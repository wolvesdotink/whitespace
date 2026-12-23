//! The account root key.

use core::fmt;

use ws_crypto::SigningKey;
use ws_protocol::identity::{
    AccountDeletion, DeviceCertificate, DeviceRevocation, ROOT_KEY_ALGORITHM,
};
use ws_protocol::{KeyId, UnixTime};
use zeroize::Zeroizing;

use crate::encoding::{self, base64url, hex};
use crate::error::Result;
use crate::phrase::{self, PhraseFault};
use crate::stored::{self, Kind};
use crate::{SignedStatement, identity_device_key};

/// An account's root key: ML-DSA-87 (identity section 6).
///
/// The root key is the account. It signs device certificates, device
/// revocations and the deletion of the account, and nothing else: it has
/// no method that signs a request,
/// a post or a sign-out, so it cannot be used for one by mistake.
///
/// The secret stays inside this handle. Two methods give it out:
/// [`export_for_device_storage`](Self::export_for_device_storage), in the
/// stored form of this crate, for the platform's protected storage, and
/// [`phrase`](Self::phrase), for the person to write down. A device
/// stores it only until the person confirmed the phrase (identity section
/// 6.2); the package README says what each platform can protect.
#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct RootKey {
    key: SigningKey,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl RootKey {
    /// Generates a new root key from the platform's secure random source.
    ///
    /// # Errors
    ///
    /// [`Randomness`](crate::ErrorCode::Randomness) if the source fails.
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn generate() -> Result<Self> {
        Ok(Self {
            key: SigningKey::generate(ROOT_KEY_ALGORITHM)?,
        })
    }
}

// Outside the UniFFI interface: on a phone the stored form leaves Rust only
// sealed (crates/ws-native).
impl RootKey {
    /// Loads a root key from the bytes that
    /// [`export_for_device_storage`](Self::export_for_device_storage)
    /// returned.
    ///
    /// # Errors
    ///
    /// [`WrongKeyKind`](crate::ErrorCode::WrongKeyKind) for the stored form
    /// of a session, and [`StateCorrupt`](crate::ErrorCode::StateCorrupt)
    /// for anything else that is not the stored form of a root key.
    pub fn restore(stored: &[u8]) -> Result<Self> {
        let (_, seed) = stored::read(Kind::Root, stored)?;
        Ok(Self {
            key: SigningKey::from_random_seed(ROOT_KEY_ALGORITHM, &seed),
        })
    }

    /// The root key of a recovery phrase (identity section 6.1), as
    /// [`phrase`](Self::phrase) wrote it or as a person typed it: in any
    /// case, with any white space between the words.
    ///
    /// Any phrase that BIP-39 made from 32 bytes gives a root key, so a
    /// caller checks that it is the account's before it certifies anything
    /// (identity section 6.3).
    ///
    /// # Errors
    ///
    /// The [`PhraseFault`]. A wrong word comes before a wrong count, and
    /// that before a wrong checksum.
    pub fn from_phrase(phrase: &str) -> core::result::Result<Self, PhraseFault> {
        let seed = phrase::read(phrase)?;
        Ok(Self {
            key: SigningKey::from_random_seed(ROOT_KEY_ALGORITHM, &seed),
        })
    }

    /// The recovery phrase of this key (identity section 6.1): 24 lowercase
    /// words with one space between them, to show to the account holder and
    /// nobody else. Anyone who holds these words holds the account.
    pub fn phrase(&self) -> Zeroizing<String> {
        phrase::write(self.key.export_seed())
    }

