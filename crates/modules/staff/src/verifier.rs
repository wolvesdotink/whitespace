//! Verifying staff requests: `docs/protocol/staff.md`.

use axum::http::HeaderValue;
use sqlx::PgPool;
use ws_core::{
    Permission, Problem, StaffCaller, StaffId, StaffRequestVerifier, StaffVerifyFuture,
    UnverifiedRequest,
};
use ws_crypto::VerifyingKey;
use ws_protocol::identity::{
    Audience, HttpRequest, RequestDomain, RequestSignature, SIGNATURE_HEADER,
};
use ws_protocol::{AccountId, Error};

use crate::error::{Code, Failure};
use crate::store;

/// The staff module's [`StaffRequestVerifier`]. Put it into the app state
/// with [`AppState::with_staff_verifier`](ws_core::AppState::with_staff_verifier).
///
/// For each request, in this order:
///
/// 1. Parse the `Whitespace-Signature` header.
/// 2. Look up the staff key by the key id the header names. Only a key
///    whose key and member are not revoked counts.
/// 3. Verify the request in the staff domain, for the member the key
///    belongs to, against the audience given here and the system time.
/// 4. The atomic acceptance step: with the key's row locked, check that
///    the key and the member are still current and that the member holds
///    the permission, and record the nonce.
///
/// Every failure of steps 1 to 3 except the time window is `not_staff`, so
/// the answer does not tell whether a key is a staff key.
#[derive(Debug)]
pub struct StaffVerifier {
    audience: Audience,
}

impl StaffVerifier {
    /// A verifier for staff requests to the service whose identity key has
    /// the key id `audience`: for the hub, its root key.
    pub fn new(audience: Audience) -> Self {
        Self { audience }
    }

    async fn check(
        &self,
        pool: &PgPool,
        request: UnverifiedRequest<'_>,
        permission: Option<Permission>,
    ) -> Result<StaffCaller, Failure> {
        let not_staff = Failure::Refused(Code::NotStaff);
        let values = request
            .headers
            .get_all(SIGNATURE_HEADER)
            .iter()
            .map(HeaderValue::as_bytes);
        let Ok(signature) = RequestSignature::from_header_values(values) else {
            return Err(not_staff);
        };
        let Some((staff, key)) = store::current_key(pool, &signature.signer_key_id()).await? else {
            return Err(not_staff);
        };
        let key = VerifyingKey::from_bytes(&key)
            .map_err(|_| Failure::Internal("a stored staff key does not parse"))?;
        let http = HttpRequest::new(request.method, request.path, request.query, request.body);
        let verified = signature
            .verify_in(
                RequestDomain::Staff,
                &key,
                &AccountId::from_bytes(*staff.as_bytes()),
                &self.audience,
                &http,
                store::system_time(),
            )
            .map_err(|err| match err {
                Error::NotYetValid => Failure::Refused(Code::NotYetValid),
                Error::Expired => Failure::Refused(Code::Expired),
                _ => Failure::Refused(Code::NotStaff),
            })?;
        store::accept(pool, &verified, staff, permission).await?;
        Ok(StaffCaller::new(
            StaffId::from_bytes(*verified.account().as_bytes()),
            verified.key_id(),
        ))
    }
}

impl StaffRequestVerifier for StaffVerifier {
    fn verify<'a>(
        &'a self,
        pool: &'a PgPool,
        request: UnverifiedRequest<'a>,
        permission: Option<Permission>,
    ) -> StaffVerifyFuture<'a> {
        Box::pin(async move {
            self.check(pool, request, permission)
                .await
                .map_err(Problem::from)
        })
    }
}
