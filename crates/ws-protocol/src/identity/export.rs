//! The sealed account export: section 10.9 of `docs/protocol/identity.md`.
//!
//! The device asks for its account's export with a signed request whose
//! body carries a fresh ML-KEM-1024 encapsulation key. The hub answers with
//! a sealed export:
//!
//! 1. A preamble and an [`ExportHeader`], signed by the hub directory key,
//!    that names the hub, the account, the request it answers, the
//!    encapsulation key it encrypts to and the KEM ciphertext, followed by
//!    the hub key certificates of the signing key.
//! 2. The bundle in chunks, each sealed with XChaCha20-Poly1305 under a key
//!    derived from the KEM shared secret and the signed header. Each chunk
//!    authenticates its index and whether it is the last one, so a
//!    truncated, reordered or extended stream fails.
//!
//! The hub uses [`ExportHeader::new`], signs it, and seals the bundle with
//! [`ExportSealer`]. The device opens the answer with [`ExportOpener`],
//! which verifies the header against its [`HubKeyring`] before it decrypts
//! anything, or with [`open_sealed_export`] when it holds the whole answer.

use ws_crypto::{
    ContentHash, DecapsulationKey, EncapsulationKey, KemAlgorithm, KemCiphertext, SEAL_OVERHEAD,
    SigningKey, SymmetricKey,
};
use zeroize::Zeroizing;

use crate::{
    AccountId, Error, KeyId, UnixTime,
    codec::{Reader, Writer, narrow},
    directory::{HubKeyRole, HubKeyring},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    identity::{Audience, RequestSignature},
    ids::check_not_future,
    object::{Extension, normalize_extensions, read_extensions, write_extensions},
};

/// The export header payload version this crate reads and writes.
pub const EXPORT_HEADER_VERSION: u8 = 1;

/// The only KEM parameter set of an export recipient key.
pub const EXPORT_KEM_ALGORITHM: KemAlgorithm = KemAlgorithm::MlKem1024;

/// The context of the key derivation that turns the KEM shared secret and
/// the signed header into the key of the chunks.
pub const EXPORT_KEY_CONTEXT: &str = "whitespace/identity/v1/export-key";

/// The magic at the start of a sealed export.
pub const SEALED_EXPORT_MAGIC: [u8; 4] = *b"wsxb";

/// The version of the sealed export framing.
pub const SEALED_EXPORT_VERSION: u8 = 1;

/// The largest plaintext of one chunk, in bytes.
pub const MAX_EXPORT_CHUNK_LEN: usize = 65536;

/// The most hub key certificates a sealed export carries.
pub const MAX_EXPORT_CERTIFICATES: usize = 8;

/// The largest header or certificate envelope in the framing, in bytes.
const MAX_FRAMED_ENVELOPE_LEN: usize = 16384;

/// The prefix of the associated data of every chunk.
const CHUNK_AD_MAGIC: [u8; 4] = *b"wsxc";

/// Length of an encoded ML-KEM-1024 ciphertext, tag byte included.
const CIPHERTEXT_LEN: usize = EXPORT_KEM_ALGORITHM.ciphertext_len();

/// The id of a signed request: the BLAKE3 hash of its signature block
/// (section 10.5), exactly as the `Whitespace-Signature` header carries it
/// after base64url decoding.
///
/// The block holds the account, the key id, the time, the nonce and the
/// signature over the canonical form, which covers the audience, the
/// method, the path, the query and the body hash. A hub accepts each
/// block at most once (section 11), so the id names one accepted request.
pub fn request_id(signature: &RequestSignature) -> ContentHash {
    ContentHash::of(signature.as_bytes())
}

/// The hub's statement of which export it is sending: to which device key,
/// for which request, encrypted under which KEM ciphertext. Structure type
/// 22, signed by the hub directory key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportHeader {
    audience: Audience,
    account: AccountId,
    request: ContentHash,
    recipient: ContentHash,
    ciphertext: KemCiphertext,
    exported_at: UnixTime,
    extensions: Vec<Extension>,
}

/// An export header envelope that has not been verified.
pub type SignedExportHeader = Signed<ExportHeader>;

/// An export header whose signature and bindings have been verified.
pub type VerifiedExportHeader = Verified<ExportHeader>;

