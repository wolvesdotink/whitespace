//! The records behind the smaller versions of videos, which a service makes
//! after the post is out (`docs/decisions/0008-transcoding-service.md`).
//!
//! No list of waiting videos exists: [`claim`] asks the database for a video
//! of a live manifest with a good scan and no finished row, so one that was
//! posted before there was a service is found too, and without one nothing
//! asks and no row appears. `media.renditions` holds what a job began.
//!
//! A process keeps its job as a scan does, by moving `free_at` on under a
//! random claim, see [`super::video`].
//!
//! A job is for one post of one account. [`claim`] and [`settle`] ask the
//! modules that own posts and stories whether they still serve one, and hold
//! the manifest and its lease, shared, until they commit. A deletion changes
//! one of these two rows before it calls [`drop_unneeded`]. So it either finds
//! the row of the job, or comes first and the job finds no manifest.

use std::time::Duration;

use ws_core::{ManifestUsers, PlatformEntry, UsageEntry, UsageKind, UsageRecorded, day_of};

use ws_protocol::limits::UPLOAD_HOLD_SECS;

use super::*;

/// What is made of a video now, which its row names. Other sizes, rates or
/// qualities are another recipe, and a migration gives it to the jobs under
/// way. A finished video keeps what an older one made: to convert it anew,
/// delete its row.
///
/// `h264 r1` held an average rate, `h264 r2` holds a quality
/// (`docs/decisions/0018-video-quality.md`).
pub(crate) const RECIPE: &str = "h264 r2";

/// Orders the claims of all processes, "mdrn" in ASCII.
const CLAIM_LOCK: i64 = 0x6d64_726e;

/// How many jobs one video gets.
const MAX_TRIES: i32 = 3;

/// How many seconds a video waits after its first and its second failed job.
const RETRY_SECS: [i32; 2] = [60, 600];

/// How many seconds a video waits after the first job that was no try. It
/// doubles with each further one, up to [`POSTPONE_MAX_SECS`].
const POSTPONE_SECS: i32 = 30;
const POSTPONE_MAX_SECS: i32 = 600;

/// The condition for a manifest `$m` with the lease `$l` whose videos are
/// converted, at the hub clock `$2`: the hub serves it to more people than
/// moderators.
macro_rules! live {
    ($m:literal, $l:literal) => {
        concat!(
            "(",
            $m,
            ".envelope IS NOT NULL AND NOT ",
            $l,
            ".kept AND coalesce(",
            $m,
            ".expires_at > $2, ",
            $l,
            ".renew))"
        )
    };
}

/// The condition for a manifest `$m` with the lease `$l` whose original the
/// hub still has, at the hub clock `$2`: one at a node goes with its upload
/// hold, `$1` seconds after the upload at the latest.
macro_rules! at_hand {
    ($m:literal, $l:literal) => {
        concat!(
            "(",
            $m,
            ".received_at > $2 - $1 OR NOT EXISTS (SELECT 1 FROM media.delist_feeds f
              WHERE f.provider_id = ",
            $l,
            ".provider_id))"
        )
    };
}

/// A video that a process converts.
#[derive(Debug, Clone)]
pub(crate) struct Conversion {
    pub(crate) original: ContentId,
    /// Who pays for the objects the job stores.
    pub(crate) account: AccountId,
    /// Which try this is, from 1.
    pub(crate) tries: i32,
    /// How many jobs before it were taken back.
    postponed: i32,
    claim: String,
}

/// Where a job stands.
#[derive(Debug)]
pub(crate) enum Progress<'a> {
    /// Still under way. Without this word the video is free again after
    /// [`CLAIM_SECS`].
    Working,
    /// Nothing was wrong with the video: no server took it, or the hub could
    /// not read or store. This was no try, but it was the turn of the account,
    /// and the video waits longer each time: one that no server ever takes
    /// holds back nobody.
    Postponed,
    /// The conversion failed. The last try stops the video.
    Failed,
    /// No other try can help, as when the storage of the account is full.
    Stopped,
    /// The objects are stored: all that a derivation of the original lists.
    Done(&'a [ObjectEntry]),
}

