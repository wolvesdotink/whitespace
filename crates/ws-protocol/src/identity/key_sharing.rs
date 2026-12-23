//! How the holders of an organisation's keys pass them on: section 20 of
//! `docs/protocol/identity.md`.
//!
//! A device publishes a [`ReceivingKey`], signed by its device key. A
//! holder seals the seed of the voice key or of the root key to it, as a
//! [`KeyShare`]. The hub stores and forwards shares and can open none.

use ws_crypto::{
    ContentHash, DecapsulationKey, EncapsulationKey, KemAlgorithm, KemCiphertext, SEAL_OVERHEAD,
    SIGNING_SEED_LEN, SharedSecret, SignatureAlgorithm, SigningKey, SymmetricKey, VerifyingKey,
};
use zeroize::Zeroizing;

use crate::{
    AccountId, Error, KeyId, UnixTime,
    codec::{Reader, Writer},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    ids::check_not_future,
    object::{Extension, read_extensions, write_extensions},
    post::KeyStatus,
};

/// The receiving key payload version this crate reads and writes.
pub const RECEIVING_KEY_VERSION: u8 = 1;

/// The only parameter set of a receiving key: ML-KEM-1024.
pub const RECEIVING_KEY_ALGORITHM: KemAlgorithm = KemAlgorithm::MlKem1024;

/// The magic at the start of a key share.
pub const KEY_SHARE_MAGIC: [u8; 4] = *b"wsks";

/// The key share version this crate reads and writes.
pub const KEY_SHARE_VERSION: u8 = 1;

/// The context of the key derivation that turns the KEM shared secret and
/// the open part of a share into the key that seals the seed.
pub const KEY_SHARE_CONTEXT: &str = "whitespace/identity/v1/key-share";

/// Length of an encoded ML-KEM-1024 encapsulation key, tag byte included.
const ENCAPSULATION_KEY_LEN: usize = RECEIVING_KEY_ALGORITHM.encapsulation_key_len();

/// `ws-crypto` tag byte of an ML-KEM-1024 encapsulation key.
const ML_KEM_1024_ENCAPSULATION_KEY_TAG: u8 = 0x21;

/// Length of an encoded ML-KEM-1024 ciphertext, tag byte included.
const CIPHERTEXT_LEN: usize = RECEIVING_KEY_ALGORITHM.ciphertext_len();

/// `ws-crypto` tag byte of an ML-KEM-1024 ciphertext.
const ML_KEM_1024_CIPHERTEXT_TAG: u8 = 0x22;

/// Length of the sealed seed, nonce and tag included.
const SEALED_SEED_LEN: usize = SIGNING_SEED_LEN.saturating_add(SEAL_OVERHEAD);

/// The statement, signed by a device key, that an organisation's keys for
/// this device are to be encrypted to an ML-KEM-1024 key.
///
/// It does not expire. It stops counting when the device key that signed
/// it is revoked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivingKey {
    account: AccountId,
    key: EncapsulationKey,
    issued_at: UnixTime,
    extensions: Vec<Extension>,
}

/// A receiving key envelope that has not been verified.
pub type SignedReceivingKey = Signed<ReceivingKey>;

/// A receiving key whose signature and account have been verified.
pub type VerifiedReceivingKey = Verified<ReceivingKey>;

impl ReceivingKey {
    /// Builds the statement with no extensions.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `key` is not ML-KEM-1024.
    pub fn new(
        account: AccountId,
        key: &EncapsulationKey,
        issued_at: UnixTime,
    ) -> Result<Self, Error> {
        if key.algorithm() != RECEIVING_KEY_ALGORITHM {
            return Err(Error::UnsupportedAlgorithm);
        }
        Ok(Self {
            account,
            key: key.clone(),
            issued_at,
            extensions: Vec::new(),
        })
    }

    /// The account of the person whose device this is.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// The key to encrypt to.
    pub fn key(&self) -> &EncapsulationKey {
        &self.key
    }

    /// When the device key signed the statement, by the signer's clock.
    pub fn issued_at(&self) -> UnixTime {
        self.issued_at
    }

    /// The extensions, sorted by type.
    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }

    /// The unsigned payload bytes, as they appear inside the envelope.
    ///
    /// # Errors
    ///
    /// [`Error::OverLimit`] if the payload is longer than
    /// [`MAX_PAYLOAD_LEN`](crate::limits::MAX_PAYLOAD_LEN).
    pub fn to_payload_bytes(&self) -> Result<Vec<u8>, Error> {
        envelope::payload_bytes(self)
    }

    /// Signs the statement with a device key.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `device_key` is not ML-DSA-65,
    /// and [`Error::Signing`] if signing fails.
    pub fn sign(&self, device_key: &SigningKey) -> Result<SignedReceivingKey, Error> {
        envelope::sign(self, device_key)
    }
}

