//! The signed envelope that carries every protocol structure.
//!
//! Layout, all integers big-endian:
//!
//! | Offset    | Length | Field                                   |
//! |-----------|--------|-----------------------------------------|
//! | 0         | 4      | magic, ASCII `wssp`                     |
//! | 4         | 1      | envelope version, 1                     |
//! | 5         | 1      | structure type                          |
//! | 6         | 32     | signer key id                           |
//! | 38        | 4      | payload length `P`                      |
//! | 42        | `P`    | payload                                 |
//! | 42 + `P`  | rest   | signature in the `ws-crypto` encoding   |
//!
//! The signature covers bytes `0 .. 42 + P`, with the signing context of the
//! structure type. Storage structures (`docs/protocol/storage.md`),
//! identity structures (`docs/protocol/identity.md`), posts
//! (`docs/protocol/posts.md`), comments (`docs/protocol/comments.md`) and the answers of the key directory
//! (`docs/protocol/directory.md`) share this layout and differ in their
//! type codes and contexts. Verifiers check the signature over the bytes they
//! received and only then parse the payload, so no structure is ever
//! re-encoded before verification.

use core::{fmt, marker::PhantomData};

use ws_crypto::{Signature, SignatureAlgorithm, SigningContext, SigningKey, VerifyingKey};

use crate::{
    ContentId, Error, KeyId,
    codec::{Reader, Writer, narrow},
    limits::{MAX_ENVELOPE_LEN, MAX_PAYLOAD_LEN},
};

/// The first four bytes of every envelope: ASCII `wssp`.
pub const ENVELOPE_MAGIC: [u8; 4] = *b"wssp";

/// The envelope version this crate reads and writes.
pub const ENVELOPE_VERSION: u8 = 1;

/// Length of the envelope header before the payload, in bytes.
pub const ENVELOPE_HEADER_LEN: usize = 42;

/// The signature parameter set of every storage structure, of every
/// identity structure a device key signs, of posts, stories and their
/// publication records, of comments and their records, of the signatures under
/// the terms of a collaboration, and of the answers the hub directory key signs. Structures
/// that an account root key or the hub root key signs use ML-DSA-87, see
/// [`StructureType::signature_algorithm`].
pub const SIGNATURE_ALGORITHM: SignatureAlgorithm = SignatureAlgorithm::MlDsa65;

/// `ws-crypto` tag byte of an ML-DSA-65 signature.
const ML_DSA_65_SIGNATURE_TAG: u8 = 0x32;
/// `ws-crypto` tag byte of an ML-DSA-87 signature.
const ML_DSA_87_SIGNATURE_TAG: u8 = 0x42;

