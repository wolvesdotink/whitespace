//! The smaller versions of a photo, which the hub makes after the post is out.
//!
//! [`make_next_photo_versions`] takes a photo from `store/photos.rs`, scales
//! it with `ws-imaging`, has it encoded as AVIF and compared (`avif.rs`), stores the versions
//! for the account that posts and signs a derivation of them. Until then, and
//! whenever the photo gets none, viewers show the original.

use std::sync::Arc;

use tracing::{error, warn};
use ws_core::AppState;
use ws_imaging::{DeriveError, ImageType, Picture, Refusal, Rendition};
use ws_protocol::{MediaType, ObjectEntry, ObjectRole};

use crate::avif::AvifEncoder;
use crate::derivation::{DerivationError, hub, store_derived};
use crate::error::{Code, Failure};
use crate::hosted::{Fetched, HostedMedia, ScanSize};
use crate::renditions::users;
use crate::store::photos::{self as store, Photo, PhotoJob};
use crate::store::{Attach, Hub, check_room_for, storage};

/// How long the binary waits after [`make_next_photo_versions`] made none.
pub const PHOTO_POLL_SECS: u64 = 5;

/// How long a photo waits after the hub could not read or store.
const RETRY_SECS: i32 = 600;

/// How a job ends that did not fail.
enum End {
    /// The versions are signed, or the photo gets none.
    Over,
    /// No post shows the photo. Ask again after so many seconds.
    Later(i32),
}

/// Makes the smaller versions of the next photo that waits for them. Answers
/// `false` if the next call should wait: no photo waits, or the hub could not
/// read or store. Runs in one of the scan slots, so the memory for decoding
/// stays bounded, and scans go on in the other.
///
/// A dropped call leaves the photo to a later one.
///
/// # Errors
///
/// [`DerivationError`] if hosted storage is off, or the database fails before
/// or after the job. How a job ends is no error.
pub async fn make_next_photo_versions(state: &AppState) -> Result<bool, DerivationError> {
    let hub = hub(state)?;
    let Some(job) = store::claim(state.pool()).await? else {
        return Ok(false);
    };
    let (later, go_on) = match make(state, &hub, &job).await {
        Ok(End::Over) => (None, true),
        Ok(End::Later(secs)) => (Some(secs), true),
        // Taken away meanwhile, or its account has no room for them.
        Err(DerivationError::Refused(
            Code::ManifestNotFound | Code::Delisted | Code::AccountDeleted | Code::StorageFull,
        )) => (None, true),
        Err(why) => {
            warn!(%why, "media: a photo got no smaller versions this time");
            (Some(RETRY_SECS), false)
        }
    };
    store::end(state.pool(), &job, later).await?;
    Ok(go_on)
}

async fn make(state: &AppState, hub: &Hub<'_>, job: &PhotoJob) -> Result<End, DerivationError> {
    let users = users(state)?;
    let hosted = hub.hosted;
    let mut conn = state.pool().acquire().await.map_err(Failure::from)?;
    let Some(photo) = store::photo(&mut conn, job, &hosted.provider_id()).await? else {
        return Ok(End::Over);
    };
    let needed = users.manifest_use(&mut conn, &job.manifest_id).await;
    if !needed.map_err(Failure::from)?.is_served() {
        // A manifest is registered before its post, and some never get one:
        // ask again once it is twice as old.
        let now = hub.directory.peek_hub_clock(&mut conn).await;
        let now = now.map_err(Failure::from)?.as_secs();
        let age = i32::try_from(now.saturating_sub(photo.received_at.as_secs()));
        return Ok(End::Later(age.unwrap_or(i32::MAX).clamp(10, 86_400)));
    }
    drop(conn);

    let made = versions(hub, job, photo, state.extension::<AvifEncoder>()).await?;
    if made.is_empty() {
        return Ok(End::Over);
    }
    let sizes = made.iter().map(|version| version.bytes.len() as u64);
    // A tenth of the account's room stays free. Else versions of old photos
    // could take what the person's next post needs.
    let spare = hosted.limits.max_stored_bytes / 10;
    check_room_for(
        hosted,
        photo.account,
        sizes.sum::<u64>().saturating_add(spare),
    )
    .await?;

    let stored = {
        let (state, original) = (state.clone(), job.original);
        let store = move || {
            let stored = made.iter().map(|version| {
                let media_type = match version.image_type {
                    ImageType::Avif => MediaType::Avif,
                    _ => MediaType::Jpeg,
                };
                let entry = store_derived(
                    &state,
                    photo.account,
                    &original,
                    ObjectRole::Rendition,
                    media_type,
                    &|out| out.write_all(&version.bytes),
                )?;
                sized(entry, version)
            });
            stored.collect::<Result<Vec<_>, _>>()
        };
        tokio::task::spawn_blocking(store)
    };
    let objects = stored
        .await
        .map_err(|_| Failure::Internal("storing the versions of a photo did not end"))??;
    let signer = state.derivation_signer();
    let signer = signer.ok_or(Failure::Internal("the app has no signer of derivations"))?;
    let shown = Attach::Shown(users);
    hub.attach(signer, &job.manifest_id, &job.original, objects, shown)
        .await?;
    Ok(End::Over)
}

