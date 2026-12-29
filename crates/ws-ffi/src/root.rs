//! The account root key.

use core::fmt;

use ws_crypto::{ContentHash, SigningKey};
use ws_protocol::identity::{
    AccountDeletion, DeviceCertificate, DeviceRevocation, DeviceState, ROOT_KEY_ALGORITHM,
    RootKeyChange, RootKeyChangeFields, RootKeyReplacement, SignedRootKeyChange,
};
use ws_protocol::{KeyId, StructureType, UnixTime};
use zeroize::Zeroizing;

use crate::encoding::{self, base64url, hex};
use crate::error::{ErrorCode, Result};
use crate::phrase::{self, PhraseFault};
use crate::stored::{self, Kind};
use crate::{SignedStatement, identity_device_key};

/// An account's root key: ML-DSA-87 (identity section 6).
///
/// The root key is the account. It signs device certificates, device
/// revocations, the change to another root key, the deletion of the account
/// and the key that its devices seal backups to, and nothing else: it has no method that signs a request, a post
/// or a sign-out, so it cannot be used for one by mistake.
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
    pub(crate) fn new(key: SigningKey) -> Self {
        Self { key }
    }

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

    pub(crate) fn signing_key(&self) -> &SigningKey {
        &self.key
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
    /// /identity/accounts/{account}/revocations`. Another device key signs it.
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

    /// Signs a root key change (identity section 9.6): this root key and
    /// `new_root_key` state to the hub whose root key is `hub_root_key` that
    /// `new_root_key` takes over `account`. Returns the envelope.
    ///
    /// `previous_change` is the envelope of the account's change before this
    /// one, or `None` for its first. `keep` holds the key ids of the devices
    /// that go on, at least one, and `end` those that end with the change
    /// but whose earlier posts stay valid. Nothing that a device in neither
    /// list signed verifies any more. This method checks no device: the
    /// caller fills the lists and verifies the kept ones as identity section
    /// 9.6 says. `signed_at` is the device's clock.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](crate::ErrorCode::InvalidInput) for an account
    /// that is not 16 bytes, a key id that is not 32 bytes or a hub root key
    /// that does not decode,
    /// [`UnsupportedAlgorithm`](crate::ErrorCode::UnsupportedAlgorithm) for
    /// a hub root key that is not ML-DSA-87, the envelope errors of
    /// `previous_change`,
    /// [`WrongStructureType`](crate::ErrorCode::WrongStructureType) if it
    /// is another statement,
    /// [`Malformed`](crate::ErrorCode::Malformed) if the two root keys are
    /// the same, a device is listed twice or none goes on,
    /// [`OverLimit`](crate::ErrorCode::OverLimit) for too many devices, and
    /// the signing errors.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "bindings pass lists of byte strings by value"
    )]
    #[expect(clippy::too_many_arguments, reason = "the fields of a change")]
    pub fn change(
        &self,
        account: &[u8],
        hub_root_key: &[u8],
        new_root_key: &RootKey,
        previous_change: Option<Vec<u8>>,
        keep: Vec<Vec<u8>>,
        end: Vec<Vec<u8>>,
        signed_at: u64,
    ) -> Result<Vec<u8>> {
        let previous = step_before(previous_change.as_deref(), &ANY_STEP)?;
        let fields = change_fields(account, hub_root_key, previous, &keep, &end, signed_at)?;
        let signed = RootKeyChange::sign(fields, &self.key, &new_root_key.key)?;
        Ok(signed.as_bytes().to_vec())
    }

    /// Signs a root key replacement (identity section 20.6): this root key
    /// states alone that it takes over the organisation `account`, whose
    /// root key `old_root_key` is lost. Returns the envelope. The other
    /// parameters are those of [`change`](Self::change), with the voice keys
    /// for devices.
    ///
    /// # Errors
    ///
    /// Those of [`change`](Self::change), which here takes no recovery as the
    /// change before, since no organisation has one, and
    /// [`InvalidInput`](crate::ErrorCode::InvalidInput) or
    /// [`UnsupportedAlgorithm`](crate::ErrorCode::UnsupportedAlgorithm) for
    /// an old root key that is not an ML-DSA-87 verifying key.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "bindings pass lists of byte strings by value"
    )]
    #[expect(clippy::too_many_arguments, reason = "the fields of a replacement")]
    pub fn replace_lost(
        &self,
        account: &[u8],
        hub_root_key: &[u8],
        old_root_key: &[u8],
        previous_change: Option<Vec<u8>>,
        keep: Vec<Vec<u8>>,
        end: Vec<Vec<u8>>,
        signed_at: u64,
    ) -> Result<Vec<u8>> {
        let old = encoding::verifying_key(old_root_key, ROOT_KEY_ALGORITHM)?;
        // No organisation has a recovery.
        let steps = [
            StructureType::RootKeyChange,
            StructureType::RootKeyReplacement,
        ];
        let previous = step_before(previous_change.as_deref(), &steps)?;
        let fields = change_fields(account, hub_root_key, previous, &keep, &end, signed_at)?;
        let signed = RootKeyReplacement::sign(fields, &old, &self.key)?;
        Ok(signed.as_bytes().to_vec())
    }

    /// Signs an account deletion (identity section 9.5): this root key asks
    /// the hub whose root key is `hub_root_key` to delete `account`.
    /// Returns the envelope and the JSON body of `POST
    /// /identity/accounts/{account}/deletion`. A device key signs it.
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

/// What leads from one root key of an account to the next.
const ANY_STEP: [StructureType; 3] = [
    StructureType::RootKeyChange,
    StructureType::RootKeyReplacement,
    StructureType::RootKeyRecovery,
];

/// The hash of `envelope`, the change before, which is one of `kinds`.
pub(crate) fn step_before(
    envelope: Option<&[u8]>,
    kinds: &[StructureType],
) -> Result<Option<ContentHash>> {
    // The layout does not depend on the structure type.
    let Some(step) = envelope.map(SignedRootKeyChange::from_bytes).transpose()? else {
        return Ok(None);
    };
    let kind = step.structure_type_code();
    if !kinds.iter().any(|allowed| allowed.code() == kind) {
        return Err(ErrorCode::WrongStructureType.into());
    }
    Ok(Some(ContentHash::of(step.as_bytes())))
}

/// What a root key change, a replacement and a recovery state alike.
pub(crate) fn change_fields(
    account: &[u8],
    hub_root_key: &[u8],
    previous_change: Option<ContentHash>,
    keep: &[Vec<u8>],
    end: &[Vec<u8>],
    signed_at: u64,
) -> Result<RootKeyChangeFields> {
    let kept = keep.iter().map(|id| (id, DeviceState::GoesOn));
    let ended = end.iter().map(|id| (id, DeviceState::Ended));
    let devices = kept
        .chain(ended)
        .map(|(id, state)| Ok((encoding::key_id(id)?, state)))
        .collect::<Result<_>>()?;
    Ok(RootKeyChangeFields {
        account: encoding::account(account)?,
        audience: encoding::hub_audience(hub_root_key)?,
        previous_change,
        signed_at: UnixTime::from_secs(signed_at),
        devices,
        extensions: Vec::new(),
    })
}

impl fmt::Debug for RootKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RootKey")
            .field("key_id", &hex(&self.key_id()))
            .finish_non_exhaustive()
    }
}
