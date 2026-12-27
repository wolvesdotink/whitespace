//! The collections of posts that curators choose for Explore. The README gives
//! the rules and their reasons.

use serde::{Deserialize, Serialize};
use sqlx::postgres::PgRow;
use sqlx::{FromRow, PgConnection, PgPool, Row as _};
use utoipa::ToSchema;
use ws_core::{
    ActingRole, AppState, KeyDirectory, PostCollected, SignedRequest, StaffAction, StaffCaller,
    StaffLogEntry, StaffResource, acting_account,
};
use ws_protocol::post::SignedPost;
use ws_protocol::{AccountId, ContentId};

use super::{
    Audience, Lookups, Row, Served, begin, begin_read, by_ids, lock_post, lock_post_shared,
    media_data, places::lock_standing, post_lock_key, publish_event, served,
};
use crate::error::{Code, Failure};
use crate::text;

/// How many collections run at once at most: they stand above the topics and
/// must not push the sample away.
pub(crate) const MAX_RUNNING: i64 = 6;
/// How long one runs at most, from its start.
pub(crate) const MAX_SECS: i64 = 30 * 86_400;
/// How many posts a collection shows its reader at least. With fewer it is not
/// there for them: it would praise one account.
const SHOWN_MIN: usize = 3;
/// How long the hub keeps one after its end: a complaint about it can still be
/// decided then.
const KEPT_SECS: i64 = 184 * 86_400;
/// How many of the newest a curator reads.
const LISTED: i64 = 100;

/// The first key of the advisory lock that every change of a collection takes,
/// "coll" in ASCII. The second is 0: there are few changes.
const LOCK_CLASS: i32 = 0x636f_6c6c;

/// Why no curator can choose a post that everyone reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Unfit {
    /// It is a highlight, which shows on its author's page and nowhere else.
    Highlight,
    /// Its author labelled it as a paid partnership, or a moderator marked it as
    /// an advertisement.
    Advertising,
    /// Its author keeps it, or all of their posts, out of collections.
    KeptOut,
}

/// Why no collection shows the post, although everyone reads it.
pub(crate) fn unfit(
    envelope: &[u8],
    marked_as_ad: bool,
    highlight: bool,
) -> Result<Option<Unfit>, Failure> {
    let post = SignedPost::from_bytes(envelope)
        .and_then(|signed| signed.read_stored())
        .map_err(|_| Failure::Internal("a stored post does not parse"))?;
    Ok(if highlight {
        Some(Unfit::Highlight)
    } else if marked_as_ad || post.paid_partnership() {
        Some(Unfit::Advertising)
    } else {
        None
    })
}

fn unfit_row(row: &Row) -> Result<Option<Unfit>, Failure> {
    unfit(&row.envelope, row.marked_as_ad, row.places.highlight)
}

/// A text in the languages of the app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct InBothLanguages {
    /// German.
    pub de: String,
    /// English.
    pub en: String,
}

/// What readers find above the posts of a collection, and until when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Face {
    pub(crate) title: InBothLanguages,
    pub(crate) sentence: InBothLanguages,
    pub(crate) ends_at: i64,
}

/// A collection as stored, without its posts.
#[derive(Debug, Clone)]
pub(crate) struct Collection {
    pub(crate) id: Vec<u8>,
    pub(crate) version: i32,
    pub(crate) face: Face,
    pub(crate) started_at: i64,
    pub(crate) changed_by: Vec<u8>,
}

impl FromRow<'_, PgRow> for Collection {
    fn from_row(row: &PgRow) -> Result<Self, sqlx::Error> {
        let words = |de, en| -> Result<InBothLanguages, sqlx::Error> {
            let (de, en) = (row.try_get(de)?, row.try_get(en)?);
            Ok(InBothLanguages { de, en })
        };
        Ok(Self {
            id: row.try_get("id")?,
            version: row.try_get("version")?,
            face: Face {
                title: words("title_de", "title_en")?,
                sentence: words("sentence_de", "sentence_en")?,
                ends_at: row.try_get("ends_at")?,
            },
            started_at: row.try_get("started_at")?,
            changed_by: row.try_get("changed_by")?,
        })
    }
}

