//! What a hub signs to try a provider: one grant and one lease.
//!
//! It only builds and reads bodies. The hub sends them with
//! [`check_node`](crate::check_node), over HTTPS; `ws-conformance` sends
//! them with a client of its own.

use ws_crypto::SigningKey;
use ws_protocol::http::{LeaseBatch, LeaseBatchAnswer, LeaseResult, encode_grant_header};
use ws_protocol::{
    AccountId, ContentId, Error, GrantId, KeyId, Lease, MediaType, ProviderId, UnixTime,
    UploadGrant, UploadGrantFields,
};

/// How long the grant is valid, in seconds: longer than any trial takes.
const GRANT_SECS: u64 = 900;

/// How long the lease keeps the object, in seconds.
const LEASE_SECS: u64 = 3600;

/// The key and the names a provider is tried with.
#[derive(Clone, Copy)]
pub struct Trial<'a> {
    /// The hub grant key, which signs the grant and the lease.
    pub grant_key: &'a SigningKey,
    /// The provider both are for.
    pub provider: ProviderId,
    /// The account both are for.
    pub account: AccountId,
    /// When both are issued.
    pub now: UnixTime,
}

impl Trial<'_> {
    /// The `Whitespace-Grant` header of an upload of `object`. The grant
    /// names no device: it carries the key id of 32 zero bytes.
    ///
    /// # Errors
    ///
    /// [`Error::Signing`] if the random source or the key fails, and the
    /// error of [`UploadGrant::new`] for an empty object.
    pub fn grant(&self, object: &[u8]) -> Result<String, Error> {
        let grant = UploadGrant::new(UploadGrantFields {
            id: GrantId::from_bytes(ws_crypto::random_bytes().map_err(|_| Error::Signing)?),
            account: self.account,
            device_key: KeyId::from_bytes([0; 32]),
            provider: self.provider,
            object: ContentId::of(object),
            size: u64::try_from(object.len()).map_err(|_| Error::OverLimit)?,
            media_type: MediaType::Jpeg,
            issued_at: self.now,
            expires_at: self.now.saturating_add(GRANT_SECS),
        })?;
        encode_grant_header(grant.sign(self.grant_key)?.as_bytes())
    }

    /// A batch of one lease that keeps `object` for an hour. No manifest
    /// names the object, so the lease refers to the object itself.
    ///
    /// # Errors
    ///
    /// The error of [`Lease::sign`] if the key fails.
    pub fn lease(&self, object: ContentId) -> Result<LeaseBatch, Error> {
        self.lease_until(object, self.now.saturating_add(LEASE_SECS))
    }

    /// The same, which keeps `object` until `until`.
    ///
    /// # Errors
    ///
    /// As for [`Trial::lease`], and the error of [`Lease::new`] for a time
    /// that is not after `now`.
    pub fn lease_until(&self, object: ContentId, until: UnixTime) -> Result<LeaseBatch, Error> {
        let (account, provider) = (self.account, self.provider);
        let lease = Lease::new(account, provider, object, self.now, until, vec![object])?
            .sign(self.grant_key)?;
        LeaseBatch::new(vec![lease.as_bytes().to_vec()])
    }
}

/// The result that `body`, the answer to `batch`, gives its one lease.
///
/// # Errors
///
/// The parser's error, and [`Error::LeaseMismatch`] if the answer is not
/// one to a batch of one lease (binding section 6.3).
pub fn lease_result(body: &[u8], batch: &LeaseBatch) -> Result<LeaseResult, Error> {
    let answer = LeaseBatchAnswer::from_bytes(body)?;
    answer.check_answers(batch)?;
    match answer.results() {
        [result] => Ok(result.clone()),
        _ => Err(Error::LeaseMismatch),
    }
}
