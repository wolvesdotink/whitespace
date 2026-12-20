//! The module's records: each story the hub published, until it ends.
//! Every query of the schema `stories` lives here. Another module's
//! records are read only through the [`KeyDirectory`], the
//! [`HubDirectory`], the [`AccountStanding`] and the [`FollowGraph`] of
//! `ws-core`, on the same connection.
//!
//! # Locks
//!
//! A publication takes, in this order: the advisory lock of its story id,
//! the directory module's configuration row shared
//! ([`HubDirectory::check_configuration`]), the shared lock on the story's
//! signing key ([`KeyDirectory::lock_device_key`]), then the hub clock row
//! ([`KeyDirectory::hub_clock`]), and writes only its own new row after
//! it. A deletion takes the story id lock, then the account's standing
//! shared. The removal of ended stories takes the clock row, then the rows
//! it deletes, and the erasure of an account only the rows it deletes.
//! That is the one order of the posts module's transactions and of the
//! identity module's (story id locks, configuration row, account rows,
//! device key rows, clock row, then this module's rows), and no
//! transaction that holds one of this module's rows waits for the clock
//! row. So no two transactions wait for each other in a cycle.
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
//! read compares E with a reading of the hub clock and serves only stories
//! before it, so serving never depends on [`remove_ended`] having run.

use std::collections::{HashMap, HashSet};

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{
    AccountStanding, DeviceKeyRecord, FollowGraph, HubDirectory, HubRecordSigner, KeyDirectory,
    Standing,
};
use ws_crypto::VerifyingKey;
use ws_protocol::limits::STORY_LIFETIME_SECS;
use ws_protocol::post::{DirectoryAnswers, KeyStatus, Publication, Receipts, SignedPublication};
use ws_protocol::story::SignedStory;
use ws_protocol::{AccountId, ContentId, KeyId, UnixTime};

use crate::error::{Code, Failure};

/// The first key of every advisory lock of this module, "stry" in ASCII.
const STORY_LOCK_CLASS: i32 = 0x7374_7279;

/// How many live stories of an account one answer holds at most, newest
/// first. The rate limit of publications lets an account publish about
/// 4300 stories in 24 hours; an answer of all of them would be megabytes.
pub const MAX_LIVE_STORIES: i64 = 50;

/// How many rows one transaction of [`remove_ended`], [`erase`] or the
/// export touches at most.
pub(crate) const BATCH: i64 = 100;

/// What [`publish`] did.
#[derive(Debug)]
pub(crate) enum Outcome {
    /// The hub published the story now and signed this record.
    Published(Vec<u8>),
    /// The hub had published the story before. This is the record it
    /// signed then.
    Existing(Vec<u8>),
}

/// A story the hub may serve, with the keys a viewer needs directory
/// answers for.
#[derive(Debug, Clone)]
pub(crate) struct Served {
    pub(crate) story_id: ContentId,
    pub(crate) envelope: Vec<u8>,
    pub(crate) record: Vec<u8>,
    pub(crate) account: AccountId,
    pub(crate) published_at: UnixTime,
    pub(crate) signer_key_id: KeyId,
    pub(crate) media_key_id: KeyId,
}

fn time_to_db(at: UnixTime) -> Result<i64, Failure> {
    i64::try_from(at.as_secs()).map_err(|_| Failure::Internal("a time beyond the database"))
}

fn time_from_db(secs: i64) -> Result<UnixTime, Failure> {
    u64::try_from(secs)
        .map(UnixTime::from_secs)
        .map_err(|_| Failure::Internal("a negative time in the database"))
}

