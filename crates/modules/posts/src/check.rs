//! The checks the hub runs on a post before it publishes it, section 12.1
//! of `docs/protocol/posts.md`, given what the store read: the standings
//! of the post's and the manifest's signing keys, the manifest the post
//! names with its receipt, the display hints of its originals, the receipt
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

use ws_core::{DeviceKeyRecord, ImageHints, ManifestReceipt};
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
/// blocks together, then the originals no image block names (the publish
/// rule of `ws-protocol`), then each image block's aspect ratio against
/// the pixel size the scan found (section 10.5). Step 2 holds for every
/// manifest the hub holds: it accepts one only through the publish gate.
/// Step 7 concerns collaborations, which this hub does not publish.
///
/// `hints` are the display hints of the manifest's originals. An image
/// block whose original has none is refused with `media_not_scanned`:
/// the hub accepted the manifest before it kept a pixel size, and cannot
/// check the ratio.
pub(crate) fn publishable(
    post: &VerifiedPost,
    manifest: Option<&VerifiedManifest>,
    hints: &[(ContentId, ImageHints)],
) -> Result<(), Failure> {
    post.contents()
        .check_publishable(manifest.map(|manifest| manifest.contents()))
        .map_err(Failure::publish)?;
    for (index, block) in post.contents().blocks().iter().enumerate() {
        let Block::Image(image) = block else {
            continue;
        };
        let at = u32::try_from(index).ok();
        let refuse = |code, detail| Failure::Refused {
            code,
            detail,
            block: at,
        };
        let Some((_, size)) = hints.iter().find(|(id, _)| *id == image.original()) else {
            return Err(refuse(
                Code::MediaNotScanned,
                "The hub holds no pixel size for this image. Register its manifest again; \
                 if the hub still holds none, upload the image again in a new manifest.",
            ));
        };
        if !image.aspect_ratio().matches(size.width, size.height) {
            return Err(refuse(
                Code::AspectMismatch,
                "The image's pixel size does not match the block's aspect ratio.",
            ));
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