/// Takes the next video to convert, or none.
///
/// First come the accounts with the fewest videos converted in the last hour,
/// of those that are still there, then the newest video. So many videos of one
/// account wait for one of everybody else, and an account has one job at a time.
pub(crate) async fn claim(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    users: &dyn ManifestUsers,
) -> Result<Option<Conversion>, Failure> {
    give_up(pool).await?;
    // Each round takes a video, puts one off, or finds that its last job
    // settled it just now, so this ends.
    loop {
        let mut tx = begin(pool).await?;
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(CLAIM_LOCK)
            .execute(&mut *tx)
            .await?;
        let now = directory.peek_hub_clock(&mut tx).await?;
        let Some((original, account, received_at)) = next(&mut tx, now).await? else {
            return Ok(None);
        };
        let served = is_served(&mut tx, users, now, &original, &account).await?;
        // A manifest is registered before its post, and some never get one:
        // ask again once it is twice as old.
        let age = now.as_secs().saturating_sub(received_at.as_secs());
        let pause = if served {
            CLAIM_SECS
        } else {
            i32::try_from(age).unwrap_or(i32::MAX).clamp(10, 86_400)
        };
        let taken: Option<(i32, i32, Option<String>)> = sqlx::query_as(
            "INSERT INTO media.renditions AS kept
                 (original, recipe, state, account, tries, begun_at, free_at, claim)
             VALUES ($1, $2, 'working', $3, $4::int, CASE WHEN $4 = 1 THEN now() END,
                     now() + make_interval(secs => $5),
                     CASE WHEN $4 = 1 THEN gen_random_uuid() END)
             ON CONFLICT (original, recipe) DO UPDATE
             SET account = $3, tries = kept.tries + $4, free_at = excluded.free_at,
                 begun_at = coalesce(excluded.begun_at, kept.begun_at), claim = excluded.claim
             WHERE kept.state = 'working'
             RETURNING tries, postponed, claim::text",
        )
        .bind(&original.to_bytes()[..])
        .bind(RECIPE)
        .bind(&account.as_bytes()[..])
        .bind(i32::from(served))
        .bind(f64::from(pause))
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        if let Some((tries, postponed, Some(claim))) = taken {
            return Ok(Some(Conversion {
                original,
                account,
                tries,
                postponed,
                claim,
            }));
        }
    }
}

/// Stops the videos whose last try ended with its process.
async fn give_up(pool: &PgPool) -> Result<(), Failure> {
    let stopped: Vec<Vec<u8>> = sqlx::query_scalar(
        "UPDATE media.renditions SET state = 'stopped', claim = NULL
         WHERE (original, recipe) IN (
             SELECT original, recipe FROM media.renditions
             WHERE account IS NOT NULL AND state = 'working' AND tries >= $1 AND free_at <= now()
             FOR UPDATE SKIP LOCKED)
         RETURNING original",
    )
    .bind(MAX_TRIES)
    .fetch_all(pool)
    .await?;
    for original in &stopped {
        log_stop(&text::content_id_from_db(original)?);
    }
    Ok(())
}

fn log_stop(original: &ContentId) {
    error!(%original, "media: gave up making the smaller versions of a video");
}

