//! Signed API requests: the app signs every request to the hub with its
//! device key.
//!
//! The signature covers a canonical form of the request that both sides
//! build from the parts of the HTTP request: method, path, query and a hash
//! of the body, plus the audience, the account, the signer's key id, the
//! time and a random nonce. The canonical form never travels. Only the
//! fields the server cannot know travel, together with the signature, in
//! one header, [`SIGNATURE_HEADER`].

use core::fmt;

use ws_crypto::{ContentHash, Signature, SigningContext, SigningKey, VerifyingKey};

use crate::{
    AccountId, Error, KeyId, UnixTime, base64,
    codec::{Reader, Writer, narrow},
    envelope::SIGNATURE_ALGORITHM,
    ids::encode_hex,
    limits::{
        MAX_CLOCK_SKEW_SECS, MAX_METHOD_LEN, MAX_PATH_LEN, MAX_QUERY_LEN, MAX_QUERY_PAIRS,
        MAX_SIGNATURE_HEADER_LEN,
    },
};

/// The name of the HTTP header that carries the request signature. HTTP
/// header names are case-insensitive.
pub const SIGNATURE_HEADER: &str = "whitespace-signature";

/// The first four bytes of every canonical request: ASCII `wsrq`.
pub const REQUEST_MAGIC: [u8; 4] = *b"wsrq";

/// The version of the canonical request and of the signature header that
/// this crate reads and writes.
pub const REQUEST_VERSION: u8 = 1;

/// The signing context of a request signature.
pub const REQUEST_CONTEXT: SigningContext =
    SigningContext::new(b"whitespace/identity/v1/api-request");

/// The signing context of a staff request signature, `docs/protocol/staff.md`.
pub const STAFF_REQUEST_CONTEXT: SigningContext =
    SigningContext::new(b"whitespace/staff/v1/api-request");

/// Whom a signed request speaks for. Both use the same canonical form and
/// header; each signs under its own context, so a signature of one never
/// verifies as the other, whichever keys a server holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestDomain {
    /// An account, signed by one of its device keys, under [`REQUEST_CONTEXT`].
    Account,
    /// A staff member, signed by one of their staff keys, under
    /// [`STAFF_REQUEST_CONTEXT`]. The account field holds the staff
    /// member's id.
    Staff,
}

impl RequestDomain {
    const fn context(self) -> &'static SigningContext {
        match self {
            RequestDomain::Account => &REQUEST_CONTEXT,
            RequestDomain::Staff => &STAFF_REQUEST_CONTEXT,
        }
    }
}

/// Length of the signature header block before the signature, in bytes:
/// version, account, key id, time and nonce.
pub const SIGNATURE_BLOCK_HEADER_LEN: usize = 1 + 16 + 32 + 8 + 16;

/// `ws-crypto` tag byte of an ML-DSA-65 signature.
const ML_DSA_65_SIGNATURE_TAG: u8 = 0x32;
/// `ws-crypto` tag byte of an ML-DSA-87 signature.
const ML_DSA_87_SIGNATURE_TAG: u8 = 0x42;

/// Names the service a request is for, so that a request for one service
/// cannot be replayed to another: the [`KeyId`] of the service's identity
/// key.
///
/// For the hub that is the hub root key that ships with the app. For a
/// storage provider it is the provider identity key, so the audience equals
/// the [`ProviderId`](crate::ProviderId).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Audience([u8; 32]);

impl Audience {
    /// The audience of the service whose identity key is `key`.
    pub fn of(key: &VerifyingKey) -> Self {
        Self(*KeyId::of(key).as_bytes())
    }

    /// Wraps 32 bytes received from elsewhere.
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// The 32 bytes.
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl From<crate::ProviderId> for Audience {
    fn from(provider: crate::ProviderId) -> Self {
        Self(*provider.as_bytes())
    }
}

impl fmt::Debug for Audience {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Audience({})", encode_hex(&self.0))
    }
}

/// The 16 random bytes that make each signed request unique, for replay
/// protection.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RequestNonce([u8; 16]);

impl RequestNonce {
    /// A fresh nonce from the operating system random source.
    ///
    /// # Errors
    ///
    /// [`Error::Signing`] if the random source fails.
    pub fn generate() -> Result<Self, Error> {
        ws_crypto::random_bytes()
            .map(Self)
            .map_err(|_| Error::Signing)
    }

