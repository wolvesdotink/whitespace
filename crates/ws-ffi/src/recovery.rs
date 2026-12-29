//! The way back by mail (identity section 23): what the root key says of the
//! account's address, a new root key that takes over, and what others do when
//! they meet one (directory section 8.8).

use core::fmt;
use std::sync::Arc;

use ws_crypto::random_bytes;
use ws_protocol::directory::{RootKeyStep, SignedRootKeyStatement};
use ws_protocol::identity::{
    self, Audience, RECOVERY_SALT_LEN, ROOT_KEY_ALGORITHM, RecoveryAddress, RootKeyRecovery,
    SignedRecoveryConsent, recovery_address_hash,
};
use ws_protocol::{AccountId, KeyId, StructureType, UnixTime};
use zeroize::Zeroizing;

use crate::encoding::{self, hex};
use crate::error::{ErrorCode, Result};
use crate::root::{change_fields, step_before};
use crate::{RootKey, ViewerState};

/// What the root key of an account says of its mail address, verified, or
/// that it said nothing yet.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct RecoveryConsent {
    account: AccountId,
    audience: Audience,
    /// The envelope, the key id of the root key that signed it, and what it
    /// says.
    signed: Option<(Vec<u8>, KeyId, identity::RecoveryConsent)>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl RecoveryConsent {
    /// Of an account that never signed one, on the hub whose root key is
    /// `hub_root_key`.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) and
    /// [`UnsupportedAlgorithm`](ErrorCode::UnsupportedAlgorithm).
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn none(account: &[u8], hub_root_key: &[u8]) -> Result<Self> {
        Ok(Self {
            account: encoding::account(account)?,
            audience: encoding::hub_audience(hub_root_key)?,
            signed: None,
        })
    }

    /// Whether the account has an address.
    pub fn has_address(&self) -> bool {
        self.hash().is_some()
    }

    /// Whether somebody who reads the mail of the address may give the
    /// account a new root key.
    pub fn way_back(&self) -> bool {
        matches!(self.address(), RecoveryAddress::WayBack(_))
    }

    /// Whether it is about `address`, which the hub gave out with `salt`. If
    /// not, the hub shows another address than the person signed for.
    pub fn is_for(&self, address: &str, salt: &[u8]) -> bool {
        encoding::array(salt)
            .ok()
            .map(Zeroizing::new)
            .and_then(|salt| recovery_address_hash(&salt, address).ok())
            .is_some_and(|hash| self.hash() == Some(hash))
    }

    /// The envelope, to keep as the newest that this device has seen.
    pub fn envelope(&self) -> Option<Vec<u8>> {
        self.signed.as_ref().map(|(envelope, ..)| envelope.clone())
    }
}

// Not for bindings: UniFFI exports every method of a block it is on.
impl RecoveryConsent {
    fn address(&self) -> RecoveryAddress {
        let said = self.signed.as_ref();
        said.map_or(RecoveryAddress::None, |(.., consent)| *consent.address())
    }

    fn hash(&self) -> Option<ws_crypto::ContentHash> {
        match self.address() {
            RecoveryAddress::None => None,
            RecoveryAddress::NoticesOnly(hash) | RecoveryAddress::WayBack(hash) => Some(hash),
        }
    }
}

/// A new consent.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct NewRecoveryConsent {
    /// The envelope.
    pub envelope: Vec<u8>,
    /// The salt in the hash of the address, for the hub and for nobody else.
    /// `None` without an address.
    pub salt: Option<Vec<u8>>,
}

