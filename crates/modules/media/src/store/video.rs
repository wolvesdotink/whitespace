//! The records behind [`crate::video`]: the scan of each video and each
//! file of sound, as a job and then as a verdict.
//!
//! A process takes a waiting job by moving its `free_at` on, and keeps doing
//! so while it works, so no two processes work on one job and none keeps it
//! after it stopped. The times are those of the database, one clock for every
//! process. Each claim has a random id, so a write of a process that lost the
//! job changes nothing, also when the job was erased or began anew.
//!
//! A verdict depends on the bytes alone, so it holds for every account. What
//! stopped a scan can depend on the account that reported it, and only that
//! account reads it.

use super::*;
use crate::video::{PARSER, ScanState, VIDEO_TYPES};

/// Orders the claims of all processes, "mdvs" in ASCII.
const CLAIM_LOCK: i64 = 0x6d64_7673;

/// How long a process has a job before it must say that it still works.
pub(crate) const CLAIM_SECS: i32 = 60;

/// How often a job may be taken, also by a process it then takes down.
pub(crate) const MAX_ATTEMPTS: i32 = 5;

/// A scan a process works on.
#[derive(Debug, Clone)]
pub(crate) struct Job {
    pub(crate) id: ContentId,
    pub(crate) media_type: MediaType,
    pub(crate) account: AccountId,
    pub(crate) attempt: i32,
    claim: String,
}

/// The columns of a [`Job`], in its order.
type JobRow = (Vec<u8>, i32, Vec<u8>, i32, String);

/// Takes the job that waits longest of the accounts that have none under way
/// and none that pauses after a failed try, so one account's files never hold
/// more than one slot.
pub(crate) async fn claim(pool: &PgPool) -> Result<Option<Job>, Failure> {
    let mut tx = begin(pool).await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(CLAIM_LOCK)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "UPDATE media.video_scans SET state = 'stopped', code = $1
         WHERE account IS NOT NULL AND state = 'waiting' AND free_at <= now() AND attempts >= $2",
    )
    .bind(Code::ScanFailed.as_str())
    .bind(MAX_ATTEMPTS)
    .execute(&mut *tx)
    .await?;
    let row: Option<JobRow> = sqlx::query_as(
        "UPDATE media.video_scans
         SET attempts = attempts + 1, claim = gen_random_uuid(),
             free_at = now() + make_interval(secs => $2)
         WHERE state = 'waiting' AND (content_id, media_type, parser) = (
             SELECT w.content_id, w.media_type, w.parser FROM media.video_scans w
             WHERE w.account IS NOT NULL AND w.state = 'waiting' AND w.parser = $1
               AND NOT EXISTS (SELECT 1 FROM media.video_scans busy
                               WHERE busy.state = 'waiting' AND busy.account = w.account
                                 AND busy.free_at > now())
             ORDER BY w.queued_at LIMIT 1)
         RETURNING content_id, media_type, account, attempts, claim::text",
    )
    .bind(PARSER)
    .bind(f64::from(CLAIM_SECS))
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    row.map(|(id, media_type, account, attempt, claim)| {
        let media_type = VIDEO_TYPES
            .into_iter()
            .find(|known| i32::from(known.code()) == media_type);
        Ok(Job {
            id: text::content_id_from_db(&id)?,
            media_type: media_type.ok_or(Failure::Internal("a scan of an unknown type"))?,
            account: text::account_from_db(&account)?,
            attempt,
            claim,
        })
    })
    .transpose()
}

