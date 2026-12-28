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

use ws_core::{DerivationSigner, Recording};
use ws_protocol::limits::UPLOAD_HOLD_SECS;

use super::*;
use crate::video::{Facts, PARSER, ScanState, VIDEO_TYPES};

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
        Ok(Job {
            id: text::content_id_from_db(&id)?,
            media_type: media_type_from_db(media_type)?,
            account: text::account_from_db(&account)?,
            attempt,
            claim,
        })
    })
    .transpose()
}

/// Records where `job` stands, with what an accepted one found, unless
/// the caller lost the job, which the answer says. A job that still waits is
/// free again after `pause` seconds.
pub(crate) async fn settle(
    pool: &PgPool,
    job: &Job,
    pause: i32,
    (state, code, facts): (ScanState, Option<Code>, Option<Facts>),
) -> Result<bool, Failure> {
    let facts = facts.as_ref();
    let objects = facts.map(|facts| &facts.objects);
    let ids = objects.map(|all| all.iter().map(|o| o.id().to_bytes().to_vec()).collect());
    let sizes = objects.map(|all| all.iter().map(|o| text::u64_to_db(o.size())).collect());
    let roles = objects.map(|all| all.iter().map(|o| o.role().code().into()).collect());
    let done = sqlx::query(
        "UPDATE media.video_scans
         SET state = $6, code = $7, free_at = now() + make_interval(secs => $8),
             account = CASE WHEN $6 IN ('waiting', 'stopped') THEN account END,
             object_ids = $9, object_sizes = $10, object_roles = $11,
             duration_ms = $12, width = $13, height = $14, sound = $15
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
    .bind(facts.map(|facts| facts.duration_ms))
    .bind(facts.and_then(|facts| facts.width))
    .bind(facts.and_then(|facts| facts.height))
    .bind(facts.map(|facts| facts.sound))
    .execute(pool)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// Keeps the peaks of the file of sound that `job` scanned.
pub(crate) async fn keep_peaks(pool: &PgPool, job: &Job, peaks: &[u8]) -> Result<(), Failure> {
    sqlx::query(
        "UPDATE media.video_scans SET peaks = $4
         WHERE content_id = $1 AND media_type = $2 AND parser = $3",
    )
    .bind(&job.id.to_bytes()[..])
    .bind(i32::from(job.media_type.code()))
    .bind(PARSER)
    .bind(peaks)
    .execute(pool)
    .await?;
    Ok(())
}

/// Removes what a job left that nobody asked for again within a day, also
/// one of an earlier parser. Verdicts stay, without the peaks of a sound that
/// no live manifest names any more. Those of a sound that no manifest ever
/// named wait for one as long as its upload does.
pub(crate) async fn reclaim_scans(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
) -> Result<(), Failure> {
    sqlx::query(
        "DELETE FROM media.video_scans
         WHERE account IS NOT NULL AND queued_at < now() - interval '1 day'",
    )
    .execute(pool)
    .await?;
    let now = directory
        .peek_hub_clock(&mut *pool.acquire().await?)
        .await?;
    sqlx::query(
        "UPDATE media.video_scans s SET peaks = NULL
         WHERE peaks IS NOT NULL
           AND (queued_at < now() - make_interval(secs => $2) OR EXISTS (
               SELECT 1 FROM media.manifest_objects o WHERE o.content_id = s.content_id))
           AND NOT EXISTS (
               SELECT 1 FROM media.manifest_objects o JOIN media.manifests m USING (manifest_id)
               WHERE o.content_id = s.content_id AND m.envelope IS NOT NULL
                 AND coalesce(m.expires_at > $1, true))",
    )
    .bind(db_time(now)?)
    .bind(UPLOAD_HOLD_SECS as f64)
    .execute(pool)
    .await?;
    Ok(())
}

/// Where a scan stands, why, for one that is refused or stopped, and the
/// duration in milliseconds of an accepted one.
pub(crate) type KeptScan = (ScanState, Option<Code>, Option<i64>);

async fn read_scan(
    conn: &mut PgConnection,
    account: &AccountId,
    id: ContentId,
    media_type: MediaType,
) -> Result<Option<KeptScan>, Failure> {
    let row: Option<(String, Option<String>, Option<i64>)> = sqlx::query_as(
        "SELECT state, code, duration_ms FROM media.video_scans
             WHERE content_id = $1 AND media_type = $2 AND parser = $3
               AND (state <> 'stopped' OR account = $4)",
    )
    .bind(&id.to_bytes()[..])
    .bind(i32::from(media_type.code()))
    .bind(PARSER)
    .bind(&account.as_bytes()[..])
    .fetch_optional(conn)
    .await?;
    let Some((state, code, duration_ms)) = row else {
        return Ok(None);
    };
    let state = ScanState::ALL.into_iter().find(|s| s.as_str() == state);
    let state = state.ok_or(Failure::Internal("a scan in an unknown state"))?;
    let named = |code: String| Code::ALL.into_iter().find(|c| c.as_str() == code);
    Ok(Some((state, code.and_then(named), duration_ms)))
}

/// A video or a file of sound of a manifest: its content id, whether it is
/// delisted, whether the manifest has its derivation, and the state, the
/// duration, the width and the height of its scan.
type RecordingRow = (
    Vec<u8>,
    bool,
    bool,
    Option<String>,
    Option<i64>,
    Option<i32>,
    Option<i32>,
);

/// For [`ws_core::ManifestRecords::recordings`]. What an earlier parser found
/// still counts, as the derivation made with it does. Its refusal does not: a
/// registration asks the parser of today.
pub(crate) async fn recordings(
    conn: &mut PgConnection,
    manifest_id: &ContentId,
) -> Result<Vec<(ContentId, Recording)>, Failure> {
    let rows: Vec<RecordingRow> = sqlx::query_as(
        "SELECT o.content_id,
                EXISTS (SELECT 1 FROM media.delisted d WHERE d.content_id = o.content_id),
                o.derivation IS NOT NULL, s.state, s.duration_ms, s.width, s.height
         FROM media.manifest_objects o
         LEFT JOIN LATERAL (
             SELECT * FROM media.video_scans v
             WHERE v.content_id = o.content_id AND v.media_type = o.media_type
               AND (v.state = 'accepted' OR v.state = 'refused' AND v.parser = $2)
             ORDER BY v.state, v.queued_at DESC LIMIT 1) s ON true
         WHERE o.manifest_id = $1 AND o.role = 1 AND o.media_type IN (16, 20)",
    )
    .bind(&manifest_id.to_bytes()[..])
    .bind(PARSER)
    .fetch_all(conn)
    .await?;
    let side = |side: i32| {
        u32::try_from(side).map_err(|_| Failure::Internal("a kept size of a video is negative"))
    };
    rows.into_iter()
        .map(|(id, delisted, derived, state, duration, width, height)| {
            let recording = match (state.as_deref(), duration) {
                _ if delisted => Recording::Refused,
                (Some("refused"), _) => Recording::Refused,
                (Some(_), Some(duration)) if derived => Recording::Playable {
                    duration_ms: text::u64_from_db(duration)?,
                    size: match (width, height) {
                        (Some(width), Some(height)) => Some((side(width)?, side(height)?)),
                        _ => None,
                    },
                },
                _ => Recording::Pending,
            };
            Ok((text::content_id_from_db(&id)?, recording))
        })
        .collect()
}

impl Hub<'_> {
    /// Where the scan of `id` stands for `account`, why, for one that is
    /// refused or stopped, and the duration in milliseconds of an accepted one.
    pub(crate) async fn kept_scan(
        &self,
        account: &AccountId,
        id: ContentId,
        media_type: MediaType,
    ) -> Result<Option<KeptScan>, Failure> {
        read_scan(&mut *self.pool.acquire().await?, account, id, media_type).await
    }

    /// Records a scan of `id` for `account`, or starts a stopped one again,
    /// and answers where it stands. With `again`, also one that was accepted,
    /// because the provider no longer holds what it stored.
    pub(crate) async fn queue_scan(
        &self,
        account: AccountId,
        id: ContentId,
        media_type: MediaType,
        again: bool,
    ) -> Result<KeptScan, Failure> {
        let mut tx = begin(self.pool).await?;
        // So the erasure of the account finds the row.
        lock_standing(&mut tx, self.accounts, &account).await?;
        sqlx::query(
            "INSERT INTO media.video_scans AS kept (content_id, media_type, parser, state, account)
             VALUES ($1, $2, $3, 'waiting', $4)
             ON CONFLICT (content_id, media_type, parser) DO UPDATE
             SET state = 'waiting', account = $4, code = NULL, queued_at = now(), attempts = 0,
                 free_at = now(), duration_ms = NULL, width = NULL, height = NULL, sound = NULL,
                 object_ids = NULL, object_sizes = NULL, object_roles = NULL
             WHERE kept.state = 'stopped' OR ($5 AND kept.state = 'accepted')",
        )
        .bind(&id.to_bytes()[..])
        .bind(i32::from(media_type.code()))
        .bind(PARSER)
        .bind(&account.as_bytes()[..])
        .bind(again)
        .execute(&mut *tx)
        .await?;
        // The insert locks a row it leaves as it is too, so no scan of
        // another account stops or goes before this read.
        let kept = read_scan(&mut tx, &account, id, media_type).await?;
        tx.commit().await?;
        kept.ok_or(Failure::Internal("a scan just queued is gone"))
    }

    /// Refuses `videos` of `account` unless each has a good verdict, and one
    /// for a story is short enough. Records a scan of one the hub knows
    /// nothing of.
    ///
    /// A scan that stopped because the original was gone starts again at once
    /// if the account holds it now. Any other stop is answered once: the
    /// caller mends the cause and sends the manifest again, which starts a
    /// new scan.
    pub(super) async fn check_videos(
        &self,
        account: AccountId,
        story: bool,
        videos: &[(ContentId, MediaType)],
    ) -> Result<(), Failure> {
        const STORY_MS: i64 = ws_video::STORY_MAX_DURATION_SECS as i64 * 1000;
        let ids: Vec<ContentId> = videos.iter().map(|(id, _)| *id).collect();
        derivation::refuse_delisted(self.pool, &ids).await?;
        let (mut refused, mut pending) = (Vec::new(), Vec::new());
        for &(id, media_type) in videos {
            let mut kept = self.kept_scan(&account, id, media_type).await?;
            if matches!(
                kept,
                Some((ScanState::Stopped, Some(Code::ObjectsMissing), _))
            ) {
                let held = self.hosted.storage.held_size(account, id).await;
                kept = kept.filter(|_| !matches!(held, Ok(Some(_))));
            }
            let Some((state, code, duration_ms)) = kept else {
                self.queue_scan(account, id, media_type, false).await?;
                pending.push((Code::ScanPending, id));
                continue;
            };
            let long = story
                && media_type == MediaType::Mp4
                && duration_ms.is_some_and(|duration| duration > STORY_MS);
            match state {
                ScanState::Waiting => pending.push((Code::ScanPending, id)),
                ScanState::Accepted if long => refused.push((Code::VideoTooLong, id)),
                ScanState::Accepted => {}
                ScanState::Refused | ScanState::Stopped => {
                    if state == ScanState::Stopped {
                        self.forget_stopped(&account, id, media_type).await?;
                    }
                    refused.push((code.unwrap_or(Code::ScanFailed), id));
                }
            }
        }
        refused.append(&mut pending);
        refuse_first(&refused)
    }

    /// Removes the stopped scan of `id` that `account` asked for.
    async fn forget_stopped(
        &self,
        account: &AccountId,
        id: ContentId,
        media_type: MediaType,
    ) -> Result<(), Failure> {
        sqlx::query(
            "DELETE FROM media.video_scans
             WHERE content_id = $1 AND media_type = $2 AND parser = $3 AND account = $4
               AND state = 'stopped'",
        )
        .bind(&id.to_bytes()[..])
        .bind(i32::from(media_type.code()))
        .bind(PARSER)
        .bind(&account.as_bytes()[..])
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// Attaches to the accepted manifest `manifest_id` of `account` what the
    /// hub derived from each of its videos, where nothing is attached yet. If
    /// the provider no longer holds that, the scan runs again and the answer
    /// is `scan_pending`. A video that was delisted meanwhile gets nothing.
    /// One that was converted before gets its smaller versions at once, if the
    /// provider holds them and the account has room.
    pub(crate) async fn attach_videos(
        &self,
        signer: Option<&dyn DerivationSigner>,
        account: AccountId,
        manifest_id: &ContentId,
        receipt: &Receipt,
    ) -> Result<(), Failure> {
        let mut conn = self.pool.acquire().await?;
        let rows: Vec<(Vec<u8>, i32)> = sqlx::query_as(
            "SELECT content_id, media_type FROM media.manifest_objects o
             WHERE manifest_id = $1 AND role = 1 AND derivation IS NULL
               AND media_type IN (16, 20) AND NOT EXISTS
                   (SELECT 1 FROM media.delisted d WHERE d.content_id = o.content_id)
             ORDER BY position",
        )
        .bind(&manifest_id.to_bytes()[..])
        .fetch_all(&mut *conn)
        .await?;
        if rows.is_empty() {
            return Ok(());
        }
        let now = self.directory.peek_hub_clock(&mut conn).await?;
        drop(conn);
        if receipt.expires_at.is_some_and(|at| at <= now) {
            super::persist_clock(self.pool, self.directory, now).await?;
            return Ok(());
        }
        let signer = signer.ok_or(Failure::Internal("the app has no signer of derivations"))?;
        let videos = rows
            .iter()
            .map(|(id, code)| Ok((text::content_id_from_db(id)?, media_type_from_db(*code)?)))
            .collect::<Result<Vec<_>, Failure>>()?;
        self.check_videos(account, false, &videos).await?;
        let mut pending = Vec::new();
        for (id, media_type) in videos {
            let smaller = renditions::finished(self.pool, &id).await?;
            if !smaller.is_empty() {
                let attached = self.attach(signer, manifest_id, &id, smaller, Attach::First);
                match attached.await {
                    Err(Failure::Refused {
                        code: Code::ObjectsMissing,
                        ..
                    }) => renditions::forget(self.pool, &id).await?,
                    Err(Failure::Refused {
                        code: Code::StorageFull | Code::NodeFull,
                        ..
                    }) => {}
                    Ok(()) => {
                        end_all_made(self.pool, account, id).await?;
                        continue;
                    }
                    Err(Failure::Refused {
                        code: Code::ManifestNotFound | Code::Delisted,
                        ..
                    }) => continue,
                    Err(failure) => return Err(failure),
                }
            }
            let objects = self.scanned_objects(id, media_type).await?;
            if objects.is_empty() {
                // Another account had the scan run again meanwhile.
                pending.push((Code::ScanPending, id));
                continue;
            }
            match self
                .attach(signer, manifest_id, &id, objects, Attach::First)
                .await
            {
                // A video still gets its smaller versions, and they end it.
                Ok(()) if media_type == MediaType::Mp4 => {}
                Ok(()) => end_all_made(self.pool, account, id).await?,
                Err(Failure::Refused {
                    code: Code::ObjectsMissing,
                    ..
                }) => {
                    self.queue_scan(account, id, media_type, true).await?;
                    pending.push((Code::ScanPending, id));
                }
                // Deleted or delisted meanwhile: the receipt is still the
                // answer.
                Err(Failure::Refused {
                    code: Code::ManifestNotFound | Code::Delisted,
                    ..
                }) => {}
                Err(failure) => return Err(failure),
            }
        }
        refuse_first(&pending)
    }

    /// What the accepted scan of `id` stored.
    async fn scanned_objects(
        &self,
        id: ContentId,
        media_type: MediaType,
    ) -> Result<Vec<ObjectEntry>, Failure> {
        let rows: Vec<(Vec<u8>, i64, i16)> = sqlx::query_as(
            "SELECT o.id, o.size, o.role FROM media.video_scans,
                    UNNEST(object_ids, object_sizes, object_roles)
                    WITH ORDINALITY AS o (id, size, role, n)
             WHERE content_id = $1 AND media_type = $2 AND parser = $3 ORDER BY o.n",
        )
        .bind(&id.to_bytes()[..])
        .bind(i32::from(media_type.code()))
        .bind(PARSER)
        .fetch_all(self.pool)
        .await?;
        entries(rows, media_type)
    }
}

/// The kept objects of a derivation of an original of the type `media_type`,
/// each with its content id, its size and its role.
pub(super) fn entries(
    rows: Vec<(Vec<u8>, i64, i16)>,
    media_type: MediaType,
) -> Result<Vec<ObjectEntry>, Failure> {
    let entry = |(id, size, role): (Vec<u8>, i64, i16)| {
        let playlist = role == i16::from(ObjectRole::HlsPlaylist.code());
        let (role, media_type) = if playlist {
            (ObjectRole::HlsPlaylist, MediaType::HlsPlaylist)
        } else {
            (ObjectRole::HlsSegment, media_type)
        };
        let id = text::content_id_from_db(&id)?;
        ObjectEntry::new(id, text::u64_from_db(size)?, media_type, role, Vec::new())
            .map_err(|_| Failure::Internal("a derived object that is none"))
    };
    rows.into_iter().map(entry).collect()
}

fn media_type_from_db(code: i32) -> Result<MediaType, Failure> {
    VIDEO_TYPES
        .into_iter()
        .find(|known| i32::from(known.code()) == code)
        .ok_or(Failure::Internal(
            "a scan of a media type the hub does not scan",
        ))
}
