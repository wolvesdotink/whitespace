//! The module's records: published posts, deleted post ids and the hub
//! media keys that signed records. Every query of the module's schema
//! lives here. Another module's records are read only through the
//! [`KeyDirectory`] and the [`FollowGraph`] of `ws-core`, on the same
//! connection.
//!
//! # Isolation
//!
//! A write runs at `READ COMMITTED`, set explicitly by [`begin`], whatever
//! the database's default is: after a statement waited for a lock, the
//! next statement must see what the lock holder committed, such as a
//! revocation. A read runs in one `REPEATABLE READ READ ONLY` transaction,
//! set by [`begin_read`], so the posts, the follow graph and the key
//! standings of one answer come from one snapshot.
//!
//! # Locking
//!
//! A publication takes, in this order:
//!
//! 1. the transaction-scoped advisory lock of its post id, so one post id
//!    has one writer at a time, and two copies of one publication, or a
//!    publication and a deletion of the same post, run one after the
//!    other;
//! 2. the shared lock on the post's signing key, through
//!    [`KeyDirectory::lock_device_key`], which a revocation of that key
//!    waits for;
//! 3. the hub clock row, which the identity module locks when it moves the
//!    clock forward, through [`KeyDirectory::hub_clock`];
//! 4. the row of the hub media key in `media_keys` if it inserts it, and
//!    the new post row.
//!
//! The identity module takes a key's lock before the clock row too, and
//! takes no lock of this module, so no two transactions wait for each
//! other in a cycle. Two publications of different posts share the
//! clock row and the media key row, and always ask for them in the same
//! order.
//!
//! The clock is read after the key's lock is held. So a revocation of the
//! key is either recorded before, and the publication sees its R, which is
//! at or before the clock reading because the clock never goes back, or
//! it waits until the publication commits and then reads the clock itself,
//! so its R is at or after the receipt time. If R equals the receipt time,
//! the post counts as received at R, so the hub stops serving it (section
//! 15), which the reads below do.
//!
//! A deletion takes only the advisory lock of its post id.
//!
//! A transaction that refuses a publication commits anyway, having written
//! nothing of its own, so the clock reading it acted on is stored, as the
//! identity module does for every reading it acts on.
//!
//! # What a read serves
//!
//! A read serves a post only while it is not deleted, the identity module
//! has a record of its signing key for the post's account, and that record
//! shows no revocation at or before the post's receipt time (section 15).
//! A page drops the posts it may not serve after it selected them, so a
//! page can hold fewer posts than its limit while more follow.

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{Caller, DeviceKeyRecord, FollowGraph, KeyDirectory, publish as publish_event};
use ws_protocol::post::{Publication, Receipts, SignedPost};
use ws_protocol::{AccountId, ContentId, KeyId, UnixTime};

use crate::check;
use crate::env::Env;
use crate::error::{Code, Failure};
use crate::events::{PostDeleted, PostPublished};
use crate::hooks::hook;
use crate::keys::HubMediaKey;
use crate::ordering::{OrderingInput, PostAttributes, Rule};
use crate::text;

/// The first key of every advisory lock of this module, "post" in ASCII.
/// The second key comes from the post id, see [`post_lock_key`]. Other
/// code that uses two-key advisory locks picks another first key.
pub(crate) const POST_LOCK_CLASS: i32 = 0x706f_7374;

/// The rule of every list the store serves.
const RULE: Rule = Rule::NewestFirst;

/// What [`publish`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// The hub published the post now and signed this record.
    Published(Vec<u8>),
    /// The hub had published the post before. This is the record it
    /// signed then.
    Existing(Vec<u8>),
}

/// A place in a list: the publication time and the post id of a post.
/// A page holds the posts below it in the order of the rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Position {
    pub(crate) published_at: u64,
    pub(crate) post_id: [u8; 33],
}

/// A post the store may serve, with what a viewer needs to verify it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ServedPost {
    pub(crate) post_id: ContentId,
    pub(crate) envelope: Vec<u8>,
    pub(crate) record: Vec<u8>,
    pub(crate) position: Position,
}

