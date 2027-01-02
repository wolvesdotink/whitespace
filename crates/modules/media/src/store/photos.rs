//! The photos of posts that wait for their smaller versions, in
//! `media.photo_jobs`.
//!
//! The registration of a manifest writes a row for each of its photos, and the
//! end of the job removes it. So the table stays as short as what is left to
//! do, however many photos the hub holds. A row says nothing about its photo:
//! [`photo`] asks for that when the job begins, and a deletion, a removal or a
//! delisting before then needs no word to the queue.

use super::*;

/// How long a process has a job for itself. One that says nothing by then has
/// ended. A second process with the same job would make the same bytes.
const CLAIM_SECS: i32 = 600;

/// How many jobs a photo gets that take their process with them.
const MAX_TRIES: i32 = 3;

/// A photo of a manifest, taken by this process.
#[derive(Debug, Clone)]
pub(crate) struct PhotoJob {
    pub(crate) manifest_id: ContentId,
    pub(crate) original: ContentId,
    claim: String,
}

/// What the job of a photo works on.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Photo {
    pub(crate) account: AccountId,
    pub(crate) image: ImageType,
    pub(crate) size: u64,
    pub(crate) received_at: UnixTime,
}

/// Takes the photo that became free last, so a new one never waits for old
/// ones or for an account that posts many at once.
pub(crate) async fn claim(pool: &PgPool) -> Result<Option<PhotoJob>, Failure> {
    let lost: Vec<Vec<u8>> = sqlx::query_scalar(
        "DELETE FROM media.photo_jobs WHERE tries >= $1 AND free_at <= now() RETURNING original",
    )
    .bind(MAX_TRIES)
    .fetch_all(pool)
    .await?;
    for original in &lost {
        let original = text::content_id_from_db(original)?;
        error!(%original, "media: gave up making the smaller versions of a photo");
    }
    let row: Option<(Vec<u8>, Vec<u8>, String)> = sqlx::query_as(
        "UPDATE media.photo_jobs
         SET tries = tries + 1, claim = gen_random_uuid(),
             free_at = now() + make_interval(secs => $1)
         WHERE (manifest_id, original) = (
             SELECT manifest_id, original FROM media.photo_jobs WHERE free_at <= now()
             ORDER BY free_at DESC LIMIT 1 FOR UPDATE SKIP LOCKED)
         RETURNING manifest_id, original, claim::text",
    )
    .bind(f64::from(CLAIM_SECS))
    .fetch_optional(pool)
    .await?;
    row.map(|(manifest_id, original, claim)| {
        Ok(PhotoJob {
            manifest_id: text::content_id_from_db(&manifest_id)?,
            original: text::content_id_from_db(&original)?,
            claim,
        })
    })
    .transpose()
}

/// The photo of `job`, or nothing if its manifest is gone, serves nobody but
/// moderators or has its objects at another provider than `hosted`, or if the
/// photo was delisted.
pub(crate) async fn photo(
    conn: &mut PgConnection,
    job: &PhotoJob,
    hosted: &ProviderId,
) -> Result<Option<Photo>, Failure> {
    let row: Option<(Vec<u8>, i32, i64, i64)> = sqlx::query_as(
        "SELECT m.account, o.media_type, o.size, m.received_at FROM media.manifest_objects o
         JOIN media.manifests m USING (manifest_id) JOIN media.leases l USING (manifest_id)
         WHERE o.manifest_id = $1 AND o.content_id = $2 AND o.source IS NULL
           AND m.envelope IS NOT NULL AND l.renew AND NOT l.kept AND l.provider_id = $3
           AND NOT EXISTS (SELECT 1 FROM media.delisted d WHERE d.content_id = o.content_id)",
    )
    .bind(&job.manifest_id.to_bytes()[..])
    .bind(&job.original.to_bytes()[..])
    .bind(&hosted.as_bytes()[..])
    .fetch_optional(conn)
    .await?;
    row.map(|(account, media_type, size, received_at)| {
        let image = u16::try_from(media_type)
            .ok()
            .and_then(ImageType::from_code);
        Ok(Photo {
            account: text::account_from_db(&account)?,
            image: image.ok_or(Failure::Internal("a photo of no image type"))?,
            size: text::u64_from_db(size)?,
            received_at: time(received_at)?,
        })
    })
    .transpose()
}

/// Ends `job` for good, or puts it off for `later` seconds. Changes nothing if
/// another process took it meanwhile.
pub(crate) async fn end(pool: &PgPool, job: &PhotoJob, later: Option<i32>) -> Result<(), Failure> {
    let query = match later {
        Some(secs) => sqlx::query(
            "UPDATE media.photo_jobs
             SET tries = tries - 1, claim = NULL, free_at = now() + make_interval(secs => $4)
             WHERE manifest_id = $1 AND original = $2 AND claim = $3::uuid",
        )
        .bind(job.manifest_id.to_bytes().to_vec())
        .bind(job.original.to_bytes().to_vec())
        .bind(&job.claim)
        .bind(f64::from(secs)),
        None => sqlx::query(
            "DELETE FROM media.photo_jobs
             WHERE manifest_id = $1 AND original = $2 AND claim = $3::uuid",
        )
        .bind(job.manifest_id.to_bytes().to_vec())
        .bind(job.original.to_bytes().to_vec())
        .bind(&job.claim),
    };
    query.execute(pool).await?;
    Ok(())
}

/// Has the photos of the post manifest `manifest_id`, which the caller just
/// recorded, wait for their smaller versions. JPEG and AVIF alone, which are what
/// the app writes.
pub(super) async fn queue(conn: &mut PgConnection, manifest_id: &ContentId) -> Result<(), Failure> {
    sqlx::query(
        "INSERT INTO media.photo_jobs (manifest_id, original, free_at)
         SELECT manifest_id, content_id, now() FROM media.manifest_objects
         WHERE manifest_id = $1 AND role = 1 AND media_type IN (1, 4)",
    )
    .bind(&manifest_id.to_bytes()[..])
    .execute(conn)
    .await?;
    Ok(())
}

/// For [`ws_core::ManifestRecords::image_versions`].
pub(crate) async fn served(
    conn: &mut PgConnection,
    manifest_ids: &[ContentId],
) -> Result<Vec<(ContentId, Vec<u8>)>, Failure> {
    let ids: Vec<Vec<u8>> = manifest_ids
        .iter()
        .map(|id| id.to_bytes().to_vec())
        .collect();
    let rows: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT o.manifest_id, o.derivation FROM media.manifest_objects o
         WHERE o.manifest_id = ANY($1) AND o.source IS NULL AND o.media_type IN (1, 4)
           AND o.derivation IS NOT NULL AND NOT EXISTS (
               SELECT 1 FROM media.manifest_objects v LEFT JOIN media.delisted d USING (content_id)
               WHERE v.manifest_id = o.manifest_id AND COALESCE(v.source, content_id) = o.content_id
                 AND (v.lost_at IS NOT NULL OR d.content_id IS NOT NULL))
         ORDER BY o.manifest_id, o.position",
    )
    .bind(ids)
    .fetch_all(conn)
    .await?;
    rows.into_iter()
        .map(|(manifest, envelope)| Ok((text::content_id_from_db(&manifest)?, envelope)))
        .collect()
}
