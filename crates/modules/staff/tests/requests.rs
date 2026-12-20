//! Staff requests through the staff module's verifier, with real
//! signatures: who passes, who is refused, and with what.
//!
//! `bins/ws-api/tests/staff.rs` shows that an account's signature and a
//! staff signature never pass for each other.

use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use ws_core::{AppState, ModuleRegistry, Problem, StaffId, StaffRequest, require};
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::identity::{Audience, HttpRequest, RequestDomain, RequestNonce, RequestSignature};
use ws_protocol::{AccountId, KeyId, UnixTime};
use ws_staff::{FirstOwner, Staff, StaffVerifier};

fn now() -> UnixTime {
    // check-allow(test-clock): the verifier checks signatures against the system clock.
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    UnixTime::from_secs(secs)
}

fn audience() -> Audience {
    Audience::from_bytes([7; 32])
}

fn key() -> SigningKey {
    SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|err| panic!("{err}"))
}

/// A route that requires the permission to moderate, and answers who
/// signed.
async fn moderate(staff: StaffRequest<require::Moderate>) -> Result<Json<Value>, Problem> {
    Ok(Json(
        json!({"staff": hex(staff.caller().staff().as_bytes())}),
    ))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

async fn app(pool: &PgPool) -> Router {
    let mut registry = ModuleRegistry::new();
    registry
        .register(Staff::new())
        .unwrap_or_else(|err| panic!("{err}"));
    registry
        .migrate(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let state = AppState::new(pool.clone()).with_staff_verifier(StaffVerifier::new(audience()));
    let (router, _) = registry.router().split_for_parts();
    router.route("/moderate", get(moderate)).with_state(state)
}

async fn first_owner(pool: &PgPool, key: &SigningKey) -> StaffId {
    match ws_staff::enrol_first_owner(pool, key.verifying_key()).await {
        Ok(FirstOwner::Enrolled(staff)) => staff,
        other => panic!("{other:?}"),
    }
}

/// A member with `role` and one key, written as a later route that enrols
/// staff will write them.
async fn member(pool: &PgPool, role: &str) -> (StaffId, SigningKey) {
    let (staff, key) = (
        StaffId::from_bytes(ws_crypto::random_bytes().unwrap_or_default()),
        key(),
    );
    let id = &staff.as_bytes()[..];
    let run = |query: sqlx::query::Query<'static, sqlx::Postgres, _>| query.execute(pool);
    run(
        sqlx::query("INSERT INTO staff.members (staff, enrolled_at) VALUES ($1, 0)")
            .bind(id.to_vec()),
    )
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    run(
        sqlx::query("INSERT INTO staff.roles (staff, role) VALUES ($1, $2)")
            .bind(id.to_vec())
            .bind(role.to_owned()),
    )
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    run(sqlx::query(
        "INSERT INTO staff.keys (staff, key_id, verifying_key, enrolled_at) VALUES ($1, $2, $3, 0)",
    )
    .bind(id.to_vec())
    .bind(KeyId::of(key.verifying_key()).as_bytes().to_vec())
    .bind(key.verifying_key().as_bytes().to_vec()))
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    (staff, key)
}

/// The signature header of a staff request by `key` of `staff`.
fn sign(key: &SigningKey, staff: StaffId, target: &str, at: UnixTime) -> String {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    RequestSignature::sign_in(
        RequestDomain::Staff,
        key,
        AccountId::from_bytes(*staff.as_bytes()),
        &audience(),
        &HttpRequest::new("GET", path, query, b""),
        at,
        RequestNonce::generate().unwrap_or_else(|err| panic!("{err}")),
    )
    .unwrap_or_else(|err| panic!("{err}"))
    .to_header_value()
}

async fn send(app: &Router, target: &str, signature: Option<&str>) -> (StatusCode, Value) {
    let mut request = Request::get(target);
    if let Some(signature) = signature {
        request = request.header("whitespace-signature", signature);
    }
    let request = request
        .body(Body::empty())
        .unwrap_or_else(|err| panic!("{err}"));
    let response = app
        .clone()
        .oneshot(request)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let status = response.status();
    let body = to_bytes(response.into_body(), 1 << 16)
        .await
        .unwrap_or_default();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

#[sqlx::test(migrations = false)]
async fn the_first_owner_reads_who_they_are(pool: PgPool) {
    let app = app(&pool).await;
    let owner = key();
    let staff = first_owner(&pool, &owner).await;
    let (status, body) = send(
        &app,
        "/staff/me",
        Some(&sign(&owner, staff, "/staff/me", now())),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({
            "staff": hex(staff.as_bytes()),
            "roles": ["owner"],
            "permissions": ["manage_staff", "moderate", "operate_infrastructure", "enter_costs", "read_staff_log"],
        })
    );
}

#[sqlx::test(migrations = false)]
async fn the_first_owner_setting_enrols_once_and_converges(pool: PgPool) {
    let _migrated = app(&pool).await;
    let owner = key();
    let staff = first_owner(&pool, &owner).await;
    let again = ws_staff::enrol_first_owner(&pool, owner.verifying_key()).await;
    assert_eq!(again.ok(), Some(FirstOwner::Recorded(staff)));
    let other = ws_staff::enrol_first_owner(&pool, key().verifying_key()).await;
    assert_eq!(other.ok(), Some(FirstOwner::StaffExist));
    let members: i64 = sqlx::query_scalar("SELECT count(*) FROM staff.members")
        .fetch_one(&pool)
        .await
        .unwrap_or_default();
    assert_eq!(members, 1);
}

#[sqlx::test(migrations = false)]
async fn a_route_admits_only_staff_whose_roles_hold_its_permission(pool: PgPool) {
    let app = app(&pool).await;
    let owner = key();
    let owner_id = first_owner(&pool, &owner).await;
    let (moderator_id, moderator) = member(&pool, "moderator").await;
    let (operator_id, operator) = member(&pool, "operator").await;
    for (label, key, staff, expected) in [
        ("owner", &owner, owner_id, StatusCode::OK),
        ("moderator", &moderator, moderator_id, StatusCode::OK),
        ("operator", &operator, operator_id, StatusCode::FORBIDDEN),
    ] {
        let (status, body) = send(
            &app,
            "/moderate",
            Some(&sign(key, staff, "/moderate", now())),
        )
        .await;
        assert_eq!(status, expected, "{label}: {body}");
        if expected == StatusCode::OK {
            assert_eq!(body["staff"], hex(staff.as_bytes()), "{label}");
        } else {
            assert_eq!(body["code"], "missing_permission", "{label}");
        }
    }
}

#[sqlx::test(migrations = false)]
async fn a_request_not_signed_by_a_current_staff_key_gets_one_refusal(pool: PgPool) {
    let app = app(&pool).await;
    let owner = key();
    let owner_id = first_owner(&pool, &owner).await;
    let (moderator_id, moderator) = member(&pool, "moderator").await;
    let (auditor_id, auditor) = member(&pool, "auditor").await;
    let without_query = sign(&auditor, auditor_id, "/staff/me", now());
    let stranger = sign(&key(), owner_id, "/staff/me", now());
    ws_staff::revoke_key(&pool, &KeyId::of(owner.verifying_key()))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let revoked_key = sign(&owner, owner_id, "/staff/me", now());
    ws_staff::revoke_member(&pool, moderator_id)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let revoked_member = sign(&moderator, moderator_id, "/staff/me", now());
    let mut refusals = Vec::new();
    for (label, target, signature) in [
        ("unsigned", "/staff/me", None),
        (
            "query added after signing",
            "/staff/me?a=1",
            Some(without_query),
        ),
        ("unknown key", "/staff/me", Some(stranger)),
        ("revoked key", "/staff/me", Some(revoked_key)),
        ("revoked member", "/staff/me", Some(revoked_member)),
    ] {
        let (status, body) = send(&app, target, signature.as_deref()).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{label}: {body}");
        refusals.push((label, body));
    }
    for (label, body) in &refusals {
        assert_eq!(body, &refusals[0].1, "{label}");
    }
    assert_eq!(refusals[0].1["code"], "not_staff");
}

#[sqlx::test(migrations = false)]
async fn a_staff_signature_is_accepted_once_and_only_while_fresh(pool: PgPool) {
    let app = app(&pool).await;
    let owner = key();
    let staff = first_owner(&pool, &owner).await;
    let stale = sign(
        &owner,
        staff,
        "/staff/me",
        UnixTime::from_secs(now().as_secs() - 301),
    );
    let (status, body) = send(&app, "/staff/me", Some(&stale)).await;
    assert_eq!(
        (status, &body["code"]),
        (StatusCode::UNAUTHORIZED, &json!("expired"))
    );
    let signature = sign(&owner, staff, "/staff/me", now());
    assert_eq!(
        send(&app, "/staff/me", Some(&signature)).await.0,
        StatusCode::OK
    );
    let (status, body) = send(&app, "/staff/me", Some(&signature)).await;
    assert_eq!(
        (status, &body["code"]),
        (StatusCode::UNAUTHORIZED, &json!("replayed"))
    );
}