impl ExportHeader {
    /// Builds a header with no extensions.
    ///
    /// `request` is the [`request_id`] of the export request, `recipient`
    /// the encapsulation key from its body, and `ciphertext` the result of
    /// encapsulating to it.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `recipient` or `ciphertext` is
    /// not ML-KEM-1024.
    pub fn new(
        audience: Audience,
        account: AccountId,
        request: ContentHash,
        recipient: &EncapsulationKey,
        ciphertext: KemCiphertext,
        exported_at: UnixTime,
    ) -> Result<Self, Error> {
        if recipient.algorithm() != EXPORT_KEM_ALGORITHM
            || ciphertext.algorithm() != EXPORT_KEM_ALGORITHM
        {
            return Err(Error::UnsupportedAlgorithm);
        }
        Ok(Self {
            audience,
            account,
            request,
            recipient: ContentHash::of(recipient.as_bytes()),
            ciphertext,
            exported_at,
            extensions: Vec::new(),
        })
    }

    /// Replaces the extensions of the header.
    ///
    /// # Errors
    ///
    /// As for [`ObjectEntry::with_extensions`](crate::ObjectEntry::with_extensions).
    pub fn with_extensions(mut self, extensions: Vec<Extension>) -> Result<Self, Error> {
        self.extensions = normalize_extensions(extensions)?;
        Ok(self)
    }

    /// The hub's audience: the key id of its hub root key.
    pub fn audience(&self) -> Audience {
        self.audience
    }

    /// The exported account.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// The [`request_id`] of the request this export answers.
    pub fn request(&self) -> ContentHash {
        self.request
    }

    /// The BLAKE3 hash of the encapsulation key the export is encrypted to.
    pub fn recipient(&self) -> ContentHash {
        self.recipient
    }

    /// The KEM ciphertext.
    pub fn ciphertext(&self) -> &KemCiphertext {
        &self.ciphertext
    }

    /// When the export started, by the hub clock.
    pub fn exported_at(&self) -> UnixTime {
        self.exported_at
    }

    /// The extensions, sorted by type.
    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }

    /// Signs the header with the hub directory key.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `key` is not ML-DSA-65, and
    /// [`Error::Signing`] if signing fails.
    pub fn sign(&self, key: &SigningKey) -> Result<SignedExportHeader, Error> {
        envelope::sign(self, key)
    }
}

impl Sealed for ExportHeader {}

impl Codec for ExportHeader {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(EXPORT_HEADER_VERSION);
        w.bytes(self.audience.as_bytes());
        w.bytes(self.account.as_bytes());
        w.bytes(self.request.as_bytes());
        w.bytes(self.recipient.as_bytes());
        w.bytes(self.ciphertext.as_bytes());
        w.u64(self.exported_at.as_secs());
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != EXPORT_HEADER_VERSION {
            return Err(Error::UnknownVersion);
        }
        let audience = Audience::from_bytes(r.array()?);
        let account = AccountId::from_bytes(r.array()?);
        let request = ContentHash::from_bytes(&r.array::<32>()?).map_err(|_| Error::Malformed)?;
        let recipient = ContentHash::from_bytes(&r.array::<32>()?).map_err(|_| Error::Malformed)?;
        let ciphertext = r.bytes(CIPHERTEXT_LEN)?;
        let ciphertext = match KemCiphertext::from_bytes(ciphertext) {
            Ok(c) if c.algorithm() == EXPORT_KEM_ALGORITHM => c,
            _ => return Err(Error::UnsupportedAlgorithm),
        };
        let exported_at = UnixTime::from_secs(r.u64()?);
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            audience,
            account,
            request,
            recipient,
            ciphertext,
            exported_at,
            extensions,
        })
    }
}

impl Structure for ExportHeader {
    const STRUCTURE_TYPE: StructureType = StructureType::ExportHeader;
}

/// What the device expects of the export it asked for.
#[derive(Debug, Clone, Copy)]
pub struct ExpectedExport<'a> {
    /// The account the request asked for.
    pub account: AccountId,
    /// The [`request_id`] of the request the device sent.
    pub request: ContentHash,
    /// The encapsulation key the device put into the request.
    pub recipient: &'a EncapsulationKey,
}

/// Why a sealed export did not open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ExportOpenError {
    /// The header, or a hub key certificate, failed verification with this
    /// protocol error: for example [`Error::WrongSigner`] for a key the
    /// keyring does not hold as an active directory key,
    /// [`Error::BadSignature`] for a changed header, [`Error::WrongAudience`]
    /// for another hub, [`Error::WrongAccount`] for another account.
    #[error("the export header did not verify: {0}")]
    Header(Error),
    /// The header answers another request.
    #[error("the export answers another request")]
    WrongRequest,
    /// The header names another recipient key.
    #[error("the export is encrypted to another key")]
    WrongRecipient,
    /// The framing breaks the format.
    #[error("the sealed export is malformed")]
    Malformed,
    /// A chunk did not decrypt: it was changed, reordered, moved, or its
    /// last-chunk flag was changed.
    #[error("a chunk of the export failed authentication")]
    Tampered,
    /// The stream ended before the last chunk. The hub ends it this way
    /// when the export fails or runs past its deadline.
    #[error("the export is incomplete")]
    Incomplete,
    /// Bytes follow the last chunk.
    #[error("bytes follow the last chunk of the export")]
    TrailingBytes,
}