/// Which structure an envelope carries.
///
/// The type byte sits in the signed header, and each type also has its own
/// signing context, so a signature made for one type never verifies as
/// another. Each type also fixes the one parameter set its signer uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum StructureType {
    /// A media manifest, signed by a creator device key. Code 1.
    MediaManifest,
    /// An upload grant, signed by the hub grant key. Code 2.
    UploadGrant,
    /// A derivation, signed by the hub media key. Code 3.
    Derivation,
    /// A lease, signed by the hub grant key. Code 4.
    Lease,
    /// A page of a provider's delist list, signed by the hub grant key.
    /// Code 5.
    DelistPage,
    /// A device certificate, signed by an account root key. Code 16.
    DeviceCertificate,
    /// A device revocation, signed by an account root key. Code 17.
    DeviceRevocation,
    /// A sign-out, signed by the device key it revokes. Code 18.
    SignOut,
    /// A root key change, signed by the old account root key, with the new
    /// one's signature inside. Code 20.
    RootKeyChange,
    /// A root key replacement, signed by the new root key of an organisation
    /// that lost its old one. Code 24.
    RootKeyReplacement,
    /// An account deletion, signed by an account root key. Code 21.
    AccountDeletion,
    /// The header of a sealed account export, signed by the hub directory
    /// key. Code 22.
    ExportHeader,
    /// A post, signed by a creator device key. Code 32.
    Post,
    /// A publication record of a post, signed by the hub media key. Code
    /// 33.
    Publication,
    /// A story, signed by a creator device key. Code 34.
    Story,
    /// A comment on a post, signed by a device key of its writer. Code 64.
    Comment,
    /// The hub's record of a comment, signed by the hub media key. Code
    /// 65.
    CommentRecord,
    /// A side's signature under the terms of a collaboration, signed by a
    /// device key of the person who acts. Code 80.
    TermsSignature,
    /// The likes and views of a post of a collaboration, signed by the hub
    /// media key. Code 81.
    FiguresRecord,
    /// A hub key certificate, signed by the hub root key. Code 48.
    HubKeyCertificate,
    /// A key standing answer of the key directory, signed by the hub
    /// directory key. Code 49.
    KeyStanding,
    /// A root key statement of the key directory, signed by the hub
    /// directory key. Code 50.
    RootKeyStatement,
    /// A provider entry of the key directory, signed by the hub directory
    /// key. Code 51.
    ProviderEntry,
    /// An MLS key certificate, signed by a device key. Code 19.
    MlsKeyCertificate,
    /// A receiving key, signed by a device key. Code 23.
    ReceivingKey,
    /// A backup key, signed by an account root key. Code 25.
    BackupKey,
    /// The index of a message backup, signed by a device key. Code 26.
    BackupIndex,
    /// The openers of an account, signed by its root key. Code 27.
    Openers,
    /// Which mail address an account has and whether it allows the way back by
    /// mail, signed by its root key. Code 28.
    RecoveryConsent,
    /// A root key recovery, signed by the new root key of a person who lost
    /// the old one, with the consent of the old one inside. Code 29.
    RootKeyRecovery,
    /// The request of a device that its opener joins them, signed by its
    /// device key. Code 30.
    OpenerRequest,
    /// A connection statement, signed by a node's identity key. Code 6.
    ConnectionStatement,
}

impl StructureType {
    /// The code in the envelope header.
    pub const fn code(self) -> u8 {
        match self {
            Self::MediaManifest => 1,
            Self::UploadGrant => 2,
            Self::Derivation => 3,
            Self::Lease => 4,
            Self::DelistPage => 5,
            Self::DeviceCertificate => 16,
            Self::DeviceRevocation => 17,
            Self::SignOut => 18,
            Self::RootKeyChange => 20,
            Self::RootKeyReplacement => 24,
            Self::AccountDeletion => 21,
            Self::ExportHeader => 22,
            Self::Post => 32,
            Self::Publication => 33,
            Self::Story => 34,
            Self::Comment => 64,
            Self::CommentRecord => 65,
            Self::TermsSignature => 80,
            Self::FiguresRecord => 81,
            Self::HubKeyCertificate => 48,
            Self::MlsKeyCertificate => 19,
            Self::ReceivingKey => 23,
            Self::BackupKey => 25,
            Self::BackupIndex => 26,
            Self::Openers => 27,
            Self::RecoveryConsent => 28,
            Self::RootKeyRecovery => 29,
            Self::OpenerRequest => 30,
            Self::ConnectionStatement => 6,
            Self::KeyStanding => 49,
            Self::RootKeyStatement => 50,
            Self::ProviderEntry => 51,
        }
    }