    /// Wraps 16 bytes. A signer must draw them from a secure random source
    /// and never use them twice.
    pub const fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    /// The 16 bytes.
    pub const fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}

impl fmt::Debug for RequestNonce {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RequestNonce({})", encode_hex(&self.0))
    }
}

/// The parts of an HTTP request that the signature covers.
///
/// `path` and `query` are the request target as sent: the path up to the
/// first `?`, and the query after it without the `?`, empty if there is
/// none. Use the raw, still percent-encoded forms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HttpRequest<'a> {
    /// The method, such as `GET`.
    pub method: &'a str,
    /// The path, starting with `/`, exactly as sent.
    pub path: &'a str,
    /// The query string without the `?`, exactly as sent.
    pub query: &'a str,
    /// BLAKE3 of the body. An empty or missing body hashes as zero bytes.
    pub body_hash: ContentHash,
}

impl<'a> HttpRequest<'a> {
    /// The request with the hash of `body`.
    pub fn new(method: &'a str, path: &'a str, query: &'a str, body: &[u8]) -> Self {
        Self {
            method,
            path,
            query,
            body_hash: ContentHash::of(body),
        }
    }
}

/// The canonical form of a query string: name and value pairs,
/// percent-decoded, with `+` read as a space, ordered by name. Pairs with
/// the same name keep the order in which they were sent.
///
/// Two query strings with the same canonical form mean the same to a
/// server that reads them as `application/x-www-form-urlencoded` and
/// treats parameters with different names as unordered, which the
/// specification requires.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CanonicalQuery {
    pairs: Vec<(Vec<u8>, Vec<u8>)>,
}

impl CanonicalQuery {
    /// Parses a raw query string, without the `?`.
    ///
    /// # Errors
    ///
    /// In this order: [`Error::OverLimit`] if `raw` is longer than
    /// [`MAX_QUERY_LEN`], [`Error::Malformed`] for a byte outside `!` to `~`
    /// or a `#`, then for each pair in turn [`Error::OverLimit`] once there
    /// are more than [`MAX_QUERY_PAIRS`] pairs and [`Error::Malformed`] for
    /// a `%` that is not followed by two hex digits.
    pub fn parse(raw: &str) -> Result<Self, Error> {
        let raw = raw.as_bytes();
        if raw.len() > MAX_QUERY_LEN {
            return Err(Error::OverLimit);
        }
        if raw.iter().any(|&b| !is_visible(b) || b == b'#') {
            return Err(Error::Malformed);
        }
        let mut pairs = Vec::new();
        for piece in raw.split(|&b| b == b'&').filter(|p| !p.is_empty()) {
            if pairs.len() == MAX_QUERY_PAIRS {
                return Err(Error::OverLimit);
            }
            let (name, value) = match piece.iter().position(|&b| b == b'=') {
                Some(i) => match piece.split_at_checked(i) {
                    Some((name, [_, value @ ..])) => (name, value),
                    _ => return Err(Error::Malformed),
                },
                None => (piece, &[][..]),
            };
            pairs.push((form_decode(name)?, form_decode(value)?));
        }
        // A stable sort keeps repeated names in the order they were sent.
        pairs.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(Self { pairs })
    }

    /// The pairs, ordered by name.
    pub fn pairs(&self) -> &[(Vec<u8>, Vec<u8>)] {
        &self.pairs
    }

    fn write(&self, w: &mut Writer) -> Result<(), Error> {
        w.u16(narrow(self.pairs.len())?);
        for (name, value) in &self.pairs {
            w.u16(narrow(name.len())?);
            w.bytes(name);
            w.u16(narrow(value.len())?);
            w.bytes(value);
        }
        Ok(())
    }
}

const fn is_visible(b: u8) -> bool {
    matches!(b, 0x21..=0x7e)
}

/// Decodes one name or value of `application/x-www-form-urlencoded`: `+`
/// is a space and `%` starts a two-digit hex escape in either case.
fn form_decode(bytes: &[u8]) -> Result<Vec<u8>, Error> {
    fn digit(b: u8) -> Option<u8> {
        char::from(b)
            .to_digit(16)
            .and_then(|d| u8::try_from(d).ok())
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while let Some((&b, tail)) = rest.split_first() {
        rest = tail;
        match b {
            b'+' => out.push(b' '),
            b'%' => {
                let [high, low, tail @ ..] = rest else {
                    return Err(Error::Malformed);
                };
                let (Some(high), Some(low)) = (digit(*high), digit(*low)) else {
                    return Err(Error::Malformed);
                };
                out.push((high << 4) | low);
                rest = tail;
            }
            other => out.push(other),
        }
    }
    Ok(out)
}

fn check_method(method: &str) -> Result<(), Error> {
    if method.is_empty() {
        return Err(Error::Malformed);
    }
    if method.len() > MAX_METHOD_LEN {
        return Err(Error::OverLimit);
    }
    if !method.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(Error::Malformed);
    }
    Ok(())
}