/// The associated data of chunk `index`.
fn chunk_ad(index: u64, last: bool) -> [u8; 13] {
    let [m0, m1, m2, m3] = CHUNK_AD_MAGIC;
    let [i0, i1, i2, i3, i4, i5, i6, i7] = index.to_be_bytes();
    [
        m0,
        m1,
        m2,
        m3,
        i0,
        i1,
        i2,
        i3,
        i4,
        i5,
        i6,
        i7,
        u8::from(last),
    ]
}

/// The chunk key: the KEM shared secret and the hash of the whole signed
/// header envelope, through the key derivation of `ws-crypto`.
fn chunk_key(shared_secret: &[u8; 32], header: &[u8]) -> SymmetricKey {
    ws_crypto::derive_key(
        EXPORT_KEY_CONTEXT,
        &[shared_secret, ContentHash::of(header).as_bytes()],
    )
}

/// The hub's side: frames the header and seals the chunks of one export.
pub struct ExportSealer {
    key: SymmetricKey,
    next: u64,
    finished: bool,
}

impl std::fmt::Debug for ExportSealer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExportSealer")
            .field("next", &self.next)
            .field("finished", &self.finished)
            .finish_non_exhaustive()
    }
}

impl ExportSealer {
    /// Encapsulates to `recipient` and returns the ciphertext with the
    /// shared secret, for [`ExportHeader::new`] and [`ExportSealer::start`].
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `recipient` is not ML-KEM-1024,
    /// [`Error::Signing`] if the random source fails.
    pub fn encapsulate(
        recipient: &EncapsulationKey,
    ) -> Result<(KemCiphertext, ws_crypto::SharedSecret), Error> {
        if recipient.algorithm() != EXPORT_KEM_ALGORITHM {
            return Err(Error::UnsupportedAlgorithm);
        }
        recipient.encapsulate().map_err(|_| Error::Signing)
    }

    /// Starts the export with the signed `header` made from the ciphertext
    /// that came with `shared_secret`, and the hub key certificates of the
    /// key that signed it. Returns the sealer and the bytes that open the
    /// stream: the preamble, the header and the certificates.
    ///
    /// # Errors
    ///
    /// [`Error::OverLimit`] for more than [`MAX_EXPORT_CERTIFICATES`]
    /// certificates or an envelope longer than the framing allows.
    pub fn start(
        header: &SignedExportHeader,
        shared_secret: &ws_crypto::SharedSecret,
        certificates: &[Vec<u8>],
    ) -> Result<(Self, Vec<u8>), Error> {
        if certificates.len() > MAX_EXPORT_CERTIFICATES {
            return Err(Error::OverLimit);
        }
        let mut w = Writer::new();
        w.bytes(&SEALED_EXPORT_MAGIC);
        w.u8(SEALED_EXPORT_VERSION);
        for envelope in
            std::iter::once(header.as_bytes()).chain(certificates.iter().map(|c| &c[..]))
        {
            if envelope.len() > MAX_FRAMED_ENVELOPE_LEN {
                return Err(Error::OverLimit);
            }
        }
        w.u32(narrow(header.as_bytes().len())?);
        w.bytes(header.as_bytes());
        w.u8(narrow(certificates.len())?);
        for certificate in certificates {
            w.u32(narrow(certificate.len())?);
            w.bytes(certificate);
        }
        let sealer = Self {
            key: chunk_key(shared_secret.as_bytes(), header.as_bytes()),
            next: 0,
            finished: false,
        };
        Ok((sealer, w.into_vec()))
    }

    /// Seals the next chunk of the bundle, `last` if no chunk follows, and
    /// returns its frame.
    ///
    /// # Errors
    ///
    /// [`Error::OverLimit`] if `plaintext` is longer than
    /// [`MAX_EXPORT_CHUNK_LEN`], or if the chunk would be the one at index
    /// `2^64 - 1` and not `last`; [`Error::Malformed`] after the last chunk;
    /// and [`Error::Signing`] if the random source fails.
    pub fn seal(&mut self, plaintext: &[u8], last: bool) -> Result<Vec<u8>, Error> {
        if self.finished {
            return Err(Error::Malformed);
        }
        if plaintext.len() > MAX_EXPORT_CHUNK_LEN || (self.next == u64::MAX && !last) {
            return Err(Error::OverLimit);
        }
        let sealed = self
            .key
            .seal(plaintext, &chunk_ad(self.next, last))
            .map_err(|_| Error::Signing)?;
        self.next = self.next.saturating_add(1);
        self.finished = last;
        let mut w = Writer::new();
        w.u8(u8::from(last));
        w.u32(narrow(sealed.len())?);
        w.bytes(&sealed);
        Ok(w.into_vec())
    }
}

