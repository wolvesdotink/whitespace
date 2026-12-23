//! Formats of the Whitespace key directory: which keys the hub uses,
//! which device keys act for which account, which root key an account
//! has, and where a storage provider is.
//!
//! This module is the reference implementation of
//! `docs/protocol/directory.md`. Every answer is signed, so no verifier
//! depends on TLS for it:
//!
//! - [`HubKeyCertificate`]: the hub root key, which ships with the app and
//!   which a storage node learns by its key id, certifies a hub working
//!   key: the grant key, the media key or the directory key. A verifier merges every
//!   certificate it verifies into a [`HubKeyring`].
//! - [`KeyStanding`]: the hub directory key states, for one device key,
//!   its certificate exactly as recorded, when the hub recorded it, and
//!   its revocation with the hub's receipt time R, if any.
//! - [`RootKeyStatement`]: the hub directory key states an account's root
//!   key. A verifier pins it on first use in [`RootKeyPins`]. It follows a
//!   later statement to another key only through the root key changes that
//!   lead there, and keeps them as a [`RootKeyChain`].
//! - [`ProviderEntry`]: the hub directory key states a storage provider's
//!   identity key and addresses.
//!
//! A verifier keeps its keyring, its pins and the device revocations it
//! authenticated in a [`DirectoryState`]. A viewer verifies a post with
//! [`DirectoryState::verify_published_post`], which verifies the signed
//! answers and resolves the standing of every signer at the same time as
//! the post.
//!
//! ```
//! use ws_crypto::{SignatureAlgorithm, SigningKey};
//! use ws_protocol::{AccountId, KeyId, UnixTime};
//! use ws_protocol::directory::{
//!     DirectoryState, HubKeyCertificate, HubKeyRole, HubKeyState, HubKeyring, KeyStanding,
//!     RootKeyPins, RootKeyStatement, SignedRootKeyStatement,
//! };
//! use ws_protocol::identity::DeviceCertificate;
//!
//! let hub_root = SigningKey::generate(SignatureAlgorithm::MlDsa87)?;
//! let directory_key = SigningKey::generate(SignatureAlgorithm::MlDsa65)?;
//! let account_root = SigningKey::generate(SignatureAlgorithm::MlDsa87)?;
//! let device = SigningKey::generate(SignatureAlgorithm::MlDsa65)?;
//! let account = AccountId::from_bytes([1; 16]);
//! let now = UnixTime::from_secs(1_800_000_000);
//!
//! // Offline, the hub root key certifies the directory key for 90 days.
//! let certificate = HubKeyCertificate::new(
//!     HubKeyRole::Directory,
//!     directory_key.verifying_key(),
//!     now,
//!     now.saturating_add(90 * 86_400),
//!     HubKeyState::Active,
//! )?
//! .sign(&hub_root)?;
//!
//! // The hub answers for the account's root key and for a device key.
//! let root_statement = RootKeyStatement::new(account, account_root.verifying_key(), now, now)?
//!     .sign(&directory_key)?;
//! let device_certificate =
//!     DeviceCertificate::new(account, device.verifying_key(), now)?.sign(&account_root)?;
//! let standing = KeyStanding::new(account, now, now, device_certificate, None)?
//!     .sign(&directory_key)?;
//!
//! // A viewer that ships with the hub root key verifies all of it. It
//! // stores the certificate, the pin and the revocation evidence durably.
//! let mut keyring = HubKeyring::new(hub_root.verifying_key())?;
//! keyring.add(certificate.as_bytes(), now)?;
//! let mut state = DirectoryState::new(keyring, RootKeyPins::new());
//! let statement = SignedRootKeyStatement::from_bytes(root_statement.as_bytes())?;
//! state.pin(&account, &statement, &[], now)?;
//!
//! // The standing of the device key at this time. Post verification
//! // resolves it again at its own time.
//! let resolved = state.resolve([standing.as_bytes()], now)?;
//! assert!(resolved.device_key(&KeyId::of(device.verifying_key())).is_some());
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # What callers must still do
//!
//! - Ship the hub root key with the build and pass it to
//!   [`HubKeyring::new`].
//! - Keep state. Store every hub key certificate added to the keyring,
//!   every root key pinned with its changes, the clock floor of
//!   [`DirectoryState::clock_floor`] and the revocation evidence of
//!   [`DirectoryState::revocation_evidence`], durably, and load them
//!   again after a restart.
//! - Fetch new hub key certificates at least once per freshness bound, and
//!   fresh answers for each key before the old ones pass the bound.
//! - On the account's own devices, compare the hub's root key statement
//!   for the account with the root key they know, and warn the user on a
//!   mismatch (section 8.3 of the specification).
//! - Pass the reading of a [`TimeFloor`](crate::TimeFloor) as every
//!   `now`, and never lower that floor. A viewer verifies a post with one
//!   reading of it, never with its storage time floor. A [`DirectoryState`] refuses a
//!   `now` below the latest one it was given.