impl Sealed for ReceivingKey {}

impl Codec for ReceivingKey {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(RECEIVING_KEY_VERSION);
        w.bytes(self.account.as_bytes());
        w.bytes(self.key.as_bytes());
        w.u64(self.issued_at.as_secs());
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != RECEIVING_KEY_VERSION {
            return Err(Error::UnknownVersion);
        }
        let account = AccountId::from_bytes(r.array()?);
        let key = r.bytes(ENCAPSULATION_KEY_LEN)?;
        if key.first() != Some(&ML_KEM_1024_ENCAPSULATION_KEY_TAG) {
            return Err(Error::UnsupportedAlgorithm);
        }
        let key = EncapsulationKey::from_bytes(key).map_err(|_| Error::Malformed)?;
        let issued_at = UnixTime::from_secs(r.u64()?);
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            account,
            key,
            issued_at,
            extensions,
        })
    }
}

impl Structure for ReceivingKey {
    const STRUCTURE_TYPE: StructureType = StructureType::ReceivingKey;
}

impl Signed<ReceivingKey> {
    /// Verifies the statement against `device_key`, a certified device key
    /// of `account` with the standing `status`.
    ///
    /// # Errors
    ///
    /// The envelope errors, the payload errors, then
    /// [`Error::WrongAccount`], [`Error::NotYetValid`], and
    /// [`Error::WrongSigner`] if the device key is revoked.
    pub fn verify(
        &self,
        device_key: &VerifyingKey,
        account: &AccountId,
        status: KeyStatus,
        now: UnixTime,
    ) -> Result<VerifiedReceivingKey, Error> {
        let statement = envelope::open(self, device_key)?;
        if statement.account != *account {
            return Err(Error::WrongAccount);
        }
        check_not_future(statement.issued_at, now)?;
        match status {
            KeyStatus::Active => {}
            KeyStatus::RevokedAt(_) => return Err(Error::WrongSigner),
        }
        Ok(Verified::new(self.clone(), statement))
    }
}

/// Which key of an organisation a share carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SharedKey {
    /// The voice key, ML-DSA-65. Code 1.
    Voice,
    /// The root key, ML-DSA-87. Code 2.
    Root,
}

impl SharedKey {
    const fn code(self) -> u8 {
        match self {
            Self::Voice => 1,
            Self::Root => 2,
        }
    }

    /// The kind of a key with this parameter set.
    fn of(algorithm: SignatureAlgorithm) -> Result<Self, Error> {
        match algorithm {
            SignatureAlgorithm::MlDsa65 => Ok(Self::Voice),
            SignatureAlgorithm::MlDsa87 => Ok(Self::Root),
            _ => Err(Error::UnsupportedAlgorithm),
        }
    }
}

/// The seed of an organisation's voice key or root key, sealed to one
/// device's [`ReceivingKey`].
///
/// A share is not signed, so nothing in it says who made it.
/// [`open`](Self::open) proves what matters: the seed inside is the one of
/// the key the recipient already trusts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyShare {
    bytes: Box<[u8]>,
    kind: SharedKey,
    organisation: AccountId,
    key_id: KeyId,
    recipient: ContentHash,
}

/// The key that seals the seed: from the KEM shared secret and the hash of
/// everything in the share before the sealed seed.
fn sealing_key(shared_secret: &SharedSecret, open_part: &[u8]) -> SymmetricKey {
    ws_crypto::derive_key(
        KEY_SHARE_CONTEXT,
        &[
            shared_secret.as_bytes(),
            ContentHash::of(open_part).as_bytes(),
        ],
    )
}

impl KeyShare {
    /// Seals the seed of `key`, the voice key or the root key of
    /// `organisation`, to a device's receiving key.
    ///
    /// The caller has verified the [`ReceivingKey`] that `recipient` comes
    /// from, and a person has confirmed whose it is.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `recipient` is not ML-KEM-1024,
    /// and [`Error::Signing`] if the random source fails.
    pub fn seal(
        organisation: AccountId,
        key: &SigningKey,
        recipient: &EncapsulationKey,
    ) -> Result<Self, Error> {
        if recipient.algorithm() != RECEIVING_KEY_ALGORITHM {
            return Err(Error::UnsupportedAlgorithm);
        }
        let (ciphertext, secret) = recipient.encapsulate().map_err(|_| Error::Signing)?;
        let mut w = Writer::new();
        w.bytes(&KEY_SHARE_MAGIC);
        w.u8(KEY_SHARE_VERSION);
        w.u8(SharedKey::of(key.algorithm())?.code());
        w.bytes(organisation.as_bytes());
        w.bytes(KeyId::of(key.verifying_key()).as_bytes());
        w.bytes(ContentHash::of(recipient.as_bytes()).as_bytes());
        w.bytes(ciphertext.as_bytes());
        let mut bytes = w.into_vec();
        let sealed = sealing_key(&secret, &bytes)
            .seal(key.export_seed(), b"")
            .map_err(|_| Error::Signing)?;
        bytes.extend_from_slice(&sealed);
        Self::from_bytes(&bytes)
    }