fn check_path(path: &str) -> Result<(), Error> {
    if path.len() > MAX_PATH_LEN {
        return Err(Error::OverLimit);
    }
    if !path.starts_with('/') {
        return Err(Error::Malformed);
    }
    if path
        .bytes()
        .any(|b| !is_visible(b) || b == b'?' || b == b'#')
    {
        return Err(Error::Malformed);
    }
    Ok(())
}

/// The bytes a request signature covers.
///
/// Exposed so that a signer that keeps its key elsewhere, such as in a
/// hardware key store, can sign them with [`REQUEST_CONTEXT`], and so that
/// other implementations can compare. [`RequestSignature::sign`] and
/// [`RequestSignature::verify`] build the same bytes.
///
/// # Errors
///
/// In this order: the method errors ([`Error::Malformed`] if it is empty,
/// [`Error::OverLimit`] above [`MAX_METHOD_LEN`], [`Error::Malformed`] for
/// a byte other than `A` to `Z`), the path errors ([`Error::OverLimit`]
/// above [`MAX_PATH_LEN`], [`Error::Malformed`] if it does not start with
/// `/` or holds a byte outside `!` to `~`, a `?` or a `#`), then the errors
/// of [`CanonicalQuery::parse`].
pub fn canonical_request(
    audience: &Audience,
    account: &AccountId,
    key_id: &KeyId,
    time: UnixTime,
    nonce: &RequestNonce,
    request: &HttpRequest<'_>,
) -> Result<Vec<u8>, Error> {
    check_method(request.method)?;
    check_path(request.path)?;
    let query = CanonicalQuery::parse(request.query)?;
    let mut w = Writer::new();
    w.bytes(&REQUEST_MAGIC);
    w.u8(REQUEST_VERSION);
    w.bytes(audience.as_bytes());
    w.bytes(account.as_bytes());
    w.bytes(key_id.as_bytes());
    w.u64(time.as_secs());
    w.bytes(nonce.as_bytes());
    w.bytes(request.body_hash.as_bytes());
    w.u8(narrow(request.method.len())?);
    w.bytes(request.method.as_bytes());
    w.u16(narrow(request.path.len())?);
    w.bytes(request.path.as_bytes());
    query.write(&mut w)?;
    Ok(w.into_vec())
}

/// The value of the signature header of a request, parsed but not
/// verified.
///
/// The header value is the base64url encoding, without padding, of a
/// block: version, account, signer key id, time, nonce and signature. Only
/// the account and the key id can be read before verification, to look up
/// the device key. [`RequestSignature::verify`] checks everything else and
/// returns a [`VerifiedRequest`].
#[derive(Clone, PartialEq, Eq)]
pub struct RequestSignature {
    block: Box<[u8]>,
    account: AccountId,
    signer: KeyId,
    time: UnixTime,
    nonce: RequestNonce,
    signature: Signature,
}

impl RequestSignature {
    /// Signs `request` for `audience` with the device key `key` of
    /// `account`, at `time`, with a fresh nonce.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `key` is not ML-DSA-65, the
    /// errors of [`canonical_request`], and [`Error::Signing`] if the
    /// random source or signing fails.
    pub fn sign(
        key: &SigningKey,
        account: AccountId,
        audience: &Audience,
        request: &HttpRequest<'_>,
        time: UnixTime,
    ) -> Result<Self, Error> {
        Self::sign_with_nonce(
            key,
            account,
            audience,
            request,
            time,
            RequestNonce::generate()?,
        )
    }