    /// The signing context for this structure type.
    pub const fn context(self) -> SigningContext {
        match self {
            Self::MediaManifest => SigningContext::new(b"whitespace/storage/v1/media-manifest"),
            Self::UploadGrant => SigningContext::new(b"whitespace/storage/v1/upload-grant"),
            Self::Derivation => SigningContext::new(b"whitespace/storage/v1/derivation"),
            Self::Lease => SigningContext::new(b"whitespace/storage/v1/lease"),
            Self::DelistPage => SigningContext::new(b"whitespace/storage/v1/delist-page"),
            Self::DeviceCertificate => {
                SigningContext::new(b"whitespace/identity/v1/device-certificate")
            }
            Self::DeviceRevocation => {
                SigningContext::new(b"whitespace/identity/v1/device-revocation")
            }
            Self::SignOut => SigningContext::new(b"whitespace/identity/v1/sign-out"),
            Self::RootKeyChange => SigningContext::new(b"whitespace/identity/v1/root-key-change"),
            Self::RootKeyReplacement => {
                SigningContext::new(b"whitespace/identity/v1/root-key-replacement")
            }
            Self::AccountDeletion => {
                SigningContext::new(b"whitespace/identity/v1/account-deletion")
            }
            Self::ExportHeader => SigningContext::new(b"whitespace/identity/v1/export-header"),
            Self::Post => SigningContext::new(b"whitespace/posts/v1/post"),
            Self::Publication => SigningContext::new(b"whitespace/posts/v1/publication"),
            Self::Story => SigningContext::new(b"whitespace/posts/v1/story"),
            Self::Comment => SigningContext::new(b"whitespace/comments/v1/comment"),
            Self::CommentRecord => SigningContext::new(b"whitespace/comments/v1/record"),
            Self::TermsSignature => {
                SigningContext::new(b"whitespace/collaborations/v1/terms-signature")
            }
            Self::FiguresRecord => {
                SigningContext::new(b"whitespace/collaborations/v1/figures-record")
            }
            Self::HubKeyCertificate => {
                SigningContext::new(b"whitespace/directory/v1/hub-key-certificate")
            }
            Self::KeyStanding => SigningContext::new(b"whitespace/directory/v1/key-standing"),
            Self::RootKeyStatement => SigningContext::new(b"whitespace/directory/v1/root-key"),
            Self::ProviderEntry => SigningContext::new(b"whitespace/directory/v1/provider"),
            Self::MlsKeyCertificate => {
                SigningContext::new(b"whitespace/identity/v1/messaging-key-certificate")
            }
            Self::ReceivingKey => SigningContext::new(b"whitespace/identity/v1/receiving-key"),
            Self::BackupKey => SigningContext::new(b"whitespace/identity/v1/backup-key"),
            Self::BackupIndex => SigningContext::new(b"whitespace/identity/v1/backup-index"),
            Self::Openers => SigningContext::new(b"whitespace/identity/v1/openers"),
            Self::RecoveryConsent => {
                SigningContext::new(b"whitespace/identity/v1/recovery-consent")
            }
            Self::RootKeyRecovery => {
                SigningContext::new(b"whitespace/identity/v1/root-key-recovery")
            }
            Self::OpenerRequest => SigningContext::new(b"whitespace/identity/v1/opener-request"),
            Self::ConnectionStatement => {
                SigningContext::new(b"whitespace/storage/v1/connection-statement")
            }
        }
    }

    /// The only parameter set allowed for the signer of this structure
    /// type, for the key and for the signature.
    ///
    /// ML-DSA-87 for the structures an account root key or the hub root
    /// key signs, ML-DSA-65 for all others.
    pub const fn signature_algorithm(self) -> SignatureAlgorithm {
        match self {
            Self::DeviceCertificate
            | Self::DeviceRevocation
            | Self::RootKeyChange
            | Self::RootKeyReplacement
            | Self::AccountDeletion
            | Self::BackupKey
            | Self::Openers
            | Self::RecoveryConsent
            | Self::RootKeyRecovery
            | Self::HubKeyCertificate => SignatureAlgorithm::MlDsa87,
            Self::MediaManifest
            | Self::UploadGrant
            | Self::Derivation
            | Self::Lease
            | Self::DelistPage
            | Self::SignOut
            | Self::ExportHeader
            | Self::Post
            | Self::Publication
            | Self::Story
            | Self::Comment
            | Self::CommentRecord
            | Self::TermsSignature
            | Self::FiguresRecord
            | Self::KeyStanding
            | Self::RootKeyStatement
            | Self::ProviderEntry
            | Self::MlsKeyCertificate
            | Self::ReceivingKey
            | Self::BackupIndex
            | Self::OpenerRequest
            | Self::ConnectionStatement => SIGNATURE_ALGORITHM,
        }
    }
}

