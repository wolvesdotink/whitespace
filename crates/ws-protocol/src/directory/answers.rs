//! Which hub media keys and device key answers count at a time: the steps
//! of section 10.3 of the specification that need no state beyond the
//! keyring.

use std::collections::BTreeMap;

use ws_crypto::VerifyingKey;

use crate::{
    KeyId, UnixTime,
    directory::{HubKeyRole, HubKeyState, HubKeyring, VerifiedKeyStanding, check_fresh},
    ids::check_not_future,
    post::KeyStatus,
};

/// Whether `standing` still counts at `now`: the directory key that
/// signed it is still usable and not retired, the answer is not dated
/// before the key was certified, and it is within the freshness bound.
fn counts_at(keyring: &HubKeyring, standing: &VerifiedKeyStanding, now: UnixTime) -> bool {
    let answered_at = standing.answered_at();
    keyring
        .usable(HubKeyRole::Directory, &standing.signer(), now)
        .and_then(|signer| signer.check_answered(answered_at))
        .and_then(|()| check_not_future(answered_at, now))
        .and_then(|()| check_fresh(answered_at, now))
        .is_ok()
}

/// Which of two answers for the same key wins: a revocation over no
/// revocation, the earlier receipt time R of two revocations, and the
/// later answer of two without one.
fn prefer<'a>(a: &'a VerifiedKeyStanding, b: &'a VerifiedKeyStanding) -> &'a VerifiedKeyStanding {
    match (a.status(), b.status()) {
        (KeyStatus::Active, KeyStatus::RevokedAt(_)) => b,
        (KeyStatus::RevokedAt(_), KeyStatus::Active) => a,
        (KeyStatus::RevokedAt(ra), KeyStatus::RevokedAt(rb)) => {
            if rb < ra {
                b
            } else {
                a
            }
        }
        (KeyStatus::Active, KeyStatus::Active) => {
            if b.answered_at() > a.answered_at() {
                b
            } else {
                a
            }
        }
    }
}

/// Step 1 of section 10.3: every hub media key of `keyring`, as revoked
/// at its time if it is revoked, and as active if it is active or retired
/// and the keyring lets the verifier use it at `now`. A media key outside
/// its certificates' bounds is left out.
pub(crate) fn media_keys(keyring: &HubKeyring, now: UnixTime) -> Vec<(VerifyingKey, KeyStatus)> {
    let mut out = Vec::new();
    for (id, held) in keyring.keys() {
        if held.role() != HubKeyRole::Media {
            continue;
        }
        let status = match held.state() {
            HubKeyState::Revoked(t) => KeyStatus::RevokedAt(t),
            HubKeyState::Active | HubKeyState::Retired(_) => {
                if keyring.usable(HubKeyRole::Media, id, now).is_err() {
                    continue;
                }
                KeyStatus::Active
            }
        };
        out.push((held.key().clone(), status));
    }
    out
}

/// Steps 2 to 4 of section 10.3: of `standings`, the answers that still
/// count at `now`, one per device key, a revocation over none, the
/// earlier R of two revocations, and the later of two answers without
/// one. A device key that the counting answers attribute to more than one
/// account is left out: no answer is chosen for it.
pub(crate) fn best_standings<'a>(
    keyring: &HubKeyring,
    standings: &'a [VerifiedKeyStanding],
    now: UnixTime,
) -> Vec<&'a VerifiedKeyStanding> {
    // `None` marks a key that two accounts claim.
    let mut best: BTreeMap<KeyId, Option<&'a VerifiedKeyStanding>> = BTreeMap::new();
    for standing in standings {
        if !counts_at(keyring, standing, now) {
            continue;
        }
        let id = standing.device_key_id();
        let chosen = match best.get(&id) {
            None => Some(standing),
            Some(None) => None,
            Some(Some(held)) if held.account() != standing.account() => None,
            Some(Some(held)) => Some(prefer(held, standing)),
        };
        best.insert(id, chosen);
    }
    best.into_values().flatten().collect()
}
