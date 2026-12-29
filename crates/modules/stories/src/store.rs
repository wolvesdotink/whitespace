//! The module's records: each story the hub published, until it ends.
//! Every query of the schema `stories` lives here, in `publish`, in
//! `read` and in the crate's `moderation`. Another module's
//! records are read only through the [`KeyDirectory`], the
//! [`HubDirectory`], the [`AccountStanding`], the [`FollowGraph`],
//! the [`ManifestRecords`] and the [`ContentCases`] of `ws-core`, on the same
//! connection.
//!
//! # Locks
//!
//! A publication takes, in this order: the advisory lock of its story id,
//! the directory module's configuration row shared
//! ([`HubDirectory::check_configuration`]), for one with media the
//! manifest's lock shared ([`ManifestRecords::lock_manifest`]), for one
//! that mentions somebody the accounts of the caller, of the story and of the
//! mentioned person and then the two that a block takes, shared
//! ([`ws_core::BlockCheck::lock_blocked_between`]), for one
//! that names an organisation the accounts of the caller and of the
//! organisation and then its row, all shared ([`ws_core::may_act`]), for one
//! in a project the caller's account and that project's row, shared, and for
//! one that runs an approved draft the row of the project that this can take
//! public ([`ws_core::lock_projects_to_publish`]) and that of its request ([`ws_core::CollaborationDrafts::lock_story`]), the
//! shared locks on the story's signing key and the manifest's, and for an
//! organisation on the key that asked, in ascending key id order
//! ([`KeyDirectory::lock_device_key`]), then
//! the hub clock row ([`KeyDirectory::hub_clock`]), and writes only
//! its own new row after it. Taking a story off a project takes the story id
//! lock, then the story's row, the accounts and the project's row. A deletion
//! takes the story id lock, then the
//! story's row, then for an organisation what [`ws_core::may_act`] locks,
//! then the account's standing shared. A report, a decision or
//! a reversal of the moderation module takes the story's row before any
//! standing too, and peeks at the clock. Taking a name out of a story takes the
//! story's row alone. The removal of ended
//! stories takes the clock row, then the rows it reads, passing over a
//! locked one. The erasure of an account takes its own rows, those it
//! published for an organisation and those that mention it, what follows a
//! block the rows in which one of the two mentions the other, and what follows
//! a deleted project the rows of its stories, in the order of their ids.
//! So the order is: story id locks, configuration row, manifest locks, a
//! story's row that exists, account rows, the row of an organisation, that of a
//! project, that of a request to work together, device key rows, clock row, new
//! rows. No transaction that holds one of this
//! module's rows waits for the clock row, and the removal of ended stories
//! waits for no row but those of the drafts that ran
//! ([`ws_core::CollaborationDrafts::stories_ended`]). Nobody who holds one of
//! these waits for a story or the clock, except for the publication, which has
//! the clock before. So no two transactions wait for each other in a cycle.
//!
//! The receipt time and the publication time of a story are one reading
//! of the hub clock, taken while the signing key's shared lock is held. A
//! revocation of the key takes its row exclusively and then reads the same
//! clock. So it was recorded before the reading, at or before it, and the
//! story is refused, or it waits for the commit and its time R lies at or
//! after P, as for posts.
//!
//! # Time
//!
//! A story ends at E, its publication time P plus 86400 seconds. Every
//! read compares E, and the expiry time of its manifest, with
//! a reading of the hub clock and serves only stories before both, so
//! serving never depends on [`remove_ended`] having run.

/// The condition on a row its author learns of: any but that of an ended
/// story that only a case keeps, which would tell them of a report. One they
/// deleted answers as a deleted one until its end, and then as one whose row
/// is gone. Of an ended one that a decision withholds ask [`ended_untold`] too.
macro_rules! author_sees {
    () => {
        "(NOT kept OR withheld_by IS NOT NULL AND NOT author_deleted)"
    };
}

mod paid;
mod publish;
mod read;
pub(crate) mod views;

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{
    AccountStanding, ActingRole, AppState, ContentCases, Event, KeyDirectory, LookupError,
    ManifestReleased, ManifestUse, PageKind, Pages, ProjectPlaces, ProjectsOpen, SignedRequest,
    Standing, StoryEnded, StoryMentionChanged, TakenOffPage, acting_account, acts_for_none,
    acts_in, hex,
};
use ws_protocol::limits::STORY_LIFETIME_SECS;
use ws_protocol::post::SignedPublication;
use ws_protocol::{AccountId, ContentId, KeyId, UnixTime};