    /// As [`sign`](Self::sign), with a nonce the caller chose. The nonce
    /// must come from a secure random source and must never be used twice:
    /// the server rejects the second request with the same nonce.
    ///
    /// # Errors
    ///
    /// As for [`sign`](Self::sign).
    pub fn sign_with_nonce(
        key: &SigningKey,
        account: AccountId,
        audience: &Audience,
        request: &HttpRequest<'_>,
        time: UnixTime,
        nonce: RequestNonce,
    ) -> Result<Self, Error> {
        Self::sign_in(
            RequestDomain::Account,
            key,
            account,
            audience,
            request,
            time,
            nonce,
        )
    }

    /// As [`sign_with_nonce`](Self::sign_with_nonce), for `domain`. For
    /// [`RequestDomain::Staff`], `account` is the staff member's id.
    ///
    /// # Errors
    ///
    /// As for [`sign`](Self::sign).
    pub fn sign_in(
        domain: RequestDomain,
        key: &SigningKey,
        account: AccountId,
        audience: &Audience,
        request: &HttpRequest<'_>,
        time: UnixTime,
        nonce: RequestNonce,
    ) -> Result<Self, Error> {
        if key.algorithm() != SIGNATURE_ALGORITHM {
            return Err(Error::UnsupportedAlgorithm);
        }
        let key_id = KeyId::of(key.verifying_key());
        let message = canonical_request(audience, &account, &key_id, time, &nonce, request)?;
        let signature = key
            .sign(domain.context(), &message)
            .map_err(|_| Error::Signing)?;
        let mut w = Writer::new();
        w.u8(REQUEST_VERSION);
        w.bytes(account.as_bytes());
        w.bytes(key_id.as_bytes());
        w.u64(time.as_secs());
        w.bytes(nonce.as_bytes());
        w.bytes(signature.as_bytes());
        Self::from_block(&w.into_vec())
    }

    /// Parses the value of the signature header.
    ///
    /// # Errors
    ///
    /// In this order: [`Error::OverLimit`] if the value is longer than
    /// [`MAX_SIGNATURE_HEADER_LEN`], [`Error::Malformed`] if it is not
    /// strict base64url without padding or the block is shorter than
    /// [`SIGNATURE_BLOCK_HEADER_LEN`], [`Error::UnknownVersion`] for a
    /// version other than 1, [`Error::Malformed`] if no signature follows
    /// or an ML-DSA signature has the wrong length, and
    /// [`Error::UnsupportedAlgorithm`] for any other signature tag.
    pub fn from_header(value: &str) -> Result<Self, Error> {
        if value.len() > MAX_SIGNATURE_HEADER_LEN {
            return Err(Error::OverLimit);
        }
        let block = base64::decode(value).ok_or(Error::Malformed)?;
        Self::from_block(&block)
    }

    /// Parses the signature header from all values a request carries for
    /// [`SIGNATURE_HEADER`], as raw bytes.
    ///
    /// # Errors
    ///
    /// [`Error::MissingSignature`] if there is none, [`Error::Malformed`]
    /// if there is more than one or the value is not ASCII, then the errors
    /// of [`from_header`](Self::from_header).
    pub fn from_header_values<'a, I>(values: I) -> Result<Self, Error>
    where
        I: IntoIterator<Item = &'a [u8]>,
    {
        let mut values = values.into_iter();
        let value = values.next().ok_or(Error::MissingSignature)?;
        if values.next().is_some() {
            return Err(Error::Malformed);
        }
        if value.len() > MAX_SIGNATURE_HEADER_LEN {
            return Err(Error::OverLimit);
        }
        let text = core::str::from_utf8(value).map_err(|_| Error::Malformed)?;
        Self::from_header(text)
    }

    fn from_block(block: &[u8]) -> Result<Self, Error> {
        if block.len() < SIGNATURE_BLOCK_HEADER_LEN {
            return Err(Error::Malformed);
        }
        let mut r = Reader::new(block);
        if r.u8()? != REQUEST_VERSION {
            return Err(Error::UnknownVersion);
        }
        let account = AccountId::from_bytes(r.array()?);
        let signer = KeyId::from_bytes(r.array()?);
        let time = UnixTime::from_secs(r.u64()?);
        let nonce = RequestNonce::from_bytes(r.array()?);
        let signature_bytes = r.remaining();
        let signature = match signature_bytes.first() {
            None => return Err(Error::Malformed),
            Some(&ML_DSA_65_SIGNATURE_TAG | &ML_DSA_87_SIGNATURE_TAG) => {
                Signature::from_bytes(signature_bytes).map_err(|_| Error::Malformed)?
            }
            Some(_) => return Err(Error::UnsupportedAlgorithm),
        };
        Ok(Self {
            block: block.into(),
            account,
            signer,
            time,
            nonce,
            signature,
        })
    }