pub(crate) mod private {
    /// Keeps [`Structure`](super::Structure) closed to this crate. It has
    /// no methods: anything a supertrait carries is callable on every
    /// `T: Structure`, also outside this crate.
    pub trait Sealed {}
}

/// The payload codec of a structure.
///
/// Crate-private and not a supertrait of [`Structure`], so code outside
/// this crate cannot turn payload bytes into a structure. The only way in
/// from bytes is `verify`, which checks the signature first.
pub(crate) trait Codec: Sized {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error>;
    fn read_payload(bytes: &[u8]) -> Result<Self, Error>;
}

/// A structure that travels in a signed envelope: [`Manifest`],
/// [`UploadGrant`], [`Derivation`], [`Lease`], [`DelistPage`], one of the identity structures
/// [`DeviceCertificate`], [`DeviceRevocation`], [`SignOut`], [`RootKeyChange`],
/// [`RootKeyReplacement`], [`AccountDeletion`] and
/// [`ExportHeader`], a
/// [`Post`], a [`Publication`], a [`Story`], a [`Comment`], a [`CommentRecord`], a [`TermsSignature`], a
/// [`FiguresRecord`], or one of the directory structures
/// [`HubKeyCertificate`], [`KeyStanding`], [`RootKeyStatement`] and
/// [`ProviderEntry`], an [`MlsKeyCertificate`], a [`ReceivingKey`], a
/// [`BackupKey`], a [`BackupIndex`], [`Openers`], a [`RecoveryConsent`], a
/// [`RootKeyRecovery`], an [`OpenerRequest`] or a
/// [`ConnectionStatement`]. Other crates cannot implement it.
///
/// The trait gives no access to the payload codec, so a generic function
/// cannot read the contents of an envelope it has not verified:
///
/// ```compile_fail,E0599
/// use ws_protocol::{ENVELOPE_HEADER_LEN, Signed, Structure};
///
/// fn peek<T: Structure>(signed: &Signed<T>) -> T {
///     T::read_payload(&signed.as_bytes()[ENVELOPE_HEADER_LEN..]).unwrap()
/// }
/// ```
///
/// [`Manifest`]: crate::Manifest
/// [`UploadGrant`]: crate::UploadGrant
/// [`Derivation`]: crate::Derivation
/// [`Lease`]: crate::Lease
/// [`DelistPage`]: crate::DelistPage
/// [`DeviceCertificate`]: crate::identity::DeviceCertificate
/// [`DeviceRevocation`]: crate::identity::DeviceRevocation
/// [`SignOut`]: crate::identity::SignOut
/// [`RootKeyChange`]: crate::identity::RootKeyChange
/// [`RootKeyReplacement`]: crate::identity::RootKeyReplacement
/// [`RecoveryConsent`]: crate::identity::RecoveryConsent
/// [`RootKeyRecovery`]: crate::identity::RootKeyRecovery
/// [`AccountDeletion`]: crate::identity::AccountDeletion
/// [`ExportHeader`]: crate::identity::ExportHeader
/// [`Post`]: crate::post::Post
/// [`Publication`]: crate::post::Publication
/// [`Story`]: crate::story::Story
/// [`Comment`]: crate::comment::Comment
/// [`CommentRecord`]: crate::comment::CommentRecord
/// [`TermsSignature`]: crate::terms::TermsSignature
/// [`FiguresRecord`]: crate::figures::FiguresRecord
/// [`HubKeyCertificate`]: crate::directory::HubKeyCertificate
/// [`KeyStanding`]: crate::directory::KeyStanding
/// [`RootKeyStatement`]: crate::directory::RootKeyStatement
/// [`ProviderEntry`]: crate::directory::ProviderEntry
/// [`MlsKeyCertificate`]: crate::identity::MlsKeyCertificate
/// [`ReceivingKey`]: crate::identity::ReceivingKey
/// [`BackupKey`]: crate::identity::BackupKey
/// [`BackupIndex`]: crate::backup::BackupIndex
/// [`Openers`]: crate::identity::Openers
/// [`OpenerRequest`]: crate::identity::OpenerRequest
/// [`ConnectionStatement`]: crate::ConnectionStatement
pub trait Structure: private::Sealed {
    /// The structure type in the envelope header.
    const STRUCTURE_TYPE: StructureType;
}