/// A hub media key as the module recorded it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MediaKey {
    pub(crate) key_id: KeyId,
    pub(crate) verifying_key: Vec<u8>,
}

/// Posts to serve and the key standings a viewer needs for them: the
/// device keys that signed them and the hub media keys that signed their
/// records, each once.
#[derive(Debug, Clone, Default)]
pub(crate) struct Served {
    pub(crate) posts: Vec<ServedPost>,
    pub(crate) devices: Vec<(KeyId, DeviceKeyRecord)>,
    pub(crate) media: Vec<MediaKey>,
}

/// One page of a list.
#[derive(Debug, Clone, Default)]
pub(crate) struct Page {
    pub(crate) served: Served,
    /// The position of the last post selected, if the list goes on after
    /// it.
    pub(crate) next: Option<Position>,
}

/// Begins a writing transaction at `READ COMMITTED`, see the module docs.
async fn begin(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// Begins a reading transaction with one snapshot, see the module docs.
async fn begin_read(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// The second key of the advisory lock of `post_id`: four bytes of its
/// digest. When two post ids share a key, their writers wait for each
/// other, which is safe.
pub(crate) fn post_lock_key(post_id: &ContentId) -> i32 {
    let bytes = post_id.to_bytes();
    i32::from_be_bytes([bytes[1], bytes[2], bytes[3], bytes[4]])
}

/// Takes the advisory lock of `post_id` for the rest of the transaction.
async fn lock_post(conn: &mut PgConnection, post_id: &ContentId) -> Result<(), Failure> {
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(POST_LOCK_CLASS)
        .bind(post_lock_key(post_id))
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// What the store recorded about a post id before a publication.
struct Earlier {
    deleted: bool,
    received_at: UnixTime,
    record: Option<Vec<u8>>,
}

async fn earlier(conn: &mut PgConnection, post_id: &ContentId) -> Result<Option<Earlier>, Failure> {
    let row: Option<(bool, i64, Option<Vec<u8>>)> =
        sqlx::query_as("SELECT deleted, received_at, record FROM posts.posts WHERE post_id = $1")
            .bind(&post_id.to_bytes()[..])
            .fetch_optional(&mut *conn)
            .await?;
    row.map(|(deleted, received_at, record)| {
        Ok(Earlier {
            deleted,
            received_at: UnixTime::from_secs(text::time_from_db(received_at)?),
            record,
        })
    })
    .transpose()
}

/// Publishes `signed` for the account of `caller`, the device that signed
/// the publication request, or returns the record of an earlier
/// publication of the same post id. Section 12.1, in its order:
///
/// 1. Take the post id's lock, then read what the store has for the id.
/// 2. Lock the signing key's standing, then read the hub clock. The
///    receipt time is the one recorded before, or this reading.
/// 3. Steps 4 to 11 of section 11 ([`check::verify`]).
/// 4. A deleted post id: `post_deleted`. A published one: its first
///    record, with its times unchanged.
/// 5. The publish rule ([`check::publishable`]).
/// 6. Sign the record with `media_key`: received and published at the
///    clock reading. Store the envelope, the record, the request's key
///    and the event, and commit.
///
/// The caller compared the post id in the request with the envelope's
/// content id and parsed the envelope before.
pub(crate) async fn publish(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    media_key: &HubMediaKey,
    caller: &Caller,
    signed: &SignedPost,
    env: &Env,
) -> Result<Outcome, Failure> {
    let post_id = signed.content_id();
    let account = caller.account();
    let mut tx = begin(pool).await?;
    lock_post(&mut tx, &post_id).await?;
    let earlier = earlier(&mut tx, &post_id).await?;
    let standing = directory
        .lock_device_key(&mut tx, &signed.signer_key_id())
        .await?;
    let now = directory.hub_clock(&mut tx).await?;
    hook!(env, PublishLocked);

    let received_at = earlier.as_ref().map_or(now, |e| e.received_at);
    let outcome = decide(
        signed,
        standing.as_ref(),
        &account,
        received_at,
        now,
        earlier,
    );
    let post = match outcome {
        Decision::Refuse(failure) => {
            tx.commit().await?;
            return Err(failure);
        }
        Decision::Existing(record) => {
            tx.commit().await?;
            return Ok(Outcome::Existing(record));
        }
        Decision::Publish(post) => post,
    };

    let record = Publication::new(post_id, account, Receipts::new(now, None), now)
        .and_then(|record| record.sign(media_key.signing_key()))
        .map_err(|_| Failure::Internal("signing a publication record failed"))?;
    let at = text::time_to_db(now.as_secs())?;
    sqlx::query(
        "INSERT INTO posts.media_keys (key_id, verifying_key, first_used_at)
         VALUES ($1, $2, $3) ON CONFLICT (key_id) DO NOTHING",
    )
    .bind(&media_key.key_id().as_bytes()[..])
    .bind(media_key.verifying_key().as_bytes())
    .bind(at)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO posts.posts (post_id, account, received_at, published_at, envelope,
                                  signer_key_id, record, media_key_id, request_key_id)
         VALUES ($1, $2, $3, $3, $4, $5, $6, $7, $8)",
    )
    .bind(&post_id.to_bytes()[..])
    .bind(&account.as_bytes()[..])
    .bind(at)
    .bind(post.as_bytes())
    .bind(&post.signer().as_bytes()[..])
    .bind(record.as_bytes())
    .bind(&media_key.key_id().as_bytes()[..])
    .bind(&caller.key_id().as_bytes()[..])
    .execute(&mut *tx)
    .await?;
    let event = PostPublished {
        post_id: post_id.to_text(),
        account: text::hex(account.as_bytes()),
    };
    publish_event(&mut tx, &event)
        .await
        .map_err(|_| Failure::Internal("publishing an event failed"))?;
    hook!(env, PublishRecorded);
    tx.commit().await?;
    Ok(Outcome::Published(record.as_bytes().to_vec()))
}

/// What a publication does once it holds its locks.
enum Decision {
    Refuse(Failure),
    Existing(Vec<u8>),
    Publish(ws_protocol::post::VerifiedPost),
}

fn decide(
    signed: &SignedPost,
    standing: Option<&DeviceKeyRecord>,
    account: &AccountId,
    received_at: UnixTime,
    now: UnixTime,
    earlier: Option<Earlier>,
) -> Decision {
    let post = match check::verify(signed, standing, account, received_at, now) {
        Ok(post) => post,
        Err(failure) => return Decision::Refuse(failure),
    };
    match earlier {
        Some(Earlier { deleted: true, .. }) => Decision::Refuse(Failure::refuse(
            Code::PostDeleted,
            "This post was deleted, and its id is never published again.",
        )),
        Some(Earlier {
            record: Some(record),
            ..
        }) => Decision::Existing(record),
        Some(Earlier { record: None, .. }) => {
            Decision::Refuse(Failure::Internal("a published post without a record"))
        }
        None => match check::publishable(&post) {
            Ok(()) => Decision::Publish(post),
            Err(failure) => Decision::Refuse(failure),
        },
    }
}

/// Deletes the post `post_id` of `account`. Returns whether this call
/// deleted it: `false` if it was deleted before. Section 5.3: the request
/// passed the acceptance step, and the post's publication record must
/// name the account the request acts for, which the stored row does.
///
/// # Errors
///
/// `post_not_found` if the hub never published the post id, or published
/// it for another account. The two answers are the same, so a deletion
/// tells nobody whether another account's post exists.
pub(crate) async fn delete(
    pool: &PgPool,
    account: &AccountId,
    post_id: &ContentId,
    env: &Env,
) -> Result<bool, Failure> {
    let mut tx = begin(pool).await?;
    lock_post(&mut tx, post_id).await?;
    hook!(env, DeleteLocked);
    let row: Option<(Vec<u8>, bool)> =
        sqlx::query_as("SELECT account, deleted FROM posts.posts WHERE post_id = $1")
            .bind(&post_id.to_bytes()[..])
            .fetch_optional(&mut *tx)
            .await?;
    let deleted = match row {
        Some((owner, deleted)) if owner == account.as_bytes() => deleted,
        _ => {
            return Err(Failure::refuse(
                Code::PostNotFound,
                "No post of this account has this id.",
            ));
        }
    };
    if deleted {
        return Ok(false);
    }
    sqlx::query(
        "UPDATE posts.posts
         SET deleted = true, envelope = NULL, signer_key_id = NULL, record = NULL,
             media_key_id = NULL, request_key_id = NULL
         WHERE post_id = $1",
    )
    .bind(&post_id.to_bytes()[..])
    .execute(&mut *tx)
    .await?;
    let event = PostDeleted {
        post_id: post_id.to_text(),
        account: text::hex(account.as_bytes()),
    };
    publish_event(&mut tx, &event)
        .await
        .map_err(|_| Failure::Internal("publishing an event failed"))?;
    tx.commit().await?;
    Ok(true)
}

/// A stored post that is not deleted, as a page or a read selects it.
struct Row {
    post_id: ContentId,
    account: AccountId,
    received_at: UnixTime,
    position: Position,
    envelope: Vec<u8>,
    signer_key_id: KeyId,
    record: Vec<u8>,
    media_key_id: KeyId,
}

type DbRow = (
    Vec<u8>,
    Vec<u8>,
    i64,
    i64,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
);

/// The columns of a [`DbRow`], as a literal for `concat!`.
macro_rules! select_posts {
    () => {
        "SELECT post_id, account, received_at, published_at, envelope,
                signer_key_id, record, media_key_id
         FROM posts.posts"
    };
}

fn row(db: DbRow) -> Result<Row, Failure> {
    let (post_id, account, received_at, published_at, envelope, signer, record, media) = db;
    let missing = || Failure::Internal("a published post without its envelope or record");
    let published_at = text::time_from_db(published_at)?;
    let post_bytes: [u8; 33] = post_id
        .as_slice()
        .try_into()
        .map_err(|_| Failure::Internal("a post id of the wrong length in the database"))?;
    Ok(Row {
        post_id: text::post_id_from_db(&post_id)?,
        account: text::account_from_db(&account)?,
        received_at: UnixTime::from_secs(text::time_from_db(received_at)?),
        position: Position {
            published_at,
            post_id: post_bytes,
        },
        envelope: envelope.ok_or_else(missing)?,
        signer_key_id: text::key_id_from_db(&signer.ok_or_else(missing)?)?,
        record: record.ok_or_else(missing)?,
        media_key_id: text::key_id_from_db(&media.ok_or_else(missing)?)?,
    })
}

/// Whether the hub may serve a post of `account` received at
/// `received_at`, signed by the key whose record is `standing`: the key
/// acts for the account, and no revocation is recorded at or before the
/// receipt time (section 15).
pub(crate) fn may_serve(
    standing: Option<&DeviceKeyRecord>,
    account: &AccountId,
    received_at: UnixTime,
) -> bool {
    standing.is_some_and(|record| {
        record.account == *account && record.revoked_at.is_none_or(|r| r > received_at)
    })
}

/// The rows of `rows` the hub may serve, with the key standings for them.
async fn serve(
    conn: &mut PgConnection,
    directory: &dyn KeyDirectory,
    rows: Vec<Row>,
) -> Result<Served, Failure> {
    let mut signers: Vec<KeyId> = rows.iter().map(|row| row.signer_key_id).collect();
    signers.sort_unstable();
    signers.dedup();
    let standings = directory.device_keys(conn, &signers).await?;
    let standing = |id: &KeyId| {
        standings
            .iter()
            .find(|(key, _)| key == id)
            .map(|(_, record)| record)
    };
    let rows: Vec<Row> = rows
        .into_iter()
        .filter(|row| may_serve(standing(&row.signer_key_id), &row.account, row.received_at))
        .collect();

    let mut devices: Vec<(KeyId, DeviceKeyRecord)> = Vec::new();
    let mut media_ids: Vec<Vec<u8>> = Vec::new();
    for row in &rows {
        if !devices.iter().any(|(id, _)| *id == row.signer_key_id)
            && let Some(record) = standing(&row.signer_key_id)
        {
            devices.push((row.signer_key_id, record.clone()));
        }
        let media = row.media_key_id.as_bytes().to_vec();
        if !media_ids.contains(&media) {
            media_ids.push(media);
        }
    }
    let media: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT key_id, verifying_key FROM posts.media_keys WHERE key_id = ANY($1)
         ORDER BY first_used_at, key_id",
    )
    .bind(&media_ids)
    .fetch_all(&mut *conn)
    .await?;
    Ok(Served {
        posts: rows
            .into_iter()
            .map(|row| ServedPost {
                post_id: row.post_id,
                envelope: row.envelope,
                record: row.record,
                position: row.position,
            })
            .collect(),
        devices,
        media: media
            .into_iter()
            .map(|(key_id, verifying_key)| {
                Ok(MediaKey {
                    key_id: text::key_id_from_db(&key_id)?,
                    verifying_key,
                })
            })
            .collect::<Result<_, Failure>>()?,
    })
}

/// The post `post_id` with the key standings a viewer needs, or `None` if
/// the hub may not serve it: never published, deleted, or signed by a key
/// revoked at or before its receipt time. The three are not told apart.
pub(crate) async fn read(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    post_id: &ContentId,
) -> Result<Option<Served>, Failure> {
    let mut tx = begin_read(pool).await?;
    let found: Option<DbRow> = sqlx::query_as(concat!(
        select_posts!(),
        " WHERE post_id = $1 AND NOT deleted"
    ))
    .bind(&post_id.to_bytes()[..])
    .fetch_optional(&mut *tx)
    .await?;
    let Some(found) = found else {
        return Ok(None);
    };
    let served = serve(&mut tx, directory, vec![row(found)?]).await?;
    tx.commit().await?;
    Ok((!served.posts.is_empty()).then_some(served))
}

/// The bounds of a page in the order of the rule: the posts strictly below
/// `before` and strictly above `after`.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Bounds {
    pub(crate) before: Option<Position>,
    pub(crate) after: Option<Position>,
}