    /// The header value: the block in base64url without padding.
    pub fn to_header_value(&self) -> String {
        base64::encode(&self.block)
    }

    /// The decoded block, exactly as parsed or signed.
    pub fn as_bytes(&self) -> &[u8] {
        &self.block
    }

    /// The account the block claims. Unverified: use it only to look up
    /// the device key, then call [`verify`](Self::verify).
    pub fn claimed_account(&self) -> AccountId {
        self.account
    }

    /// The key id the block claims as signer. Unverified: use it only to
    /// look up the device key, then call [`verify`](Self::verify).
    pub fn signer_key_id(&self) -> KeyId {
        self.signer
    }

    /// The time the block claims, by the signing device's clock.
    /// Unverified: a server that stored an accepted request verifies it
    /// again later with this time as `now`, so that the time window of
    /// [`verify`](Self::verify) holds as it did when it accepted it.
    pub fn claimed_time(&self) -> UnixTime {
        self.time
    }

    /// Verifies the signature of `request` with the device key
    /// `device_key` of `account`, for `audience`, at `now`.
    ///
    /// The caller gets `device_key` from its record of certified, not
    /// revoked device keys of `account`, by [`claimed_account`] and
    /// [`signer_key_id`]. The audience is the caller's own, never one the
    /// request names. A request for another audience, or with any other
    /// part changed, fails with [`Error::BadSignature`].
    ///
    /// Success does not make the request acceptable yet: the caller must
    /// then run its replay check, see [`VerifiedRequest`].
    ///
    /// [`claimed_account`]: Self::claimed_account
    /// [`signer_key_id`]: Self::signer_key_id
    ///
    /// # Errors
    ///
    /// In this order: [`Error::UnsupportedAlgorithm`] if `device_key` or
    /// the signature is not ML-DSA-65, [`Error::WrongSigner`] if the key id
    /// is not the key id of `device_key`, [`Error::WrongAccount`] if the
    /// account is not `account`, the errors of [`canonical_request`],
    /// [`Error::BadSignature`], then [`Error::NotYetValid`] if the time is
    /// more than [`MAX_CLOCK_SKEW_SECS`] after `now` and [`Error::Expired`]
    /// if it is more than that before `now`.
    pub fn verify(
        &self,
        device_key: &VerifyingKey,
        account: &AccountId,
        audience: &Audience,
        request: &HttpRequest<'_>,
        now: UnixTime,
    ) -> Result<VerifiedRequest, Error> {
        self.verify_in(
            RequestDomain::Account,
            device_key,
            account,
            audience,
            request,
            now,
        )
    }

    /// As [`verify`](Self::verify), for `domain`. A request signed for the
    /// other domain fails with [`Error::BadSignature`].
    ///
    /// # Errors
    ///
    /// As for [`verify`](Self::verify).
    pub fn verify_in(
        &self,
        domain: RequestDomain,
        device_key: &VerifyingKey,
        account: &AccountId,
        audience: &Audience,
        request: &HttpRequest<'_>,
        now: UnixTime,
    ) -> Result<VerifiedRequest, Error> {
        if device_key.algorithm() != SIGNATURE_ALGORITHM
            || self.signature.algorithm() != SIGNATURE_ALGORITHM
        {
            return Err(Error::UnsupportedAlgorithm);
        }
        let key_id = self.signer_key_id();
        if key_id != KeyId::of(device_key) {
            return Err(Error::WrongSigner);
        }
        if self.claimed_account() != *account {
            return Err(Error::WrongAccount);
        }
        let (time, nonce) = (self.time, self.nonce);
        let message = canonical_request(audience, account, &key_id, time, &nonce, request)?;
        device_key
            .verify(domain.context(), &message, &self.signature)
            .map_err(|_| Error::BadSignature)?;
        if time > now.saturating_add(MAX_CLOCK_SKEW_SECS) {
            return Err(Error::NotYetValid);
        }
        let verified = VerifiedRequest {
            account: *account,
            key_id,
            time,
            nonce,
        };
        verified.check_not_expired(now)?;
        Ok(verified)
    }
}

impl fmt::Debug for RequestSignature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RequestSignature")
            .field("len", &self.block.len())
            .finish_non_exhaustive()
    }
}