impl fmt::Debug for NewRecoveryConsent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // With the salt somebody can try addresses against the envelope.
        f.debug_struct("NewRecoveryConsent").finish_non_exhaustive()
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl RootKey {
    /// Signs which address the account has, after `before`: `address` as the
    /// person typed it, or `None` for no address, and with `way_back` that
    /// somebody who reads its mail may give the account a new root key. Each
    /// call makes a new salt.
    ///
    /// A new root key signs one too, with the consent of the old one as
    /// `before`. `signed_at` is the device's clock.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for a way back without an
    /// address, [`Malformed`](ErrorCode::Malformed) for an empty address,
    /// [`OverLimit`](ErrorCode::OverLimit) for one that is too long,
    /// [`Randomness`](ErrorCode::Randomness), and the signing errors.
    pub fn sign_recovery_consent(
        &self,
        before: &RecoveryConsent,
        address: Option<String>,
        way_back: bool,
        signed_at: u64,
    ) -> Result<NewRecoveryConsent> {
        let own = KeyId::of(self.signing_key().verifying_key());
        let last = before.signed.as_ref().filter(|(_, by, _)| *by == own);
        let number = match last {
            Some((.., last)) => last.number().checked_add(1).ok_or(ErrorCode::OverLimit)?,
            None => 1,
        };
        let (said, salt) = match address.map(Zeroizing::new) {
            None if way_back => return Err(ErrorCode::InvalidInput.into()),
            None => (RecoveryAddress::None, None),
            Some(address) => {
                let salt: Zeroizing<[u8; RECOVERY_SALT_LEN]> = Zeroizing::new(random_bytes()?);
                let hash = recovery_address_hash(&salt, &address)?;
                let said = if way_back {
                    RecoveryAddress::WayBack(hash)
                } else {
                    RecoveryAddress::NoticesOnly(hash)
                };
                (said, Some(salt.to_vec()))
            }
        };
        let signed_at = UnixTime::from_secs(signed_at);
        let (account, audience) = (before.account, before.audience);
        let consent = identity::RecoveryConsent::new(audience, account, number, said, signed_at)?;
        let envelope = consent.sign(self.signing_key())?.as_bytes().to_vec();
        Ok(NewRecoveryConsent { envelope, salt })
    }

    /// Signs that this root key, a new one, takes over the account of a person
    /// who lost `old_root_key` and every device (identity section 23.2).
    /// Returns the envelope.
    ///
    /// `consent` is the last one of the old root key, as the hub gave it out,
    /// and `end` holds the key ids of all devices that no earlier change ended,
    /// so that what they signed stays valid. The other parameters are those of
    /// [`change`](Self::change).
    ///
    /// # Errors
    ///
    /// Those of [`replace_lost`](Self::replace_lost), and those of identity
    /// section 23.1 for a consent that does not allow the way back for this
    /// account.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "bindings pass lists of byte strings by value"
    )]
    #[expect(clippy::too_many_arguments, reason = "the fields of a recovery")]
    pub fn recover(
        &self,
        account: &[u8],
        hub_root_key: &[u8],
        old_root_key: &[u8],
        previous_change: Option<Vec<u8>>,
        end: Vec<Vec<u8>>,
        consent: &[u8],
        signed_at: u64,
    ) -> Result<Vec<u8>> {
        let old = encoding::verifying_key(old_root_key, ROOT_KEY_ALGORITHM)?;
        // No person has a replacement.
        let steps = [StructureType::RootKeyChange, StructureType::RootKeyRecovery];
        let previous = step_before(previous_change.as_deref(), &steps)?;
        let fields = change_fields(account, hub_root_key, previous, &[], &end, signed_at)?;
        let (account, audience, at) = (fields.account, fields.audience, fields.signed_at);
        let consent = SignedRecoveryConsent::from_bytes(consent)?;
        let signed = RootKeyRecovery::sign(fields, &old, consent, self.signing_key())?;
        // Finds a consent that does not fit before the hub does.
        signed.verify(&account, &audience, at)?;
        Ok(signed.as_bytes().to_vec())
    }
}

/// The way back of a person that this device has not taken yet: a new root key
/// that the holder of the one before did not sign. Nobody can prove that it is
/// the same person.
#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Recovery {
    account: AccountId,
    statement: SignedRootKeyStatement,
    changes: Vec<Vec<u8>>,
    root_key: ws_crypto::VerifyingKey,
    recovered_at: UnixTime,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Recovery {
    /// The encoded root key that took over.
    pub fn root_key(&self) -> Vec<u8> {
        self.root_key.as_bytes().to_vec()
    }

    /// When it took over. Whoever made it wrote this, so it can lie before
    /// the real time.
    pub fn recovered_at(&self) -> u64 {
        self.recovered_at.as_secs()
    }
}