/// The next video, its account and when the hub received the manifest that
/// names it. Locks the manifest and its lease, shared.
///
/// Of several accounts that hold one video, the first to register it is asked, so
/// nobody can spend the tries of another account's video, or stop it with a
/// full storage of their own.
async fn next(
    conn: &mut PgConnection,
    now: UnixTime,
) -> Result<Option<(ContentId, AccountId, UnixTime)>, Failure> {
    let row: Option<(Vec<u8>, Vec<u8>, i64)> = sqlx::query_as(concat!(
        "WITH taken AS (
             SELECT m.account, count(DISTINCT r.original) AS jobs
             FROM media.renditions r
             JOIN media.manifest_objects o ON o.content_id = r.original AND o.role = 1
             JOIN media.manifests m USING (manifest_id)
             WHERE r.begun_at > now() - interval '1 hour' GROUP BY m.account)
         SELECT o.content_id, m.account, m.received_at
         FROM media.manifest_objects o
         JOIN media.manifests m USING (manifest_id) JOIN media.leases l USING (manifest_id)
         LEFT JOIN taken ON taken.account = m.account
         WHERE o.role = 1 AND o.media_type = 16 AND o.lost_at IS NULL AND ",
        live!("m", "l"),
        " AND ",
        at_hand!("m", "l"),
        "  AND NOT EXISTS (SELECT 1 FROM media.renditions r
                           WHERE r.original = o.content_id
                             AND (r.state <> 'working' OR r.free_at > now()))
           AND NOT EXISTS (SELECT 1 FROM media.renditions busy
                           WHERE busy.account = m.account AND busy.claim IS NOT NULL
                             AND busy.free_at > now())
           AND NOT EXISTS (SELECT 1 FROM media.delisted d WHERE d.content_id = o.content_id)
           AND EXISTS (SELECT 1 FROM media.video_scans s
                       WHERE s.content_id = o.content_id AND s.media_type = 16
                         AND s.state = 'accepted')
           AND NOT EXISTS (
               SELECT 1 FROM media.manifest_objects o2
               JOIN media.manifests m2 USING (manifest_id) JOIN media.leases l2 USING (manifest_id)
               WHERE o2.content_id = o.content_id AND o2.role = 1 AND o2.lost_at IS NULL
                 AND m2.account <> m.account
                 AND (m2.received_at, m2.manifest_id) < (m.received_at, m.manifest_id) AND ",
        live!("m2", "l2"),
        " AND ",
        at_hand!("m2", "l2"),
        ") ORDER BY coalesce(taken.jobs, 0), m.received_at DESC, o.content_id LIMIT 1
           FOR SHARE OF m, l"
    ))
    .bind(i64::try_from(UPLOAD_HOLD_SECS).unwrap_or(i64::MAX))
    .bind(db_time(now)?)
    .fetch_optional(conn)
    .await?;
    row.map(|(original, account, received_at)| {
        Ok((
            text::content_id_from_db(&original)?,
            text::account_from_db(&account)?,
            time(received_at)?,
        ))
    })
    .transpose()
}

