//! Connection statements: a node's signed proof that it agrees to serve an
//! account on a hub.

use ws_crypto::{SignatureAlgorithm, SigningKey, VerifyingKey};

use crate::{
    AccountId, Error, KeyId, ProviderId, UnixTime, base64, check_base_url as check_base_url_syntax,
    codec::{Reader, Writer, narrow},
    envelope::{
        self, Codec, ENVELOPE_HEADER_LEN, Signed, Structure, StructureType, Verified,
        private::Sealed,
    },
    ids::check_not_future,
    limits::{MAX_BASE_URL_LEN, MAX_CONNECTION_AGE_SECS, MAX_EXTENSION_LIST_LEN},
    object::{Extension, normalize_extensions, read_extensions, write_extensions},
};

/// The connection statement payload version this crate reads and writes.
pub const CONNECTION_STATEMENT_VERSION: u8 = 1;

/// Length of an encoded ML-DSA-65 verifying key: tag byte plus 1952 bytes.
const IDENTITY_KEY_LEN: usize = SignatureAlgorithm::MlDsa65.verifying_key_len();

/// A connection statement, signed by a node's ML-DSA-65 identity key,
/// that proves the node's operator agrees to serve an account on a hub.
///
/// The signer key id in the envelope is the provider id (the key id of
/// the node's identity key). The hub verifies it with the identity
/// verifying key the person gives in the connect code.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ConnectionStatement {
    hub_root_key_id: KeyId,
    account: AccountId,
    base_url: Vec<u8>,
    issued_at: UnixTime,
    extensions: Vec<Extension>,
}

/// A connection statement envelope that has not been verified.
pub type SignedConnectionStatement = Signed<ConnectionStatement>;

/// A connection statement whose signature and fields have been verified.
pub type VerifiedConnectionStatement = Verified<ConnectionStatement>;

impl ConnectionStatement {
    /// Builds a statement with no extensions.
    ///
    /// `base_url` must satisfy the base URL syntax of directory section 9.3
    /// and be at most 255 bytes. This crate checks the syntax; the hub's
    /// fetcher rules (HTTPS only, a DNS name, port 443, global addresses)
    /// are applied separately before any request.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] if `base_url` is empty or breaks the syntax,
    /// [`Error::OverLimit`] if it is longer than 255 bytes.
    pub fn new(
        hub_root_key_id: KeyId,
        account: AccountId,
        base_url: &[u8],
        issued_at: UnixTime,
    ) -> Result<Self, Error> {
        check_statement_url(base_url)?;
        Ok(Self {
            hub_root_key_id,
            account,
            base_url: base_url.to_vec(),
            issued_at,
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

    /// The key id of the hub root key this statement names.
    pub fn hub_root_key_id(&self) -> KeyId {
        self.hub_root_key_id
    }

    /// The account the node agrees to serve.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// The base URL of the node, as raw bytes.
    ///
    /// Syntax-checked by the crate's base URL grammar (directory section
    /// 9.3). The hub's fetcher rules must pass before any request.
    pub fn base_url(&self) -> &[u8] {
        &self.base_url
    }

    /// When the node signed, by the node's clock.
    pub fn issued_at(&self) -> UnixTime {
        self.issued_at
    }

    /// The extensions, sorted by type.
    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }

    /// Signs the statement with a node identity key.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `identity_key` is not ML-DSA-65,
    /// [`Error::OverLimit`] if the payload is too long, and
    /// [`Error::Signing`] if signing fails.
    pub fn sign(&self, identity_key: &SigningKey) -> Result<SignedConnectionStatement, Error> {
        envelope::sign(self, identity_key)
    }
}

/// Checks that `url` satisfies the base URL syntax of directory section 9.3
/// and is at most [`MAX_BASE_URL_LEN`] bytes.
fn check_statement_url(url: &[u8]) -> Result<(), Error> {
    if url.len() > MAX_BASE_URL_LEN {
        return Err(Error::OverLimit);
    }
    check_base_url_syntax(url)
}

impl Sealed for ConnectionStatement {}

impl Codec for ConnectionStatement {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(CONNECTION_STATEMENT_VERSION);
        w.bytes(self.hub_root_key_id.as_bytes());
        w.bytes(self.account.as_bytes());
        w.u8(narrow(self.base_url.len())?);
        w.bytes(&self.base_url);
        w.u64(self.issued_at.as_secs());
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != CONNECTION_STATEMENT_VERSION {
            return Err(Error::UnknownVersion);
        }
        let hub_root_key_id = KeyId::from_bytes(r.array()?);
        let account = AccountId::from_bytes(r.array()?);
        let url_len = usize::from(r.u8()?);
        if url_len == 0 {
            return Err(Error::Malformed);
        }
        let base_url = r.bytes(url_len)?;
        check_base_url_syntax(base_url)?;
        let issued_at = UnixTime::from_secs(r.u64()?);
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            hub_root_key_id,
            account,
            base_url: base_url.to_vec(),
            issued_at,
            extensions,
        })
    }
}