/// The query of a page. Its `ORDER BY` is the rule's, see
/// `Rule::sql_order`, and a unit test holds the two together.
const PAGE_SQL: &str = concat!(
    select_posts!(),
    "
     WHERE NOT deleted AND account = ANY($1)
       AND (published_at, post_id) < ($2, $3)
       AND (published_at, post_id) > ($4, $5)
     ORDER BY published_at DESC, post_id DESC
     LIMIT $6"
);

/// Selects at most `limit` posts of `accounts` within `bounds`, in the
/// order of the rule, orders them with the rule's function, and drops the
/// ones the hub may not serve. `follows` is the reader's follow graph for
/// a list built from it.
async fn page(
    conn: &mut PgConnection,
    directory: &dyn KeyDirectory,
    accounts: &[AccountId],
    follows: Option<Vec<AccountId>>,
    bounds: Bounds,
    limit: u32,
) -> Result<Page, Failure> {
    let ids: Vec<Vec<u8>> = accounts.iter().map(|a| a.as_bytes().to_vec()).collect();
    let before = bounds.before.unwrap_or(Position {
        published_at: u64::try_from(i64::MAX).unwrap_or(u64::MAX),
        post_id: [0xff; 33],
    });
    let (after_time, after_id) = match bounds.after {
        Some(after) => (
            text::time_to_db(after.published_at)?,
            after.post_id.to_vec(),
        ),
        None => (-1, Vec::new()),
    };
    // One row more than the page, to know whether the list goes on.
    let fetch = i64::from(limit) + 1;
    let rows: Vec<DbRow> = sqlx::query_as(PAGE_SQL)
        .bind(&ids)
        .bind(text::time_to_db(before.published_at)?)
        .bind(&before.post_id[..])
        .bind(after_time)
        .bind(after_id)
        .bind(fetch)
        .fetch_all(&mut *conn)
        .await?;
    let take = usize::try_from(limit).unwrap_or(usize::MAX);
    let more = rows.len() > take;
    let mut rows: Vec<Row> = rows
        .into_iter()
        .take(take)
        .map(row)
        .collect::<Result<_, _>>()?;
    let next = if more {
        rows.last().map(|row| row.position)
    } else {
        None
    };

    // The rule's function decides the order of what was selected.
    let ordered = RULE.order(OrderingInput {
        posts: rows
            .iter()
            .map(|row| PostAttributes {
                post_id: row.post_id,
                account: row.account,
                published_at: UnixTime::from_secs(row.position.published_at),
            })
            .collect(),
        follows,
        seed: [0; 32],
    });
    let mut sorted = Vec::with_capacity(ordered.len());
    for attributes in ordered {
        if let Some(index) = rows
            .iter()
            .position(|row| row.post_id == attributes.post_id)
        {
            sorted.push(rows.swap_remove(index));
        }
    }
    let served = serve(conn, directory, sorted).await?;
    Ok(Page { served, next })
}

