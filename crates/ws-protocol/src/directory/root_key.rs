//! Root key statements and the root keys a verifier pins.

use std::collections::BTreeMap;

use ws_crypto::{SigningKey, VerifyingKey};

use crate::{
    AccountId, Error, KeyId, UnixTime,
    codec::{Reader, Writer},
    directory::{HubKeyRole, HubKeyring, check_fresh},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    identity::ROOT_KEY_ALGORITHM,
    ids::check_not_future,
    object::{Extension, normalize_extensions, read_extensions, write_extensions},
};

/// The root key statement payload version this crate reads and writes.
pub const ROOT_KEY_STATEMENT_VERSION: u8 = 1;

/// Length of an encoded ML-DSA-87 verifying key, tag byte included.
const ROOT_KEY_LEN: usize = ROOT_KEY_ALGORITHM.verifying_key_len();

/// `ws-crypto` tag byte of an ML-DSA-87 verifying key.
const ML_DSA_87_VERIFYING_KEY_TAG: u8 = 0x41;

/// The directory states which root key an account has, and since when the
/// hub has recorded it. Structure type 50, signed by the hub directory
/// key. Section 8 of the specification.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RootKeyStatement {
    account: AccountId,
    root_key: VerifyingKey,
    recorded_at: UnixTime,
    answered_at: UnixTime,
    extensions: Vec<Extension>,
}

/// A root key statement envelope that has not been verified.
pub type SignedRootKeyStatement = Signed<RootKeyStatement>;

/// A root key statement whose signature and times have been verified.
pub type VerifiedRootKeyStatement = Verified<RootKeyStatement>;

impl RootKeyStatement {
    /// Builds a statement with no extensions.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `root_key` is not ML-DSA-87, and
    /// [`Error::Malformed`] if `recorded_at` is after `answered_at`.
    pub fn new(
        account: AccountId,
        root_key: &VerifyingKey,
        recorded_at: UnixTime,
        answered_at: UnixTime,
    ) -> Result<Self, Error> {
        if root_key.algorithm() != ROOT_KEY_ALGORITHM {
            return Err(Error::UnsupportedAlgorithm);
        }
        if recorded_at > answered_at {
            return Err(Error::Malformed);
        }
        Ok(Self {
            account,
            root_key: root_key.clone(),
            recorded_at,
            answered_at,
            extensions: Vec::new(),
        })
    }

    /// Replaces the extensions of the statement.
    ///
    /// # Errors
    ///
    /// As for [`ObjectEntry::with_extensions`](crate::ObjectEntry::with_extensions).
    pub fn with_extensions(mut self, extensions: Vec<Extension>) -> Result<Self, Error> {
        self.extensions = normalize_extensions(extensions)?;
        Ok(self)
    }

    /// The account.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// The account's root key.
    pub fn root_key(&self) -> &VerifyingKey {
        &self.root_key
    }

    /// The key id of the account's root key.
    pub fn root_key_id(&self) -> KeyId {
        KeyId::of(&self.root_key)
    }

    /// When the hub recorded the root key, by its clock.
    pub fn recorded_at(&self) -> UnixTime {
        self.recorded_at
    }

    /// When the hub signed the statement, by its clock.
    pub fn answered_at(&self) -> UnixTime {
        self.answered_at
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

    /// Signs the statement with the hub directory key.
    ///
    /// # Errors
    ///
    /// As for [`KeyStanding::sign`](super::KeyStanding::sign).
    pub fn sign(&self, directory_key: &SigningKey) -> Result<SignedRootKeyStatement, Error> {
        envelope::sign(self, directory_key)
    }
}

impl Sealed for RootKeyStatement {}

impl Codec for RootKeyStatement {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(ROOT_KEY_STATEMENT_VERSION);
        w.bytes(self.account.as_bytes());
        w.bytes(self.root_key.as_bytes());
        w.u64(self.recorded_at.as_secs());
        w.u64(self.answered_at.as_secs());
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != ROOT_KEY_STATEMENT_VERSION {
            return Err(Error::UnknownVersion);
        }
        let account = AccountId::from_bytes(r.array()?);
        let key_bytes = r.bytes(ROOT_KEY_LEN)?;
        if key_bytes.first() != Some(&ML_DSA_87_VERIFYING_KEY_TAG) {
            return Err(Error::UnsupportedAlgorithm);
        }
        // Every byte string of this length after the tag is an ML-DSA-87
        // key.
        let root_key = VerifyingKey::from_bytes(key_bytes).map_err(|_| Error::Malformed)?;
        let recorded_at = UnixTime::from_secs(r.u64()?);
        let answered_at = UnixTime::from_secs(r.u64()?);
        if recorded_at > answered_at {
            return Err(Error::Malformed);
        }
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            account,
            root_key,
            recorded_at,
            answered_at,
            extensions,
        })
    }
}