use crate::error::{Code, Failure};

pub(crate) use publish::{Beside, Hub, Outcome, publish};
pub use read::{MAX_FOLLOWED_WITH_STORIES, MAX_LIVE_STORIES};
pub(crate) use read::{Served, following, live, live_by_device, may_serve};

/// The first key of every advisory lock of this module, "stry" in ASCII.
const STORY_LOCK_CLASS: i32 = 0x7374_7279;

/// The bytes of a column that can be empty.
type Bytes = Option<Vec<u8>>;

/// The case that keeps an ended story and withholds it, for [`ended_untold`].
macro_rules! kept_by {
    () => {
        "CASE WHEN kept THEN withheld_by END"
    };
}

/// Whether an ended story, which `kept_by!` says that a case keeps, is to its
/// author as one whose row is gone, because they may not know of that case.
async fn ended_untold(
    conn: &mut PgConnection,
    cases: &dyn ContentCases,
    kept_by: Option<Vec<u8>>,
) -> Result<bool, Failure> {
    let Some(case_id) = kept_by else {
        return Ok(false);
    };
    Ok(!cases.told(conn, case_from_db(&case_id)?).await?)
}

pub(crate) fn case_from_db(bytes: &[u8]) -> Result<[u8; 16], Failure> {
    <[u8; 16]>::try_from(bytes).map_err(|_| Failure::Internal("a stored case id is not 16 bytes"))
}

/// How many rows one transaction of [`remove_ended`], [`erase`] or the
/// export touches at most.
pub(crate) const BATCH: i64 = 100;

fn time_to_db(at: UnixTime) -> Result<i64, Failure> {
    i64::try_from(at.as_secs()).map_err(|_| Failure::Internal("a time beyond the database"))
}

fn time_from_db(secs: i64) -> Result<UnixTime, Failure> {
    u64::try_from(secs)
        .map(UnixTime::from_secs)
        .map_err(|_| Failure::Internal("a negative time in the database"))
}

pub(crate) fn content_id_from_db(bytes: &[u8]) -> Result<ContentId, Failure> {
    ContentId::from_bytes(bytes).map_err(|_| Failure::Internal("a stored id does not parse"))
}

pub(crate) fn account_from_db(bytes: &[u8]) -> Result<AccountId, Failure> {
    <[u8; 16]>::try_from(bytes)
        .map(AccountId::from_bytes)
        .map_err(|_| Failure::Internal("an account id of the wrong length"))
}

pub(crate) fn key_id_from_db(bytes: &[u8]) -> Result<KeyId, Failure> {
    <[u8; 32]>::try_from(bytes)
        .map(KeyId::from_bytes)
        .map_err(|_| Failure::Internal("a key id of the wrong length"))
}

/// The latest publication time of a story that has ended at `now`: a story
/// published at P ends at P plus [`STORY_LIFETIME_SECS`], and the hub
/// serves it only while `now` is before that.
pub(crate) fn ended_by(now: UnixTime) -> Result<i64, Failure> {
    time_to_db(UnixTime::from_secs(
        now.as_secs().saturating_sub(STORY_LIFETIME_SECS),
    ))
}

