//! Deleting an account: the root key asks one hub to delete the account.

use ws_crypto::{SigningKey, VerifyingKey};

use crate::{
    AccountId, Error, UnixTime,
    codec::{Reader, Writer},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    identity::Audience,
    limits::MAX_CLOCK_SKEW_SECS,
    object::{Extension, normalize_extensions, read_extensions, write_extensions},
};

/// The account deletion payload version this crate reads and writes.
pub const ACCOUNT_DELETION_VERSION: u8 = 1;

/// The statement, signed by an account's root key, that the hub named by
/// its audience shall delete the account.
///
/// Only the root key signs it, never a device key: a deletion cannot be
/// undone, and a stolen device must not be able to end the account. It is
/// valid only within the clock skew around `signed_at`, so a copy that was
/// held back cannot delete the account long after its holder signed it.
/// See section 9.5 of `docs/protocol/identity.md`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AccountDeletion {
    account: AccountId,
    audience: Audience,
    signed_at: UnixTime,
    extensions: Vec<Extension>,
}

/// An account deletion envelope that has not been verified.
pub type SignedAccountDeletion = Signed<AccountDeletion>;

/// An account deletion whose signature, account, audience and time have
/// been verified.
pub type VerifiedAccountDeletion = Verified<AccountDeletion>;

impl AccountDeletion {
    /// Builds a deletion of `account` at the hub whose audience is
    /// `audience`, with no extensions.
    pub fn new(account: AccountId, audience: Audience, signed_at: UnixTime) -> Self {
        Self {
            account,
            audience,
            signed_at,
            extensions: Vec::new(),
        }
    }

    /// Replaces the extensions of the deletion.
    ///
    /// # Errors
    ///
    /// As for [`ObjectEntry::with_extensions`](crate::ObjectEntry::with_extensions).
    pub fn with_extensions(mut self, extensions: Vec<Extension>) -> Result<Self, Error> {
        self.extensions = normalize_extensions(extensions)?;
        Ok(self)
    }

    /// The account to delete.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// The hub that shall delete it: the key id of its hub root key.
    pub fn audience(&self) -> Audience {
        self.audience
    }

    /// When the root key signed the deletion, by the signer's clock.
    pub fn signed_at(&self) -> UnixTime {
        self.signed_at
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

    /// Signs the deletion with the account root key.
    ///
    /// # Errors
    ///
    /// As for [`DeviceCertificate::sign`](super::DeviceCertificate::sign).
    pub fn sign(&self, root_key: &SigningKey) -> Result<SignedAccountDeletion, Error> {
        envelope::sign(self, root_key)
    }

    /// Whether the deletion may still take effect at `clock`: `Err` with
    /// [`Error::Expired`] once `clock` is more than the clock skew after
    /// `signed_at`. The bound is inclusive, as for requests: at exactly
    /// `signed_at` plus 300 seconds the deletion is still valid.
    ///
    /// [`Signed::verify`](Signed::<AccountDeletion>::verify) checks this
    /// against its `now`. A hub checks it again in the step that records
    /// the deletion, against its clock that never goes back.
    ///
    /// # Errors
    ///
    /// [`Error::Expired`] as above.
    pub fn check_not_expired(&self, clock: UnixTime) -> Result<(), Error> {
        if clock > self.signed_at.saturating_add(MAX_CLOCK_SKEW_SECS) {
            Err(Error::Expired)
        } else {
            Ok(())
        }
    }
}

impl Sealed for AccountDeletion {}

impl Codec for AccountDeletion {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(ACCOUNT_DELETION_VERSION);
        w.bytes(self.account.as_bytes());
        w.bytes(self.audience.as_bytes());
        w.u64(self.signed_at.as_secs());
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != ACCOUNT_DELETION_VERSION {
            return Err(Error::UnknownVersion);
        }
        let account = AccountId::from_bytes(r.array()?);
        let audience = Audience::from_bytes(r.array()?);
        let signed_at = UnixTime::from_secs(r.u64()?);
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            account,
            audience,
            signed_at,
            extensions,
        })
    }
}