impl Structure for ConnectionStatement {
    const STRUCTURE_TYPE: StructureType = StructureType::ConnectionStatement;
}

impl Verified<ConnectionStatement> {
    /// The provider id: the key id of the identity key that signed.
    pub fn provider_id(&self) -> ProviderId {
        ProviderId::from_bytes(*self.signer().as_bytes())
    }
}

impl Signed<ConnectionStatement> {
    /// Verifies the connection statement.
    ///
    /// Steps from the decision, in order:
    /// 1. The key id of `identity_key` equals the envelope's signer key id.
    /// 2. The signature holds.
    /// 3. The account in the statement is `expected_account`.
    /// 4. The hub root key id in the statement is `expected_hub_root_key_id`.
    /// 5. `issued_at` is at most 300 seconds ahead of `now`, at most 3600
    ///    seconds behind it, and strictly newer than `last_accepted`.
    ///
    /// The base URL in the verified statement is syntax-checked only
    /// (directory section 9.3). The caller must apply the hub's fetcher
    /// rules before any request.
    ///
    /// # Errors
    ///
    /// In this order: [`Error::WrongStructureType`],
    /// [`Error::UnsupportedAlgorithm`], [`Error::WrongSigner`],
    /// [`Error::BadSignature`], payload errors, [`Error::WrongAccount`],
    /// [`Error::WrongAudience`] (for a wrong hub root key id),
    /// [`Error::NotYetValid`], [`Error::Expired`].
    pub fn verify(
        &self,
        identity_key: &VerifyingKey,
        expected_account: &AccountId,
        expected_hub_root_key_id: &KeyId,
        now: UnixTime,
        last_accepted: Option<UnixTime>,
    ) -> Result<VerifiedConnectionStatement, Error> {
        let statement = envelope::open(self, identity_key)?;
        if statement.account != *expected_account {
            return Err(Error::WrongAccount);
        }
        if statement.hub_root_key_id != *expected_hub_root_key_id {
            return Err(Error::WrongAudience);
        }
        // issued_at at most SKEW ahead of now.
        check_not_future(statement.issued_at, now)?;
        // issued_at at most MAX_CONNECTION_AGE_SECS behind now. Saturating
        // addition prevents wrap-around near the ends of the time range.
        if now.as_secs()
            > statement
                .issued_at
                .saturating_add(MAX_CONNECTION_AGE_SECS)
                .as_secs()
        {
            return Err(Error::Expired);
        }
        // Strictly newer than the last accepted issued_at.
        if let Some(last) = last_accepted
            && statement.issued_at.as_secs() <= last.as_secs()
        {
            return Err(Error::Expired);
        }
        Ok(Verified::new(self.clone(), statement))
    }
}

// --- Connect code ---