    /// Reads a share. Nothing in it is proven until [`open`](Self::open)
    /// succeeds.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`], [`Error::UnknownVersion`], and
    /// [`Error::UnsupportedAlgorithm`] for an unknown kind of key or a KEM
    /// ciphertext that is not ML-KEM-1024.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.array::<4>()? != KEY_SHARE_MAGIC {
            return Err(Error::Malformed);
        }
        if r.u8()? != KEY_SHARE_VERSION {
            return Err(Error::UnknownVersion);
        }
        let kind = match r.u8()? {
            1 => SharedKey::Voice,
            2 => SharedKey::Root,
            _ => return Err(Error::UnsupportedAlgorithm),
        };
        let organisation = AccountId::from_bytes(r.array()?);
        let key_id = KeyId::from_bytes(r.array()?);
        let recipient = ContentHash::from_bytes(&r.array::<32>()?).map_err(|_| Error::Malformed)?;
        if r.bytes(CIPHERTEXT_LEN)?.first() != Some(&ML_KEM_1024_CIPHERTEXT_TAG) {
            return Err(Error::UnsupportedAlgorithm);
        }
        r.bytes(SEALED_SEED_LEN)?;
        r.finish()?;
        Ok(Self {
            bytes: bytes.into(),
            kind,
            organisation,
            key_id,
            recipient,
        })
    }

    /// The bytes of the share.
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Which key the share says it carries.
    pub fn kind(&self) -> SharedKey {
        self.kind
    }

    /// The organisation the share names.
    pub fn organisation(&self) -> AccountId {
        self.organisation
    }

    /// The key id of the key the share says it carries.
    pub fn key_id(&self) -> KeyId {
        self.key_id
    }

    /// The BLAKE3 hash of the encoded receiving key the share is sealed to.
    pub fn recipient(&self) -> ContentHash {
        self.recipient
    }

    /// Opens the share and returns the key, once its seed gives `expected`.
    ///
    /// `expected` is the key the recipient trusts already: the root key it
    /// has pinned for `organisation`, or the voice key of a certificate
    /// that this root key signed.
    ///
    /// # Errors
    ///
    /// In this order: [`Error::WrongAccount`] for a share of another
    /// organisation; [`Error::WrongSigner`] if it names another key than
    /// `expected`, or the wrong kind of it; [`Error::BadSignature`] if it
    /// is sealed to another receiving key or was changed; and
    /// [`Error::WrongSigner`] if the seed is not the one of `expected`.
    pub fn open(
        &self,
        organisation: &AccountId,
        expected: &VerifyingKey,
        recipient: &DecapsulationKey,
    ) -> Result<SigningKey, Error> {
        if self.organisation != *organisation {
            return Err(Error::WrongAccount);
        }
        if self.key_id != KeyId::of(expected) || self.kind != SharedKey::of(expected.algorithm())? {
            return Err(Error::WrongSigner);
        }
        if self.recipient != ContentHash::of(recipient.encapsulation_key().as_bytes()) {
            return Err(Error::BadSignature);
        }
        let (open_part, sealed) = self
            .bytes
            .split_last_chunk::<SEALED_SEED_LEN>()
            .ok_or(Error::Malformed)?;
        let (_, ciphertext) = open_part
            .split_last_chunk::<CIPHERTEXT_LEN>()
            .ok_or(Error::Malformed)?;
        let ciphertext = KemCiphertext::from_bytes(ciphertext).map_err(|_| Error::Malformed)?;
        let secret = recipient
            .decapsulate(&ciphertext)
            .map_err(|_| Error::UnsupportedAlgorithm)?;
        let seed = sealing_key(&secret, open_part)
            .open(sealed, b"")
            .map(Zeroizing::new)
            .map_err(|_| Error::BadSignature)?;
        let seed: &[u8; SIGNING_SEED_LEN] =
            seed.as_slice().try_into().map_err(|_| Error::Malformed)?;
        let key = SigningKey::from_random_seed(expected.algorithm(), seed);
        if key.verifying_key() != expected {
            return Err(Error::WrongSigner);
        }
        Ok(key)
    }
}