async fn begin(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

async fn lock_story(conn: &mut PgConnection, story_id: &ContentId) -> Result<(), Failure> {
    // Four bytes of the digest. Two story ids that share them wait for
    // each other, which is safe.
    let [_, a, b, c, d, ..] = story_id.to_bytes();
    let key = i32::from_be_bytes([a, b, c, d]);
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(STORY_LOCK_CLASS)
        .bind(key)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

pub(crate) fn media_key_of(record: &[u8]) -> Result<KeyId, Failure> {
    SignedPublication::from_bytes(record)
        .map(|signed| signed.signer_key_id())
        .map_err(|_| Failure::Internal("a stored publication record does not parse"))
}

fn account_deleted() -> Failure {
    Failure::refuse(Code::AccountDeleted, "The hub deleted this account.")
}

fn page_not_found() -> Failure {
    Failure::refuse(
        Code::PageNotFound,
        "No project with this id takes this from the caller.",
    )
}

/// What answers for the projects of a hub that has opened them.
fn projects(state: &AppState) -> Result<(&dyn Pages, &dyn ProjectPlaces), Failure> {
    let open = state.extension::<ProjectsOpen>();
    let mut pages = state.pages().into_iter();
    let pages = pages.find(|pages| pages.kind() == PageKind::Project);
    let found = open.and(pages).zip(state.project_places());
    found.ok_or_else(page_not_found)
}

/// Takes the story `story_id` off `project`, of which the account that `signed`
/// acts for, the caller's or an organisation's they act for there
/// ([`acts_in`]), is the owner or an admin. Then its author alone reads it. Changes nothing if
/// it is not there. The author hears of it, unless they did it. That
/// a decision withholds the story changes nothing: they may not know of it.
///
/// # Errors
///
/// Those of [`acting_account`], and `page_not_found` for everybody else.
pub(crate) async fn take_off(
    state: &AppState,
    standing: &dyn AccountStanding,
    signed: &SignedRequest,
    story_id: &ContentId,
    project: &AccountId,
) -> Result<(), Failure> {
    let (_, places) = projects(state)?;
    let mut tx = begin(state.pool()).await?;
    lock_story(&mut tx, story_id).await?;
    // The story's row before any account, as in [`delete`].
    sqlx::query("SELECT 1 FROM stories.stories WHERE story_id = $1 FOR UPDATE")
        .bind(&story_id.to_bytes()[..])
        .execute(&mut *tx)
        .await?;
    let account = acting_account(state, &mut tx, signed, ActingRole::Member).await?;
    let caller = signed.caller().account();
    if !acts_in(state, &mut tx, &caller, &account, project.as_bytes()).await? {
        return Err(acts_for_none().into());
    }
    let standings = standing.lock_standing(&mut tx, &[account]).await?;
    if standings.contains(&Standing::Deleted) {
        return Err(account_deleted());
    }
    if !places
        .manages(&mut tx, &account, project.as_bytes())
        .await?
        // Again under the project's lock, for whom the organisation named.
        || !acts_in(state, &mut tx, &caller, &account, project.as_bytes()).await?
    {
        return Err(page_not_found());
    }
    let taken: Option<(Vec<u8>, bool)> = sqlx::query_as(
        "UPDATE stories.stories SET taken_off = true
         WHERE story_id = $1 AND project = $2 AND NOT deleted AND NOT taken_off
         RETURNING account, author_deleted OR kept",
    )
    .bind(&story_id.to_bytes()[..])
    .bind(&project.as_bytes()[..])
    .fetch_optional(&mut *tx)
    .await?;
    // One that only a case keeps, after its end or its deletion, is gone to them.
    if let Some((author, false)) = taken
        && ![&caller, &account]
            .iter()
            .any(|by| by.as_bytes()[..] == author[..])
    {
        let event = TakenOffPage {
            content_id: story_id.to_text(),
            is_story: true,
            account: hex(&author),
            page: hex(project.as_bytes()),
            of: PageKind::Project,
        };
        publish_event(&mut tx, &event).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Deletes the story `story_id` of the account that `signed` acts for, the
/// caller's or that of an organisation they are at least an editor of
/// (section 5 of the stories protocol, as posts section 5.3) and publishes
/// [`StoryEnded`], and [`ManifestReleased`] if it named a manifest. Deleting a
/// deleted story succeeds. One that a case of `cases` needs stays for moderators alone,
/// `author_deleted`, until [`remove_ended`] finds that no case needs it.
///
/// # Errors
///
/// Those of [`acting_account`].
/// `story_not_found` if the hub holds no story of the account with this
/// id, which includes another account's story, and `account_deleted` if
/// the hub deleted the account.
pub(crate) async fn delete(
    state: &AppState,
    standing: &dyn AccountStanding,
    cases: &dyn ContentCases,
    signed: &SignedRequest,
    story_id: &ContentId,
) -> Result<(), Failure> {
    let mut tx = begin(state.pool()).await?;
    lock_story(&mut tx, story_id).await?;
    let row: Option<(Vec<u8>, Bytes, Bytes)> = sqlx::query_as(concat!(
        "SELECT account, manifest_id, ",
        kept_by!(),
        " FROM stories.stories WHERE story_id = $1 AND ",
        author_sees!(),
        " FOR UPDATE"
    ))
    .bind(&story_id.to_bytes()[..])
    .fetch_optional(&mut *tx)
    .await?;
    // A report holds the story's row and waits for accounts, so these come after it.
    let account = acting_account(state, &mut tx, signed, ActingRole::Editor).await?;
    let standings = standing.lock_standing(&mut tx, &[account]).await?;
    if standings.contains(&Standing::Deleted) {
        return Err(account_deleted());
    }
    let gone = || Failure::refuse(Code::StoryNotFound, "No story of this account has this id.");
    let row = row.filter(|(owner, ..)| owner == account.as_bytes());
    let (owner, manifest, kept_by) = row.ok_or_else(gone)?;
    if ended_untold(&mut tx, cases, kept_by).await? {
        return Err(gone());
    }
    views::forget(&mut tx, &[story_id.to_bytes().to_vec()]).await?;
    match cases.needed(&mut tx, &[*story_id], true).await?.first() {
        Some((_, case_id)) => {
            sqlx::query(
                "UPDATE stories.stories
                 SET author_deleted = true, withheld_by = coalesce(withheld_by, $2)
                 WHERE story_id = $1 AND NOT deleted",
            )
            .bind(&story_id.to_bytes()[..])
            .bind(&case_id[..])
            .execute(&mut *tx)
            .await?;
        }
        None => drop_bytes(&mut tx, &[story_id.to_bytes().to_vec()]).await?,
    }
    ended(&mut tx, story_id, &owner, manifest.as_deref()).await?;
    tx.commit().await?;
    Ok(())
}

/// Leaves of each of `stories` the row that refuses its id to a retry.
async fn drop_bytes(conn: &mut PgConnection, stories: &[Vec<u8>]) -> Result<(), Failure> {
    sqlx::query(
        "UPDATE stories.stories
         SET deleted = true, envelope = NULL, signer_key_id = NULL, record = NULL,
             manifest_id = NULL, withheld_by = NULL, author_deleted = false,
             published_by = NULL, project = NULL, for_members = false, taken_off = false,
             mention = NULL, marked_as_ad = false
         WHERE story_id = ANY($1)",
    )
    .bind(stories)
    .execute(&mut *conn)
    .await?;
    sqlx::query("DELETE FROM stories.paid WHERE story_id = ANY($1)")
        .bind(stories)
        .execute(conn)
        .await?;
    Ok(())
}

/// Publishes [`StoryEnded`] for `story_id` of `account`, and
/// [`ManifestReleased`] for the `manifest` it named.
async fn ended(
    tx: &mut Transaction<'_, Postgres>,
    story_id: &ContentId,
    account: &[u8],
    manifest: Option<&[u8]>,
) -> Result<(), Failure> {
    let event = StoryEnded {
        story_id: story_id.to_text(),
        account: crate::routes::hex(account_from_db(account)?.as_bytes()),
    };
    publish_event(tx, &event).await?;
    release_manifest(tx, account, manifest).await
}

/// Takes the stories in `project`, which is deleted, off it, in transactions of
/// at most [`BATCH`] rows, and publishes [`StoryEnded`] for each: they show
/// nowhere again. The project's deletion waited for every publication into it,
/// so none is added after this. A crash loses nothing, a second call finds none.
pub(crate) async fn end_with_project(pool: &PgPool, project: &[u8]) -> Result<(), Failure> {
    loop {
        let mut tx = begin(pool).await?;
        let taken: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
            "UPDATE stories.stories SET taken_off = true WHERE story_id IN (
                 SELECT story_id FROM stories.stories
                 WHERE project = $1 AND NOT deleted AND NOT taken_off
                 ORDER BY story_id LIMIT $2 FOR UPDATE)
             RETURNING story_id, account",
        )
        .bind(project)
        .bind(BATCH)
        .fetch_all(&mut *tx)
        .await?;
        for (story_id, account) in &taken {
            ended(&mut tx, &content_id_from_db(story_id)?, account, None).await?;
        }
        tx.commit().await?;
        if i64::try_from(taken.len()) != Ok(BATCH) {
            return Ok(());
        }
    }
}

async fn publish_event(
    tx: &mut Transaction<'_, Postgres>,
    event: &impl Event,
) -> Result<(), Failure> {
    let published = ws_core::publish(tx, event).await;
    published.map_err(|_| Failure::Internal("publishing an event failed"))?;
    Ok(())
}

/// Publishes [`ManifestReleased`] for the `manifest` a story of `account`
/// named, if there is one.
pub(crate) async fn release_manifest(
    tx: &mut Transaction<'_, Postgres>,
    account: &[u8],
    manifest: Option<&[u8]>,
) -> Result<(), Failure> {
    let Some(manifest) = manifest else {
        return Ok(());
    };
    let event = ManifestReleased {
        manifest_id: content_id_from_db(manifest)?.to_text(),
        account: crate::routes::hex(account_from_db(account)?.as_bytes()),
    };
    publish_event(tx, &event).await
}

/// The stories that name `manifest_id` and are not deleted, with their
/// accounts, also those that ended.
pub(crate) async fn stories_of(
    conn: &mut PgConnection,
    manifest_id: &ContentId,
) -> Result<Vec<(ContentId, AccountId)>, LookupError> {
    let stories: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT story_id, account FROM stories.stories WHERE manifest_id = $1 AND NOT deleted",
    )
    .bind(&manifest_id.to_bytes()[..])
    .fetch_all(conn)
    .await?;
    let stories = stories
        .iter()
        .map(|(story, account)| Ok((content_id_from_db(story)?, account_from_db(account)?)));
    Ok(stories.collect::<Result<_, Failure>>()?)
}

/// Who still needs `manifest_id` at `now` for a story that names it. Once a
/// story ended that is moderators alone, also before [`remove_ended`] found
/// whether a case needs it. Locks nothing, see [`ws_core::ManifestUsers`] for
/// why that suffices.
pub(crate) async fn manifest_use(
    conn: &mut PgConnection,
    manifest_id: &ContentId,
    now: UnixTime,
) -> Result<ManifestUse, LookupError> {
    let stories: Vec<(bool, bool)> = sqlx::query_as(
        "SELECT DISTINCT author_deleted OR published_at <= $2, withheld_by IS NOT NULL
         FROM stories.stories WHERE manifest_id = $1 AND NOT deleted",
    )
    .bind(&manifest_id.to_bytes()[..])
    .bind(ended_by(now)?)
    .fetch_all(&mut *conn)
    .await?;
    let uses = stories.into_iter().map(|story| match story {
        (true, _) => ManifestUse::Kept,
        (false, true) => ManifestUse::Withheld,
        (false, false) => ManifestUse::Served,
    });
    Ok(uses.max().unwrap_or(ManifestUse::Unused))
}

/// Removes every row of a story that has ended by the hub clock, deleted
/// or not, in transactions of at most [`BATCH`] rows, but keeps a story
/// that is not deleted while a case of `cases` needs it. Returns how many
/// it removed. Drops the bytes of a story its author deleted, ended or not,
/// once no case needs it. Publishes [`StoryEnded`] and [`ManifestReleased`] for
/// each story that ended or whose bytes went, and tells the drafts of `state`
/// the last views of those that ended. It asks with the rows locked, so
/// a report that found the story live is seen, and passes over a row a report
/// or a like holds until the next round. Two workers can run it at once and a
/// crash loses nothing.
pub(crate) async fn remove_ended(
    state: &AppState,
    directory: &dyn KeyDirectory,
    cases: &dyn ContentCases,
) -> Result<u64, Failure> {
    let drafts = state.collaboration_drafts();
    let drafts = drafts.ok_or(Failure::Internal("the app has no drafts"))?;
    let mut removed = 0u64;
    let mut after = (-1, Vec::new());
    loop {
        let mut tx = begin(state.pool()).await?;
        let now = directory.hub_clock(&mut tx).await?;
        let ended_by = ended_by(now)?;
        let rows: Vec<Row> = sqlx::query_as(
            "SELECT story_id, published_at, CASE WHEN NOT deleted THEN author_deleted END,
                    published_at <= $1 AND NOT kept, account, manifest_id
             FROM stories.stories
             WHERE (published_at <= $1 OR author_deleted) AND (published_at, story_id) > ($2, $3)
             ORDER BY published_at, story_id LIMIT $4 FOR UPDATE SKIP LOCKED",
        )
        .bind(ended_by)
        .bind(after.0)
        .bind(&after.1)
        .bind(BATCH)
        .fetch_all(&mut *tx)
        .await?;
        if rows.is_empty() {
            tx.commit().await?;
            return Ok(removed);
        }
        let mut needed: Vec<Vec<u8>> = Vec::new();
        for by_author in [false, true] {
            let held = rows
                .iter()
                .filter(|(_, _, deleted, ..)| *deleted == Some(by_author))
                .map(|(id, ..)| content_id_from_db(id))
                .collect::<Result<Vec<_>, _>>()?;
            let found = cases.needed(&mut tx, &held, by_author).await?;
            needed.extend(found.iter().map(|(id, _)| id.to_bytes().to_vec()));
        }
        let ids = rows.iter().map(|(id, ..)| id.clone());
        let unneeded: Vec<Vec<u8>> = ids.filter(|id| !needed.contains(id)).collect();
        for (id, _, _, just_ended, account, manifest) in &rows {
            if *just_ended || unneeded.contains(id) {
                let id = content_id_from_db(id)?;
                ended(&mut tx, &id, account, manifest.as_deref()).await?;
            }
        }
        let just_ended = rows.iter().filter(|(_, _, _, just_ended, ..)| *just_ended);
        let just_ended: Vec<_> = just_ended.map(|(id, ..)| id.clone()).collect();
        let last = views::last(&mut tx, &just_ended).await?;
        drafts.stories_ended(state, &mut tx, &last, now).await?;
        sqlx::query(
            "UPDATE stories.stories SET kept = true
             WHERE story_id = ANY($1) AND published_at <= $2 AND NOT kept",
        )
        .bind(&needed)
        .bind(ended_by)
        .execute(&mut *tx)
        .await?;
        views::forget(&mut tx, &unneeded).await?;
        let count = sqlx::query(
            "DELETE FROM stories.stories WHERE story_id = ANY($1) AND published_at <= $2",
        )
        .bind(&unneeded)
        .bind(ended_by)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        // Those left have not ended.
        drop_bytes(&mut tx, &unneeded).await?;
        tx.commit().await?;
        removed = removed.saturating_add(count);
        match rows.last() {
            Some((id, at, ..)) if i64::try_from(rows.len()) == Ok(BATCH) => {
                after = (*at, id.clone())
            }
            _ => return Ok(removed),
        }
    }
}

/// A row as [`remove_ended`] reads it: the story id, P, whether its author
/// deleted it, or null once the bytes went, whether this round is the first
/// to find it ended, its account and the manifest it names.
type Row = (Vec<u8>, i64, Option<bool>, bool, Vec<u8>, Option<Vec<u8>>);

/// The manifest that the story `story_id` names, unless the story was
/// deleted.
pub(crate) async fn manifest_of(
    conn: &mut PgConnection,
    story_id: &ContentId,
) -> Result<Option<ContentId>, Failure> {
    let id: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT manifest_id FROM stories.stories WHERE story_id = $1")
            .bind(&story_id.to_bytes()[..])
            .fetch_optional(&mut *conn)
            .await?
            .flatten();
    id.as_deref().map(content_id_from_db).transpose()
}

/// Takes the name of `mentioned` out of the story `story_id`, for good. Changes
/// nothing for a story that does not mention them, without saying so: the
/// caller learns of no story by asking.
pub(crate) async fn end_mention(
    pool: &PgPool,
    mentioned: &AccountId,
    story_id: &ContentId,
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    let ended = sqlx::query(
        "UPDATE stories.stories SET mention = NULL
         WHERE story_id = $1 AND substr(mention, 1, 16) = $2",
    )
    .bind(&story_id.to_bytes()[..])
    .bind(&mentioned.as_bytes()[..])
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if ended > 0 {
        mention_changed(&mut tx, story_id).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Publishes [`StoryMentionChanged`] for `story_id`.
pub(crate) async fn mention_changed(
    tx: &mut Transaction<'_, Postgres>,
    story_id: &ContentId,
) -> Result<(), Failure> {
    let story_id = story_id.to_text();
    publish_event(tx, &StoryMentionChanged { story_id }).await
}

/// Ends every mention of one of `a` and `b` in the stories of the other, once a
/// block began between them. A publication holds the block off until its commit,
/// so this sees its row. Idempotent.
pub(crate) async fn end_mentions_between(
    pool: &PgPool,
    a: &AccountId,
    b: &AccountId,
) -> Result<(), Failure> {
    for (author, mentioned) in [(a, b), (b, a)] {
        end_mentions(pool, Some(author), Some(mentioned)).await?;
    }
    Ok(())
}

/// Ends the mentions in the stories of `author`, of `mentioned`, or of the one
/// by the other, in transactions of at most [`BATCH`] rows, and publishes
/// [`StoryMentionChanged`] for each. A crash loses nothing, a second call finds
/// none.
async fn end_mentions(
    pool: &PgPool,
    author: Option<&AccountId>,
    mentioned: Option<&AccountId>,
) -> Result<(), Failure> {
    let bytes = |account: Option<&AccountId>| account.map(|id| id.as_bytes().to_vec());
    loop {
        let mut tx = begin(pool).await?;
        let ended: Vec<Vec<u8>> = sqlx::query_scalar(
            "UPDATE stories.stories SET mention = NULL WHERE story_id IN (
                 SELECT story_id FROM stories.stories
                 WHERE mention IS NOT NULL AND ($1::bytea IS NULL OR account = $1)
                       AND ($2::bytea IS NULL OR substr(mention, 1, 16) = $2)
                 ORDER BY story_id LIMIT $3 FOR UPDATE)
             RETURNING story_id",
        )
        .bind(bytes(author))
        .bind(bytes(mentioned))
        .bind(BATCH)
        .fetch_all(&mut *tx)
        .await?;
        for story_id in &ended {
            mention_changed(&mut tx, &content_id_from_db(story_id)?).await?;
        }
        tx.commit().await?;
        if i64::try_from(ended.len()) != Ok(BATCH) {
            return Ok(());
        }
    }
}

/// Removes every row of `account`, which the hub deleted, its name from
/// what it published for an organisation, every mention of it and what it paid
/// for ([`paid::forget`]), in
/// transactions of at most [`BATCH`] rows. Idempotent.
pub(crate) async fn erase(pool: &PgPool, account: &AccountId) -> Result<(), Failure> {
    end_mentions(pool, Some(account), None).await?;
    end_mentions(pool, None, Some(account)).await?;
    for sql in [
        "DELETE FROM stories.views WHERE story_id IN (
             SELECT v.story_id FROM stories.views v JOIN stories.stories s USING (story_id)
             WHERE s.account = $1 ORDER BY v.story_id LIMIT $2 FOR UPDATE OF v)",
        "DELETE FROM stories.stories WHERE story_id IN (
             SELECT story_id FROM stories.stories WHERE account = $1
             ORDER BY story_id LIMIT $2 FOR UPDATE)",
        "UPDATE stories.stories SET published_by = NULL WHERE story_id IN (
             SELECT story_id FROM stories.stories WHERE published_by = $1
             ORDER BY story_id LIMIT $2 FOR UPDATE)",
    ] {
        loop {
            let mut tx = begin(pool).await?;
            let count = sqlx::query(sql)
                .bind(&account.as_bytes()[..])
                .bind(BATCH)
                .execute(&mut *tx)
                .await?
                .rows_affected();
            tx.commit().await?;
            if count < BATCH.unsigned_abs() {
                break;
            }
        }
    }
    paid::forget(pool, account).await
}

