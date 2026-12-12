//! The checks the hub runs on a post before it publishes it, section 12.1
//! of `docs/protocol/posts.md`, given what the store read: the post
//! signer's standing, the receipt time and the hub clock.
//!
//! The store runs them in two parts for a new post. [`untimed`] and
//! [`publishable`] need no time and run before the publication counter is
//! locked: they hold the signature check and the publish rule. [`timed`]
//! holds the two checks that need the receipt time and the hub clock, and
//! runs inside the section the counter serializes, with the receipt time
//! read before the counter and the publication time read under it. When the first part
//! refuses a post, the store runs [`verify`] with the time instead, so a
//! post with two faults gets the error the protocol names first.

use ws_core::DeviceKeyRecord;
use ws_crypto::VerifyingKey;
use ws_protocol::limits::MAX_CLOCK_SKEW_SECS;
use ws_protocol::post::{DirectoryAnswers, KeyStatus, Receipts, SignedPost, VerifiedPost};
use ws_protocol::{AccountId, Error, UnixTime};

use crate::error::{Code, Failure};

/// Steps 4 to 11 of section 11, as step 1 of section 12.1 asks: with the
/// account of the publication request in place of the record's, the
/// receipt time the hub records in place of the record's, the standing
/// the hub recorded for the signing key, and the hub clock as the current
/// time.
///
/// `standing` is the identity module's record of the post's signing key,
/// or `None` if it has none, which refuses the post with `wrong_signer`.
///
/// A post that names a media manifest is refused with
/// `media_not_supported` where step 9 would compare its manifest with the
/// one the hub received. The hub side of the storage protocol does not
/// exist yet, so the hub receives no manifest, and the protocol call
/// reports that step as `publication_mismatch`. Only step 9 gives that
/// code here, because this call is given no record and no post id to
/// compare. So a post with media gets every error of steps 4 to 8 first,
/// and never one of steps 10 and 11.
///
/// A parse error that one block causes carries that block's index, which
/// the problem shows in its `block` member.
pub(crate) fn verify(
    signed: &SignedPost,
    standing: Option<&DeviceKeyRecord>,
    account: &AccountId,
    received_at: UnixTime,
    now: UnixTime,
) -> Result<VerifiedPost, Failure> {
    let key = standing
        .map(|record| {
            VerifyingKey::from_bytes(&record.key)
                .map(|key| (record, key))
                .map_err(|_| Failure::Internal("a recorded device key does not parse"))
        })
        .transpose()?;
    let directory = match &key {
        Some((record, key)) => DirectoryAnswers::from_hub_records().with_device_key(
            key,
            record.account,
            record
                .revoked_at
                .map_or(KeyStatus::Active, KeyStatus::RevokedAt),
        ),
        None => DirectoryAnswers::from_hub_records(),
    };
    let receipts = Receipts::new(received_at, None);
    match signed.verify_detailed(&directory, account, &receipts, None, now) {
        Ok((post, _)) => Ok(post),
        Err(error) if error.error() == Error::PublicationMismatch => Err(Failure::refuse(
            Code::MediaNotSupported,
            "The hub does not publish posts with media yet.",
        )),
        Err(error) => Err(Failure::post(error)),
    }
}

/// Every check of [`verify`] that does not depend on the time: as if the
/// key had no revocation recorded and the hub clock stood at the end of
/// time. A post this refuses, [`verify`] refuses too, and a post this
/// passes, [`verify`] passes once [`timed`] does.
pub(crate) fn untimed(
    signed: &SignedPost,
    standing: Option<&DeviceKeyRecord>,
    account: &AccountId,
) -> Result<VerifiedPost, Failure> {
    let unrevoked = standing.map(|record| DeviceKeyRecord {
        revoked_at: None,
        ..record.clone()
    });
    verify(
        signed,
        unrevoked.as_ref(),
        account,
        UnixTime::from_secs(0),
        UnixTime::NEVER,
    )
}

/// The checks of [`verify`] that [`untimed`] leaves out, in the order of
/// section 11: a revocation recorded at or before the receipt time
/// (`wrong_signer`, step 4), then a created at more than the allowed
/// clock skew after the hub clock (`not_yet_valid`, step 10). Both are
/// errors the protocol names before the publish rule.
pub(crate) fn timed(
    post: &VerifiedPost,
    standing: Option<&DeviceKeyRecord>,
    received_at: UnixTime,
    now: UnixTime,
) -> Result<(), Failure> {
    if standing
        .and_then(|record| record.revoked_at)
        .is_some_and(|revoked_at| revoked_at <= received_at)
    {
        return Err(Failure::protocol(Error::WrongSigner));
    }
    if post.contents().created_at() > now.saturating_add(MAX_CLOCK_SKEW_SECS) {
        return Err(Failure::protocol(Error::NotYetValid));
    }
    Ok(())
}

/// Steps 3 and 4 of section 12.1 for a post without media: each block in
/// order, then the text of all blocks together. Steps 2, 5 and 6 concern
/// media and step 7 collaborations, neither of which this hub publishes.
pub(crate) fn publishable(post: &VerifiedPost) -> Result<(), Failure> {
    post.contents()
        .check_publishable(None)
        .map_err(Failure::publish)
}