    /// The secret key in the stored form of this crate, for the device's
    /// protected storage and nowhere else. Anyone who holds these bytes
    /// holds the account.
    ///
    /// The returned buffer is the caller's to wipe.
    pub fn export_for_device_storage(&self) -> Vec<u8> {
        stored::write(Kind::Root, &[], self.key.export_seed()).to_vec()
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl RootKey {
    /// The encoded ML-DSA-87 verifying key, tag byte `0x41` included.
    pub fn verifying_key(&self) -> Vec<u8> {
        self.key.verifying_key().as_bytes().to_vec()
    }

    /// The key id of the root key, 32 bytes.
    pub fn key_id(&self) -> Vec<u8> {
        KeyId::of(self.key.verifying_key()).as_bytes().to_vec()
    }

    /// The JSON body of `POST /identity/reservations`, the first step of
    /// creating an account: `{"root_key":"<base64url>"}`. The route is not
    /// signed.
    pub fn reservation_body(&self) -> String {
        format!(
            "{{\"root_key\":\"{}\"}}",
            base64url(self.key.verifying_key().as_bytes())
        )
    }

    /// Signs a device certificate (identity section 8): this root key
    /// states that `device_key`, an encoded ML-DSA-65 verifying key, acts
    /// for `account`. Returns the envelope.
    ///
    /// `issued_at` is the device's clock, in seconds since the Unix epoch.
    /// The hub refuses a certificate dated more than 300 seconds after its
    /// own clock.
    ///
    /// The new device sends the certificate in a request it signs with the
    /// certified key: see
    /// [`Session::create_account_body`](crate::Session::create_account_body)
    /// and [`Session::add_device_body`](crate::Session::add_device_body).
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](crate::ErrorCode::InvalidInput) for an account
    /// that is not 16 bytes or a key that does not decode,
    /// [`UnsupportedAlgorithm`](crate::ErrorCode::UnsupportedAlgorithm) for
    /// a key that is not ML-DSA-65, and the signing errors.
    pub fn certify_device(
        &self,
        account: &[u8],
        device_key: &[u8],
        issued_at: u64,
    ) -> Result<Vec<u8>> {
        let account = encoding::account(account)?;
        let device_key = identity_device_key(device_key)?;
        let signed = DeviceCertificate::new(account, &device_key, UnixTime::from_secs(issued_at))?
            .sign(&self.key)?;
        Ok(signed.as_bytes().to_vec())
    }

    /// Signs a device revocation (identity section 9.1): this root key
    /// revokes the device key with key id `device_key_id` of `account`.
    /// Returns the envelope and the JSON body of `POST
    /// /identity/accounts/{account}/revocations`, which is not signed.
    ///
    /// `signed_at` is the device's clock. The revocation takes effect when
    /// the hub records it, not at `signed_at` (identity section 9.4).
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](crate::ErrorCode::InvalidInput) for an account
    /// that is not 16 bytes or a key id that is not 32 bytes, and the
    /// signing errors.
    pub fn revoke_device(
        &self,
        account: &[u8],
        device_key_id: &[u8],
        signed_at: u64,
    ) -> Result<SignedStatement> {
        let account = encoding::account(account)?;
        let key_id = encoding::key_id(device_key_id)?;
        let signed = DeviceRevocation::new(account, key_id, UnixTime::from_secs(signed_at))
            .sign(&self.key)?;
        let envelope = signed.as_bytes().to_vec();
        let body = format!("{{\"revocation\":\"{}\"}}", base64url(&envelope));
        Ok(SignedStatement { envelope, body })
    }

    /// Signs an account deletion (identity section 9.5): this root key asks
    /// the hub whose root key is `hub_root_key` to delete `account`.
    /// Returns the envelope and the JSON body of `POST
    /// /identity/accounts/{account}/deletion`, which is not signed.
    ///
    /// `signed_at` is the device's clock. The hub accepts the deletion only
    /// while its clock is within 300 seconds of `signed_at`, so a retry
    /// signs again. A deletion names its hub, so it cannot delete the
    /// account at another hub that knows the same root key.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](crate::ErrorCode::InvalidInput) for an account
    /// that is not 16 bytes or a hub root key that does not decode,
    /// [`UnsupportedAlgorithm`](crate::ErrorCode::UnsupportedAlgorithm) for
    /// a hub root key that is not ML-DSA-87, and the signing errors.
    pub fn delete_account(
        &self,
        account: &[u8],
        hub_root_key: &[u8],
        signed_at: u64,
    ) -> Result<SignedStatement> {
        let account = encoding::account(account)?;
        let audience = encoding::hub_audience(hub_root_key)?;
        let signed = AccountDeletion::new(account, audience, UnixTime::from_secs(signed_at))
            .sign(&self.key)?;
        let envelope = signed.as_bytes().to_vec();
        let body = format!("{{\"deletion\":\"{}\"}}", base64url(&envelope));
        Ok(SignedStatement { envelope, body })
    }
}

impl fmt::Debug for RootKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RootKey")
            .field("key_id", &hex(&self.key_id()))
            .finish_non_exhaustive()
    }
}
