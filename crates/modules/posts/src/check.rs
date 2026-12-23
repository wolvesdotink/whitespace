//! The checks the hub runs on a post before it publishes it, section 12.1
//! of `docs/protocol/posts.md`, given what the store read: the standings
//! of the post's and the manifest's signing keys, the manifest the post
//! names with its receipt, what the scan found of its originals, the receipt
//! time and the hub clock.
//!
//! The store runs them in two parts for a new post. [`untimed`] and
//! [`publishable`] need no time and run before the publication counter is
//! locked: they hold the signature checks, the manifest checks and the
//! publish rule. [`timed`] holds the checks that need the receipt times
//! and the hub clock, and runs inside the section the counter serializes,
//! with the receipt time read before the counter and the publication time
//! read under it. When the first part refuses a post, or [`timed`] finds a
//! fault, the store runs [`verify`] with the time instead, so a post with
//! two faults gets the error the protocol names first.

use core::num::NonZeroU32;

use ws_core::{DeviceKeyRecord, ImageHints, ManifestReceipt, Recording};
use ws_crypto::VerifyingKey;
use ws_protocol::limits::MAX_CLOCK_SKEW_SECS;
use ws_protocol::post::{Block, DirectoryAnswers, KeyStatus, Receipts, SignedPost, VerifiedPost};
use ws_protocol::{AccountId, ContentId, KeyId, UnixTime, VerifiedManifest};

use crate::error::{Code, Failure};

/// The media manifest a post names, as the store found it.
#[derive(Debug, Clone)]
pub(crate) enum Media {
    /// The post names no manifest.
    None,
    /// The post names this manifest, and the hub holds no envelope for it:
    /// it never accepted it, or its account deleted it.
    Missing(ContentId),
    /// The post names this manifest, which the hub accepted and holds.
    Held {
        /// The manifest id.
        id: ContentId,
        /// What the hub recorded when it accepted the manifest.
        receipt: ManifestReceipt,
        /// The envelope, exactly as the hub accepted it.
        envelope: Vec<u8>,
        /// The identity module's record of the manifest's signing key.
        standing: Option<DeviceKeyRecord>,
    },
}

/// What the hub's scan found of the originals of a manifest.
#[derive(Debug, Default)]
pub(crate) struct Scans {
    /// The display hints of the images.
    pub(crate) hints: Vec<(ContentId, ImageHints)>,
    /// Where the hub stands with each video and each file of sound.
    pub(crate) recordings: Vec<(ContentId, Recording)>,
}

impl Scans {
    /// The pixel size of the image `id`.
    fn image(&self, id: ContentId) -> Result<(u32, u32), Fault> {
        let found = self.hints.iter().find(|(image, _)| *image == id);
        found.map(|(_, hints)| (hints.width, hints.height)).ok_or((
            Code::MediaNotScanned,
            "The hub holds no pixel size for this image. Register its manifest again; \
             if the hub still holds none, upload the image again in a new manifest.",
        ))
    }

    /// The size of the video or the recording `id`, which a viewer can play
    /// and which `signed` says the duration of.
    fn recording(&self, id: ContentId, signed: NonZeroU32) -> Result<Option<(u32, u32)>, Fault> {
        let found = self.recordings.iter().find(|(file, _)| *file == id);
        match found.map(|(_, recording)| *recording) {
            Some(Recording::Playable { duration_ms, size }) => {
                // The whole milliseconds on either side of the file's time, so
                // it does not matter how the client rounds.
                let signed = u64::from(signed.get());
                if signed == duration_ms || signed.checked_add(1) == Some(duration_ms) {
                    return Ok(size);
                }
                Err((
                    Code::DurationMismatch,
                    "The file does not play for as long as the block states.",
                ))
            }
            Some(Recording::Refused) => Err((
                Code::MediaRefused,
                "The hub does not take this file, whatever post shows it.",
            )),
            Some(Recording::Pending) | None => Err((
                Code::MediaNotScanned,
                "The hub has not finished with this file. Register its manifest again until \
                 the hub accepts it, then send the post again.",
            )),
        }
    }
}