impl Structure for AccountDeletion {
    const STRUCTURE_TYPE: StructureType = StructureType::AccountDeletion;
}

impl Signed<AccountDeletion> {
    /// Verifies the envelope against the account root key `root_key`,
    /// parses the deletion and checks, in this order, that it is for
    /// `account`, that it names `audience`, the verifier's own, and that
    /// `now` lies within the clock skew around its `signed_at`.
    ///
    /// # Errors
    ///
    /// The envelope and payload errors as for
    /// [`SignedDeviceCertificate::verify`](super::SignedDeviceCertificate),
    /// then [`Error::WrongAccount`], [`Error::WrongAudience`],
    /// [`Error::NotYetValid`] if `signed_at` is more than 300 seconds after
    /// `now`, and [`Error::Expired`] if `now` is more than 300 seconds after
    /// `signed_at`.
    pub fn verify(
        &self,
        root_key: &VerifyingKey,
        account: &AccountId,
        audience: &Audience,
        now: UnixTime,
    ) -> Result<VerifiedAccountDeletion, Error> {
        let deletion = envelope::open(self, root_key)?;
        if deletion.account != *account {
            return Err(Error::WrongAccount);
        }
        if deletion.audience != *audience {
            return Err(Error::WrongAudience);
        }
        crate::ids::check_not_future(deletion.signed_at, now)?;
        deletion.check_not_expired(now)?;
        Ok(Verified::new(self.clone(), deletion))
    }
}

#[cfg(test)]
mod tests {
    use ws_crypto::SignatureAlgorithm;

    use super::*;

    fn keys() -> (SigningKey, Audience) {
        let root = SigningKey::generate(SignatureAlgorithm::MlDsa87).unwrap();
        let hub = SigningKey::generate(SignatureAlgorithm::MlDsa87).unwrap();
        (root, Audience::of(hub.verifying_key()))
    }

    #[test]
    fn the_time_window_is_inclusive_at_both_ends() {
        let (root, audience) = keys();
        let account = AccountId::from_bytes([3; 16]);
        let signed_at = UnixTime::from_secs(1_800_000_000);
        let signed = AccountDeletion::new(account, audience, signed_at)
            .sign(&root)
            .unwrap();
        let at = |secs: u64| {
            signed
                .verify(
                    root.verifying_key(),
                    &account,
                    &audience,
                    UnixTime::from_secs(secs),
                )
                .map(|_| ())
        };
        assert_eq!(at(1_800_000_000 - 300), Ok(()));
        assert_eq!(at(1_800_000_000 - 301), Err(Error::NotYetValid));
        assert_eq!(at(1_800_000_000 + 300), Ok(()));
        assert_eq!(at(1_800_000_000 + 301), Err(Error::Expired));
    }

    #[test]
    fn another_audience_is_refused_after_the_account() {
        let (root, audience) = keys();
        let (_, other) = keys();
        let account = AccountId::from_bytes([3; 16]);
        let now = UnixTime::from_secs(1_800_000_000);
        let signed = AccountDeletion::new(account, audience, now)
            .sign(&root)
            .unwrap();
        assert_eq!(
            signed
                .verify(root.verifying_key(), &account, &other, now)
                .map(|_| ()),
            Err(Error::WrongAudience)
        );
        assert_eq!(
            signed
                .verify(
                    root.verifying_key(),
                    &AccountId::from_bytes([4; 16]),
                    &other,
                    now
                )
                .map(|_| ()),
            Err(Error::WrongAccount)
        );
    }

    #[test]
    fn a_device_key_cannot_sign_a_deletion() {
        let device = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
        let (_, audience) = keys();
        let deletion = AccountDeletion::new(
            AccountId::from_bytes([3; 16]),
            audience,
            UnixTime::from_secs(0),
        );
        assert_eq!(
            deletion.sign(&device).map(|_| ()),
            Err(Error::UnsupportedAlgorithm)
        );
    }
}