/// Whether the hub serves a post or a story of `account` with `original`. Locks
/// its live manifests that name it, and their leases, shared.
async fn is_served(
    conn: &mut PgConnection,
    users: &dyn ManifestUsers,
    now: UnixTime,
    original: &ContentId,
    account: &AccountId,
) -> Result<bool, Failure> {
    // An account can register one video again and again, so this reads the
    // newest ones alone.
    let manifests: Vec<Vec<u8>> = sqlx::query_scalar(concat!(
        "SELECT o.manifest_id FROM media.manifest_objects o
         JOIN media.manifests m USING (manifest_id) JOIN media.leases l USING (manifest_id)
         WHERE o.content_id = $1 AND o.role = 1 AND m.account = $3 AND ",
        live!("m", "l"),
        "  AND NOT EXISTS (SELECT 1 FROM media.delisted d WHERE d.content_id = $1)
         ORDER BY m.received_at DESC LIMIT 64 FOR SHARE OF m, l"
    ))
    .bind(&original.to_bytes()[..])
    .bind(db_time(now)?)
    .bind(&account.as_bytes()[..])
    .fetch_all(&mut *conn)
    .await?;
    for manifest in &manifests {
        let manifest = text::content_id_from_db(manifest)?;
        if users.manifest_use(conn, &manifest).await?.is_served() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Records where `job` stands, and answers whether the caller may go on with
/// it. `false`: another process has the video, or the hub serves no post of
/// the account with it any more. Then nothing more is stored or signed for
/// this job, and its row is gone. Ask with [`Progress::Working`] at least every
/// quarter of [`CLAIM_SECS`], and before anything is stored.
pub(crate) async fn settle(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    users: &dyn ManifestUsers,
    job: &Conversion,
    progress: Progress<'_>,
) -> Result<bool, Failure> {
    let retry = usize::try_from(job.tries - 1).map(|tried| RETRY_SECS.get(tried));
    let (state, pause) = match (&progress, retry) {
        (Progress::Working, _) => ("working", CLAIM_SECS),
        (Progress::Postponed, _) => {
            let doubled = 1 << job.postponed.clamp(0, 5);
            let pause = POSTPONE_SECS * doubled;
            ("working", pause.min(POSTPONE_MAX_SECS))
        }
        (Progress::Failed, Ok(Some(secs))) => ("working", *secs),
        (Progress::Failed | Progress::Stopped, _) => ("stopped", 0),
        (Progress::Done(_), _) => ("done", 0),
    };
    let objects = match progress {
        Progress::Done(objects) => Some(objects),
        _ => None,
    };
    let ids = objects.map(|all| all.iter().map(|o| o.id().to_bytes().to_vec()).collect());
    let sizes = objects.map(|all| all.iter().map(|o| text::u64_to_db(o.size())).collect());
    let roles = objects.map(|all| all.iter().map(|o| o.role().code().into()).collect());

    let mut tx = begin(pool).await?;
    let now = directory.peek_hub_clock(&mut tx).await?;
    if !is_served(&mut tx, users, now, &job.original, &job.account).await? {
        sqlx::query("DELETE FROM media.renditions WHERE original = $1 AND claim = $2::uuid")
            .bind(&job.original.to_bytes()[..])
            .bind(&job.claim)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Ok(false);
    }
    let ours = sqlx::query(
        "UPDATE media.renditions
         SET state = $3, free_at = now() + make_interval(secs => $4),
             claim = CASE WHEN $5 THEN claim END,
             tries = tries - $6, postponed = postponed + $6,
             account = CASE WHEN $3 <> 'done' THEN account END,
             object_ids = $7, object_sizes = $8, object_roles = $9
         WHERE original = $1 AND claim = $2::uuid",
    )
    .bind(&job.original.to_bytes()[..])
    .bind(&job.claim)
    .bind(state)
    .bind(f64::from(pause))
    .bind(matches!(progress, Progress::Working))
    .bind(i32::from(matches!(progress, Progress::Postponed)))
    .bind::<Option<Vec<Vec<u8>>>>(ids)
    .bind::<Option<Vec<i64>>>(sizes.transpose()?)
    .bind::<Option<Vec<i16>>>(roles)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    tx.commit().await?;
    if ours && state == "stopped" {
        log_stop(&job.original);
    }
    Ok(ours)
}

/// The live manifests with the video `original` whose derivation does not name
/// `last`, the first registered first.
pub(crate) async fn lacking(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    original: &ContentId,
    last: &ContentId,
) -> Result<Vec<ContentId>, Failure> {
    let mut conn = pool.acquire().await?;
    let now = directory.peek_hub_clock(&mut conn).await?;
    let rows: Vec<Vec<u8>> = sqlx::query_scalar(concat!(
        "SELECT o.manifest_id FROM media.manifest_objects o
         JOIN media.manifests m USING (manifest_id) JOIN media.leases l USING (manifest_id)
         WHERE o.content_id = $1 AND o.role = 1 AND ",
        live!("m", "l"),
        "  AND NOT EXISTS (SELECT 1 FROM media.manifest_objects d
                           WHERE d.manifest_id = o.manifest_id AND d.source = $1
                             AND d.content_id = $3)
         ORDER BY m.received_at, o.manifest_id"
    ))
    .bind(&original.to_bytes()[..])
    .bind(db_time(now)?)
    .bind(&last.to_bytes()[..])
    .fetch_all(&mut *conn)
    .await?;
    rows.iter().map(|id| text::content_id_from_db(id)).collect()
}

/// The accounts with a manifest that names the video `original`.
pub(crate) async fn accounts_with(
    pool: &PgPool,
    original: &ContentId,
) -> Result<Vec<AccountId>, Failure> {
    let rows: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT DISTINCT m.account FROM media.manifest_objects o
         JOIN media.manifests m USING (manifest_id)
         WHERE o.content_id = $1 AND o.role = 1 AND m.envelope IS NOT NULL",
    )
    .bind(&original.to_bytes()[..])
    .fetch_all(pool)
    .await?;
    rows.iter().map(|id| text::account_from_db(id)).collect()
}