/// What a curator wants a collection to be, its words checked.
#[derive(Debug)]
pub(crate) struct Wanted {
    /// The version they read, or 0 for a new collection.
    pub(crate) version: i32,
    pub(crate) face: Face,
    /// In their order, none twice.
    pub(crate) posts: Vec<ContentId>,
}

/// Takes the lock of every collection until the transaction ends.
pub(crate) async fn lock(conn: &mut PgConnection) -> Result<(), Failure> {
    sqlx::query("SELECT pg_advisory_xact_lock($1, 0)")
        .bind(LOCK_CLASS)
        .execute(conn)
        .await?;
    Ok(())
}

async fn stored(conn: &mut PgConnection, id: &[u8; 16]) -> Result<Option<Collection>, Failure> {
    let found = sqlx::query_as("SELECT * FROM posts.collections WHERE id = $1");
    Ok(found.bind(&id[..]).fetch_optional(conn).await?)
}

/// Each of `collections` with its posts, in its order.
async fn with_posts(
    conn: &mut PgConnection,
    collections: Vec<Collection>,
) -> Result<Vec<(Collection, Vec<ContentId>)>, Failure> {
    let ids: Vec<&[u8]> = collections.iter().map(|c| c.id.as_slice()).collect();
    let rows: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT collection, post_id FROM posts.collection_posts
         WHERE collection = ANY($1) ORDER BY position",
    )
    .bind(&ids)
    .fetch_all(conn)
    .await?;
    let posts_of = |id: &[u8]| {
        let posts = rows.iter().filter(|(collection, _)| collection == id);
        posts.map(|(_, post)| text::post_id_from_db(post)).collect()
    };
    let found = collections.into_iter().map(|collection| {
        let posts: Result<Vec<ContentId>, Failure> = posts_of(&collection.id);
        Ok((collection, posts?))
    });
    found.collect()
}

/// Those of `posts` that their authors keep out of collections. A collection that
/// has one loses it as the author says so, so only what puts posts in asks.
pub(crate) async fn kept_out(
    conn: &mut PgConnection,
    posts: &[ContentId],
) -> Result<Vec<ContentId>, Failure> {
    let ids: Vec<Vec<u8>> = posts.iter().map(|id| id.to_bytes().to_vec()).collect();
    let found: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT post_id FROM posts.posts WHERE post_id = ANY($1)
             AND (not_in_collections OR account IN (SELECT account FROM posts.kept_out))",
    )
    .bind(&ids)
    .fetch_all(conn)
    .await?;
    found.iter().map(|id| text::post_id_from_db(id)).collect()
}

