//! The keys of an organisation on a device of one of its members, and how
//! they pass to another device (identity section 20).

use core::fmt;

use ws_crypto::{DecapsulationKey, KEM_SEED_LEN, SigningKey, VerifyingKey, derive_key};
use ws_protocol::identity::{
    DEVICE_KEY_ALGORITHM, KeyShare, RECEIVING_KEY_ALGORITHM, ROOT_KEY_ALGORITHM, ReceivingKey,
    SignedReceivingKey,
};
use ws_protocol::post::KeyStatus;
use ws_protocol::{AccountId, KeyId, UnixTime};
use zeroize::Zeroizing;

use crate::encoding::{self, hex};
use crate::error::{ErrorCode, Result};
use crate::{RootKey, Session, ViewerState};

/// The context string of the seed of a device's receiving key.
const RECEIVING_KEY: &str = "whitespace/identity/v1/receiving-key";

/// The receiving key of the device whose device key is `key` (identity
/// section 20.3). Another derivation would lock every device out of the
/// shares it has, so this one never changes.
fn decapsulation_key(key: &SigningKey) -> DecapsulationKey {
    let mut seed = Zeroizing::new([0u8; KEM_SEED_LEN]);
    let (halves, _) = seed.as_chunks_mut();
    for (half, number) in halves.iter_mut().zip(0u8..) {
        *half = *derive_key(RECEIVING_KEY, &[key.export_seed(), &[number]]).export_bytes();
    }
    DecapsulationKey::from_random_seed(RECEIVING_KEY_ALGORITHM, &seed)
}

/// The root key or the voice key of an organisation (identity section
/// 20.1).
///
/// These are the only keys that can go to another device, and this handle
/// itself gives them out only as a key share, sealed to one device. A
/// [`RootKey`] or a [`Session`] has no such method, so a person's own keys
/// cannot be shared by mistake. But [`root_key`](Self::root_key) and
/// [`session`](Self::session) return ordinary handles, which export the
/// organisation's key like any other. An app must neither store nor show
/// what they export.
#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct OrganisationKey {
    organisation: AccountId,
    key: SigningKey,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl OrganisationKey {
    /// A new root key for `organisation`.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for an account that is not
    /// 16 bytes, and [`Randomness`](ErrorCode::Randomness).
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn generate_root(organisation: &[u8]) -> Result<Self> {
        Ok(Self {
            organisation: encoding::account(organisation)?,
            key: SigningKey::generate(ROOT_KEY_ALGORITHM)?,
        })
    }

    /// A new voice key for `organisation`.
    ///
    /// # Errors
    ///
    /// As [`generate_root`](Self::generate_root).
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn generate_voice(organisation: &[u8]) -> Result<Self> {
        Ok(Self {
            organisation: encoding::account(organisation)?,
            key: SigningKey::generate(DEVICE_KEY_ALGORITHM)?,
        })
    }

    /// The encoded verifying key, which [`Session::open_share`] asks for.
    pub fn verifying_key(&self) -> Vec<u8> {
        self.key.verifying_key().as_bytes().to_vec()
    }

    /// The key id, 32 bytes.
    pub fn key_id(&self) -> Vec<u8> {
        KeyId::of(self.key.verifying_key()).as_bytes().to_vec()
    }

    /// The root key, to certify and revoke voice keys. It is an ordinary
    /// handle: an app must neither store nor show its stored form or its
    /// phrase.
    ///
    /// # Errors
    ///
    /// [`WrongKeyKind`](ErrorCode::WrongKeyKind) for a voice key.
    pub fn root_key(&self) -> Result<RootKey> {
        Ok(RootKey::new(self.copy(ROOT_KEY_ALGORITHM)?))
    }

    /// A session that acts for the organisation with its voice key, on the
    /// hub of `device`. It is an ordinary handle: an app must not store its
    /// stored form.
    ///
    /// # Errors
    ///
    /// [`WrongKeyKind`](ErrorCode::WrongKeyKind) for a root key.
    pub fn session(&self, device: &Session) -> Result<Session> {
        let key = self.copy(DEVICE_KEY_ALGORITHM)?;
        Ok(Session::new(self.organisation, device.hub(), key))
    }

    /// The key as a share that only the device of `device` opens: the one form
    /// in which an app may store it. The hub takes the same bytes as the
    /// share of this device.
    ///
    /// # Errors
    ///
    /// [`SignedOut`](ErrorCode::SignedOut) after a sign-out, and
    /// [`SigningFailed`](ErrorCode::SigningFailed) if the random source
    /// fails.
    pub fn share_with_self(&self, device: &Session) -> Result<Vec<u8>> {
        let recipient = device.with_key(|key| Ok(decapsulation_key(key)))?;
        let share = KeyShare::seal(self.organisation, &self.key, recipient.encapsulation_key())?;
        Ok(share.as_bytes().to_vec())
    }

    /// The key as a share for one device of `account`: the device of
    /// `standing`, a fresh key standing answer of the directory, with its
    /// `receiving_key` envelope (identity section 20.4).
    ///
    /// This checks that the root key that `viewer` pinned for the account
    /// certified the device, that nothing revoked it, and that the device
    /// signed the receiving key. Whose account it is, a person must have
    /// confirmed before.
    ///
    /// # Errors
    ///
    /// The errors of a standing answer,
    /// [`WrongAccount`](ErrorCode::WrongAccount) for one about another
    /// account, those of a receiving key,
    /// [`WrongSigner`](ErrorCode::WrongSigner) for one that another device
    /// signed or for a device that is revoked, and
    /// [`SigningFailed`](ErrorCode::SigningFailed) if the random source
    /// fails.
    pub fn share_with(
        &self,
        viewer: &ViewerState,
        account: &[u8],
        standing: &[u8],
        receiving_key: &[u8],
        system_time: u64,
    ) -> Result<Vec<u8>> {
        let account = encoding::account(account)?;
        let (device_key, now) = viewer.active_device_key(&account, standing, system_time)?;
        let recipient = SignedReceivingKey::from_bytes(receiving_key)?.verify(
            &device_key,
            &account,
            KeyStatus::Active,
            now,
        )?;
        let share = KeyShare::seal(self.organisation, &self.key, recipient.contents().key())?;
        Ok(share.as_bytes().to_vec())
    }
}