enum Stage {
    Preamble,
    Header,
    Certificates {
        header: SignedExportHeader,
        left: u8,
    },
    Chunks,
    Done,
}

/// The device's side: verifies and decrypts a sealed export as its bytes
/// arrive.
///
/// [`push`](Self::push) takes the next bytes and returns the plaintext of
/// every chunk they complete. It verifies the header, with the hub key
/// certificates the export carries added to the keyring, before it returns
/// any plaintext. [`finish`](Self::finish) reports whether the stream
/// ended exactly after the last chunk. Plaintext returned before
/// [`finish`](Self::finish) succeeded is authentic but may be the start of
/// an export that never completes: keep it apart until then.
///
/// The opener keeps at most one incomplete item between calls: the
/// preamble, the header, a certificate or a chunk frame. To complete it,
/// it copies only the bytes that item still needs, then reads the
/// complete items of the rest of the input in place. So each byte is
/// copied at most once, the work is linear in the length of the stream
/// however it is split, and the working buffer never holds more than one
/// item.
///
/// The verification time is the `now` given to [`new`](Self::new), taken
/// once when the device starts to read the response, also for a download
/// that lasts past the end of a certificate.
pub struct ExportOpener<'a> {
    recipient: &'a DecapsulationKey,
    keyring: HubKeyring,
    expected: ExpectedExport<'a>,
    now: UnixTime,
    buffer: Vec<u8>,
    stage: Stage,
    key: Option<SymmetricKey>,
    next: u64,
    failed: Option<ExportOpenError>,
    /// Bytes copied into `buffer`, for the test that bounds the work.
    #[cfg(test)]
    copied: usize,
}

impl<'a> ExportOpener<'a> {
    /// An opener for the answer to the request `expected` describes, with
    /// the recipient's decapsulation key, a keyring that holds the hub
    /// root key whose key id is the hub's audience, and the device's
    /// current time.
    pub fn new(
        recipient: &'a DecapsulationKey,
        keyring: HubKeyring,
        expected: ExpectedExport<'a>,
        now: UnixTime,
    ) -> Self {
        Self {
            recipient,
            keyring,
            expected,
            now,
            buffer: Vec::new(),
            stage: Stage::Preamble,
            key: None,
            next: 0,
            failed: None,
            #[cfg(test)]
            copied: 0,
        }
    }

    /// The keyring, with the certificates the export carried added.
    pub fn keyring(&self) -> &HubKeyring {
        &self.keyring
    }