impl Structure for RootKeyStatement {
    const STRUCTURE_TYPE: StructureType = StructureType::RootKeyStatement;
}

impl Signed<RootKeyStatement> {
    /// Verifies the statement with the hub directory key that `keyring`
    /// lists under its signer key id, and its times at `now`. Section 11.4
    /// of the specification.
    ///
    /// # Errors
    ///
    /// In this order: [`Error::WrongStructureType`],
    /// [`Error::UnsupportedAlgorithm`], [`Error::WrongSigner`] if `keyring`
    /// holds no usable hub directory key with the signer key id,
    /// [`Error::BadSignature`], the payload errors, [`Error::WrongSigner`]
    /// if the directory key is retired or the answer is dated before
    /// the key was certified,
    /// [`Error::NotYetValid`], and [`Error::Expired`] past the freshness
    /// bound.
    pub fn verify(
        &self,
        keyring: &HubKeyring,
        now: UnixTime,
    ) -> Result<VerifiedRootKeyStatement, Error> {
        let signer = keyring.usable(HubKeyRole::Directory, &self.signer_key_id(), now);
        let statement: RootKeyStatement = envelope::open_with(self, signer.map(|s| s.key()))?;
        signer?.check_answered(statement.answered_at)?;
        check_not_future(statement.answered_at, now)?;
        check_fresh(statement.answered_at, now)?;
        Ok(Verified::new(self.clone(), statement))
    }
}

/// The root keys a verifier has pinned, one per account. Section 8.2 of
/// the specification.
///
/// A pin never changes: version 1 has no root key rotation, so a
/// statement that names another root key for a pinned account is refused
/// with [`Error::RootKeyChanged`] and the pin stays. The verifier stores
/// its pins durably.
#[derive(Debug, Clone, Default)]
pub struct RootKeyPins {
    pins: BTreeMap<AccountId, VerifyingKey>,
}

impl RootKeyPins {
    /// No pins.
    pub fn new() -> Self {
        Self::default()
    }

    /// Pins `root_key` for `account` without a statement, for a root key
    /// the verifier knows from elsewhere, such as the account's own device
    /// that holds it, or a pin it stored earlier.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `root_key` is not ML-DSA-87, and
    /// [`Error::RootKeyChanged`] if another root key is pinned for
    /// `account`.
    pub fn insert(&mut self, account: AccountId, root_key: &VerifyingKey) -> Result<(), Error> {
        if root_key.algorithm() != ROOT_KEY_ALGORITHM {
            return Err(Error::UnsupportedAlgorithm);
        }
        match self.pins.get(&account) {
            Some(pinned) if pinned == root_key => Ok(()),
            Some(_) => Err(Error::RootKeyChanged),
            None => {
                self.pins.insert(account, root_key.clone());
                Ok(())
            }
        }
    }

    /// Pins the root key that `statement` names for `account`, or checks
    /// it against the pin. Section 8.2 of the specification.
    ///
    /// `account` is the account the verifier asked about. The statement
    /// is verified again here against `keyring` at `now`, so a statement
    /// that was verified and kept before its signer was retired or
    /// revoked pins nothing afterwards. Only a statement for `account`
    /// changes a pin: a valid statement for another account, given in
    /// reply to a lookup for `account`, is refused.
    ///
    /// # Errors
    ///
    /// In this order: the envelope and payload errors and the errors of
    /// [`SignedRootKeyStatement::verify`] at `now`, then
    /// [`Error::WrongAccount`] if the statement is for another account
    /// than `account`, then [`Error::RootKeyChanged`] if another root key
    /// is pinned for `account`. On an error no pin changes.
    pub fn pin(
        &mut self,
        account: &AccountId,
        statement: &SignedRootKeyStatement,
        keyring: &HubKeyring,
        now: UnixTime,
    ) -> Result<VerifiedRootKeyStatement, Error> {
        let verified = statement.verify(keyring, now)?;
        let s = verified.contents();
        if s.account != *account {
            return Err(Error::WrongAccount);
        }
        self.insert(s.account, &s.root_key)?;
        Ok(verified)
    }

    /// The pinned root key of `account`.
    pub fn root_key(&self, account: &AccountId) -> Option<&VerifyingKey> {
        self.pins.get(account)
    }
}