/// Records where `job` stands, with the objects of an accepted one, unless
/// the caller lost the job, which the answer says. A job that still waits is
/// free again after `pause` seconds.
pub(crate) async fn settle(
    pool: &PgPool,
    job: &Job,
    pause: i32,
    (state, code, objects): (ScanState, Option<Code>, Option<Vec<ObjectEntry>>),
) -> Result<bool, Failure> {
    let objects = objects.as_deref();
    let ids = objects.map(|all| all.iter().map(|o| o.id().to_bytes().to_vec()).collect());
    let sizes = objects.map(|all| all.iter().map(|o| text::u64_to_db(o.size())).collect());
    let roles = objects.map(|all| all.iter().map(|o| o.role().code().into()).collect());
    let done = sqlx::query(
        "UPDATE media.video_scans
         SET state = $6, code = $7, free_at = now() + make_interval(secs => $8),
             account = CASE WHEN $6 IN ('waiting', 'stopped') THEN account END,
             object_ids = $9, object_sizes = $10, object_roles = $11
         WHERE content_id = $1 AND media_type = $2 AND parser = $3
           AND state = 'waiting' AND account = $4 AND claim = $5::uuid",
    )
    .bind(&job.id.to_bytes()[..])
    .bind(i32::from(job.media_type.code()))
    .bind(PARSER)
    .bind(&job.account.as_bytes()[..])
    .bind(&job.claim)
    .bind(state.as_str())
    .bind(code.map(Code::as_str))
    .bind(f64::from(pause))
    .bind::<Option<Vec<Vec<u8>>>>(ids)
    .bind::<Option<Vec<i64>>>(sizes.transpose()?)
    .bind::<Option<Vec<i16>>>(roles)
    .execute(pool)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// Removes what a job left that nobody asked for again within a day, also
/// one of an earlier parser. Verdicts stay.
pub(crate) async fn reclaim_scans(pool: &PgPool) -> Result<(), Failure> {
    sqlx::query(
        "DELETE FROM media.video_scans
         WHERE account IS NOT NULL AND queued_at < now() - interval '1 day'",
    )
    .execute(pool)
    .await?;
    Ok(())
}

async fn read_scan(
    conn: &mut PgConnection,
    account: &AccountId,
    id: ContentId,
    media_type: MediaType,
) -> Result<Option<(ScanState, Option<Code>)>, Failure> {
    let row: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT state, code FROM media.video_scans
             WHERE content_id = $1 AND media_type = $2 AND parser = $3
               AND (state <> 'stopped' OR account = $4)",
    )
    .bind(&id.to_bytes()[..])
    .bind(i32::from(media_type.code()))
    .bind(PARSER)
    .bind(&account.as_bytes()[..])
    .fetch_optional(conn)
    .await?;
    let Some((state, code)) = row else {
        return Ok(None);
    };
    let state = ScanState::ALL.into_iter().find(|s| s.as_str() == state);
    let state = state.ok_or(Failure::Internal("a scan in an unknown state"))?;
    let named = |code: String| Code::ALL.into_iter().find(|c| c.as_str() == code);
    Ok(Some((state, code.and_then(named))))
}

impl Hub<'_> {
    /// Where the scan of `id` stands for `account`, and why, for one that is
    /// refused or stopped.
    pub(crate) async fn kept_scan(
        &self,
        account: &AccountId,
        id: ContentId,
        media_type: MediaType,
    ) -> Result<Option<(ScanState, Option<Code>)>, Failure> {
        read_scan(&mut *self.pool.acquire().await?, account, id, media_type).await
    }

    /// Records a scan of `id` for `account`, or starts a stopped one again,
    /// and answers where it stands.
    pub(crate) async fn queue_scan(
        &self,
        account: AccountId,
        id: ContentId,
        media_type: MediaType,
    ) -> Result<(ScanState, Option<Code>), Failure> {
        let mut tx = begin(self.pool).await?;
        // So the erasure of the account finds the row.
        lock_standing(&mut tx, self.accounts, &account).await?;
        sqlx::query(
            "INSERT INTO media.video_scans AS kept (content_id, media_type, parser, state, account)
             VALUES ($1, $2, $3, 'waiting', $4)
             ON CONFLICT (content_id, media_type, parser) DO UPDATE
             SET state = 'waiting', account = $4, code = NULL, queued_at = now(), attempts = 0,
                 free_at = now()
             WHERE kept.state = 'stopped'",
        )
        .bind(&id.to_bytes()[..])
        .bind(i32::from(media_type.code()))
        .bind(PARSER)
        .bind(&account.as_bytes()[..])
        .execute(&mut *tx)
        .await?;
        // The insert locks a row it leaves as it is too, so no scan of
        // another account stops or goes before this read.
        let kept = read_scan(&mut tx, &account, id, media_type).await?;
        tx.commit().await?;
        kept.ok_or(Failure::Internal("a scan just queued is gone"))
    }
}