    /// Takes the next bytes of the stream and returns the plaintext of the
    /// chunks they complete, in order.
    ///
    /// Every buffer that held plaintext is wiped when it is dropped: the
    /// one returned, on success and on error, and each chunk's. The
    /// returned buffer is allocated once and never grows, so no
    /// reallocation leaves a copy behind.
    ///
    /// # Errors
    ///
    /// The first error of the stream. Every later call returns it again.
    pub fn push(&mut self, bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>, ExportOpenError> {
        if let Some(failed) = self.failed {
            return Err(failed);
        }
        // A chunk's plaintext is shorter than its frame, and this call
        // opens only frames that the buffer and `bytes` hold, so this
        // capacity holds all it opens.
        let mut plaintext = Zeroizing::new(Vec::with_capacity(
            self.buffer.len().saturating_add(bytes.len()),
        ));
        match self.read(bytes, &mut plaintext) {
            Ok(()) => Ok(plaintext),
            Err(err) => {
                self.failed = Some(err);
                self.buffer = Vec::new();
                Err(err)
            }
        }
    }

    /// Completes the incomplete item in the buffer, if any, with only as
    /// many bytes of `bytes` as it needs, then reads the complete items of
    /// the rest in place and keeps the incomplete end.
    fn read(&mut self, mut bytes: &[u8], plaintext: &mut Vec<u8>) -> Result<(), ExportOpenError> {
        if !self.buffer.is_empty() {
            loop {
                let need = self.needed(&self.buffer)?;
                if self.buffer.len() >= need {
                    break;
                }
                let take = need.saturating_sub(self.buffer.len()).min(bytes.len());
                let (head, tail) = bytes
                    .split_at_checked(take)
                    .ok_or(ExportOpenError::Malformed)?;
                self.buffer.reserve_exact(take);
                self.buffer.extend_from_slice(head);
                #[cfg(test)]
                {
                    self.copied += take;
                }
                bytes = tail;
                if bytes.is_empty() && self.buffer.len() < self.needed(&self.buffer)? {
                    return Ok(());
                }
            }
            // The buffer holds exactly one complete item.
            let item = std::mem::take(&mut self.buffer);
            let used = self.consume(&item, plaintext)?;
            if used != item.len() {
                return Err(ExportOpenError::Malformed);
            }
        }
        let used = self.consume(bytes, plaintext)?;
        self.keep(bytes.get(used..).ok_or(ExportOpenError::Malformed)?);
        Ok(())
    }

    /// How many bytes the next item takes, judged from `start`, the bytes
    /// of it that arrived: its whole length once its length prefix is in
    /// `start`, else the length of that prefix.
    fn needed(&self, start: &[u8]) -> Result<usize, ExportOpenError> {
        let prefixed = |prefix: usize, max: usize| -> Result<usize, ExportOpenError> {
            // The length is the last four bytes of the prefix.
            let Some(len) = start.get(..prefix).and_then(<[u8]>::last_chunk::<4>) else {
                return Ok(prefix);
            };
            let len = usize::try_from(u32::from_be_bytes(*len))
                .map_err(|_| ExportOpenError::Malformed)?;
            if len == 0 || len > max {
                return Err(ExportOpenError::Malformed);
            }
            prefix.checked_add(len).ok_or(ExportOpenError::Malformed)
        };
        match &self.stage {
            Stage::Preamble => Ok(5),
            // The envelope, then the count of certificates.
            Stage::Header => prefixed(4, MAX_FRAMED_ENVELOPE_LEN)?
                .checked_add(1)
                .ok_or(ExportOpenError::Malformed),
            Stage::Certificates { left: 0, .. } => Ok(0),
            Stage::Certificates { .. } => prefixed(4, MAX_FRAMED_ENVELOPE_LEN),
            Stage::Chunks => prefixed(5, MAX_EXPORT_CHUNK_LEN + SEAL_OVERHEAD),
            Stage::Done => Err(ExportOpenError::TrailingBytes),
        }
    }

    /// The capacity of the working buffer, for the test that bounds it.
    #[cfg(test)]
    fn buffer_capacity(&self) -> usize {
        self.buffer.capacity()
    }

    /// Keeps `rest`, the incomplete end of an input, for the next call.
    fn keep(&mut self, rest: &[u8]) {
        #[cfg(test)]
        {
            self.copied += rest.len();
        }
        self.buffer.extend_from_slice(rest);
    }

    /// Ends the stream.
    ///
    /// # Errors
    ///
    /// The error of an earlier [`push`](Self::push), else
    /// [`ExportOpenError::Incomplete`] if the last chunk has not arrived.
    pub fn finish(self) -> Result<(), ExportOpenError> {
        if let Some(failed) = self.failed {
            return Err(failed);
        }
        match self.stage {
            Stage::Done => Ok(()),
            _ => Err(ExportOpenError::Incomplete),
        }
    }

    /// Reads every complete item at the start of `input` and returns how
    /// many bytes they took.
    fn consume(&mut self, input: &[u8], plaintext: &mut Vec<u8>) -> Result<usize, ExportOpenError> {
        let mut pos = 0;
        loop {
            let rest = input.get(pos..).ok_or(ExportOpenError::Malformed)?;
            let used = match &mut self.stage {
                Stage::Preamble => {
                    let Some(&[m0, m1, m2, m3, version]) = rest.first_chunk::<5>() else {
                        return Ok(pos);
                    };
                    if [m0, m1, m2, m3] != SEALED_EXPORT_MAGIC || version != SEALED_EXPORT_VERSION {
                        return Err(ExportOpenError::Malformed);
                    }
                    self.stage = Stage::Header;
                    5
                }
                Stage::Header => {
                    let Some((envelope, used)) = framed(rest)? else {
                        return Ok(pos);
                    };
                    let Some(&count) = rest.get(used) else {
                        return Ok(pos);
                    };
                    if usize::from(count) > MAX_EXPORT_CERTIFICATES {
                        return Err(ExportOpenError::Malformed);
                    }
                    let header = SignedExportHeader::from_bytes(envelope)
                        .map_err(ExportOpenError::Header)?;
                    self.stage = Stage::Certificates {
                        header,
                        left: count,
                    };
                    used.checked_add(1).ok_or(ExportOpenError::Malformed)?
                }
                Stage::Certificates { header, left } => {
                    if let Some(remaining) = left.checked_sub(1) {
                        let Some((certificate, used)) = framed(rest)? else {
                            return Ok(pos);
                        };
                        self.keyring
                            .add(certificate, self.now)
                            .map_err(ExportOpenError::Header)?;
                        *left = remaining;
                        used
                    } else {
                        let header = header.clone();
                        self.key = Some(self.open_header(&header)?);
                        self.stage = Stage::Chunks;
                        0
                    }
                }
                Stage::Chunks => {
                    let Some(&[flag, l0, l1, l2, l3]) = rest.first_chunk::<5>() else {
                        return Ok(pos);
                    };
                    let last = match flag {
                        0 => false,
                        1 => true,
                        _ => return Err(ExportOpenError::Malformed),
                    };
                    // The chunk at the last index ends the stream.
                    if self.next == u64::MAX && !last {
                        return Err(ExportOpenError::Malformed);
                    }
                    let len = u32::from_be_bytes([l0, l1, l2, l3]);
                    let len = usize::try_from(len).map_err(|_| ExportOpenError::Malformed)?;
                    if !(SEAL_OVERHEAD..=MAX_EXPORT_CHUNK_LEN + SEAL_OVERHEAD).contains(&len) {
                        return Err(ExportOpenError::Malformed);
                    }
                    let end = len.checked_add(5).ok_or(ExportOpenError::Malformed)?;
                    let Some(sealed) = rest.get(5..end) else {
                        return Ok(pos);
                    };
                    let key = self.key.as_ref().ok_or(ExportOpenError::Malformed)?;
                    let opened = Zeroizing::new(
                        key.open(sealed, &chunk_ad(self.next, last))
                            .map_err(|_| ExportOpenError::Tampered)?,
                    );
                    plaintext.extend_from_slice(&opened);
                    self.next = self.next.saturating_add(1);
                    if last {
                        self.stage = Stage::Done;
                    }
                    end
                }
                Stage::Done => {
                    if rest.is_empty() {
                        return Ok(pos);
                    }
                    return Err(ExportOpenError::TrailingBytes);
                }
            };
            pos = pos.checked_add(used).ok_or(ExportOpenError::Malformed)?;
        }
    }

    /// Verifies the header and derives the chunk key.
    fn open_header(&self, header: &SignedExportHeader) -> Result<SymmetricKey, ExportOpenError> {
        let verified = header
            .verify(&self.keyring, self.now)
            .map_err(ExportOpenError::Header)?;
        let contents = verified.contents();
        if contents.audience != Audience::of(self.keyring.root_key()) {
            return Err(ExportOpenError::Header(Error::WrongAudience));
        }
        if contents.account != self.expected.account {
            return Err(ExportOpenError::Header(Error::WrongAccount));
        }
        if contents.request != self.expected.request {
            return Err(ExportOpenError::WrongRequest);
        }
        if contents.recipient != ContentHash::of(self.expected.recipient.as_bytes())
            || self.recipient.encapsulation_key().as_bytes() != self.expected.recipient.as_bytes()
        {
            return Err(ExportOpenError::WrongRecipient);
        }
        let shared = self
            .recipient
            .decapsulate(&contents.ciphertext)
            .map_err(|_| ExportOpenError::Tampered)?;
        Ok(chunk_key(shared.as_bytes(), header.as_bytes()))
    }
}

/// One length-prefixed envelope at the start of `buffer`, and how many
/// bytes it took, or `None` if it has not fully arrived.
fn framed(buffer: &[u8]) -> Result<Option<(&[u8], usize)>, ExportOpenError> {
    let Some(prefix) = buffer.first_chunk::<4>() else {
        return Ok(None);
    };
    let len =
        usize::try_from(u32::from_be_bytes(*prefix)).map_err(|_| ExportOpenError::Malformed)?;
    if len == 0 || len > MAX_FRAMED_ENVELOPE_LEN {
        return Err(ExportOpenError::Malformed);
    }
    let end = len.checked_add(4).ok_or(ExportOpenError::Malformed)?;
    Ok(buffer.get(4..end).map(|envelope| (envelope, end)))
}

/// Checks that the hub may sign an export header dated `at` with the
/// directory key `id` that `keyring` knows from the certificates the
/// export will carry: the key is usable for the directory role and active
/// at `at`, and `at` lies within its certified time, from the earliest
/// issued at up to but not including the latest valid until.
///
/// The hub calls it for each export with the hub clock reading that the
/// header carries, before it answers. It allows none of the clock skew
/// that [`Signed::<ExportHeader>::verify`] allows a device, so a device
/// whose verification time is up to that skew away from the hub clock
/// still accepts the header.
///
/// # Errors
///
/// [`Error::WrongSigner`] if the key is unknown, of another role, retired,
/// revoked, or not certified at `at`.
pub fn check_export_signer(keyring: &HubKeyring, id: &KeyId, at: UnixTime) -> Result<(), Error> {
    let standing = keyring.usable(HubKeyRole::Directory, id, at)?;
    standing.check_answered(at)?;
    if at < standing.issued_from() || at >= standing.valid_until() {
        return Err(Error::WrongSigner);
    }
    Ok(())
}

impl Signed<ExportHeader> {
    /// Verifies the envelope with the hub directory key that its signer
    /// key id names in `keyring`, and checks that the key was certified
    /// and active when it signed and that `exported_at` is not more than
    /// the clock skew after `now`.
    ///
    /// It does not check what the header binds: the audience, the
    /// account, the request and the recipient. [`ExportOpener`] does.
    ///
    /// # Errors
    ///
    /// The envelope and payload errors, [`Error::WrongSigner`] if the
    /// keyring holds no usable active directory key with that key id, and
    /// [`Error::NotYetValid`] for an `exported_at` in the future.
    pub fn verify(
        &self,
        keyring: &HubKeyring,
        now: UnixTime,
    ) -> Result<VerifiedExportHeader, Error> {
        let signer = keyring.usable(HubKeyRole::Directory, &self.signer_key_id(), now);
        let header: ExportHeader = envelope::open_with(self, signer.map(|s| s.key()))?;
        signer?.check_answered(header.exported_at)?;
        check_not_future(header.exported_at, now)?;
        Ok(Verified::new(self.clone(), header))
    }
}

/// Verifies and decrypts a whole sealed export, see [`ExportOpener`].
///
/// # Errors
///
/// As for [`ExportOpener::push`] and [`ExportOpener::finish`].
pub fn open_sealed_export(
    bytes: &[u8],
    recipient: &DecapsulationKey,
    keyring: HubKeyring,
    expected: ExpectedExport<'_>,
    now: UnixTime,
) -> Result<Zeroizing<Vec<u8>>, ExportOpenError> {
    let mut opener = ExportOpener::new(recipient, keyring, expected, now);
    let plaintext = opener.push(bytes)?;
    opener.finish()?;
    Ok(plaintext)
}

#[cfg(test)]
mod tests {
    use ws_crypto::{KemAlgorithm, SignatureAlgorithm};