/// The payload bytes of `value`, checked against [`MAX_PAYLOAD_LEN`].
pub(crate) fn payload_bytes<T: Structure + Codec>(value: &T) -> Result<Vec<u8>, Error> {
    let mut w = Writer::new();
    value.write_payload(&mut w)?;
    let payload = w.into_vec();
    if payload.len() > MAX_PAYLOAD_LEN {
        return Err(Error::OverLimit);
    }
    Ok(payload)
}

/// Signs `value` with `key` and returns the envelope.
pub(crate) fn sign<T: Structure + Codec>(value: &T, key: &SigningKey) -> Result<Signed<T>, Error> {
    if key.algorithm() != T::STRUCTURE_TYPE.signature_algorithm() {
        return Err(Error::UnsupportedAlgorithm);
    }
    let payload = payload_bytes(value)?;
    let mut w = Writer::new();
    w.bytes(&ENVELOPE_MAGIC);
    w.u8(ENVELOPE_VERSION);
    w.u8(T::STRUCTURE_TYPE.code());
    w.bytes(KeyId::of(key.verifying_key()).as_bytes());
    w.u32(narrow(payload.len())?);
    w.bytes(&payload);
    let mut bytes = w.into_vec();
    let signature = key
        .sign(&T::STRUCTURE_TYPE.context(), &bytes)
        .map_err(|_| Error::Signing)?;
    bytes.extend_from_slice(signature.as_bytes());
    Signed::from_bytes(&bytes)
}

/// An envelope that has been parsed but not verified.
///
/// [`Signed::from_bytes`] checks only the envelope layout. Nothing in the
/// payload is readable until `verify` succeeds and returns a [`Verified`]
/// value, so unverified content cannot be used by accident. The signer key
/// id is available before verification, to look up the key.
pub struct Signed<T> {
    bytes: Box<[u8]>,
    structure_type: u8,
    signer: KeyId,
    /// The length of the header and the payload: the bytes the signature
    /// covers.
    signed_len: usize,
    signature: Signature,
    structure: PhantomData<fn() -> T>,
}

