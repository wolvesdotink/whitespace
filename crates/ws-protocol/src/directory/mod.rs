//! Formats of the Whitespace key directory: which keys the hub uses,
//! which device keys act for which account, which root key an account
//! has, and where a storage provider is.
//!
//! This module is the reference implementation of
//! `docs/protocol/directory.md`. Every answer is signed, so no verifier
//! depends on TLS for it:
//!
//! - [`HubKeyCertificate`]: the hub root key, which ships with the app and
//!   with the storage node, certifies a hub working key: the grant key,
//!   the media key or the directory key. A verifier merges every
//!   certificate it verifies into a [`HubKeyring`].
//! - [`KeyStanding`]: the hub directory key states, for one device key,
//!   its certificate exactly as recorded, when the hub recorded it, and
//!   its revocation with the hub's receipt time R, if any.
//! - [`RootKeyStatement`]: the hub directory key states an account's root
//!   key. A verifier pins it on first use in [`RootKeyPins`] and refuses a
//!   later statement that names another key.
//! - [`ProviderEntry`]: the hub directory key states a storage provider's
//!   identity key and addresses.
//!
//! [`directory_answers`] turns the verified answers into the
//! [`DirectoryAnswers`](crate::post::DirectoryAnswers) that post
//! verification takes, and checks the freshness bound at the time it is
//! given.
//!
//! ```
//! use ws_crypto::{SignatureAlgorithm, SigningKey};
//! use ws_protocol::{AccountId, UnixTime};
//! use ws_protocol::directory::{
//!     HubKeyCertificate, HubKeyRole, HubKeyState, HubKeyring, KeyStanding, RootKeyPins,
//!     RootKeyStatement, SignedKeyStanding, SignedRootKeyStatement, directory_answers,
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
//! // A viewer that ships with the hub root key verifies all of it.
//! let mut keyring = HubKeyring::new(hub_root.verifying_key())?;
//! keyring.add(certificate.as_bytes(), now)?;
//! let mut pins = RootKeyPins::new();
//! let statement = SignedRootKeyStatement::from_bytes(root_statement.as_bytes())?
//!     .verify(&keyring, now)?;
//! pins.pin(&statement, now)?;
//! let standing = SignedKeyStanding::from_bytes(standing.as_bytes())?
//!     .verify(&keyring, &pins, now)?;
//!
//! // The answers for post verification, fresh at the time given.
//! let answers = directory_answers(&keyring, [&standing], now);
//! assert!(answers.device_key(&standing.device_key_id()).is_some());
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # What callers must still do
//!
//! - Ship the hub root key with the build and pass it to
//!   [`HubKeyring::new`].
//! - Keep state. Store every hub key certificate added to the keyring and
//!   every root key pinned, durably, and load them again after a restart.
//! - Fetch new hub key certificates at least once per freshness bound, and
//!   fresh answers for each key before the old ones pass the bound.
//! - On the account's own devices, compare the hub's root key statement
//!   for the account with the root key they know, and warn the user on a
//!   mismatch (section 8.3 of the specification).
//! - Pass a current time from a [`TimeFloor`](crate::TimeFloor).

mod answers;
mod hub_key;
mod provider;
mod root_key;
mod standing;

pub use answers::directory_answers;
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
    ROOT_KEY_STATEMENT_VERSION, RootKeyPins, RootKeyStatement, SignedRootKeyStatement,
    VerifiedRootKeyStatement,
};
pub use standing::{
    KEY_STANDING_VERSION, KeyStanding, Revocation, SignedKeyStanding, VerifiedKeyStanding,
    VerifiedRevocation,
};

use crate::{Error, UnixTime, limits::MAX_CLOCK_SKEW_SECS, limits::MAX_DIRECTORY_ANSWER_AGE_SECS};

/// Rejects with [`Error::Expired`] once `now` is at or after
/// `answered_at` plus the freshness bound plus the clock skew.
pub(crate) fn check_fresh(answered_at: UnixTime, now: UnixTime) -> Result<(), Error> {
    let end = answered_at.saturating_add(MAX_DIRECTORY_ANSWER_AGE_SECS + MAX_CLOCK_SKEW_SECS);
    if now >= end {
        Err(Error::Expired)
    } else {
        Ok(())
    }
}
