//! The checks the hub runs on a manifest before it accepts it: the
//! verification of section 8 of `docs/protocol/storage.md` against the
//! hub's own record of the signing key, the age of a story, and the
//! locations the hub can keep objects at.

use ws_core::DeviceKeyRecord;
use ws_crypto::VerifyingKey;
use ws_protocol::{AccountId, ContentId, Error, Manifest, ProviderId, SignedManifest, UnixTime};

use crate::error::{Code, Failure};
use crate::hosted::SKEW;

/// Verifies `signed` as the hub received it at `received_at`, with the
/// hub clock at `now`, for the account `caller` the registration acts for.
/// `standing` is the identity module's record of the signing key, or
/// `None` if it has none. In this order, and the first that fails decides:
///
/// 1. No record of the signing key, or its revocation recorded at or
///    before `received_at`: `wrong_signer`. The signing key was not valid
///    when the hub received the manifest (section 8).
/// 2. The envelope and the payload, by sections 6.2 and 8, with the key
///    the hub recorded: `wrong_structure_type`, `unsupported_algorithm`,
///    `bad_signature`, `unknown_version`, `malformed`, `over_limit`,
///    `unknown_critical_extension`.
/// 3. The key acts for another account than the manifest names:
///    `wrong_signer`.
/// 4. The manifest names another account than `caller`: `wrong_account`.
/// 5. Created at more than 300 seconds after `now`: `not_yet_valid`.
/// 6. A story that has expired at `now` with the skew (check 2 of section
///    8), or that the hub may no longer publish at `now`: its expiry time
///    has passed, or its created at lies 300 seconds or more before `now`
///    (the age of a story, section 8): `expired`.
///
/// A new manifest passes the receipt time it is about to record, which is
/// also `now`. A retry of a known manifest uses [`verify_known`] instead,
/// which runs checks 1 to 4 only.
pub(crate) fn verify(
    signed: &SignedManifest,
    standing: Option<&DeviceKeyRecord>,
    caller: &AccountId,
    received_at: UnixTime,
    now: UnixTime,
) -> Result<Manifest, Failure> {
    let manifest = verify_known(signed, standing, caller, received_at)?;
    if manifest.created_at() > now.saturating_add(SKEW) {
        return Err(Failure::protocol(Error::NotYetValid));
    }
    manifest.check_not_expired(now).map_err(Failure::protocol)?;
    manifest.check_publishable(now).map_err(Failure::protocol)?;
    Ok(manifest)
}

/// Checks 1 to 4 of [`verify`], for a manifest the hub accepted at
/// `received_at`: the signing key's standing at the receipt time, the
/// envelope and payload, and the accounts. A retry of a known manifest
/// runs these against the recorded acceptance, and no time check: the
/// time checks decided once, when the hub accepted it, and a retry after
/// the age of a story has passed still gets the original receipt or
/// `manifest_deleted`.
pub(crate) fn verify_known(
    signed: &SignedManifest,
    standing: Option<&DeviceKeyRecord>,
    caller: &AccountId,
    received_at: UnixTime,
) -> Result<Manifest, Failure> {
    let Some(record) = standing else {
        return Err(Failure::protocol(Error::WrongSigner));
    };
    if record
        .revoked_at
        .is_some_and(|revoked_at| revoked_at <= received_at)
    {
        return Err(Failure::protocol(Error::WrongSigner));
    }
    let key = VerifyingKey::from_bytes(&record.key)
        .map_err(|_| Failure::Internal("a recorded device key does not parse"))?;
    // The end of time as the current time turns the protocol's own time
    // check off: the caller runs the time checks it needs.
    let retained = signed
        .verify_retained(&key, UnixTime::NEVER)
        .map_err(Failure::protocol)?;
    let manifest = retained.contents().clone();
    if manifest.account() != record.account {
        return Err(Failure::protocol(Error::WrongSigner));
    }
    if manifest.account() != *caller {
        return Err(Failure::refuse(
            Code::WrongAccount,
            "The manifest names another account than the request acts for.",
        ));
    }
    Ok(manifest)
}

/// Checks that every entry of `manifest` lists exactly `target`, the provider
/// its account uploads to now, or no location if `may_omit`. The hub sends
/// leases to every provider an entry lists (section 10.4), and a manifest has
/// one. A viewer finds a storage node only by the entry, so there none may
/// omit it.
pub(crate) fn locations(
    manifest: &Manifest,
    target: &ProviderId,
    may_omit: bool,
) -> Result<(), Failure> {
    let elsewhere: Vec<ContentId> = manifest
        .objects()
        .iter()
        .filter(|entry| match entry.locations() {
            [] => !may_omit,
            named => named.iter().any(|location| location != target),
        })
        .map(|entry| entry.id())
        .collect();
    if elsewhere.is_empty() {
        Ok(())
    } else {
        Err(self::elsewhere(elsewhere))
    }
}

/// The refusal of `objects`, which are not where the account uploads to now.
pub(crate) fn elsewhere(objects: Vec<ContentId>) -> Failure {
    Failure::about(
        Code::UnsupportedLocation,
        "These objects do not name the provider the account uploads to now. Upload them again \
         under new grants, and name the provider of the grants.",
        objects,
    )
}