impl<T: Structure> Signed<T> {
    /// Parses an envelope.
    ///
    /// Checks, in this order: total length against [`MAX_ENVELOPE_LEN`],
    /// header length, magic, envelope version, payload length, and the
    /// signature encoding. It does not check the structure type, the
    /// signer or the signature, and it does not parse the payload: `verify`
    /// does that.
    ///
    /// # Errors
    ///
    /// - [`Error::OverLimit`] if the envelope is longer than
    ///   [`MAX_ENVELOPE_LEN`] or the payload length is above
    ///   [`MAX_PAYLOAD_LEN`].
    /// - [`Error::UnknownVersion`] for an envelope version other than 1.
    /// - [`Error::UnsupportedAlgorithm`] if the signature tag is not an
    ///   ML-DSA signature tag.
    /// - [`Error::Malformed`] for everything else.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > MAX_ENVELOPE_LEN {
            return Err(Error::OverLimit);
        }
        if bytes.len() < ENVELOPE_HEADER_LEN {
            return Err(Error::Malformed);
        }
        let mut r = Reader::new(bytes);
        if r.array::<4>()? != ENVELOPE_MAGIC {
            return Err(Error::Malformed);
        }
        if r.u8()? != ENVELOPE_VERSION {
            return Err(Error::UnknownVersion);
        }
        let structure_type = r.u8()?;
        let signer = KeyId::from_bytes(r.array()?);
        let payload_len = usize::try_from(r.u32()?).map_err(|_| Error::OverLimit)?;
        if payload_len > MAX_PAYLOAD_LEN {
            return Err(Error::OverLimit);
        }
        if payload_len == 0 {
            return Err(Error::Malformed);
        }
        r.bytes(payload_len)?;
        let signature_bytes = r.remaining();
        let signature = match signature_bytes.first() {
            None => return Err(Error::Malformed),
            Some(&ML_DSA_65_SIGNATURE_TAG | &ML_DSA_87_SIGNATURE_TAG) => {
                Signature::from_bytes(signature_bytes).map_err(|_| Error::Malformed)?
            }
            Some(_) => return Err(Error::UnsupportedAlgorithm),
        };
        Ok(Self {
            bytes: bytes.into(),
            structure_type,
            signer,
            signed_len: ENVELOPE_HEADER_LEN
                .checked_add(payload_len)
                .ok_or(Error::OverLimit)?,
            signature,
            structure: PhantomData,
        })
    }

    /// The envelope bytes, exactly as parsed or signed.
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The structure type code in the header. It may not match `T` until
    /// `verify` has checked it.
    pub fn structure_type_code(&self) -> u8 {
        self.structure_type
    }

    /// The key id the envelope claims as signer. Unverified: use it only
    /// to look up the expected key, then call `verify` with that key.
    pub fn signer_key_id(&self) -> KeyId {
        self.signer
    }

    /// The header and the payload, which the signature covers.
    fn signed_part(&self) -> Result<&[u8], Error> {
        self.bytes.get(..self.signed_len).ok_or(Error::Malformed)
    }

    /// The payload.
    fn payload(&self) -> Result<&[u8], Error> {
        self.bytes
            .get(ENVELOPE_HEADER_LEN..self.signed_len)
            .ok_or(Error::Malformed)
    }

    /// The content id of the whole envelope. For a manifest this is the
    /// manifest id that derivations refer to.
    pub fn content_id(&self) -> ContentId {
        ContentId::of(&self.bytes)
    }
}

/// Checks the type, signer and signature of `signed`, then parses the
/// payload. The only place that turns payload bytes into a structure.
pub(crate) fn open<T: Structure + Codec>(
    signed: &Signed<T>,
    key: &VerifyingKey,
) -> Result<T, Error> {
    open_with(signed, Ok(key))
}

/// Like [`open`], for a verifier that looked the expected key up by the
/// envelope's signer key id. `key` is the error of that lookup when it
/// found no usable key, such as [`Error::WrongSigner`] for a key the
/// directory does not list or lists as revoked. The error counts at the
/// signer check, after the structure type and the parameter set of the
/// signature, as for a key id that does not match.
pub(crate) fn open_with<T: Structure + Codec>(
    signed: &Signed<T>,
    key: Result<&VerifyingKey, Error>,
) -> Result<T, Error> {
    open_parsed(signed, key, T::read_payload)
}

/// Like [`open_with`], with `parse` in place of the structure's own
/// payload parser. `parse` must refuse exactly what `T::read_payload`
/// refuses, with the same codes in the same order, and may say more about
/// where, as the post parser does with the index of a block.
pub(crate) fn open_parsed<T: Structure + Codec, E: From<Error>>(
    signed: &Signed<T>,
    key: Result<&VerifyingKey, Error>,
    parse: impl FnOnce(&[u8]) -> Result<T, E>,
) -> Result<T, E> {
    if signed.structure_type_code() != T::STRUCTURE_TYPE.code() {
        return Err(Error::WrongStructureType.into());
    }
    let algorithm = T::STRUCTURE_TYPE.signature_algorithm();
    let key_algorithm_wrong = key.as_ref().is_ok_and(|k| k.algorithm() != algorithm);
    if key_algorithm_wrong || signed.signature.algorithm() != algorithm {
        return Err(Error::UnsupportedAlgorithm.into());
    }
    let key = key?;
    if signed.signer_key_id() != KeyId::of(key) {
        return Err(Error::WrongSigner.into());
    }
    key.verify(
        &T::STRUCTURE_TYPE.context(),
        signed.signed_part()?,
        &signed.signature,
    )
    .map_err(|_| Error::BadSignature)?;
    parse(signed.payload()?)
}

