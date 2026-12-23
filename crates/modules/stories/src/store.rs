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
//! ([`HubDirectory::check_configuration`]), for an image story the
//! manifest's lock shared ([`ManifestRecords::lock_manifest`]), the
//! shared locks on the story's signing key and the manifest's in
//! ascending key id order ([`KeyDirectory::lock_device_key`]), then
//! the hub clock row ([`KeyDirectory::hub_clock`]), and writes only
//! its own new row after it. A deletion takes the story id lock, then the
//! story's row, then the account's standing shared. A report, a decision or
//! a reversal of the moderation module takes the story's row before any
//! standing too, and peeks at the clock. The removal of ended
//! stories takes the clock row, then the rows it reads, passing over a
//! locked one, and the erasure of an account only the rows it deletes.
//! So the order is: story id locks, configuration row, manifest locks, a
//! story's row that exists, account rows, device key rows, clock row, new
//! rows. No transaction that holds one of this module's rows waits for the
//! clock row, and the removal of ended stories waits for no row. So no two
//! transactions wait for each other in a cycle.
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
//! read compares E, and the expiry time of an image story's manifest, with
//! a reading of the hub clock and serves only stories before both, so
//! serving never depends on [`remove_ended`] having run.

/// The condition on a row its author learns of: any but that of an ended
/// story that only a case keeps, which would tell them of a report.
macro_rules! author_sees {
    () => {
        "(NOT kept OR withheld_by IS NOT NULL)"
    };
}

mod publish;
mod read;

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{
    AccountStanding, ContentCases, KeyDirectory, LookupError, ManifestReleased, Standing,
};
use ws_protocol::limits::STORY_LIFETIME_SECS;
use ws_protocol::post::SignedPublication;
use ws_protocol::{AccountId, ContentId, KeyId, UnixTime};

use crate::error::{Code, Failure};

pub(crate) use publish::{Outcome, publish};
pub use read::{MAX_FOLLOWED_WITH_STORIES, MAX_LIVE_STORIES};
pub(crate) use read::{Served, following, live, may_serve};

/// The first key of every advisory lock of this module, "stry" in ASCII.
const STORY_LOCK_CLASS: i32 = 0x7374_7279;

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

/// Deletes the story `story_id` of `account` (section 5 of the stories
/// protocol, as posts section 5.3) and publishes [`ManifestReleased`] if it
/// named a manifest. Deleting a deleted story succeeds.
///
/// # Errors
///
/// `story_not_found` if the hub holds no story of the account with this
/// id, which includes another account's story, and `account_deleted` if
/// the hub deleted the account.
pub(crate) async fn delete(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    account: AccountId,
    story_id: &ContentId,
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    lock_story(&mut tx, story_id).await?;
    let row: Option<(Vec<u8>, Option<Vec<u8>>)> = sqlx::query_as(concat!(
        "SELECT account, manifest_id FROM stories.stories WHERE story_id = $1 AND ",
        author_sees!(),
        " FOR UPDATE"
    ))
    .bind(&story_id.to_bytes()[..])
    .fetch_optional(&mut *tx)
    .await?;
    let standings = standing.lock_standing(&mut tx, &[account]).await?;
    if standings.contains(&Standing::Deleted) {
        return Err(account_deleted());
    }
    let Some((_, manifest)) = row.filter(|(owner, _)| owner == account.as_bytes()) else {
        return Err(Failure::refuse(
            Code::StoryNotFound,
            "No story of this account has this id.",
        ));
    };
    sqlx::query(
        "UPDATE stories.stories
         SET deleted = true, envelope = NULL, signer_key_id = NULL, record = NULL, manifest_id = NULL
         WHERE story_id = $1",
    )
    .bind(&story_id.to_bytes()[..])
    .execute(&mut *tx)
    .await?;
    if let Some(manifest) = manifest {
        let event = ManifestReleased {
            manifest_id: content_id_from_db(&manifest)?.to_text(),
            account: crate::routes::hex(account.as_bytes()),
        };
        ws_core::publish(&mut tx, &event)
            .await
            .map_err(|_| Failure::Internal("publishing an event failed"))?;
    }
    tx.commit().await?;
    Ok(())
}