/// Why a file does not fit its block: the code and the detail.
type Fault = (Code, &'static str);

impl Media {
    /// The manifest of `manifest_id`, given its receipt if the hub has one,
    /// and the standing of its signing key.
    pub(crate) fn of(
        manifest_id: Option<ContentId>,
        receipt: Option<ManifestReceipt>,
        standing: Option<DeviceKeyRecord>,
    ) -> Self {
        let Some(id) = manifest_id else {
            return Self::None;
        };
        match receipt {
            Some(receipt) => match receipt.envelope.clone() {
                Some(envelope) => Self::Held {
                    id,
                    receipt,
                    envelope,
                    standing,
                },
                None => Self::Missing(id),
            },
            None => Self::Missing(id),
        }
    }

    /// The same manifest as if its signing key had no revocation recorded.
    fn unrevoked(&self) -> Self {
        match self {
            Self::Held {
                id,
                receipt,
                envelope,
                standing,
            } => Self::Held {
                id: *id,
                receipt: receipt.clone(),
                envelope: envelope.clone(),
                standing: standing.as_ref().map(|record| DeviceKeyRecord {
                    revoked_at: None,
                    ..record.clone()
                }),
            },
            other => other.clone(),
        }
    }
}

/// A device key record and the key it holds.
fn parsed(record: &DeviceKeyRecord) -> Result<(&DeviceKeyRecord, VerifyingKey), Failure> {
    VerifyingKey::from_bytes(&record.key)
        .map(|key| (record, key))
        .map_err(|_| Failure::Internal("a recorded device key does not parse"))
}

/// Steps 4 to 11 of section 11, as step 1 of section 12.1 asks: with the
/// account of the publication request in place of the record's, the
/// receipt times the hub records for the post (`received_at`) and its
/// manifest (in `media`) in place of the record's, the standings the hub
/// recorded for the post's signing key (`standing`) and the manifest's,
/// and the hub clock as the current time.
///
/// A key without a record refuses the post with `wrong_signer` at the
/// step that looks it up. A manifest the hub does not hold is given as
/// missing, which section 11 answers with `manifest_mismatch` at step 11,
/// after every check of the post itself.
///
/// A parse error that one block causes carries that block's index, which
/// the problem shows in its `block` member.
pub(crate) fn verify(
    signed: &SignedPost,
    standing: Option<&DeviceKeyRecord>,
    media: &Media,
    account: &AccountId,
    received_at: UnixTime,
    now: UnixTime,
) -> Result<(VerifiedPost, Option<VerifiedManifest>), Failure> {
    let post_key = standing.map(parsed).transpose()?;
    let manifest_key = match media {
        Media::Held { standing, .. } => standing.as_ref().map(parsed).transpose()?,
        Media::None | Media::Missing(_) => None,
    };
    let mut directory = DirectoryAnswers::from_hub_records();
    // The post's key last: if both envelopes name one key, both records
    // are the same row, read at the same moment.
    for (record, key) in manifest_key.iter().chain(&post_key) {
        directory = directory.with_device_key(
            key,
            record.account,
            record
                .revoked_at
                .map_or(KeyStatus::Active, KeyStatus::RevokedAt),
        );
    }
    let (receipts, manifest) = match media {
        Media::None => (Receipts::new(received_at, None), None),
        // The receipt time stands in for the manifest's, which the hub
        // does not have. Section 11 refuses at the comparison of the
        // manifest ids, before it uses the time.
        Media::Missing(id) => (Receipts::new(received_at, Some((*id, received_at))), None),
        Media::Held {
            id,
            receipt,
            envelope,
            ..
        } => (
            Receipts::new(received_at, Some((*id, receipt.received_at))),
            Some(envelope.as_slice()),
        ),
    };
    signed
        .verify_detailed(&directory, account, &receipts, manifest, now)
        .map_err(Failure::post)
}

/// Every check of [`verify`] that does not depend on the time: as if
/// neither key had a revocation recorded and the hub clock stood at the
/// end of time. A post this refuses, [`verify`] refuses too, and a post
/// this passes, [`verify`] passes once [`timed`] does.
///
/// At the end of time a story's manifest has expired, so this refuses it
/// with `expired`; [`verify`] then gives `expired` or `expiring_manifest`
/// by the hub clock.
pub(crate) fn untimed(
    signed: &SignedPost,
    standing: Option<&DeviceKeyRecord>,
    media: &Media,
    account: &AccountId,
) -> Result<(VerifiedPost, Option<VerifiedManifest>), Failure> {
    let unrevoked = standing.map(|record| DeviceKeyRecord {
        revoked_at: None,
        ..record.clone()
    });
    verify(
        signed,
        unrevoked.as_ref(),
        &media.unrevoked(),
        account,
        UnixTime::from_secs(0),
        UnixTime::NEVER,
    )
}

/// Whether a check of [`verify`] that [`untimed`] leaves out would refuse
/// the post: a revocation of the post's signing key recorded at or before
/// the post's receipt time, or of the manifest's at or before the
/// manifest's (`wrong_signer`), or a created at of the post or the
/// manifest more than the allowed clock skew after the hub clock
/// (`not_yet_valid`). The store then runs [`verify`] for the error the
/// protocol names first.
pub(crate) fn timed(
    post: &VerifiedPost,
    manifest: Option<&VerifiedManifest>,
    standing: Option<&DeviceKeyRecord>,
    media: &Media,
    received_at: UnixTime,
    now: UnixTime,
) -> bool {
    let revoked = |record: Option<&DeviceKeyRecord>, at: UnixTime| {
        record
            .and_then(|record| record.revoked_at)
            .is_some_and(|revoked_at| revoked_at <= at)
    };
    let latest = now.saturating_add(MAX_CLOCK_SKEW_SECS);
    let manifest_revoked = match media {
        Media::Held {
            receipt, standing, ..
        } => revoked(standing.as_ref(), receipt.received_at),
        Media::None | Media::Missing(_) => false,
    };
    revoked(standing, received_at)
        || post.contents().created_at() > latest
        || manifest_revoked
        || manifest.is_some_and(|manifest| manifest.contents().created_at() > latest)
}

/// Steps 3 to 6 of section 12.1: each block in order, then the text of all
/// blocks together, then the originals no block names (the publish rule of
/// `ws-protocol`), then the files of each block in order against what the
/// scan found of them ([`check_files`]). Step 2 holds for every manifest the
/// hub holds: it accepts one only through the publish gate. Step 7 concerns
/// collaborations, which this hub does not publish.
pub(crate) fn publishable(
    post: &VerifiedPost,
    manifest: Option<&VerifiedManifest>,
    scans: &Scans,
) -> Result<(), Failure> {
    post.contents()
        .check_publishable(manifest.map(|manifest| manifest.contents()))
        .map_err(Failure::publish)?;
    for (index, block) in post.contents().blocks().iter().enumerate() {
        check_files(block, scans).map_err(|(code, detail)| Failure::Refused {
            code,
            detail,
            block: u32::try_from(index).ok(),
        })?;
    }
    Ok(())
}

/// Step 6 of section 12.1: whether the files `block` shows are ready, and are
/// what the block says. An image without display hints is not: the hub
/// accepted its manifest before it kept a pixel size, or delisted it.
fn check_files(block: &Block, scans: &Scans) -> Result<(), Fault> {
    match block {
        Block::Text(_) | Block::Unsupported(_) => {}
        Block::Image(image) => {
            let (width, height) = scans.image(image.original())?;
            if !image.aspect_ratio().matches(width, height) {
                return Err((
                    Code::AspectMismatch,
                    "The image's pixel size does not match the block's aspect ratio.",
                ));
            }
        }
        Block::Video(video) => {
            let poster = video.poster().ok_or((
                Code::PosterMissing,
                "A video needs a poster: the hub cannot make one.",
            ))?;
            let size = scans.recording(video.original(), video.duration_ms())?;
            let [width, height] = video.size().map(|side| u32::from(side.get()));
            if size != Some((width, height)) {
                return Err((
                    Code::AspectMismatch,
                    "The video is not shown at the size the block states.",
                ));
            }
            if !video.has_publishable_ratio() {
                return Err((
                    Code::UnsupportedRatio,
                    "The video is narrower than 9:16 or wider than 16:9.",
                ));
            }
            let (width, height) = scans.image(poster)?;
            if !video.fits_poster(width, height) {
                return Err((
                    Code::AspectMismatch,
                    "The poster does not have the shape of the video.",
                ));
            }
        }
        Block::Audio(audio) => {
            scans.recording(audio.original(), audio.duration_ms())?;
            if let Some(cover) = audio.cover() {
                scans.image(cover)?;
            }
        }
    }
    Ok(())
}

/// The key ids whose standing a publication of a post signed by `signer`
/// depends on, given the receipt of the manifest it names, in ascending
/// order, each once: the order in which the store locks them.
pub(crate) fn signers(signer: KeyId, manifest: Option<&ManifestReceipt>) -> Vec<KeyId> {
    let mut keys = vec![signer];
    keys.extend(
        manifest
            .filter(|receipt| !receipt.is_deleted())
            .map(|receipt| receipt.signer),
    );
    keys.sort_unstable();
    keys.dedup();
    keys
}

#[cfg(test)]
mod tests {
    use core::num::NonZeroU16;

    use ws_protocol::post::{AudioBlock, VideoBlock};

    use super::*;

    fn id(name: &str) -> ContentId {
        ContentId::of(name.as_bytes())
    }

    /// A video block of the file `file` with a poster `poster`.
    fn video(file: &str, size: [u16; 2], ms: u32, poster: Option<&str>) -> Block {
        let size = size.map(|side| NonZeroU16::new(side).unwrap_or(NonZeroU16::MIN));
        let ms = NonZeroU32::new(ms).unwrap_or(NonZeroU32::MIN);
        VideoBlock::new(id(file), size, ms, poster.map(id), "")
            .map(Block::Video)
            .unwrap_or_else(|err| panic!("{err}"))
    }

    fn sound(file: &str, ms: u32, cover: Option<&str>) -> Block {
        let ms = NonZeroU32::new(ms).unwrap_or(NonZeroU32::MIN);
        AudioBlock::new(id(file), ms, "Rain")
            .and_then(|block| match cover {
                Some(cover) => block.with_cover(id(cover), ""),
                None => Ok(block),
            })
            .map(Block::Audio)
            .unwrap_or_else(|err| panic!("{err}"))
    }

    #[test]
    fn a_video_and_a_recording_are_what_their_blocks_say() {
        let hints = |width, height| ImageHints {
            width,
            height,
            blurhash: String::new(),
            dominant_colour: [0; 3],
            luminance: 0,
        };
        let playable = |size| Recording::Playable {
            duration_ms: 1500,
            size,
        };
        let scans = Scans {
            hints: vec![
                (id("poster"), hints(1920, 1080)),
                (id("square"), hints(1000, 1000)),
            ],
            recordings: vec![
                (id("film"), playable(Some((1280, 720)))),
                (id("tower"), playable(Some((320, 720)))),
                (id("rain"), playable(None)),
                (id("scanning"), Recording::Pending),
                (id("bad"), Recording::Refused),
            ],
        };
        let film = |ms, poster| video("film", [1280, 720], ms, poster);
        let poster = Some("poster");
        let of = |file, size| video(file, size, 1500, poster);
        for (expected, blocks) in [
            (
                None,
                vec![
                    film(1500, poster),
                    film(1499, poster),
                    sound("rain", 1500, Some("square")),
                    sound("rain", 1500, None),
                ],
            ),
            (Some("poster_missing"), vec![film(1500, None)]),
            (
                Some("duration_mismatch"),
                vec![
                    film(1501, poster),
                    film(1498, poster),
                    sound("rain", 3000, None),
                ],
            ),
            (
                Some("aspect_mismatch"),
                vec![of("film", [640, 360]), film(1500, Some("square"))],
            ),
            (Some("unsupported_ratio"), vec![of("tower", [320, 720])]),
            (Some("media_refused"), vec![of("bad", [1280, 720])]),
            (
                Some("media_not_scanned"),
                vec![
                    of("scanning", [1280, 720]),
                    film(1500, Some("gone")),
                    sound("rain", 1500, Some("gone")),
                    sound("unknown", 1500, None),
                ],
            ),
        ] {
            for block in blocks {
                let found = check_files(&block, &scans).map_err(|(code, _)| code.as_str());
                assert_eq!(found.err(), expected, "{block:?}");
            }
        }
    }
}