// Not for bindings: UniFFI exports every method of a block it is on.
impl OrganisationKey {
    fn copy(&self, algorithm: ws_crypto::SignatureAlgorithm) -> Result<SigningKey> {
        if self.key.algorithm() != algorithm {
            return Err(ErrorCode::WrongKeyKind.into());
        }
        Ok(SigningKey::from_random_seed(
            algorithm,
            self.key.export_seed(),
        ))
    }
}

impl fmt::Debug for OrganisationKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OrganisationKey")
            .field("organisation", &hex(self.organisation.as_bytes()))
            .field("key_id", &hex(&self.key_id()))
            .finish_non_exhaustive()
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Session {
    /// The receiving key of this device (identity section 20.3), signed by
    /// its device key: the envelope for `PUT /identity/receiving-key`. The
    /// key is the same on every call, because it comes from the device key,
    /// and its private half never leaves this crate.
    ///
    /// # Errors
    ///
    /// [`SignedOut`](ErrorCode::SignedOut) after a sign-out, and
    /// [`SigningFailed`](ErrorCode::SigningFailed).
    pub fn receiving_key(&self, issued_at: u64) -> Result<Vec<u8>> {
        let account = encoding::account(&self.account())?;
        self.with_key(|key| {
            let recipient = decapsulation_key(key);
            let issued_at = UnixTime::from_secs(issued_at);
            let statement = ReceivingKey::new(account, recipient.encapsulation_key(), issued_at)?;
            Ok(statement.sign(key)?.as_bytes().to_vec())
        })
    }

    /// Opens a share of a key of `organisation` that is sealed to this
    /// device. `expected` is the encoded key the device trusts already: the
    /// root key it pinned for the organisation, or a voice key that this root
    /// key certified (identity section 20.4).
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for an account or a key that
    /// does not decode, [`SignedOut`](ErrorCode::SignedOut) after a sign-out,
    /// the parse errors of a share,
    /// [`WrongAccount`](ErrorCode::WrongAccount) for another organisation,
    /// [`WrongSigner`](ErrorCode::WrongSigner) for another key than
    /// `expected`, and [`BadSignature`](ErrorCode::BadSignature) for a share
    /// that is sealed to another device or was changed.
    pub fn open_share(
        &self,
        organisation: &[u8],
        expected: &[u8],
        share: &[u8],
    ) -> Result<OrganisationKey> {
        let organisation = encoding::account(organisation)?;
        let expected = VerifyingKey::from_bytes(expected).map_err(|_| ErrorCode::InvalidInput)?;
        let share = KeyShare::from_bytes(share)?;
        let recipient = self.with_key(|key| Ok(decapsulation_key(key)))?;
        let key = share.open(&organisation, &expected, &recipient)?;
        Ok(OrganisationKey { organisation, key })
    }
}

#[cfg(test)]
mod tests {
    use ws_crypto::ContentHash;

    use super::*;

    #[test]
    fn the_receiving_key_of_a_device_key_stays_the_same() {
        let device = SigningKey::from_random_seed(DEVICE_KEY_ALGORITHM, &[7; 32]);
        let key = decapsulation_key(&device);
        assert_eq!(
            hex(ContentHash::of(key.encapsulation_key().as_bytes()).as_bytes()),
            "dceb45173d75993a2f644e8ba8a1e3279eb65f69b860db80428975ab4b919aea"
        );
    }
}