/// The versions of `photo` that have fewer bytes than it, the largest first.
/// None if the provider lost it, or for a defect of `ws-imaging`, which another
/// try would meet again.
async fn versions(
    hub: &Hub<'_>,
    job: &PhotoJob,
    photo: Photo,
    encoder: Option<&AvifEncoder>,
) -> Result<Vec<Rendition>, DerivationError> {
    let hosted = hub.hosted;
    let Some(size) = ScanSize::new(photo.size, &*hosted.scanner) else {
        return Ok(Vec::new());
    };
    let defect = |why: String| {
        error!(original = %job.original, why, "media: a photo cannot get smaller versions");
        Ok(Vec::new())
    };
    let scaled = {
        let _slot = hosted.scans.slot().await?;
        let fetched = hosted.storage.fetch_object(job.original, size).await;
        let Fetched::Verified(bytes) = fetched.map_err(storage)? else {
            return Ok(Vec::new());
        };
        let scanner = Arc::clone(&hosted.scanner);
        let scale = move || match scanner.renditions(&bytes, photo.image) {
            Err(DeriveError::Refused(Refusal::NotDecoded)) => Ok(None),
            made => made.map(Some),
        };
        computed(scale).await
    };
    let pictures = match scaled {
        Ok(Some(pictures)) => pictures,
        // It was decoded before, when its post came.
        Ok(None) => return Err(Failure::Internal("an AVIF was not decoded this time").into()),
        Err(why) => return defect(why),
    };
    let mut made = Vec::new();
    for picture in pictures {
        let picture = Arc::new(picture);
        let version = match encoder {
            Some(encoder) => as_avif(hosted, encoder, &picture, photo.size).await,
            None => Ok(None),
        };
        // A JPEG in its place is larger than it had to be, and the original
        // would be larger still.
        let version = version.unwrap_or_else(|why| {
            warn!(%why, "media: a version of a photo is a JPEG, not an AVIF");
            None
        });
        let version = match version {
            Some(version) => version,
            None => match computed(move || picture.jpeg()).await {
                Ok(version) => version,
                Err(why) => return defect(why),
            },
        };
        if (version.bytes.len() as u64) < photo.size {
            made.push(version);
        }
    }
    Ok(made)
}

/// `picture` as an AVIF of fewer than `most` bytes, which the decoder showed to
/// be that picture, or why there is none. None for a photo in shades of grey.
async fn as_avif(
    hosted: &HostedMedia,
    encoder: &AvifEncoder,
    picture: &Arc<Picture>,
    most: u64,
) -> Result<Option<Rendition>, String> {
    let asked = Arc::clone(picture);
    let Some(frame) = computed(move || Ok(asked.for_av1())).await? else {
        return Ok(None);
    };
    let stream = encoder.encode(&frame, most).await;
    drop(frame);
    let stream = stream.map_err(|error| error.to_string())?;
    // The decoder takes as many pictures at once as there are slots. Without
    // one, this could turn away a photo that somebody is posting.
    let slot = hosted.scans.slot().await;
    let _slot = slot.map_err(|_| "the scan slots were closed")?;
    let (picture, decoder) = (Arc::clone(picture), encoder.decoder.clone());
    computed(move || picture.avif(&stream, &decoder))
        .await
        .map(Some)
}

/// What `work` gives on a thread that may be busy, or why it gave nothing.
async fn computed<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, DeriveError> + Send + 'static,
) -> Result<T, String> {
    let done = tokio::task::spawn_blocking(work).await;
    let done = done.map_err(|_| "ws-imaging panicked".to_owned())?;
    done.map_err(|why| why.to_string())
}

/// `entry` with the pixels of `version`, which the derivation states (section
/// 7.4 of the storage protocol).
fn sized(entry: ObjectEntry, version: &Rendition) -> Result<ObjectEntry, DerivationError> {
    let side = |side: u32| u16::try_from(side).ok().and_then(std::num::NonZeroU16::new);
    let (Some(width), Some(height)) = (side(version.width), side(version.height)) else {
        return Err(Failure::Internal("a version of a photo without a size").into());
    };
    Ok(entry
        .with_pixel_size([width, height])
        .map_err(Failure::protocol)?)
}
