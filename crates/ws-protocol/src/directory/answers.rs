//! Turning verified directory answers into the [`DirectoryAnswers`] that
//! post verification takes.

use std::collections::BTreeMap;

use crate::{
    KeyId, UnixTime,
    directory::{HubKeyRole, HubKeyState, HubKeyring, VerifiedKeyStanding, check_fresh},
    ids::check_not_future,
    post::{DirectoryAnswers, KeyStatus},
};

/// Whether `standing` still counts at `now`: the directory key that
/// signed it is still usable and was not retired at its answered at, and
/// the answer is within the freshness bound.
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

/// The [`DirectoryAnswers`] for verifying posts at `now`, built from what
/// a verifier knows: its hub keyring and the key standing answers it
/// verified. Section 10.3 of the specification.
///
/// - Every hub media key of `keyring` whose certificates still hold at
///   `now` is listed: as active if it is active or retired, because what
///   a retired media key signed stays valid, and as revoked at its time
///   if it is revoked. A media key whose certificates expired is left
///   out.
/// - Every device key of `standings` is listed with its account and
///   status, but only from answers that still count at `now`: signed by a
///   hub directory key that `keyring` still holds as usable and that was
///   not retired at the answer's answered at, and within the freshness
///   bound. An answer verified earlier and kept is checked again here, so
///   a stale answer drops out, and a post signed by its key is then
///   refused with [`Error::WrongSigner`](crate::Error::WrongSigner).
/// - Of several answers for one key, a revocation wins over none, the
///   earlier receipt time R over a later one, and of two without a
///   revocation the later answer.
///
/// So the caller's duty in [`DirectoryAnswers`], that each answer is
/// authenticated and within the freshness bound, is met.
pub fn directory_answers<'a>(
    keyring: &'a HubKeyring,
    standings: impl IntoIterator<Item = &'a VerifiedKeyStanding>,
    now: UnixTime,
) -> DirectoryAnswers<'a> {
    let mut answers = DirectoryAnswers::new();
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
        answers = answers.with_hub_media_key(held.key(), status);
    }
    let mut best: BTreeMap<KeyId, &'a VerifiedKeyStanding> = BTreeMap::new();
    for standing in standings {
        if !counts_at(keyring, standing, now) {
            continue;
        }
        let id = standing.device_key_id();
        let chosen = match best.get(&id) {
            Some(held) => prefer(held, standing),
            None => standing,
        };
        best.insert(id, chosen);
    }
    for standing in best.into_values() {
        answers =
            answers.with_device_key(standing.device_key(), standing.account(), standing.status());
    }
    answers
}