/// Whether `account` keeps all its posts out of collections.
pub(crate) async fn keeps_all_out(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<bool, Failure> {
    let found = sqlx::query_scalar("SELECT EXISTS (SELECT FROM posts.kept_out WHERE account = $1)");
    let found = found.bind(&account.as_bytes()[..]).fetch_one(conn).await?;
    Ok(found)
}

/// Whether `account` keeps its post `post_id` out of collections, `None` if it
/// has no such post.
pub(crate) async fn keeps_out(
    pool: &PgPool,
    account: &AccountId,
    post_id: &ContentId,
) -> Result<Option<bool>, Failure> {
    let found = sqlx::query_scalar(
        "SELECT not_in_collections FROM posts.posts
         WHERE post_id = $1 AND account = $2 AND NOT deleted AND NOT delete_on_lift",
    )
    .bind(post_id.to_bytes().to_vec())
    .bind(&account.as_bytes()[..]);
    Ok(found.fetch_optional(pool).await?)
}

/// Takes the post `post_id` of the caller of `signed`, or of the organisation
/// that they are an editor of, out of every collection and keeps it out, or lets
/// curators choose it again. Also one that a moderator removed, which would come
/// back with a reversal. Of a curator who chooses it meanwhile the author counts.
///
/// # Errors
///
/// `post_not_found`, and those of [`acting_account`].
pub(crate) async fn keep_out(
    state: &AppState,
    signed: &SignedRequest,
    post_id: &ContentId,
    kept_out: bool,
) -> Result<(), Failure> {
    let mut tx = begin(state.pool()).await?;
    lock_post(&mut tx, post_id).await?;
    let author = acting_account(state, &mut tx, signed, ActingRole::Editor).await?;
    lock_standing(state, &mut tx, &signed.caller().account()).await?;
    lock(&mut tx).await?;
    let changed = sqlx::query(
        "UPDATE posts.posts SET not_in_collections = $3
         WHERE post_id = $1 AND account = $2 AND NOT deleted AND NOT delete_on_lift",
    )
    .bind(&post_id.to_bytes()[..])
    .bind(&author.as_bytes()[..])
    .bind(kept_out)
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() == 0 {
        let detail = "No post of this account has this id.";
        return Err(refuse(Code::PostNotFound, detail));
    }
    if kept_out {
        forget(&mut tx, post_id).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// [`keep_out`] for every post of the account, later ones too. For an organisation
/// its admins say it.
///
/// # Errors
///
/// Those of [`acting_account`].
pub(crate) async fn keep_all_out(
    state: &AppState,
    signed: &SignedRequest,
    kept_out: bool,
) -> Result<(), Failure> {
    let mut tx = begin(state.pool()).await?;
    let author = acting_account(state, &mut tx, signed, ActingRole::Admin).await?;
    lock_standing(state, &mut tx, &signed.caller().account()).await?;
    lock(&mut tx).await?;
    let statements: &[&'static str] = if kept_out {
        &[
            "INSERT INTO posts.kept_out VALUES ($1) ON CONFLICT DO NOTHING",
            "DELETE FROM posts.collection_posts c USING posts.posts p
             WHERE c.post_id = p.post_id AND p.account = $1",
        ]
    } else {
        &["DELETE FROM posts.kept_out WHERE account = $1"]
    };
    for &statement in statements {
        let statement = sqlx::query(statement).bind(&author.as_bytes()[..]);
        statement.execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Takes the post out of every collection. The caller holds its lock.
pub(super) async fn forget(conn: &mut PgConnection, post_id: &ContentId) -> Result<(), Failure> {
    sqlx::query("DELETE FROM posts.collection_posts WHERE post_id = $1")
        .bind(&post_id.to_bytes()[..])
        .execute(conn)
        .await?;
    Ok(())
}

fn refuse(code: Code, detail: &'static str) -> Failure {
    Failure::refuse(code, detail)
}

/// Makes the collection `id` what `wanted` says, with an entry in the staff log
/// for each thing that changed, and returns its version. A repeat changes
/// nothing.
///
/// Locks the ids of the posts, shared, then the standing of their accounts, then
/// the collections, and the staff log last. So a deletion or a removal of a post
/// comes before, and the post is refused, or after, and takes it out again, and so
/// does an author who leaves. Tells the author of each post it adds.
///
/// # Errors
///
/// `collection_not_found`, `collection_changed` for another version than the
/// newest, `collection_ended`, `too_many_collections`, `invalid_end`, and for the post at
/// fault `post_not_found` where the public read finds none, `post_unfit` or
/// `same_account`. A post that is in the collection already is not asked again.
pub(crate) async fn save(
    state: &AppState,
    lookups: Lookups<'_>,
    audience: &Audience<'_>,
    staff: StaffCaller,
    id: [u8; 16],
    wanted: &Wanted,
) -> Result<i32, Failure> {
    let (directory, ..) = lookups;
    let mut tx = begin(state.pool()).await?;
    let mut keys: Vec<&ContentId> = wanted.posts.iter().collect();
    keys.sort_unstable_by_key(|post| post_lock_key(post));
    for post in keys {
        lock_post_shared(&mut tx, post).await?;
    }
    let bytes: Vec<Vec<u8>> = (wanted.posts.iter())
        .map(|post| post.to_bytes().to_vec())
        .collect();
    let accounts: Vec<(Vec<u8>, Vec<u8>)> =
        sqlx::query_as("SELECT post_id, account FROM posts.posts WHERE post_id = ANY($1)")
            .bind(&bytes)
            .fetch_all(&mut *tx)
            .await?;
    let mut authors = Vec::with_capacity(accounts.len());
    for (_, account) in &accounts {
        authors.push(text::account_from_db(account)?);
    }
    authors.sort_unstable();
    authors.dedup();
    audience.standing.lock_standing(&mut tx, &authors).await?;
    lock(&mut tx).await?;

    let now = text::time_to_db(directory.peek_hub_clock(&mut tx).await?.as_secs())?;
    let before = stored(&mut tx, &id).await?.into_iter().collect();
    let before = with_posts(&mut tx, before).await?.pop();
    let (before, had) = before.map_or((None, Vec::new()), |(was, had)| (Some(was), had));
    let started_at = match &before {
        Some(was) if was.face == wanted.face && had == wanted.posts => return Ok(was.version),
        Some(was) if was.version != wanted.version => {
            return Err(refuse(
                Code::CollectionChanged,
                "Somebody changed this collection meanwhile. Read it again.",
            ));
        }
        Some(was) if was.face.ends_at <= now => {
            return Err(refuse(Code::CollectionEnded, "This collection ended."));
        }
        Some(was) => was.started_at,
        None if wanted.version != 0 => {
            return Err(refuse(
                Code::CollectionNotFound,
                "No collection has this id.",
            ));
        }
        None => {
            let running: i64 =
                sqlx::query_scalar("SELECT count(*) FROM posts.collections WHERE ends_at > $1")
                    .bind(now)
                    .fetch_one(&mut *tx)
                    .await?;
            if running >= MAX_RUNNING {
                return Err(refuse(
                    Code::TooManyCollections,
                    "At most 6 collections run at once. End one first.",
                ));
            }
            now
        }
    };
    if wanted.face.ends_at <= now || wanted.face.ends_at > started_at.saturating_add(MAX_SECS) {
        return Err(refuse(
            Code::InvalidEnd,
            "A collection ends in the future, at most 30 days after its start.",
        ));
    }

    let added: Vec<ContentId> = (wanted.posts.iter().copied())
        .filter(|post| !had.contains(post))
        .collect();
    let read = by_ids(&mut tx, lookups, audience, &added).await?;
    let kept_out = kept_out(&mut tx, &added).await?;
    let mut seen: Vec<&[u8]> = Vec::with_capacity(wanted.posts.len());
    for (block, (post, bytes)) in (0..).zip(wanted.posts.iter().zip(&bytes)) {
        let at_fault = |code, detail| Failure::Refused {
            code,
            detail,
            block: Some(block),
        };
        if added.contains(post) {
            let row = read
                .iter()
                .find(|row| row.post_id == *post)
                .ok_or_else(|| {
                    at_fault(Code::PostNotFound, "The hub serves no post with this id.")
                })?;
            if unfit_row(row)?.is_some() {
                return Err(at_fault(
                    Code::PostUnfit,
                    "No collection shows an advertisement or a highlight.",
                ));
            }
            if kept_out.contains(post) {
                return Err(at_fault(
                    Code::PostUnfit,
                    "Its author keeps this post out of collections.",
                ));
            }
        }
        let account = accounts.iter().find(|(id, _)| id == bytes);
        let account = account.map_or(&[][..], |(_, account)| account);
        if seen.contains(&account) {
            return Err(at_fault(
                Code::SameAccount,
                "A collection has one post of each account.",
            ));
        }
        seen.push(account);
    }

    let version = wanted.version.saturating_add(1);
    sqlx::query(
        "INSERT INTO posts.collections VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         ON CONFLICT (id) DO UPDATE SET version = $2, title_de = $3, title_en = $4,
             sentence_de = $5, sentence_en = $6, ends_at = $8, changed_by = $9",
    )
    .bind(&id[..])
    .bind(version)
    .bind(&wanted.face.title.de)
    .bind(&wanted.face.title.en)
    .bind(&wanted.face.sentence.de)
    .bind(&wanted.face.sentence.en)
    .bind(started_at)
    .bind(wanted.face.ends_at)
    .bind(&staff.staff().as_bytes()[..])
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM posts.collection_posts WHERE collection = $1 AND post_id <> ALL($2)")
        .bind(&id[..])
        .bind(&bytes)
        .execute(&mut *tx)
        .await?;
    // A post whose account the hub deleted can go at any moment, and its row here
    // with it, so one that stays is moved and not written anew. Those added
    // cannot go: the standing of their accounts is locked.
    sqlx::query(
        "UPDATE posts.collection_posts c SET position = w.position - 1
         FROM unnest($2::bytea[]) WITH ORDINALITY AS w (post_id, position)
         WHERE c.collection = $1 AND c.post_id = w.post_id",
    )
    .bind(&id[..])
    .bind(&bytes)
    .execute(&mut *tx)
    .await?;
    let added_ids = added.iter().map(|post| post.to_bytes().to_vec());
    sqlx::query(
        "INSERT INTO posts.collection_posts (collection, post_id, position)
         SELECT $1, w.post_id, w.position - 1
         FROM unnest($2::bytea[]) WITH ORDINALITY AS w (post_id, position)
         WHERE w.post_id = ANY($3)",
    )
    .bind(&id[..])
    .bind(&bytes)
    .bind(added_ids.collect::<Vec<_>>())
    .execute(&mut *tx)
    .await?;

    for row in read {
        let event = PostCollected {
            post_id: row.post_id.to_text(),
            account: text::hex(row.account.as_bytes()),
        };
        let told = publish_event(&mut tx, &event).await;
        told.map_err(|_| Failure::Internal("publishing an event failed"))?;
    }

    let whole = StaffResource::Collection(id);
    let mut entries = Vec::new();
    match &before {
        None => entries.push((StaffAction::CollectionOpen, whole)),
        Some(was) if was.face != wanted.face => entries.push((StaffAction::CollectionEdit, whole)),
        Some(_) => {}
    }
    let of = |post| StaffResource::collection_post(&id, post);
    let taken = had.iter().filter(|post| !wanted.posts.contains(post));
    entries.extend(taken.map(|post| (StaffAction::CollectionTake, of(post))));
    entries.extend(
        added
            .iter()
            .map(|post| (StaffAction::CollectionAdd, of(post))),
    );
    let stay = had.iter().filter(|post| wanted.posts.contains(post));
    if !stay.eq(wanted.posts.iter().filter(|post| had.contains(post))) {
        entries.push((StaffAction::CollectionOrder, whole));
    }
    append(state, &mut tx, staff, entries).await?;
    tx.commit().await?;
    Ok(version)
}

/// Ends the collection `id` now, with its entry in the staff log. One that ended
/// already stays as it is.
///
/// # Errors
///
/// `collection_not_found`.
pub(crate) async fn close(
    state: &AppState,
    directory: &dyn KeyDirectory,
    staff: StaffCaller,
    id: [u8; 16],
) -> Result<(), Failure> {
    let mut tx = begin(state.pool()).await?;
    lock(&mut tx).await?;
    let now = text::time_to_db(directory.peek_hub_clock(&mut tx).await?.as_secs())?;
    let ended = sqlx::query(
        "UPDATE posts.collections SET ends_at = $2, version = version + 1, changed_by = $3
         WHERE id = $1 AND ends_at > $2",
    )
    .bind(&id[..])
    .bind(now)
    .bind(&staff.staff().as_bytes()[..])
    .execute(&mut *tx)
    .await?;
    if ended.rows_affected() == 0 {
        let found = stored(&mut tx, &id).await?.map(|_| ());
        return found.ok_or_else(|| refuse(Code::CollectionNotFound, "No collection has this id."));
    }
    let entry = (StaffAction::CollectionClose, StaffResource::Collection(id));
    append(state, &mut tx, staff, vec![entry]).await?;
    tx.commit().await?;
    Ok(())
}

async fn append(
    state: &AppState,
    conn: &mut PgConnection,
    staff: StaffCaller,
    entries: Vec<(StaffAction, StaffResource)>,
) -> Result<(), Failure> {
    let log = state.staff_log();
    let log = log.ok_or(Failure::Internal("the app has no staff log"))?;
    for (action, resource) in entries {
        log.append(conn, staff, StaffLogEntry { action, resource })
            .await?;
    }
    Ok(())
}

/// Every collection the hub keeps, the newest first, at most [`LISTED`], each
/// with its posts in order and whether the `audience` finds the post in it, and
/// the time.
pub(crate) async fn kept(
    pool: &PgPool,
    lookups: Lookups<'_>,
    audience: &Audience<'_>,
) -> Result<(Vec<(Collection, Vec<(ContentId, bool)>)>, i64), Failure> {
    let (directory, ..) = lookups;
    let mut tx = begin_read(pool).await?;
    let now = text::time_to_db(directory.peek_hub_clock(&mut tx).await?.as_secs())?;
    let collections: Vec<Collection> =
        sqlx::query_as("SELECT * FROM posts.collections ORDER BY started_at DESC, id LIMIT $1")
            .bind(LISTED)
            .fetch_all(&mut *tx)
            .await?;
    let collections = with_posts(&mut tx, collections).await?;
    let posts: Vec<ContentId> = (collections.iter())
        .flat_map(|(_, posts)| posts.iter().copied())
        .collect();
    let shown = shown(&mut tx, lookups, audience, &posts).await?;
    tx.commit().await?;
    let shows = |post: &ContentId| shown.iter().any(|row| row.post_id == *post);
    let found = collections.into_iter().map(|(collection, posts)| {
        let posts = posts.into_iter().map(|post| (post, shows(&post)));
        (collection, posts.collect())
    });
    Ok((found.collect(), now))
}

/// The running collections, or the one with the id `only`, those that opened
/// last first, each with the posts in its order that the `audience` finds there.
/// One with fewer than [`SHOWN_MIN`] of them is left out.
async fn found(
    conn: &mut PgConnection,
    lookups: Lookups<'_>,
    audience: &Audience<'_>,
    only: Option<&[u8; 16]>,
) -> Result<Vec<(Collection, Vec<Row>)>, Failure> {
    let (directory, ..) = lookups;
    let now = text::time_to_db(directory.peek_hub_clock(conn).await?.as_secs())?;
    let running = sqlx::query_as(
        "SELECT * FROM posts.collections WHERE ends_at > $1 AND ($2 IS NULL OR id = $2)
         ORDER BY started_at DESC, id",
    )
    .bind(now)
    .bind(only.map(|id| &id[..]))
    .fetch_all(&mut *conn)
    .await?;
    let mut found = Vec::new();
    for (collection, posts) in with_posts(conn, running).await? {
        let mut rows = shown(conn, lookups, audience, &posts).await?;
        rows.sort_by_key(|row| posts.iter().position(|post| *post == row.post_id));
        if rows.len() >= SHOWN_MIN {
            found.push((collection, rows));
        }
    }
    Ok(found)
}

/// The collections that the `audience` finds in Explore, in their order.
pub(crate) async fn running(
    pool: &PgPool,
    lookups: Lookups<'_>,
    audience: &Audience<'_>,
) -> Result<Vec<Collection>, Failure> {
    let mut tx = begin_read(pool).await?;
    let found = found(&mut tx, lookups, audience, None).await?;
    tx.commit().await?;
    Ok(found
        .into_iter()
        .map(|(collection, _)| collection)
        .collect())
}

/// The running collections that show a post of `account` to the `audience`, each
/// with that post, and whether the account keeps all its posts out.
pub(crate) async fn with_post_of(
    pool: &PgPool,
    lookups: Lookups<'_>,
    audience: &Audience<'_>,
    account: &AccountId,
) -> Result<(Vec<(Collection, ContentId)>, bool), Failure> {
    let mut tx = begin_read(pool).await?;
    let found = found(&mut tx, lookups, audience, None).await?;
    let kept_out = keeps_all_out(&mut tx, account).await?;
    tx.commit().await?;
    let of_account = found.into_iter().filter_map(|(collection, rows)| {
        let row = rows.iter().find(|row| row.account == *account)?;
        Some((collection, row.post_id))
    });
    Ok((of_account.collect(), kept_out))
}

/// The collection `id` with its posts, if the `audience` finds it.
pub(crate) async fn open(
    pool: &PgPool,
    lookups: Lookups<'_>,
    audience: &Audience<'_>,
    id: &[u8; 16],
) -> Result<Option<(Collection, Served)>, Failure> {
    let mut tx = begin_read(pool).await?;
    let found = found(&mut tx, lookups, audience, Some(id)).await?.pop();
    let Some((collection, rows)) = found else {
        return Ok(None);
    };
    let (directory, hub, records) = lookups;
    let media = media_data(&mut tx, directory, hub, records, &rows).await?;
    tx.commit().await?;
    Ok(Some((collection, served(rows, &media)?)))
}

/// The collections that each of `posts` is in, also ended ones, those that opened
/// first first, for the export of its author.
pub(crate) async fn of(
    conn: &mut PgConnection,
    posts: &[ContentId],
) -> Result<Vec<(ContentId, Collection)>, Failure> {
    let ids: Vec<Vec<u8>> = posts.iter().map(|id| id.to_bytes().to_vec()).collect();
    let rows = sqlx::query(
        "SELECT p.post_id, c.* FROM posts.collection_posts p
         JOIN posts.collections c ON c.id = p.collection
         WHERE p.post_id = ANY($1) ORDER BY c.started_at, c.id",
    )
    .bind(&ids)
    .fetch_all(conn)
    .await?;
    rows.iter()
        .map(|row| {
            let post = text::post_id_from_db(row.try_get("post_id")?)?;
            Ok((post, Collection::from_row(row)?))
        })
        .collect()
}

/// One round of the module's task: deletes the collections that ended
/// [`KEPT_SECS`] ago. One at a time, so that it never holds the row of one
/// collection while it waits for that of another.
pub(crate) async fn drop_old(pool: &PgPool, directory: &dyn KeyDirectory) -> Result<(), Failure> {
    loop {
        let mut tx = begin(pool).await?;
        let now = text::time_to_db(directory.peek_hub_clock(&mut tx).await?.as_secs())?;
        let dropped = sqlx::query(
            "DELETE FROM posts.collections WHERE id =
                 (SELECT id FROM posts.collections WHERE ends_at <= $1 ORDER BY ends_at LIMIT 1)",
        )
        .bind(now.saturating_sub(KEPT_SECS))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        if dropped.rows_affected() == 0 {
            return Ok(());
        }
    }
}

/// Those of `posts` that a collection shows to the `audience`, in no particular
/// order: what the public reads leave out, and an advertisement, is not there.
async fn shown(
    conn: &mut PgConnection,
    lookups: Lookups<'_>,
    audience: &Audience<'_>,
    posts: &[ContentId],
) -> Result<Vec<Row>, Failure> {
    let mut shown = by_ids(conn, lookups, audience, posts).await?;
    let mut failed = None;
    shown.retain(|row| match unfit_row(row) {
        Ok(unfit) => unfit.is_none(),
        Err(failure) => {
            failed = Some(failure);
            false
        }
    });
    failed.map_or(Ok(shown), Err)
}