/// Maximum byte length of a connect code after base64url decoding: the
/// largest connection statement envelope (header 42, payload 8538,
/// signature 3310) plus the ML-DSA-65 verifying key (1953) = 13843.
const MAX_CONNECT_CODE_BYTES: usize = ENVELOPE_HEADER_LEN
    + 1
    + 32
    + 16
    + 1
    + MAX_BASE_URL_LEN
    + 8
    + MAX_EXTENSION_LIST_LEN
    + SignatureAlgorithm::MlDsa65.signature_len()
    + IDENTITY_KEY_LEN;

/// Encodes a connect code: the signed statement bytes followed by the
/// identity verifying key, in base64url without padding.
///
/// # Errors
///
/// [`Error::UnsupportedAlgorithm`] if `identity_key` is not ML-DSA-65.
pub fn encode_connect_code(
    statement: &SignedConnectionStatement,
    identity_key: &VerifyingKey,
) -> Result<String, Error> {
    if identity_key.algorithm() != SignatureAlgorithm::MlDsa65 {
        return Err(Error::UnsupportedAlgorithm);
    }
    let mut bytes = Vec::with_capacity(statement.as_bytes().len().saturating_add(IDENTITY_KEY_LEN));
    bytes.extend_from_slice(statement.as_bytes());
    bytes.extend_from_slice(identity_key.as_bytes());
    Ok(base64::encode(&bytes))
}

/// Decodes a connect code from its base64url text form.
///
/// Returns the signed statement envelope and the identity verifying key.
/// The statement is not verified: the caller must call
/// [`Signed::verify`] with the returned key and the expected account and
/// hub root key id.
///
/// Whitespace (space, tab, carriage return, line feed) is stripped before
/// decoding, so a code pasted from a terminal with line breaks is accepted.
///
/// # Errors
///
/// [`Error::OverLimit`] if the raw text is too long.
/// [`Error::Malformed`] if the text is not valid base64url after stripping
/// whitespace, the decoded bytes are too short for an envelope and a key,
/// or the envelope does not parse.
/// [`Error::UnknownVersion`] if the envelope version is not supported.
/// [`Error::UnsupportedAlgorithm`] if the envelope's signature algorithm
/// or the key tag is not ML-DSA-65.
pub fn decode_connect_code(text: &str) -> Result<(SignedConnectionStatement, VerifyingKey), Error> {
    // The exact base64url character count for MAX_CONNECT_CODE_BYTES.
    let max_chars = MAX_CONNECT_CODE_BYTES
        .checked_mul(4)
        .and_then(|n| n.checked_add(2))
        .ok_or(Error::OverLimit)?
        / 3;
    // Bound the raw text with room for whitespace of a wrapped paste.
    if text.len() > max_chars.checked_mul(2).ok_or(Error::OverLimit)? {
        return Err(Error::OverLimit);
    }
    // Strip ASCII whitespace, then check the exact encoded bound.
    let stripped: String = text
        .chars()
        .filter(|&c| !matches!(c, ' ' | '\t' | '\r' | '\n'))
        .collect();
    if stripped.len() > max_chars {
        return Err(Error::OverLimit);
    }
    let bytes = base64::decode(&stripped).ok_or(Error::Malformed)?;
    if bytes.len() < IDENTITY_KEY_LEN {
        return Err(Error::Malformed);
    }
    let split = bytes
        .len()
        .checked_sub(IDENTITY_KEY_LEN)
        .ok_or(Error::Malformed)?;
    let (envelope_bytes, key_bytes) = bytes.split_at_checked(split).ok_or(Error::Malformed)?;
    if envelope_bytes.is_empty() {
        return Err(Error::Malformed);
    }
    let signed = SignedConnectionStatement::from_bytes(envelope_bytes)?;
    let key = VerifyingKey::from_bytes(key_bytes).map_err(|_| Error::UnsupportedAlgorithm)?;
    Ok((signed, key))
}
