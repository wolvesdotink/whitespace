//! Verifying signed requests: sections 10.6 and 11 of
//! `docs/protocol/identity.md`.

use std::sync::Arc;

use axum::http::HeaderValue;
use sqlx::PgPool;
use ws_core::{Caller, Problem, RequestVerifier, UnverifiedRequest, VerifyFuture};
use ws_crypto::VerifyingKey;
use ws_protocol::identity::{Audience, HttpRequest, RequestSignature, SIGNATURE_HEADER};

use crate::clock::{Clock, SystemClock};
use crate::error::{Code, Failure, Place};
use crate::store;

/// The identity module's [`RequestVerifier`]. Put it into the app state
/// with [`AppState::with_request_verifier`](ws_core::AppState::with_request_verifier),
/// and every route that takes a [`SignedRequest`](ws_core::SignedRequest)
/// accepts only requests signed by a device key that acts for the account.
///
/// For each request, in this order:
///
/// 1. Parse the `Whitespace-Signature` header (section 10.5).
/// 2. Look up the device key by the account and key id the header names.
///    Only a key the hub recorded for that account under a verified
///    certificate, and that has no recorded revocation or sign-out, counts.
///    Otherwise `wrong_signer`.
/// 3. Verify the request with `ws-protocol`: steps 1 to 7 of section 10.6,
///    against the audience given here and the system time.
/// 4. The atomic acceptance step of section 11: in one transaction, with
///    the key's lock held, check that the key still acts and record the
///    nonce.
///
/// Every refusal is a problem with the error code of the specification and
/// the status of [`status`](crate::status) for
/// [`Place::Signature`](crate::Place::Signature).
pub struct IdentityVerifier {
    audience: Audience,
    clock: Arc<dyn Clock>,
}

impl IdentityVerifier {
    /// A verifier for requests to the service whose identity key has the
    /// key id `audience`, using the system time.
    pub fn new(audience: Audience) -> Self {
        Self::with_clock(audience, Arc::new(SystemClock))
    }

    /// A verifier that reads the system time from `clock`. For tests.
    pub fn with_clock(audience: Audience, clock: Arc<dyn Clock>) -> Self {
        Self { audience, clock }
    }

    /// The audience requests must be signed for.
    pub fn audience(&self) -> Audience {
        self.audience
    }

    async fn check(
        &self,
        pool: &PgPool,
        request: UnverifiedRequest<'_>,
    ) -> Result<Caller, Failure> {
        let values = request
            .headers
            .get_all(SIGNATURE_HEADER)
            .iter()
            .map(HeaderValue::as_bytes);
        let signature = RequestSignature::from_header_values(values)
            .map_err(|err| Failure::protocol(err, Place::Signature, "Whitespace-Signature"))?;
        let account = signature.claimed_account();
        let key_id = signature.signer_key_id();

        let device_key = match store::device_key(pool, &account, &key_id).await? {
            Some((bytes, false)) => VerifyingKey::from_bytes(&bytes)
                .map_err(|_| Failure::Internal("a stored device key does not parse"))?,
            _ => {
                return Err(Failure::refuse(
                    Code::WrongSigner,
                    Place::Signature,
                    "The signing key does not act for the account.",
                ));
            }
        };

        let http = HttpRequest::new(request.method, request.path, request.query, request.body);
        let verified = signature
            .verify(
                &device_key,
                &account,
                &self.audience,
                &http,
                self.clock.now(),
            )
            .map_err(|err| Failure::protocol(err, Place::Signature, "request signature"))?;

        store::accept_request(pool, &verified, &*self.clock).await?;
        Ok(Caller::new(verified.account(), verified.key_id()))
    }
}

impl RequestVerifier for IdentityVerifier {
    fn verify<'a>(&'a self, pool: &'a PgPool, request: UnverifiedRequest<'a>) -> VerifyFuture<'a> {
        Box::pin(async move { self.check(pool, request).await.map_err(Problem::from) })
    }
}

impl std::fmt::Debug for IdentityVerifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IdentityVerifier")
            .field("audience", &self.audience)
            .finish_non_exhaustive()
    }
}