/// A request whose signature verified for the caller's audience, account
/// and device key, at a time within the allowed clock skew.
///
/// Only [`RequestSignature::verify`] creates values of this type.
///
/// # Replay protection is the caller's job
///
/// Before the server acts on the request in any way, it must take one
/// atomic step against its replay store:
///
/// 1. Read the replay clock. The replay clock is the larger of the system
///    time and the largest replay clock value stored so far, and the server
///    stores each reading durably before it acts on it, so the clock never
///    goes back, also across restarts and across all processes that share
///    the store.
/// 2. Call [`check_not_expired`](Self::check_not_expired) with that
///    reading, and refuse the request if it fails.
/// 3. Check again that the device key still acts for the account: a
///    certificate of the account's current root key covers it and no
///    revocation or sign-out of it is recorded. If not, refuse the request
///    with [`Error::WrongSigner`]. The key lookup before
///    [`RequestSignature::verify`] is not enough, because a revocation can
///    be recorded between that lookup and this step.
/// 4. Insert a record keyed by [`key_id`](Self::key_id) and
///    [`nonce`](Self::nonce), holding
///    [`replay_record_expires_at`](Self::replay_record_expires_at). If a
///    record with that key already exists, refuse the request with
///    [`Error::Replayed`].
///
/// Steps 1 to 4 must be one atomic decision. Nothing else that touches the
/// same key may happen between the clock reading and the insert: no
/// recording of a revocation and no deletion of one of the key's replay
/// records. One way: a transaction first takes a lock on the device key,
/// then reads the replay clock, then does steps 2 to 4, and both the
/// recording of a revocation and the deletion of the key's replay records
/// take the same lock. Reading the clock before waiting for the lock is
/// wrong: the cleanup can delete the original record in between, and the
/// unique key then lets a copy in.
///
/// This step is the point at which the request is accepted. The server
/// keeps each record until its replay clock is after the record's expiry,
/// and may delete it then, under the same lock: from that moment on, step 2
/// refuses every copy of the request. Section "Replay protection" of `docs/protocol/identity.md`
/// gives the reasons.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedRequest {
    account: AccountId,
    key_id: KeyId,
    time: UnixTime,
    nonce: RequestNonce,
}

impl VerifiedRequest {
    /// The account the request acts for.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// The key id of the device key that signed.
    pub fn key_id(&self) -> KeyId {
        self.key_id
    }

    /// When the device signed the request, by its own clock.
    pub fn time(&self) -> UnixTime {
        self.time
    }

    /// The nonce, unique per device key.
    pub fn nonce(&self) -> RequestNonce {
        self.nonce
    }

    /// The last replay clock reading at which the request is still
    /// accepted: the time plus [`MAX_CLOCK_SKEW_SECS`]. The replay record
    /// may be deleted once the replay clock is after it.
    pub fn replay_record_expires_at(&self) -> UnixTime {
        self.time.saturating_add(MAX_CLOCK_SKEW_SECS)
    }