/// What the finished job of the video `original` stored, or nothing. Of two
/// recipes that finished, as after one that was taken back, it is one job's.
pub(super) async fn finished(
    pool: &PgPool,
    original: &ContentId,
) -> Result<Vec<ObjectEntry>, Failure> {
    let rows = sqlx::query_as(
        "SELECT o.id, o.size, o.role
         FROM (SELECT * FROM media.renditions WHERE original = $1 AND state = 'done'
               ORDER BY recipe = $2 DESC, recipe DESC LIMIT 1) one,
              UNNEST(one.object_ids, one.object_sizes, one.object_roles)
              WITH ORDINALITY AS o (id, size, role, n)
         ORDER BY o.n",
    )
    .bind(&original.to_bytes()[..])
    .bind(RECIPE)
    .fetch_all(pool)
    .await?;
    video::entries(rows, MediaType::Mp4)
}

/// Lets the video `original` be converted again, since the provider no longer
/// holds what its finished job stored.
pub(super) async fn forget(pool: &PgPool, original: &ContentId) -> Result<(), Failure> {
    sqlx::query("DELETE FROM media.renditions WHERE original = $1 AND state = 'done'")
        .bind(&original.to_bytes()[..])
        .execute(pool)
        .await?;
    Ok(())
}

impl Hub<'_> {
    /// Reports that a server worked for `took` on a video of `account`. The
    /// time of a deleted account counts for the platform alone.
    pub(crate) async fn meter_conversion(
        &self,
        account: AccountId,
        took: Duration,
    ) -> Result<(), Failure> {
        let mut tx = begin(self.pool).await?;
        let active = match lock_standing(&mut tx, self.accounts, &account).await {
            Ok(()) => true,
            Err(Failure::Refused { .. }) => false,
            Err(failure) => return Err(failure),
        };
        let day = day_of(self.directory.peek_hub_clock(&mut tx).await?);
        let (kind, amount) = (UsageKind::TranscodeMilliseconds, took.as_millis());
        let charged = active.then(|| UsageEntry::new(&account, day, kind, amount));
        let event = UsageRecorded {
            source: "video_renditions".to_owned(),
            entries: charged.into_iter().collect(),
            platform: vec![PlatformEntry::new(day, kind, amount)],
        };
        publish_event(&mut tx, &event)
            .await
            .map_err(|_| Failure::Internal("publishing an event failed"))?;
        tx.commit().await?;
        Ok(())
    }
}

/// Removes the rows of the videos of `manifest_id` that nothing needs any
/// more, once the caller recorded that the manifest was deleted or withheld:
/// a job goes with the last live manifest of its account, and what is done
/// with the last manifest of anybody that is not deleted. `now` is the hub
/// clock.
pub(super) async fn drop_unneeded(
    conn: &mut PgConnection,
    manifest_id: &[u8],
    now: UnixTime,
) -> Result<(), Failure> {
    // Apart from the deletion: of two manifests of one video that go at once,
    // the second waits here, and then sees that the first is gone.
    sqlx::query(
        "SELECT FROM media.renditions WHERE original IN (
             SELECT content_id FROM media.manifest_objects WHERE manifest_id = $1)
         ORDER BY original, recipe FOR UPDATE",
    )
    .bind(manifest_id)
    .execute(&mut *conn)
    .await?;
    sqlx::query(concat!(
        "DELETE FROM media.renditions r
         WHERE original IN (SELECT content_id FROM media.manifest_objects WHERE manifest_id = $1)
           AND NOT EXISTS (
               SELECT 1 FROM media.manifest_objects o
               JOIN media.manifests m USING (manifest_id) JOIN media.leases l USING (manifest_id)
               WHERE o.content_id = r.original AND o.role = 1 AND m.envelope IS NOT NULL
                 AND (r.account IS NULL OR m.account = r.account AND ",
        live!("m", "l"),
        "))"
    ))
    .bind(manifest_id)
    .bind(db_time(now)?)
    .execute(conn)
    .await?;
    Ok(())
}

/// Removes the rows of delisted videos. Jobs heed the list from the commit of
/// the decision on, so a row that comes after this pass goes with the next.
pub(super) async fn drop_delisted(pool: &PgPool) -> Result<(), Failure> {
    sqlx::query(
        "DELETE FROM media.renditions WHERE (original, recipe) IN (
             SELECT r.original, r.recipe FROM media.renditions r
             JOIN media.delisted d ON d.content_id = r.original
             ORDER BY r.original, r.recipe FOR UPDATE OF r)",
    )
    .execute(pool)
    .await?;
    Ok(())
}