/// Whether a story that is not deleted and not ended at `now` names
/// `manifest_id`. Locks nothing, see [`ws_core::ManifestUsers`] for why
/// that suffices.
pub(crate) async fn names_manifest(
    conn: &mut PgConnection,
    manifest_id: &ContentId,
    now: UnixTime,
) -> Result<bool, LookupError> {
    let ended = ended_by(now)?;
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM stories.stories
         WHERE manifest_id = $1 AND NOT deleted AND published_at > $2)",
    )
    .bind(&manifest_id.to_bytes()[..])
    .bind(ended)
    .fetch_one(&mut *conn)
    .await?)
}

/// Removes every row of a story that has ended by the hub clock, deleted
/// or not, in transactions of at most [`BATCH`] rows, but keeps a story
/// that is not deleted while a case of `cases` needs it. Returns how many
/// it removed. It asks with the rows locked, so a report that found the
/// story live is seen, and passes over a row a report holds until the next
/// round. Two workers can run it at once and a crash loses nothing.
pub(crate) async fn remove_ended(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    cases: &dyn ContentCases,
) -> Result<u64, Failure> {
    let mut removed = 0u64;
    let mut after = (-1, Vec::new());
    loop {
        let mut tx = begin(pool).await?;
        let now = directory.hub_clock(&mut tx).await?;
        let rows: Vec<(Vec<u8>, i64, bool)> = sqlx::query_as(
            "SELECT story_id, published_at, deleted FROM stories.stories
             WHERE published_at <= $1 AND (published_at, story_id) > ($2, $3)
             ORDER BY published_at, story_id LIMIT $4 FOR UPDATE SKIP LOCKED",
        )
        .bind(ended_by(now)?)
        .bind(after.0)
        .bind(&after.1)
        .bind(BATCH)
        .fetch_all(&mut *tx)
        .await?;
        if rows.is_empty() {
            tx.commit().await?;
            return Ok(removed);
        }
        let ended = rows
            .iter()
            .filter(|(_, _, deleted)| !deleted)
            .map(|(id, ..)| content_id_from_db(id))
            .collect::<Result<Vec<_>, _>>()?;
        let needed: Vec<Vec<u8>> = cases
            .needed(&mut tx, &ended, false)
            .await?
            .iter()
            .map(|(id, _)| id.to_bytes().to_vec())
            .collect();
        sqlx::query("UPDATE stories.stories SET kept = true WHERE story_id = ANY($1) AND NOT kept")
            .bind(&needed)
            .execute(&mut *tx)
            .await?;
        let unneeded: Vec<&Vec<u8>> = rows
            .iter()
            .map(|(id, ..)| id)
            .filter(|id| !needed.contains(id))
            .collect();
        let count = sqlx::query("DELETE FROM stories.stories WHERE story_id = ANY($1)")
            .bind(&unneeded)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        tx.commit().await?;
        removed = removed.saturating_add(count);
        match rows.last() {
            Some((id, at, _)) if i64::try_from(rows.len()) == Ok(BATCH) => {
                after = (*at, id.clone())
            }
            _ => return Ok(removed),
        }
    }
}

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

/// Removes every row of `account`, which the hub deleted, in transactions
/// of at most [`BATCH`] rows. Idempotent.
pub(crate) async fn erase(pool: &PgPool, account: &AccountId) -> Result<(), Failure> {
    loop {
        let mut tx = begin(pool).await?;
        let count = sqlx::query(
            "DELETE FROM stories.stories WHERE story_id IN (
                 SELECT story_id FROM stories.stories WHERE account = $1 LIMIT $2)",
        )
        .bind(&account.as_bytes()[..])
        .bind(BATCH)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        tx.commit().await?;
        if count < BATCH.unsigned_abs() {
            return Ok(());
        }
    }
}

/// One row of the account for the export: the story id, P, and for a
/// story that is not deleted its envelope and record.
pub(crate) type ExportRow = (Vec<u8>, i64, Option<Vec<u8>>, Option<Vec<u8>>);

/// The rows of `account` its author learns of after `after`, a publication
/// time and a story id, oldest first, at most [`BATCH`].
pub(crate) async fn export_page(
    conn: &mut PgConnection,
    account: &AccountId,
    after: (i64, Vec<u8>),
) -> Result<Vec<ExportRow>, Failure> {
    Ok(sqlx::query_as(concat!(
        "SELECT story_id, published_at, envelope, record FROM stories.stories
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