/// A story that mentions somebody, as their export holds it: its id and P.
pub(crate) type MentionRow = (Vec<u8>, i64);

/// Those that mention `person` after `after`, as [`voice_page`], which leaves
/// out the same ones.
pub(crate) async fn mention_page(
    conn: &mut PgConnection,
    person: &AccountId,
    after: (i64, Vec<u8>),
) -> Result<Vec<MentionRow>, Failure> {
    Ok(sqlx::query_as(
        "SELECT story_id, published_at FROM stories.stories
         WHERE substr(mention, 1, 16) = $1 AND (published_at, story_id) > ($2, $3)
               AND NOT kept AND NOT author_deleted
         ORDER BY published_at, story_id LIMIT $4",
    )
    .bind(&person.as_bytes()[..])
    .bind(after.0)
    .bind(after.1)
    .bind(BATCH)
    .fetch_all(&mut *conn)
    .await?)
}

/// Who published the story `story_id` of `organisation`, `None` inside once
/// they deleted their account. `None` if the organisation has no such story,
/// deleted it, or learns of it only from a report.
pub(crate) async fn publisher(
    pool: &PgPool,
    cases: &dyn ContentCases,
    organisation: &AccountId,
    story_id: &ContentId,
) -> Result<Option<Option<AccountId>>, Failure> {
    let mut conn = pool.acquire().await?;
    let found: Option<(Bytes, Bytes)> = sqlx::query_as(concat!(
        "SELECT published_by, ",
        kept_by!(),
        " FROM stories.stories
         WHERE story_id = $1 AND account = $2 AND NOT deleted AND NOT author_deleted AND ",
        author_sees!(),
    ))
    .bind(&story_id.to_bytes()[..])
    .bind(&organisation.as_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    let Some((person, kept_by)) = found else {
        return Ok(None);
    };
    if ended_untold(&mut conn, cases, kept_by).await? {
        return Ok(None);
    }
    person.map(|id| account_from_db(&id)).transpose().map(Some)
}

/// A story a member published for an organisation, as their export holds it:
/// its id, P and the organisation.
pub(crate) type VoiceRow = (Vec<u8>, i64, Vec<u8>);

/// Those `person` published for organisations after `after`, as
/// [`export_page`]. None that ended and a case keeps, or that was deleted: one
/// more or less would tell them of a report.
pub(crate) async fn voice_page(
    conn: &mut PgConnection,
    person: &AccountId,
    after: (i64, Vec<u8>),
) -> Result<Vec<VoiceRow>, Failure> {
    Ok(sqlx::query_as(
        "SELECT story_id, published_at, account FROM stories.stories
         WHERE published_by = $1 AND (published_at, story_id) > ($2, $3)
               AND NOT kept AND NOT author_deleted
         ORDER BY published_at, story_id LIMIT $4",
    )
    .bind(&person.as_bytes()[..])
    .bind(after.0)
    .bind(after.1)
    .bind(BATCH)
    .fetch_all(&mut *conn)
    .await?)
}

/// One row of the account for the export: the story id, P, and for a
/// story its author did not delete its envelope, its record and the member who
/// published it for an organisation, until that member is erased, its project,
/// whether it is for the members alone and whether it was taken off, and the
/// opening of its mention. Then whether it has the hub's mark, and who paid.
/// Last, of an ended one, the case that keeps and withholds it.
pub(crate) type ExportRow = (
    Vec<u8>,
    i64,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    bool,
    bool,
    Option<Vec<u8>>,
    bool,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
);

/// The rows of `account` its author learns of after `after`, a publication
/// time and a story id, oldest first, at most [`BATCH`].
pub(crate) async fn export_page(
    conn: &mut PgConnection,
    account: &AccountId,
    after: (i64, Vec<u8>),
) -> Result<Vec<ExportRow>, Failure> {
    Ok(sqlx::query_as(concat!(
        "SELECT story_id, published_at, CASE WHEN NOT author_deleted THEN envelope END,
                CASE WHEN NOT author_deleted THEN record END,
                CASE WHEN NOT author_deleted THEN published_by END,
                project, for_members, taken_off,
                CASE WHEN NOT author_deleted THEN mention END, marked_as_ad,
                CASE WHEN NOT author_deleted THEN paid_by END, ",
        kept_by!(),
        " FROM stories.stories LEFT JOIN stories.paid USING (story_id)
         WHERE account = $1 AND (published_at, story_id) > ($2, $3) AND ",
        author_sees!(),
        " ORDER BY published_at, story_id LIMIT $4",
    ))
    .bind(&account.as_bytes()[..])
    .bind(after.0)
    .bind(after.1)
    .bind(BATCH)
    .fetch_all(&mut *conn)
    .await?)
}