/// The latest publication time of a story that has ended at `now`: a story
/// published at P ends at P plus [`STORY_LIFETIME_SECS`], and the hub
/// serves it only while `now` is before that.
fn ended_by(now: UnixTime) -> Result<i64, Failure> {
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

/// Step 1 and 3 of section 10 of the stories protocol for a text story,
/// with the request's `account`, the hub's record `standing` of the
/// signing key, the receipt and publication time `published_at` and the
/// hub clock `now`.
fn check(
    signed: &SignedStory,
    standing: Option<&DeviceKeyRecord>,
    account: AccountId,
    published_at: UnixTime,
    now: UnixTime,
) -> Result<(), Failure> {
    let key = standing
        .map(|record| VerifyingKey::from_bytes(&record.key))
        .transpose()
        .map_err(|_| Failure::Internal("a recorded device key does not parse"))?;
    let mut directory = DirectoryAnswers::from_hub_records();
    if let (Some(record), Some(key)) = (standing, &key) {
        let status = record
            .revoked_at
            .map_or(KeyStatus::Active, KeyStatus::RevokedAt);
        directory = directory.with_device_key(key, record.account, status);
    }
    let (story, _) = signed
        .verify_for_publication(
            &directory,
            account,
            Receipts::new(published_at, None),
            published_at,
            None,
            now,
        )
        .map_err(Failure::protocol)?;
    story
        .contents()
        .check_publishable()
        .map_err(Failure::publish)
}

/// Publishes the text story `signed` for `account`, the account of the
/// signed request, or returns the record of an earlier publication of the
/// same story id while the story is live. Section 10 of the stories
/// protocol: the checks with the hub clock as now and P, the receipt and
/// publication time, the same reading; then the record, signed with the
/// hub media key, stored with the story in the same transaction.
///
/// A retry is checked with the P it was published at, and refused with
/// `expired` once the story has ended. A deleted story id is refused with
/// `story_deleted` after the checks. A transaction that refuses commits
/// anyway, having written nothing of its own, so the hub clock reading it
/// acted on is stored.
pub(crate) async fn publish(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    media_key: &dyn HubRecordSigner,
    account: AccountId,
    signed: &SignedStory,
) -> Result<Outcome, Failure> {
    let story_id = signed.content_id();
    let mut tx = begin(pool).await?;
    lock_story(&mut tx, &story_id).await?;
    hub.check_configuration(&mut tx).await?;
    let earlier: Option<(bool, i64, Option<Vec<u8>>)> = sqlx::query_as(
        "SELECT deleted, published_at, record FROM stories.stories WHERE story_id = $1",
    )
    .bind(&story_id.to_bytes()[..])
    .fetch_optional(&mut *tx)
    .await?;
    let signer = signed.signer_key_id();
    // A device key that a retained hub key certificate also names is left
    // out by a verifier (section 10.3 of docs/protocol/directory.md, step
    // 5), so the hub treats it as a key it has no record of.
    let standing = directory
        .lock_device_key(&mut tx, &signer)
        .await?
        .filter(|_| hub.certified_hub_keys(&[signer]).is_empty());
    let now = directory.hub_clock(&mut tx).await?;
    let published_at = match &earlier {
        Some((_, at, _)) => time_from_db(*at)?,
        None => now,
    };
    let outcome = match (
        check(signed, standing.as_ref(), account, published_at, now),
        earlier,
    ) {
        (Err(failure), _) => Err(failure),
        (Ok(()), Some((true, _, _))) => Err(Failure::refuse(
            Code::StoryDeleted,
            "This story was deleted, and its id is never published again.",
        )),
        (Ok(()), Some((false, _, record))) => {
            existing(hub, record, published_at, now).map(Outcome::Existing)
        }
        (Ok(()), None) => {
            let record = sign(media_key, story_id, account, now)?;
            sqlx::query(
                "INSERT INTO stories.stories
                     (story_id, account, published_at, envelope, signer_key_id, record)
                 VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(&story_id.to_bytes()[..])
            .bind(&account.as_bytes()[..])
            .bind(time_to_db(now)?)
            .bind(signed.as_bytes())
            .bind(&signer.as_bytes()[..])
            .bind(&record)
            .execute(&mut *tx)
            .await?;
            Ok(Outcome::Published(record))
        }
    };
    tx.commit().await?;
    outcome
}

/// The stored record of a story published at `published_at`, for a retry
/// at `now`: refused with `expired` once the story has ended, and with
/// `hub_key_unusable` while a verifier cannot use the media key that
/// signed it.
fn existing(
    hub: &dyn HubDirectory,
    record: Option<Vec<u8>>,
    published_at: UnixTime,
    now: UnixTime,
) -> Result<Vec<u8>, Failure> {
    let record = record.ok_or(Failure::Internal("a published story without a record"))?;
    if now.as_secs() >= published_at.as_secs().saturating_add(STORY_LIFETIME_SECS) {
        return Err(Failure::refuse(Code::Expired, "This story has ended."));
    }
    hub.check_hub_keys(&[media_key_of(&record)?], now)?;
    Ok(record)
}

/// The publication record of the story `story_id` of `account`, received
/// and published at `now`, signed with `media_key`, which must be able to
/// sign at `now`.
fn sign(
    media_key: &dyn HubRecordSigner,
    story_id: ContentId,
    account: AccountId,
    now: UnixTime,
) -> Result<Vec<u8>, Failure> {
    media_key
        .check_signing(now)
        .map_err(Failure::HubKeyUnusable)?;
    Publication::new(story_id, account, Receipts::new(now, None), now)
        .and_then(|record| media_key.sign_publication(&record))
        .map(|signed| signed.as_bytes().to_vec())
        .map_err(|_| Failure::Internal("signing a publication record failed"))
}

fn media_key_of(record: &[u8]) -> Result<KeyId, Failure> {
    SignedPublication::from_bytes(record)
        .map(|signed| signed.signer_key_id())
        .map_err(|_| Failure::Internal("a stored publication record does not parse"))
}

fn account_deleted() -> Failure {
    Failure::refuse(Code::AccountDeleted, "The hub deleted this account.")
}

/// Deletes the story `story_id` of `account` (section 5 of the stories
/// protocol, as posts section 5.3). Deleting a deleted story succeeds.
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
    let standings = standing.lock_standing(&mut tx, &[account]).await?;
    if standings.contains(&Standing::Deleted) {
        return Err(account_deleted());
    }
    let owner: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT account FROM stories.stories WHERE story_id = $1")
            .bind(&story_id.to_bytes()[..])
            .fetch_optional(&mut *tx)
            .await?;
    if owner.as_deref() != Some(&account.as_bytes()[..]) {
        return Err(Failure::refuse(
            Code::StoryNotFound,
            "No story of this account has this id.",
        ));
    }
    sqlx::query(
        "UPDATE stories.stories
         SET deleted = true, envelope = NULL, signer_key_id = NULL, record = NULL
         WHERE story_id = $1",
    )
    .bind(&story_id.to_bytes()[..])
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// What decides whether the hub serves a story: its id, its account, P
/// and its signer's key id.
#[derive(Debug, Clone)]
pub(crate) struct Live {
    pub(crate) story_id: ContentId,
    pub(crate) account: AccountId,
    pub(crate) published_at: UnixTime,
    pub(crate) signer_key_id: KeyId,
}

/// Opens a read of one snapshot that writes nothing.
async fn begin_snapshot(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// A row as [`unended`] selects it: the story id, the account, P and the
/// signer's key id.
type LiveRow = (Vec<u8>, Vec<u8>, i64, Vec<u8>);

/// The stories of `accounts` that are not deleted and not ended at `now`,
/// at most `per_account` of each account, newest first: by P, and in one
/// second by story id, highest first. One read of `stories_by_account`
/// per account, which stops after `per_account` rows.
async fn unended(
    conn: &mut PgConnection,
    accounts: &[AccountId],
    now: UnixTime,
    per_account: i64,
) -> Result<Vec<Live>, Failure> {
    let accounts: Vec<&[u8]> = accounts.iter().map(|a| &a.as_bytes()[..]).collect();
    let rows: Vec<LiveRow> = sqlx::query_as(
        "SELECT s.story_id, s.account, s.published_at, s.signer_key_id
         FROM unnest($1::bytea[]) AS f(account)
         CROSS JOIN LATERAL (
             SELECT story_id, account, published_at, signer_key_id
             FROM stories.stories
             WHERE account = f.account AND NOT deleted AND published_at > $2
             ORDER BY published_at DESC, story_id DESC
             LIMIT $3) AS s
         ORDER BY s.published_at DESC, s.story_id DESC",
    )
    .bind(&accounts)
    .bind(ended_by(now)?)
    .bind(per_account)
    .fetch_all(&mut *conn)
    .await?;
    rows.into_iter()
        .map(|(story_id, account, published_at, signer)| {
            Ok(Live {
                story_id: ContentId::from_bytes(&story_id)
                    .map_err(|_| Failure::Internal("a story id that does not parse"))?,
                account: <[u8; 16]>::try_from(account.as_slice())
                    .map(AccountId::from_bytes)
                    .map_err(|_| Failure::Internal("an account id of the wrong length"))?,
                published_at: time_from_db(published_at)?,
                signer_key_id: <[u8; 32]>::try_from(signer.as_slice())
                    .map(KeyId::from_bytes)
                    .map_err(|_| Failure::Internal("a key id of the wrong length"))?,
            })
        })
        .collect()
}

/// The stories of `stories` the hub may serve by [`may_serve`]: their
/// signing key acts for their account, has no revocation recorded at or
/// before P, and no hub key certificate names it. The deletion of an
/// account removes its keys in its transaction, so from its commit no
/// story of the account passes, also before the erasure has run.
async fn servable(
    conn: &mut PgConnection,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    mut stories: Vec<Live>,
) -> Result<Vec<Live>, Failure> {
    let mut signers: Vec<KeyId> = stories.iter().map(|s| s.signer_key_id).collect();
    signers.sort_unstable();
    signers.dedup();
    let standings = directory.device_keys(conn, &signers).await?;
    let hub_keys = hub.certified_hub_keys(&signers);
    stories.retain(|story| {
        may_serve(
            standings
                .iter()
                .find(|(key, _)| *key == story.signer_key_id && !hub_keys.contains(key))
                .map(|(_, record)| (&record.account, record.revoked_at)),
            &story.account,
            story.published_at,
        )
    });
    Ok(stories)
}

/// The live stories of `account`, newest first, at most
/// [`MAX_LIVE_STORIES`]: of the newest stories that are not deleted and
/// not ended by the hub clock, those [`servable`] keeps. One snapshot.
pub(crate) async fn live(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    account: AccountId,
) -> Result<Vec<Served>, Failure> {
    let mut tx = begin_snapshot(pool).await?;
    let now = directory.peek_hub_clock(&mut tx).await?;
    let stories = unended(&mut tx, &[account], now, MAX_LIVE_STORIES).await?;
    let stories = servable(&mut tx, directory, hub, stories).await?;
    let ids: Vec<Vec<u8>> = stories
        .iter()
        .map(|s| s.story_id.to_bytes().to_vec())
        .collect();
    let bodies: Vec<(Vec<u8>, Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT story_id, envelope, record FROM stories.stories WHERE story_id = ANY($1)",
    )
    .bind(&ids)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let mut bodies: HashMap<Vec<u8>, (Vec<u8>, Vec<u8>)> = bodies
        .into_iter()
        .map(|(id, envelope, record)| (id, (envelope, record)))
        .collect();
    stories
        .into_iter()
        .map(|story| {
            let (envelope, record) = bodies
                .remove(&story.story_id.to_bytes()[..])
                .ok_or(Failure::Internal("a live story without its envelope"))?;
            Ok(Served {
                story_id: story.story_id,
                media_key_id: media_key_of(&record)?,
                envelope,
                record,
                account: story.account,
                published_at: story.published_at,
                signer_key_id: story.signer_key_id,
            })
        })
        .collect()
}

/// How many accounts one answer of `GET /stories/following` holds at
/// most. With 3000 followed accounts, more would need one in six of them
/// to have posted a story in the last 24 hours, and the row is scrolled by
/// hand.
pub const MAX_FOLLOWED_WITH_STORIES: usize = 500;

/// The newest live story of each account `reader` follows that has one,
/// newest first by P and in one second by story id, highest first, at
/// most [`MAX_FOLLOWED_WITH_STORIES`]. An account is in it exactly when
/// [`live`] would serve it a story in the same snapshot, and its story is
/// the first that [`live`] would serve. One snapshot, which writes
/// nothing.
///
/// # Errors
///
/// `account_deleted` if the hub deleted `reader`.
pub(crate) async fn following(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    graph: &dyn FollowGraph,
    standing: &dyn AccountStanding,
    reader: &AccountId,
) -> Result<Vec<Live>, Failure> {
    let mut tx = begin_snapshot(pool).await?;
    // The snapshot starts with this read, so it sees a deletion that
    // committed after the request's signature was checked.
    if !standing
        .deleted(&mut tx, std::slice::from_ref(reader))
        .await?
        .is_empty()
    {
        return Err(account_deleted());
    }
    let follows = graph.following(&mut tx, reader).await?;
    let now = directory.peek_hub_clock(&mut tx).await?;
    let newest = unended(&mut tx, &follows, now, 1).await?;
    let mut found = servable(&mut tx, directory, hub, newest.clone()).await?;
    let mut shown: HashSet<AccountId> = found.iter().map(|s| s.account).collect();
    // An account whose newest story is withheld may have an older one that
    // [`live`] serves: read those accounts as it reads them.
    let withheld: Vec<AccountId> = newest
        .iter()
        .map(|s| s.account)
        .filter(|account| !shown.contains(account))
        .collect();
    if !withheld.is_empty() {
        let older = unended(&mut tx, &withheld, now, MAX_LIVE_STORIES).await?;
        for story in servable(&mut tx, directory, hub, older).await? {
            if shown.insert(story.account) {
                found.push(story);
            }
        }
    }
    tx.commit().await?;
    found.sort_by(|a, b| {
        (b.published_at, b.story_id.to_bytes()).cmp(&(a.published_at, a.story_id.to_bytes()))
    });
    found.truncate(MAX_FOLLOWED_WITH_STORIES);
    Ok(found)
}

/// Whether the hub may serve a story of `account` published at
/// `published_at`, given the account and revocation time of its signing
/// key: the key acts for the story's account and no revocation is
/// recorded at or before its receipt time, which is P.
pub(crate) fn may_serve(
    key: Option<(&AccountId, Option<UnixTime>)>,
    account: &AccountId,
    published_at: UnixTime,
) -> bool {
    key.is_some_and(|(key_account, revoked_at)| {
        key_account == account && revoked_at.is_none_or(|r| r > published_at)
    })
}

/// Removes every row of a story that has ended by the hub clock, deleted
/// or not, in transactions of at most [`BATCH`] rows. Returns how many it
/// removed. Each transaction only deletes, so two workers can run it at
/// once and a crash loses nothing.
pub(crate) async fn remove_ended(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
) -> Result<u64, Failure> {
    let mut removed = 0u64;
    loop {
        let mut tx = begin(pool).await?;
        let now = directory.hub_clock(&mut tx).await?;
        let count = sqlx::query(
            "DELETE FROM stories.stories WHERE story_id IN (
                 SELECT story_id FROM stories.stories WHERE published_at <= $1
                 ORDER BY published_at LIMIT $2)",
        )
        .bind(ended_by(now)?)
        .bind(BATCH)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        tx.commit().await?;
        removed = removed.saturating_add(count);
        if count < BATCH.unsigned_abs() {
            return Ok(removed);
        }
    }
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

/// The rows of `account` after `after`, a publication time and a story id,
/// oldest first, at most [`BATCH`].
pub(crate) async fn export_page(
    conn: &mut PgConnection,
    account: &AccountId,
    after: (i64, Vec<u8>),
) -> Result<Vec<ExportRow>, Failure> {
    Ok(sqlx::query_as(
        "SELECT story_id, published_at, envelope, record FROM stories.stories
         WHERE account = $1 AND (published_at, story_id) > ($2, $3)
         ORDER BY published_at, story_id LIMIT $4",
    )
    .bind(&account.as_bytes()[..])
    .bind(after.0)
    .bind(after.1)
    .bind(BATCH)
    .fetch_all(&mut *conn)
    .await?)
}