/// Checks the structure type and the algorithm of `signed`, as [`open`] does
/// first, and parses its payload without checking the signature. Only for stored evidence whose meaning rests on
/// other signatures inside the payload, which the caller verifies: the
/// device certificate and revocation inside a key standing answer that a
/// verifier kept as proof of a revocation. The old root key of a root key
/// change, which a verifier needs to verify it. And the manifest id of a
/// post, which a hub reads only to choose a lock before it verifies the
/// post.
pub(crate) fn read_unverified<T: Structure + Codec>(signed: &Signed<T>) -> Result<T, Error> {
    if signed.structure_type_code() != T::STRUCTURE_TYPE.code() {
        return Err(Error::WrongStructureType);
    }
    if signed.signature.algorithm() != T::STRUCTURE_TYPE.signature_algorithm() {
        return Err(Error::UnsupportedAlgorithm);
    }
    T::read_payload(signed.payload()?)
}

#[expect(
    private_bounds,
    reason = "the payload codec stays internal, as for the sealed Structure"
)]
impl<T: Structure + Codec> Signed<T> {
    /// Why a verifier refuses the envelope when it holds no usable key with
    /// the signer's key id: [`Error::WrongSigner`], unless a check that
    /// comes before the signer's in section 6.2 of the storage protocol
    /// fails.
    pub fn refusal_without_key(&self) -> Error {
        open_with(self, Err(Error::WrongSigner))
            .err()
            .unwrap_or(Error::WrongSigner)
    }
}

impl<T> Clone for Signed<T> {
    fn clone(&self) -> Self {
        Self {
            bytes: self.bytes.clone(),
            structure_type: self.structure_type,
            signer: self.signer,
            signed_len: self.signed_len,
            signature: self.signature.clone(),
            structure: PhantomData,
        }
    }
}

impl<T> PartialEq for Signed<T> {
    fn eq(&self, other: &Self) -> bool {
        self.bytes == other.bytes
    }
}

impl<T> Eq for Signed<T> {}

impl<T> fmt::Debug for Signed<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Signed")
            .field("len", &self.bytes.len())
            .finish_non_exhaustive()
    }
}

/// A structure whose envelope verified against the expected key, together
/// with that envelope.
///
/// Only the `verify` methods of [`Signed`] create values of this type.
#[derive(Clone, PartialEq, Eq)]
pub struct Verified<T> {
    signed: Signed<T>,
    contents: T,
}

impl<T: Structure> Verified<T> {
    pub(crate) fn new(signed: Signed<T>, contents: T) -> Self {
        Self { signed, contents }
    }

    /// The verified contents.
    pub fn contents(&self) -> &T {
        &self.contents
    }

    /// The key id of the key that signed, which is the key passed to
    /// `verify`.
    pub fn signer(&self) -> KeyId {
        self.signed.signer_key_id()
    }

    /// The envelope bytes, for storing or forwarding.
    pub fn as_bytes(&self) -> &[u8] {
        self.signed.as_bytes()
    }

    /// The content id of the envelope bytes.
    pub fn content_id(&self) -> ContentId {
        self.signed.content_id()
    }

    /// The envelope, for passing on to a party that verifies it again.
    pub fn signed(&self) -> &Signed<T> {
        &self.signed
    }
}

impl<T: fmt::Debug> fmt::Debug for Verified<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Verified")
            .field("contents", &self.contents)
            .finish_non_exhaustive()
    }
}
