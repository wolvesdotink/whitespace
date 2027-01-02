//! Verifying signed requests: sections 10.6 and 11 of
//! `docs/protocol/identity.md`.

use std::any::Any;
use std::sync::Arc;

use axum::http::HeaderValue;
use sqlx::PgPool;
use ws_core::{
    AppState, Caller, Problem, RequestVerifier, Suspended, UnverifiedRequest, VerifyFuture,
};
use ws_crypto::VerifyingKey;
use ws_protocol::AccountId;
use ws_protocol::identity::{
    Audience, HttpRequest, RequestSignature, SIGNATURE_HEADER, VerifiedRequest,
};

use crate::clock::{Clock, SystemClock};
use crate::env::Env;
use crate::error::{Code, Failure, Place};
use crate::hooks::hook;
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
///    nonce. A paused key is refused with 403 `device_paused`, unless the
///    route is open to one ([`ws_core::open_to_paused`]).
/// 5. Refuse a request of a suspended account with 403
///    `account_suspended` and the end as `until`, and one of a closed
///    account with 403 `account_closed`, unless its route is open to such
///    accounts. The nonce is spent all the same.
///
/// Every other refusal is a problem with the error code of the specification and
/// the status of [`status`](crate::status) for
/// [`Place::Signature`](crate::Place::Signature).
pub struct IdentityVerifier {
    audience: Audience,
    env: Env,
}

impl IdentityVerifier {
    /// A verifier for requests to the service whose identity key has the
    /// key id `audience`, using the system time.
    pub fn new(audience: Audience) -> Self {
        Self::with_clock(audience, Arc::new(SystemClock))
    }

    /// A verifier that reads the system time from `clock`. For tests.
    pub fn with_clock(audience: Audience, clock: Arc<dyn Clock>) -> Self {
        Self {
            audience,
            env: Env::new(clock),
        }
    }

    /// The same verifier, pausing at the points `hooks` asks for. Only in
    /// this crate's unit tests.
    #[cfg(test)]
    pub(crate) fn with_hooks(mut self, hooks: Arc<dyn crate::hooks::Hooks>) -> Self {
        self.env = self.env.with_hooks(hooks);
        self
    }

    /// The identity verifier in `state`. The enrolment routes need it for
    /// the audience. A missing verifier or one of another type is a wiring
    /// mistake, and the route fails closed.
    pub(crate) fn of(state: &AppState) -> Result<&Self, Failure> {
        let verifier: &dyn Any = state
            .request_verifier()
            .ok_or(Failure::Internal("the app has no request verifier"))?;
        verifier.downcast_ref::<Self>().ok_or(Failure::Internal(
            "the request verifier is not the identity verifier",
        ))
    }

    pub(crate) fn env(&self) -> &Env {
        &self.env
    }

    /// The audience requests must be signed for.
    pub fn audience(&self) -> Audience {
        self.audience
    }

    async fn check(
        &self,
        pool: &PgPool,
        request: UnverifiedRequest<'_>,
    ) -> Result<Caller, Problem> {
        let signature = parse_signature(&request)?;
        let account = signature.claimed_account();
        let key_id = signature.signer_key_id();

        // One connection for both steps: the pool asks the database whether a
        // connection still works each time it hands one out.
        let mut conn = pool.acquire().await.map_err(Failure::from)?;
        let device_key = match store::device_key(&mut *conn, &account, &key_id).await? {
            Some((bytes, false)) => VerifyingKey::from_bytes(&bytes)
                .map_err(|_| Failure::Internal("a stored device key does not parse"))?,
            _ => {
                return Err(Problem::from(Failure::refuse(
                    Code::WrongSigner,
                    Place::Signature,
                    "The signing key does not act for the account.",
                )));
            }
        };

        let verified = self.verify_with_key(&signature, &device_key, &account, &request)?;
        let suspended =
            store::accept_request(&mut conn, &verified, request.open_to_paused, &self.env).await?;
        // The route takes one of its own.
        drop(conn);
        hook!(self.env, RequestPassed);
        let caller = Caller::new(verified.account(), verified.key_id()).with_suspension(suspended);
        let open = match suspended {
            None => true,
            Some(Suspended::Until(_)) => request.open_to_suspended,
            Some(Suspended::Closed) => request.open_to_closed,
        };
        if !open {
            caller.refuse_suspended()?;
        }
        Ok(caller)
    }

    /// Steps 1 to 7 of section 10.6 with `device_key` as the signer's key,
    /// for `account`, against this verifier's audience and system time.
    ///
    /// The caller found `device_key` either in the hub's records or, for an
    /// enrolment request (section 10.8), in the certificate the request
    /// carries. In both cases the acceptance step of section 11 must follow
    /// before the hub acts on the request.
    pub(crate) fn verify_with_key(
        &self,
        signature: &RequestSignature,
        device_key: &VerifyingKey,
        account: &AccountId,
        request: &UnverifiedRequest<'_>,
    ) -> Result<VerifiedRequest, Failure> {
        let http = HttpRequest::new(request.method, request.path, request.query, request.body);
        signature
            .verify(device_key, account, &self.audience, &http, self.env.now())
            .map_err(|err| Failure::protocol(err, Place::Signature, "request signature"))
    }
}

/// Parses the `Whitespace-Signature` header of `request` (section 10.5).
pub(crate) fn parse_signature(
    request: &UnverifiedRequest<'_>,
) -> Result<RequestSignature, Failure> {
    let values = request
        .headers
        .get_all(SIGNATURE_HEADER)
        .iter()
        .map(HeaderValue::as_bytes);
    RequestSignature::from_header_values(values)
        .map_err(|err| Failure::protocol(err, Place::Signature, "Whitespace-Signature"))
}

impl RequestVerifier for IdentityVerifier {
    fn verify<'a>(&'a self, pool: &'a PgPool, request: UnverifiedRequest<'a>) -> VerifyFuture<'a> {
        Box::pin(self.check(pool, request))
    }
}

impl std::fmt::Debug for IdentityVerifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IdentityVerifier")
            .field("audience", &self.audience)
            .finish_non_exhaustive()
    }
}
