//! Staff requests in the complete application: one key that is both an
//! account's device key and a staff key signs for each only in its own
//! domain. The staff module's own tests cover the rest of the verifier.

mod common;

use axum::http::StatusCode;
use common::devices::{Setup, request};
use sqlx::PgPool;
use ws_protocol::AccountId;
use ws_protocol::identity::{HttpRequest, RequestDomain, RequestNonce, RequestSignature};
use ws_staff::FirstOwner;

#[sqlx::test(migrations = false)]
async fn staff_and_account_signatures_never_pass_for_each_other(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let device = setup.device().await;
    let staff =
        match ws_staff::enrol_first_owner(setup.state.pool(), device.key.verifying_key()).await {
            Ok(FirstOwner::Enrolled(staff)) => AccountId::from_bytes(*staff.as_bytes()),
            other => panic!("{other:?}"),
        };
    // Each request names the principal that the route's verifier looks the
    // key up for, so only the domain differs from a request that passes.
    for (label, domain, principal, path, expected) in [
        (
            "staff for staff",
            RequestDomain::Staff,
            staff,
            "/staff/me",
            StatusCode::OK,
        ),
        (
            "account for staff",
            RequestDomain::Account,
            staff,
            "/staff/me",
            StatusCode::UNAUTHORIZED,
        ),
        (
            "account for account",
            RequestDomain::Account,
            device.account,
            "/costs/usage",
            StatusCode::OK,
        ),
        (
            "staff for account",
            RequestDomain::Staff,
            device.account,
            "/costs/usage",
            StatusCode::UNAUTHORIZED,
        ),
    ] {
        let signature = RequestSignature::sign_in(
            domain,
            &device.key,
            principal,
            &setup.audience,
            &HttpRequest::new("GET", path, "", b""),
            setup.now(),
            RequestNonce::generate().unwrap_or_else(|err| panic!("{err}")),
        )
        .unwrap_or_else(|err| panic!("{err}"))
        .to_header_value();
        let reply = setup
            .send(request("GET", path, String::new(), Some(&signature)))
            .await;
        assert_eq!(reply.status, expected, "{label}: {:?}", reply.body);
    }
}