    use super::*;
    use crate::directory::{HubKeyCertificate, HubKeyState};

    const NOW: u64 = 1_800_000_000;

    /// The start of a sealed export: what the device holds and expects,
    /// the sealer for its chunks, and the bytes that open the stream.
    struct Sealed {
        recipient: DecapsulationKey,
        keyring: HubKeyring,
        account: AccountId,
        request: ContentHash,
        sealer: ExportSealer,
        opening: Vec<u8>,
    }

    fn start() -> Sealed {
        let root =
            SigningKey::generate(SignatureAlgorithm::MlDsa87).unwrap_or_else(|e| panic!("{e}"));
        let directory =
            SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|e| panic!("{e}"));
        let certificate = HubKeyCertificate::new(
            HubKeyRole::Directory,
            directory.verifying_key(),
            UnixTime::from_secs(NOW - 10),
            UnixTime::from_secs(NOW + 86_400),
            HubKeyState::Active,
        )
        .and_then(|c| c.sign(&root))
        .unwrap_or_else(|e| panic!("{e}"))
        .as_bytes()
        .to_vec();
        let recipient =
            DecapsulationKey::generate(KemAlgorithm::MlKem1024).unwrap_or_else(|e| panic!("{e}"));
        let account = AccountId::from_bytes([3; 16]);
        let request = ContentHash::of(b"a request");
        let (ciphertext, shared) = ExportSealer::encapsulate(recipient.encapsulation_key())
            .unwrap_or_else(|e| panic!("{e}"));
        let header = ExportHeader::new(
            Audience::of(root.verifying_key()),
            account,
            request,
            recipient.encapsulation_key(),
            ciphertext,
            UnixTime::from_secs(NOW),
        )
        .and_then(|h| h.sign(&directory))
        .unwrap_or_else(|e| panic!("{e}"));
        let (sealer, opening) =
            ExportSealer::start(&header, &shared, &[certificate]).unwrap_or_else(|e| panic!("{e}"));
        let keyring = HubKeyring::new(root.verifying_key()).unwrap_or_else(|e| panic!("{e}"));
        Sealed {
            recipient,
            keyring,
            account,
            request,
            sealer,
            opening,
        }
    }