impl fmt::Debug for Recovery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Recovery")
            .field("root_key", &hex(KeyId::of(&self.root_key).as_bytes()))
            .finish_non_exhaustive()
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ViewerState {
    /// The way back of `account` in what the hub served, for which
    /// [`pin_root_key`](Self::pin_root_key) answers
    /// [`RootKeyRecovered`](ErrorCode::RootKeyRecovered). `None` if that call
    /// needs nobody told. Pins nothing.
    ///
    /// # Errors
    ///
    /// Those of [`pin_root_key`](Self::pin_root_key), but for a recovery.
    pub fn recovery(
        &self,
        account: &[u8],
        envelope: &[u8],
        changes: Vec<Vec<u8>>,
        system_time: u64,
    ) -> Result<Option<Arc<Recovery>>> {
        let account = encoding::account(account)?;
        let statement = SignedRootKeyStatement::from_bytes(envelope)?;
        let found = self.with_state(system_time, |state, now| {
            let served: Vec<&[u8]> = changes.iter().map(Vec::as_slice).collect();
            let (pins, keyring) = (state.pins(), state.keyring());
            Ok(pins.recovery(&account, &statement, &served, keyring, now)?)
        })?;
        Ok(found.map(|(root_key, recovered_at)| {
            Arc::new(Recovery {
                account,
                statement,
                changes,
                root_key,
                recovered_at,
            })
        }))
    }

    /// Pins the root key of `recovery`. Only after the person was told of it,
    /// and in a conversation only after they said yes (directory section 8.8).
    /// Returns when the hub signed the statement.
    ///
    /// # Errors
    ///
    /// Those of [`pin_root_key`](Self::pin_root_key): the pin can have changed
    /// since [`recovery`](Self::recovery), and the statement can be too old.
    pub fn take_recovery(&self, recovery: &Recovery, system_time: u64) -> Result<u64> {
        let Recovery {
            account,
            statement,
            changes,
            root_key,
            ..
        } = recovery;
        let changes: Vec<&[u8]> = changes.iter().map(Vec::as_slice).collect();
        self.with_state(system_time, |state, now| {
            let taken = state.pin_recovered(account, statement, &changes, now, root_key)?;
            Ok(taken.contents().answered_at().as_secs())
        })
    }

    /// When the last way back in the pin of `account` was signed, or `None` if
    /// it has none. Whoever made it chose the time, so it can lie before the
    /// real one: the 90 days of the mark count from the later of it and of when
    /// this device took the pin, if the caller keeps that (directory section
    /// 8.8).
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for an account that is not
    /// 16 bytes.
    pub fn recovered_at(&self, account: &[u8]) -> Result<Option<u64>> {
        self.last_step(account, RootKeyStep::is_recovery)
    }

    /// Verifies what the root key pinned for `account` says of its address.
    /// `newest` is the envelope of the newest consent that this device has
    /// seen: an older one of the same root key never takes its place. One of
    /// an earlier root key does not count.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for an account that is not
    /// 16 bytes or has no pin, the errors of identity section 23.1, and
    /// [`BrokenChain`](ErrorCode::BrokenChain) for one that is older than
    /// `newest`.
    pub fn verify_recovery_consent(
        &self,
        account: &[u8],
        envelope: &[u8],
        newest: Option<Vec<u8>>,
        system_time: u64,
    ) -> Result<RecoveryConsent> {
        let account = encoding::account(account)?;
        let (root_key, now) = self.pinned(&account, system_time);
        let root_key = root_key.ok_or(ErrorCode::InvalidInput)?;
        let audience = self.audience();
        let signer = KeyId::of(&root_key);
        let newest = newest
            .map(|bytes| SignedRecoveryConsent::from_bytes(&bytes))
            .transpose()?
            .filter(|consent| consent.signer_key_id() == signer)
            .map(|consent| consent.verify(&root_key, &account, &audience, None, now))
            .transpose()?;
        let consent = SignedRecoveryConsent::from_bytes(envelope)?.verify(
            &root_key,
            &account,
            &audience,
            newest.as_ref(),
            now,
        )?;
        Ok(RecoveryConsent {
            account,
            audience,
            signed: Some((envelope.to_vec(), signer, consent.contents().clone())),
        })
    }
}