mod answers;
mod hub_key;
mod provider;
mod root_key;
mod standing;
mod state;

pub(crate) use hub_key::read_working_key;
pub use hub_key::{
    GrantKeyCutoffs, HUB_KEY_CERTIFICATE_VERSION, HUB_ROOT_KEY_ALGORITHM,
    HUB_WORKING_KEY_ALGORITHM, HubKeyCertificate, HubKeyRole, HubKeyStanding, HubKeyState,
    HubKeyring, SignedHubKeyCertificate, VerifiedHubKeyCertificate,
};
pub use provider::{
    PROVIDER_ENTRY_VERSION, ProviderEntry, SignedProviderEntry, VerifiedProviderEntry,
};
pub use root_key::{
    ROOT_KEY_STATEMENT_VERSION, RootKeyChain, RootKeyPins, RootKeyStatement, RootKeyStep,
    SignedRootKeyStatement, VerifiedRootKeyStatement,
};
pub use standing::{
    KEY_STANDING_VERSION, KeyStanding, Revocation, SignedKeyStanding, VerifiedKeyStanding,
    VerifiedRevocation,
};
pub use state::{DirectoryState, ResolvedDirectory};

use crate::{Error, UnixTime, limits::MAX_CLOCK_SKEW_SECS, limits::MAX_DIRECTORY_ANSWER_AGE_SECS};

/// The freshness deadline of an answer: `answered_at` plus the freshness
/// bound plus the clock skew, saturated at the largest `u64` (section 1
/// of the specification). The answer counts only before it.
pub(crate) fn fresh_until(answered_at: UnixTime) -> UnixTime {
    answered_at.saturating_add(MAX_DIRECTORY_ANSWER_AGE_SECS + MAX_CLOCK_SKEW_SECS)
}

/// Rejects with [`Error::Expired`] once `now` is at or after the
/// freshness deadline of an answer with `answered_at`.
pub(crate) fn check_fresh(answered_at: UnixTime, now: UnixTime) -> Result<(), Error> {
    if now >= fresh_until(answered_at) {
        Err(Error::Expired)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAX: u64 = u64::MAX;
    const BOUND: u64 = MAX_DIRECTORY_ANSWER_AGE_SECS + MAX_CLOCK_SKEW_SECS;

    fn t(secs: u64) -> UnixTime {
        UnixTime::from_secs(secs)
    }

    #[test]
    fn the_freshness_deadline_saturates_at_the_largest_u64() {
        assert_eq!(fresh_until(t(MAX - BOUND - 1)), t(MAX - 1));
        assert_eq!(fresh_until(t(MAX - BOUND)), t(MAX));
        assert_eq!(fresh_until(t(MAX - 1)), t(MAX));
        assert_eq!(fresh_until(t(MAX)), t(MAX));
        // A deadline at the largest u64: the answer counts before it and
        // has expired at it, although the exact sum lies beyond.
        assert_eq!(check_fresh(t(MAX - 1), t(MAX - 1)), Ok(()));
        assert_eq!(check_fresh(t(MAX - 1), t(MAX)), Err(Error::Expired));
        assert_eq!(check_fresh(t(MAX), t(MAX)), Err(Error::Expired));
        assert_eq!(check_fresh(t(MAX - BOUND - 1), t(MAX - 2)), Ok(()));
        assert_eq!(
            check_fresh(t(MAX - BOUND - 1), t(MAX - 1)),
            Err(Error::Expired)
        );
    }
}
