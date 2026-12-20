//! Staff in the complete application: one key that is both an account's
//! device key and a staff key signs for each only in its own domain, and a
//! hub started with `WS_STAFF_FIRST_OWNER_KEY` lets its first owner enrol
//! and revoke staff. The staff module's own tests cover the rest.

mod common;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Setup, hex, request};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::AccountId;
use ws_protocol::identity::{HttpRequest, RequestDomain, RequestNonce, RequestSignature};
use ws_staff::{Chain, FirstOwner};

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

/// A staff request by `key` of the staff member `staff`, signed now.
async fn staff_call(
    setup: &Setup,
    (key, staff): (&SigningKey, &str),
    method: &str,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let body = body.map(|body| body.to_string()).unwrap_or_default();
    let bytes: Vec<u8> = (0..16)
        .filter_map(|i| u8::from_str_radix(staff.get(2 * i..2 * i + 2)?, 16).ok())
        .collect();
    let account = AccountId::from_bytes(bytes.try_into().unwrap_or_else(|_| panic!("{staff}")));
    let signature = RequestSignature::sign_in(
        RequestDomain::Staff,
        key,
        account,
        &setup.audience,
        &HttpRequest::new(method, path, "", body.as_bytes()),
        setup.now(),
        RequestNonce::generate().unwrap_or_else(|err| panic!("{err}")),
    )
    .unwrap_or_else(|err| panic!("{err}"))
    .to_header_value();
    let reply = setup
        .send(request(method, path, body, Some(&signature)))
        .await;
    let json = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
    (reply.status, json)
}

#[sqlx::test(migrations = false)]
async fn the_first_owner_of_the_setting_enrols_and_revokes_a_moderator_and_the_log_holds_it(
    pool: PgPool,
) {
    let generate =
        || SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|e| panic!("{e}"));
    let (owner, moderator) = (generate(), generate());
    let setup = Setup::start_with_owner(pool, owner.verifying_key()).await;
    // The start logs the owner's staff id; applying the setting again
    // finds it.
    let owner_id =
        match ws_staff::enrol_first_owner(setup.state.pool(), owner.verifying_key()).await {
            Ok(FirstOwner::Recorded(staff)) => hex(staff.as_bytes()),
            other => panic!("{other:?}"),
        };
    let by_owner = (&owner, owner_id.as_str());
    let enrolment = json!({
        "key": URL_SAFE_NO_PAD.encode(moderator.verifying_key().as_bytes()),
        "roles": ["moderator"],
    });
    let (status, body) =
        staff_call(&setup, by_owner, "POST", "/staff/members", Some(enrolment)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let moderator_id = body["staff"].as_str().unwrap_or_default().to_owned();
    let by_moderator = (&moderator, moderator_id.as_str());
    let (status, body) = staff_call(&setup, by_moderator, "GET", "/staff/me", None).await;
    assert_eq!(
        (status, &body["roles"]),
        (StatusCode::OK, &json!(["moderator"]))
    );
    let (status, body) = staff_call(&setup, by_moderator, "GET", "/staff/members", None).await;
    assert_eq!(
        (status, &body["code"]),
        (StatusCode::FORBIDDEN, &json!("missing_permission"))
    );
    let revoke = format!("/staff/members/{moderator_id}");
    let (status, body) = staff_call(&setup, by_owner, "DELETE", &revoke, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, body) = staff_call(&setup, by_moderator, "GET", "/staff/me", None).await;
    assert_eq!(
        (status, &body["code"]),
        (StatusCode::UNAUTHORIZED, &json!("not_staff"))
    );
    let (status, log) = staff_call(&setup, by_owner, "GET", "/staff/log", None).await;
    assert_eq!(status, StatusCode::OK, "{log}");
    let steps: Vec<(Value, Value, Value)> = log["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| {
            (
                entry["actor"].clone(),
                entry["action"].clone(),
                entry["resource"].clone(),
            )
        })
        .collect();
    assert_eq!(
        steps,
        [
            (json!(owner_id), json!("revoke_member"), json!(moderator_id)),
            (json!(owner_id), json!("enrol_member"), json!(moderator_id)),
            (Value::Null, json!("enrol_first_owner"), json!(owner_id)),
        ]
    );
    let chain = ws_staff::check_log(setup.state.pool()).await.ok();
    let head = match chain {
        Some(Chain::Intact { head: Some(head) }) => json!(hex(&head)),
        other => panic!("{other:?}"),
    };
    assert_eq!(log["head"], head);
}
