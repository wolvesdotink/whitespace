//! The previews of images that live on people's storage nodes: a small copy
//! at the hub's hosted storage, so that a moderator sees a reported picture
//! while the node is silent. See step 7 of "Publishing with a node" in
//! `docs/decisions/0005-connect-a-node.md`.
//!
//! A preview is an object at the hosted provider that no account holds, so
//! the provider serves it to nobody, and a row of `media.previews`, for which
//! [`renewed_objects`] names it, so the provider's sweep leaves its bytes. The
//! row goes once nothing needs the original any more ([`drop_unneeded`]), and
//! the next sweep removes the bytes.
//!
//! A row waits for the manifest of its original until `waits_until`. A
//! registration that relies on a preview moves `waits_until` in its own
//! transaction: then a pass at the same moment either finds the row changed
//! and leaves it, or removed it first and the registration finds none.

use tokio::sync::mpsc;
use ws_core::AppState;
use ws_imaging::{PREVIEW_MAX_BYTES, Preview};
use ws_protocol::limits::UPLOAD_HOLD_SECS;

use super::derivation::refuse_delisted;
use super::*;
use crate::derivation::{DerivationError, hub, refused_upload};

/// The account that holds a preview during its upload. It is nobody's, so
/// the platform bears the cost, a person whose hosted storage is full can
/// still publish to their node, and ending the hold never ends a person's own
/// on the same bytes.
const HUB_ACCOUNT: AccountId = AccountId::from_bytes([0; 16]);

/// Keeps `preview` as the preview of the image `original`, which lives on a
/// storage node, in place of an earlier one. Once this returns the hosted
/// provider serves it to nobody. It stays while a manifest whose lease is at
/// a node needs `original`, and without one for [`UPLOAD_HOLD_SECS`], as
/// long as an upload waits for its manifest.
///
/// # Errors
///
/// [`DerivationError`]: `delisted` if the hub delisted the original or the
/// preview, `over_limit` above [`PREVIEW_MAX_BYTES`], and `rate_limited` while
/// too many previews upload at once. A call that was cut off leaves at most
/// the upload hold, and the next one finishes.
pub async fn store_preview(
    state: &AppState,
    original: &ContentId,
    preview: Preview,
) -> Result<(), DerivationError> {
    let hub = hub(state)?;
    if preview.bytes.len() > PREVIEW_MAX_BYTES {
        return Err(DerivationError::Refused(Code::OverLimit));
    }
    let id = ContentId::of(&preview.bytes);
    let size = u64::try_from(preview.bytes.len()).unwrap_or(u64::MAX);
    refuse_delisted(hub.pool, &[*original, id]).await?;
    let mut tx = begin(hub.pool).await?;
    let now = hub.directory.hub_clock(&mut tx).await;
    let now = now.map_err(Failure::from)?;
    tx.commit().await.map_err(Failure::from)?;
    let grant = sign_grant(
        hub.hosted,
        HUB_ACCOUNT,
        hub.hosted.grant_key.key_id(),
        (id, size, MediaType::Webp),
        now,
    )?;
    let (sender, pieces) = mpsc::channel(1);
    // The channel has room for the only piece, and is still open.
    let _ = sender.try_send(preview.bytes);
    drop(sender);
    let stored = hub.hosted.storage.store_object(grant.envelope, pieces);
    stored.await.map_err(storage)?.map_err(refused_upload)?;
    Ok(keep(hub.pool, original, &id, size, now).await?)
}

/// Records the preview `id` of `original`, and ends the hold of its upload
/// in the same transaction, so the bytes are never without a reason to stay.
async fn keep(
    pool: &PgPool,
    original: &ContentId,
    id: &ContentId,
    size: u64,
    now: UnixTime,
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    sqlx::query(
        "INSERT INTO media.previews (original, content_id, size, waits_until)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (original) DO UPDATE SET content_id = excluded.content_id,
             size = excluded.size, waits_until = excluded.waits_until",
    )
    .bind(&original.to_bytes()[..])
    .bind(&id.to_bytes()[..])
    .bind(text::u64_to_db(size)?)
    .bind(db_time(now.saturating_add(UPLOAD_HOLD_SECS))?)
    .execute(&mut *tx)
    .await?;
    ws_storage::limit_hold(&mut tx, HUB_ACCOUNT, *id, None)
        .await
        .map_err(provider)?;
    tx.commit().await?;
    Ok(())
}

/// Ends the waiting of the previews of the manifest `$1`, which its account
/// deleted or which goes with its account: they stay from then on only for
/// what else needs the original.
pub(super) const END_WAITING: &str = "UPDATE media.previews SET waits_until = 0 WHERE original IN (
         SELECT p.original FROM media.previews p
         JOIN media.manifest_objects o ON o.content_id = p.original
         WHERE o.manifest_id = $1 ORDER BY p.original FOR UPDATE OF p)";

/// Removes the previews that nothing needs any more: those of delisted
/// originals, and those that wait for no manifest and whose original no
/// manifest needs at another provider than `hosted`. A manifest needs it by
/// the rule by which [`renewed_objects`] keeps the objects of hosted storage.
/// Leaves a row that another transaction holds to the next pass.
pub(crate) async fn drop_unneeded(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    hosted: &ProviderId,
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    let now = directory.hub_clock(&mut tx).await?;
    sqlx::query(concat!(
        "DELETE FROM media.previews WHERE original IN (
             SELECT p.original FROM media.previews p
             WHERE EXISTS (SELECT 1 FROM media.delisted d WHERE d.content_id = p.original)
                OR p.waits_until <= $1 AND NOT EXISTS (
                     SELECT 1 FROM media.manifest_objects o
                     JOIN media.leases l USING (manifest_id)
                     JOIN media.manifests m USING (manifest_id)
                     WHERE o.content_id = p.original AND l.provider_id <> $2 AND ",
        still_needed!(),
        ") FOR UPDATE OF p SKIP LOCKED)"
    ))
    .bind(db_time(now)?)
    .bind(&hosted.as_bytes()[..])
    .bind(released_before(now))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// For [`ws_core::ManifestRecords::preview_for_case`].
pub(crate) async fn preview_for_case(
    pool: &PgPool,
    hosted: &HostedMedia,
    manifest_id: &ContentId,
    original: &ContentId,
) -> Result<Option<Vec<u8>>, Failure> {
    let row: Option<(Vec<u8>, i64)> = sqlx::query_as(
        "SELECT p.content_id, p.size FROM media.previews p
         JOIN media.manifest_objects o ON o.content_id = p.original
         WHERE o.manifest_id = $1 AND p.original = $2
           AND NOT EXISTS (SELECT 1 FROM media.delisted d WHERE d.content_id = p.original)
         LIMIT 1",
    )
    .bind(&manifest_id.to_bytes()[..])
    .bind(&original.to_bytes()[..])
    .fetch_optional(pool)
    .await?;
    let Some((id, size)) = row else {
        return Ok(None);
    };
    let id = text::content_id_from_db(&id)?;
    let Some(size) = ScanSize::new(text::u64_from_db(size)?, &*hosted.scanner) else {
        return Ok(None);
    };
    let bytes = hosted.storage.kept_object(id, size).await;
    // Nobody after this can check them: the case names the original.
    Ok(bytes
        .map_err(storage)?
        .filter(|bytes| ContentId::of(bytes) == id))
}