    /// Checks the time against a replay clock reading, inside the atomic
    /// replay step.
    ///
    /// # Errors
    ///
    /// [`Error::Expired`] if `clock` is after
    /// [`replay_record_expires_at`](Self::replay_record_expires_at).
    pub fn check_not_expired(&self, clock: UnixTime) -> Result<(), Error> {
        if clock > self.replay_record_expires_at() {
            Err(Error::Expired)
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(raw: &str) -> Result<Vec<(String, String)>, Error> {
        CanonicalQuery::parse(raw).map(|q| {
            q.pairs()
                .iter()
                .map(|(n, v)| {
                    (
                        String::from_utf8(n.clone()).unwrap(),
                        String::from_utf8(v.clone()).unwrap(),
                    )
                })
                .collect()
        })
    }

    fn p(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(n, v)| (n.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn query_orders_by_name_and_keeps_repeated_names_in_order() {
        assert_eq!(
            pairs("b=2&a=1&b=1&a=3"),
            Ok(p(&[("a", "1"), ("a", "3"), ("b", "2"), ("b", "1")]))
        );
        assert_eq!(pairs("b=1&a=1"), pairs("a=1&b=1"));
        assert_ne!(pairs("a=1&a=2"), pairs("a=2&a=1"));
    }

    #[test]
    fn query_decodes_form_encoding() {
        assert_eq!(pairs("q=a+b"), Ok(p(&[("q", "a b")])));
        assert_eq!(pairs("q=a%20b"), pairs("q=a+b"));
        assert_eq!(pairs("q=a%2Bb"), Ok(p(&[("q", "a+b")])));
        assert_eq!(pairs("q=a%2bb"), pairs("q=a%2Bb"));
        assert_eq!(pairs("%61=1"), pairs("a=1"));
        assert_eq!(pairs("q=a=b"), Ok(p(&[("q", "a=b")])));
        assert_eq!(pairs("q=%26"), Ok(p(&[("q", "&")])));
        assert_ne!(pairs("q=%26"), pairs("q=&"));
    }

    #[test]
    fn query_empty_values_and_pieces() {
        assert_eq!(pairs(""), Ok(vec![]));
        assert_eq!(pairs("a"), Ok(p(&[("a", "")])));
        assert_eq!(pairs("a="), pairs("a"));
        assert_eq!(pairs("=v"), Ok(p(&[("", "v")])));
        assert_eq!(pairs("&&a=1&"), Ok(p(&[("a", "1")])));
        assert_eq!(pairs("&"), Ok(vec![]));
    }

    #[test]
    fn query_rejects_bad_input() {
        assert_eq!(pairs("q=%"), Err(Error::Malformed));
        assert_eq!(pairs("q=%2"), Err(Error::Malformed));
        assert_eq!(pairs("q=%zz"), Err(Error::Malformed));
        assert_eq!(pairs("q=%2g"), Err(Error::Malformed));
        assert_eq!(pairs("q=a b"), Err(Error::Malformed));
        assert_eq!(pairs("q=a#b"), Err(Error::Malformed));
        assert_eq!(pairs("q=é"), Err(Error::Malformed));
        assert_eq!(pairs("q=\x7f"), Err(Error::Malformed));
        let long = "a".repeat(MAX_QUERY_LEN + 1);
        assert_eq!(pairs(&long), Err(Error::OverLimit));
        assert!(pairs(&"a".repeat(MAX_QUERY_LEN)).is_ok());
        let many = vec!["a"; MAX_QUERY_PAIRS + 1].join("&");
        assert_eq!(pairs(&many), Err(Error::OverLimit));
        let max = vec!["a"; MAX_QUERY_PAIRS].join("&");
        assert_eq!(pairs(&max).unwrap().len(), MAX_QUERY_PAIRS);
    }

    #[test]
    fn method_rules() {
        assert_eq!(check_method("GET"), Ok(()));
        assert_eq!(check_method(&"A".repeat(MAX_METHOD_LEN)), Ok(()));
        assert_eq!(check_method(""), Err(Error::Malformed));
        assert_eq!(
            check_method(&"A".repeat(MAX_METHOD_LEN + 1)),
            Err(Error::OverLimit)
        );
        assert_eq!(check_method("get"), Err(Error::Malformed));
        assert_eq!(check_method("GE T"), Err(Error::Malformed));
        assert_eq!(check_method("M-SEARCH"), Err(Error::Malformed));
    }

    #[test]
    fn path_rules() {
        assert_eq!(check_path("/"), Ok(()));
        assert_eq!(check_path("/v1/posts/%41"), Ok(()));
        let max = format!("/{}", "a".repeat(MAX_PATH_LEN - 1));
        assert_eq!(check_path(&max), Ok(()));
        assert_eq!(check_path(&format!("{max}a")), Err(Error::OverLimit));
        assert_eq!(check_path(""), Err(Error::Malformed));
        assert_eq!(check_path("v1"), Err(Error::Malformed));
        assert_eq!(check_path("/a?b"), Err(Error::Malformed));
        assert_eq!(check_path("/a#b"), Err(Error::Malformed));
        assert_eq!(check_path("/a b"), Err(Error::Malformed));
        assert_eq!(check_path("/ä"), Err(Error::Malformed));
    }

    #[test]
    fn nonces_are_random() {
        assert_ne!(RequestNonce::generate(), RequestNonce::generate());
    }

    #[test]
    fn debug_output_is_hex() {
        assert_eq!(
            format!("{:?}", Audience::from_bytes([0xab; 32])),
            format!("Audience({})", "ab".repeat(32))
        );
        assert_eq!(
            format!("{:?}", RequestNonce::from_bytes([1; 16])),
            format!("RequestNonce({})", "01".repeat(16))
        );
    }
}