    fn opener(sealed: &Sealed) -> ExportOpener<'_> {
        ExportOpener::new(
            &sealed.recipient,
            sealed.keyring.clone(),
            ExpectedExport {
                account: sealed.account,
                request: sealed.request,
                recipient: sealed.recipient.encapsulation_key(),
            },
            UnixTime::from_secs(NOW),
        )
    }

    #[test]
    fn opening_copies_each_byte_a_bounded_number_of_times() {
        let mut sealed = start();
        let mut stream = sealed.opening.clone();
        let chunks = 256;
        let piece = vec![0x5a; 4096];
        for i in 0..chunks {
            let frame = sealed
                .sealer
                .seal(&piece, i + 1 == chunks)
                .unwrap_or_else(|e| panic!("{e}"));
            stream.extend_from_slice(&frame);
        }

        // The whole stream at once: nothing is copied into the buffer.
        let mut whole = opener(&sealed);
        let plaintext = whole.push(&stream).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(plaintext.len(), chunks * piece.len());
        assert_eq!(whole.copied, 0);
        assert_eq!(whole.finish(), Ok(()));

        // In pieces that split every frame: each byte enters the buffer at
        // most once.
        for split in [1000, 7, 65_000] {
            let mut pieces = opener(&sealed);
            let mut opened = 0;
            for part in stream.chunks(split) {
                opened += pieces.push(part).unwrap_or_else(|e| panic!("{e}")).len();
            }
            assert_eq!(opened, chunks * piece.len());
            assert!(
                pieces.copied <= stream.len(),
                "{} bytes copied for {} bytes in pieces of {split}",
                pieces.copied,
                stream.len()
            );
            assert_eq!(pieces.finish(), Ok(()));
        }
    }

    #[test]
    fn one_byte_then_the_rest_keeps_at_most_one_frame() {
        let mut sealed = start();
        let mut stream = sealed.opening.clone();
        let chunks = 64;
        let piece = vec![0xa5; MAX_EXPORT_CHUNK_LEN];
        for i in 0..chunks {
            let frame = sealed
                .sealer
                .seal(&piece, i + 1 == chunks)
                .unwrap_or_else(|e| panic!("{e}"));
            stream.extend_from_slice(&frame);
        }
        let frame = MAX_EXPORT_CHUNK_LEN + SEAL_OVERHEAD + 5;
        let one_frame = frame.max(sealed.opening.len());

        // The preamble's first byte alone, then everything else.
        let mut opener = opener(&sealed);
        assert_eq!(opener.push(&stream[..1]).map(|p| p.len()), Ok(0));
        let opened = opener.push(&stream[1..]).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(opened.len(), chunks * piece.len());
        assert!(
            opener.buffer_capacity() <= one_frame,
            "a buffer of {} bytes for frames of {one_frame}",
            opener.buffer_capacity()
        );
        assert!(opener.copied <= 5, "{} bytes copied", opener.copied);
        assert_eq!(opener.finish(), Ok(()));

        // The same split in the middle of the stream: one byte of a chunk
        // frame, then the rest.
        let at = sealed.opening.len() + frame + 1;
        let mut opener = self::opener(&sealed);
        let first = opener.push(&stream[..at]).unwrap_or_else(|e| panic!("{e}"));
        let rest = opener.push(&stream[at..]).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(first.len() + rest.len(), chunks * piece.len());
        assert!(
            opener.buffer_capacity() <= one_frame,
            "a buffer of {} bytes for frames of {one_frame}",
            opener.buffer_capacity()
        );
        assert!(opener.copied <= frame, "{} bytes copied", opener.copied);
        assert_eq!(opener.finish(), Ok(()));
    }

    #[test]
    fn the_chunk_at_the_last_index_must_be_last() {
        let mut sealed = start();
        sealed.sealer.next = u64::MAX;
        assert_eq!(sealed.sealer.seal(b"more", false), Err(Error::OverLimit));
        assert!(sealed.sealer.seal(b"end", true).is_ok());

        // A frame at that index that claims more follows, sealed with the
        // right key: the opener refuses it before it decrypts.
        let sealed = start();
        let frame = {
            let mut w = Writer::new();
            let body = sealed
                .sealer
                .key
                .seal(b"more", &chunk_ad(u64::MAX, false))
                .unwrap_or_else(|e| panic!("{e}"));
            w.u8(0);
            w.u32(narrow(body.len()).unwrap_or_else(|e| panic!("{e}")));
            w.bytes(&body);
            w.into_vec()
        };
        let mut opener = opener(&sealed);
        assert_eq!(opener.push(&sealed.opening).map(|p| p.len()), Ok(0));
        opener.next = u64::MAX;
        assert_eq!(opener.push(&frame), Err(ExportOpenError::Malformed));
    }
}