/// One page of the posts of `account`, newest first.
pub(crate) async fn account_page(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    account: &AccountId,
    before: Option<Position>,
    limit: u32,
) -> Result<Page, Failure> {
    let mut tx = begin_read(pool).await?;
    let bounds = Bounds {
        before,
        after: None,
    };
    let page = page(&mut tx, directory, &[*account], None, bounds, limit).await?;
    tx.commit().await?;
    Ok(page)
}

/// One page of the following feed of `reader`: the posts of the accounts
/// it follows, newest first, within `bounds`.
pub(crate) async fn feed_page(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    graph: &dyn FollowGraph,
    reader: &AccountId,
    bounds: Bounds,
    limit: u32,
) -> Result<Page, Failure> {
    let mut tx = begin_read(pool).await?;
    let follows = graph.following(&mut tx, reader).await?;
    let page = page(
        &mut tx,
        directory,
        &follows,
        Some(follows.clone()),
        bounds,
        limit,
    )
    .await?;
    tx.commit().await?;
    Ok(page)
}

/// Every hub media key that signed a stored record, oldest first.
pub(crate) async fn media_keys(pool: &PgPool) -> Result<Vec<MediaKey>, Failure> {
    let rows: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT key_id, verifying_key FROM posts.media_keys ORDER BY first_used_at, key_id",
    )
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(|(key_id, verifying_key)| {
            Ok(MediaKey {
                key_id: text::key_id_from_db(&key_id)?,
                verifying_key,
            })
        })
        .collect()
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn a_page_is_selected_in_the_order_of_the_rule() {
        let order = format!("ORDER BY {}\n", RULE.sql_order());
        assert!(PAGE_SQL.contains(&order), "{PAGE_SQL}");
    }

    #[test]
    fn a_revocation_at_the_receipt_time_stops_serving() {
        let account = AccountId::from_bytes([1; 16]);
        let standing = |revoked_at: Option<u64>| DeviceKeyRecord {
            account,
            key: Vec::new(),
            revoked_at: revoked_at.map(UnixTime::from_secs),
        };
        let at = UnixTime::from_secs(100);
        assert!(may_serve(Some(&standing(None)), &account, at));
        assert!(may_serve(Some(&standing(Some(101))), &account, at));
        assert!(!may_serve(Some(&standing(Some(100))), &account, at));
        assert!(!may_serve(Some(&standing(Some(99))), &account, at));
        assert!(!may_serve(None, &account, at));
        let other = AccountId::from_bytes([2; 16]);
        assert!(!may_serve(Some(&standing(None)), &other, at));
    }
}
