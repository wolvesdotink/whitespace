//! Staff requests through the staff module's verifier and its routes,
//! with real signatures: who passes, who is refused and with what, how
//! owners change staff, and the staff log those changes write.
//!
//! `bins/ws-api/tests/staff.rs` shows that an account's signature and a
//! staff signature never pass for each other.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::body::{Body, to_bytes};
use axum::extract::State;
use axum::http::{Request, StatusCode};
use axum::routing;
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use ws_core::{
    AppState, ModuleRegistry, Permission, Problem, StaffAction, StaffId, StaffLog, StaffLogEntry,
    StaffRequest, StaffResource, require,
};
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::identity::{Audience, HttpRequest, RequestDomain, RequestNonce, RequestSignature};
use ws_protocol::{AccountId, KeyId, UnixTime};
use ws_staff::{Chain, FirstOwner, Log, Staff, StaffVerifier};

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

/// A route that appends `set_roles` of the signer to the staff log, with
/// the signer as the actor, as a module appends its own action.
async fn append_set_roles(
    State(state): State<AppState>,
    staff: StaffRequest<require::AnyStaff>,
) -> Result<StatusCode, Problem> {
    let caller = staff.caller();
    let entry = StaffLogEntry {
        action: StaffAction::SetRoles,
        resource: StaffResource::Staff(caller.staff()),
    };
    let mut tx = state
        .pool()
        .begin()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    Log.append(&mut tx, caller, entry).await?;
    tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    Ok(StatusCode::NO_CONTENT)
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
    router
        .route("/moderate", routing::get(moderate))
        .route("/append-set-roles", routing::get(append_set_roles))
        .with_state(state)
}

async fn first_owner(pool: &PgPool, key: &SigningKey) -> StaffId {
    match ws_staff::enrol_first_owner(pool, key.verifying_key()).await {
        Ok(FirstOwner::Enrolled(staff)) => staff,
        other => panic!("{other:?}"),
    }
}

/// A staff member as a test signs for them.
type Who<'a> = (&'a SigningKey, StaffId);

fn encoded(key: &SigningKey) -> String {
    URL_SAFE_NO_PAD.encode(key.verifying_key().as_bytes())
}

/// A member with `role` and one key, enrolled by `owner`.
async fn member(app: &Router, owner: Who<'_>, role: &str) -> (StaffId, SigningKey) {
    let key = key();
    let body = json!({"key": encoded(&key), "roles": [role]});
    let (status, answer) = call(app, owner, "POST", "/staff/members", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    (staff_id(&answer["staff"]), key)
}

fn staff_id(hex_id: &Value) -> StaffId {
    let text = hex_id.as_str().unwrap_or_default();
    let bytes: Vec<u8> = (0..text.len())
        .step_by(2)
        .filter_map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect();
    StaffId::from_bytes(<[u8; 16]>::try_from(bytes).unwrap_or_else(|_| panic!("{hex_id}")))
}

/// The signature header of a staff request by `key` of `staff`.
fn sign(
    key: &SigningKey,
    staff: StaffId,
    method: &str,
    target: &str,
    body: &[u8],
    at: UnixTime,
) -> String {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    RequestSignature::sign_in(
        RequestDomain::Staff,
        key,
        AccountId::from_bytes(*staff.as_bytes()),
        &audience(),
        &HttpRequest::new(method, path, query, body),
        at,
        RequestNonce::generate().unwrap_or_else(|err| panic!("{err}")),
    )
    .unwrap_or_else(|err| panic!("{err}"))
    .to_header_value()
}

async fn send(
    app: &Router,
    method: &str,
    target: &str,
    body: Vec<u8>,
    signature: Option<&str>,
) -> (StatusCode, Value) {
    let mut request = Request::builder().method(method).uri(target);
    if let Some(signature) = signature {
        request = request.header("whitespace-signature", signature);
    }
    let request = request
        .body(Body::from(body))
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

/// A GET by `key` of `staff`, signed now.
async fn get(app: &Router, key: &SigningKey, staff: StaffId, target: &str) -> (StatusCode, Value) {
    call(app, (key, staff), "GET", target, None).await
}

/// A request by `who` with `body` as JSON, signed now.
async fn call(
    app: &Router,
    (key, staff): Who<'_>,
    method: &str,
    target: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let body = body
        .map(|body| body.to_string().into_bytes())
        .unwrap_or_default();
    let signature = sign(key, staff, method, target, &body, now());
    send(app, method, target, body, Some(&signature)).await
}

#[sqlx::test(migrations = false)]
async fn the_first_owner_reads_who_they_are(pool: PgPool) {
    let app = app(&pool).await;
    let owner = key();
    let staff = first_owner(&pool, &owner).await;
    let (status, body) = get(&app, &owner, staff, "/staff/me").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({
            "staff": hex(staff.as_bytes()),
            "roles": ["owner"],
            "permissions": ["manage_staff", "moderate", "operate_infrastructure", "enter_costs", "read_staff_log", "curate"],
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
    let (moderator_id, moderator) = member(&app, (&owner, owner_id), "moderator").await;
    let (operator_id, operator) = member(&app, (&owner, owner_id), "operator").await;
    let (curator_id, curator) = member(&app, (&owner, owner_id), "curator").await;
    let roles = format!("/staff/members/{}/roles", hex(moderator_id.as_bytes()));
    let (status, body) = call(
        &app,
        (&owner, owner_id),
        "PUT",
        &roles,
        Some(json!({"roles": ["moderator", "auditor"]})),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    for (label, key, staff, target, expected) in [
        ("owner", &owner, owner_id, "/moderate", StatusCode::OK),
        (
            "moderator",
            &moderator,
            moderator_id,
            "/moderate",
            StatusCode::OK,
        ),
        (
            "given the auditor role",
            &moderator,
            moderator_id,
            "/staff/log",
            StatusCode::OK,
        ),
        (
            "operator",
            &operator,
            operator_id,
            "/moderate",
            StatusCode::FORBIDDEN,
        ),
        (
            "curator",
            &curator,
            curator_id,
            "/moderate",
            StatusCode::FORBIDDEN,
        ),
        (
            "operator on an owner's route",
            &operator,
            operator_id,
            "/staff/members",
            StatusCode::FORBIDDEN,
        ),
    ] {
        let (status, body) = get(&app, key, staff, target).await;
        assert_eq!(status, expected, "{label}: {body}");
        if expected == StatusCode::FORBIDDEN {
            assert_eq!(body["code"], "missing_permission", "{label}");
        } else if target == "/moderate" {
            assert_eq!(body["staff"], hex(staff.as_bytes()), "{label}");
        }
    }
    let (status, _) = call(
        &app,
        (&owner, owner_id),
        "PUT",
        &roles,
        Some(json!({"roles": ["auditor"]})),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = get(&app, &moderator, moderator_id, "/moderate").await;
    assert_eq!(
        (status, &body["code"]),
        (StatusCode::FORBIDDEN, &json!("missing_permission")),
        "a role taken"
    );
}

#[sqlx::test(migrations = false)]
async fn a_request_not_signed_by_a_current_staff_key_gets_one_refusal(pool: PgPool) {
    let app = app(&pool).await;
    let owner = key();
    let owner_id = first_owner(&pool, &owner).await;
    let by_owner = (&owner, owner_id);
    let (moderator_id, moderator) = member(&app, by_owner, "moderator").await;
    let (auditor_id, auditor) = member(&app, by_owner, "auditor").await;
    let second = key();
    let added = format!("/staff/members/{}/keys", hex(auditor_id.as_bytes()));
    let (status, _) = call(
        &app,
        by_owner,
        "POST",
        &added,
        Some(json!({"key": encoded(&second)})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let without_query = sign(&second, auditor_id, "GET", "/staff/me", b"", now());
    let stranger = sign(&key(), owner_id, "GET", "/staff/me", b"", now());
    let revoke = format!(
        "/staff/keys/{}",
        hex(KeyId::of(auditor.verifying_key()).as_bytes())
    );
    assert_eq!(
        call(&app, by_owner, "DELETE", &revoke, None).await.0,
        StatusCode::NO_CONTENT
    );
    let revoked_key = sign(&auditor, auditor_id, "GET", "/staff/me", b"", now());
    let revoke = format!("/staff/members/{}", hex(moderator_id.as_bytes()));
    assert_eq!(
        call(&app, by_owner, "DELETE", &revoke, None).await.0,
        StatusCode::NO_CONTENT
    );
    let revoked_member = sign(&moderator, moderator_id, "GET", "/staff/me", b"", now());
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
        (
            "path that is not UTF-8, unsigned",
            "/staff/members/%FF",
            None,
        ),
    ] {
        let method = if target.starts_with("/staff/members") {
            "DELETE"
        } else {
            "GET"
        };
        let (status, body) = send(&app, method, target, Vec::new(), signature.as_deref()).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{label}: {body}");
        refusals.push((label, body));
    }
    for (label, body) in &refusals {
        assert_eq!(body, &refusals[0].1, "{label}");
    }
    assert_eq!(refusals[0].1["code"], "not_staff");
    assert_eq!(
        get(&app, &second, auditor_id, "/staff/me").await.0,
        StatusCode::OK,
        "the added key"
    );
}

#[sqlx::test(migrations = false)]
async fn a_staff_signature_is_accepted_once_and_only_while_fresh(pool: PgPool) {
    let app = app(&pool).await;
    let owner = key();
    let staff = first_owner(&pool, &owner).await;
    let stale = sign(
        &owner,
        staff,
        "GET",
        "/staff/me",
        b"",
        UnixTime::from_secs(now().as_secs() - 301),
    );
    let (status, body) = send(&app, "GET", "/staff/me", Vec::new(), Some(&stale)).await;
    assert_eq!(
        (status, &body["code"]),
        (StatusCode::UNAUTHORIZED, &json!("expired"))
    );
    let signature = sign(&owner, staff, "GET", "/staff/me", b"", now());
    assert_eq!(
        send(&app, "GET", "/staff/me", Vec::new(), Some(&signature))
            .await
            .0,
        StatusCode::OK
    );
    let (status, body) = send(&app, "GET", "/staff/me", Vec::new(), Some(&signature)).await;
    assert_eq!(
        (status, &body["code"]),
        (StatusCode::UNAUTHORIZED, &json!("replayed"))
    );
}

/// The actions of the staff log, newest first.
async fn actions(app: &Router, owner: Who<'_>) -> Vec<Value> {
    let (status, page) = call(app, owner, "GET", "/staff/log", None).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    page["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| entry["action"].clone())
        .collect()
}

#[sqlx::test(migrations = false)]
async fn enrolment_converges_and_a_revoked_key_or_member_stays_out(pool: PgPool) {
    let app = app(&pool).await;
    let owner = key();
    let owner_id = first_owner(&pool, &owner).await;
    let by_owner = (&owner, owner_id);
    let (first, second) = (key(), key());
    let enrol = |key: &SigningKey, role: &str| json!({"key": encoded(key), "roles": [role]});
    let (status, enrolled) = call(
        &app,
        by_owner,
        "POST",
        "/staff/members",
        Some(enrol(&first, "moderator")),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{enrolled}");
    let member = hex(staff_id(&enrolled["staff"]).as_bytes());
    let keys = format!("/staff/members/{member}/keys");
    let first_id = hex(KeyId::of(first.verifying_key()).as_bytes());
    let owner_keys = format!("/staff/members/{}/keys", hex(owner_id.as_bytes()));
    let new_key = |key: &SigningKey| Some(json!({"key": encoded(key)}));
    for (label, method, target, body, expected, code) in [
        (
            "enrol again",
            "POST",
            "/staff/members",
            Some(enrol(&first, "finance")),
            StatusCode::OK,
            None,
        ),
        (
            "add a key",
            "POST",
            keys.as_str(),
            new_key(&second),
            StatusCode::OK,
            None,
        ),
        (
            "add it again",
            "POST",
            keys.as_str(),
            new_key(&second),
            StatusCode::OK,
            None,
        ),
        (
            "its key to another member",
            "POST",
            owner_keys.as_str(),
            new_key(&second),
            StatusCode::CONFLICT,
            Some("key_unavailable"),
        ),
        (
            "revoke a key",
            "DELETE",
            &format!("/staff/keys/{first_id}"),
            None,
            StatusCode::NO_CONTENT,
            None,
        ),
        (
            "revoke it again",
            "DELETE",
            &format!("/staff/keys/{first_id}"),
            None,
            StatusCode::NO_CONTENT,
            None,
        ),
        (
            "enrol a revoked key",
            "POST",
            "/staff/members",
            Some(enrol(&first, "moderator")),
            StatusCode::CONFLICT,
            Some("key_unavailable"),
        ),
        (
            "revoke the member",
            "DELETE",
            &format!("/staff/members/{member}"),
            None,
            StatusCode::NO_CONTENT,
            None,
        ),
        (
            "revoke them again",
            "DELETE",
            &format!("/staff/members/{member}"),
            None,
            StatusCode::NO_CONTENT,
            None,
        ),
        (
            "roles of a revoked member",
            "PUT",
            &format!("/staff/members/{member}/roles"),
            Some(json!({"roles": []})),
            StatusCode::CONFLICT,
            Some("member_revoked"),
        ),
        (
            "unknown member",
            "DELETE",
            &format!("/staff/members/{}", "0".repeat(32)),
            None,
            StatusCode::NOT_FOUND,
            Some("not_found"),
        ),
        (
            "unknown key",
            "DELETE",
            &format!("/staff/keys/{}", "0".repeat(64)),
            None,
            StatusCode::NOT_FOUND,
            Some("not_found"),
        ),
        (
            "uppercase staff id",
            "DELETE",
            &format!("/staff/members/A{}", member.get(1..).unwrap_or_default()),
            None,
            StatusCode::BAD_REQUEST,
            Some("malformed"),
        ),
        (
            "key that does not parse",
            "POST",
            "/staff/members",
            Some(json!({"key": "AAAA", "roles": []})),
            StatusCode::BAD_REQUEST,
            Some("malformed"),
        ),
    ] {
        let (status, body) = call(&app, by_owner, method, target, body).await;
        assert_eq!(status, expected, "{label}: {body}");
        assert_eq!(body["code"].as_str(), code, "{label}");
        if label == "enrol again" {
            assert_eq!(body, enrolled, "{label}");
        }
    }
    let (status, list) = call(&app, by_owner, "GET", "/staff/members", None).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let listed = list["members"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|listed| listed["staff"] == json!(member))
        .unwrap_or_else(|| panic!("{list}"));
    assert_eq!(listed["roles"], json!(["moderator"]));
    assert!(listed["revoked_at"].is_i64(), "{listed}");
    let mut standing: Vec<(String, bool)> = listed["keys"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|key| (key["key_id"].to_string(), key["revoked_at"].is_null()))
        .collect();
    standing.sort();
    let second_id = hex(KeyId::of(second.verifying_key()).as_bytes());
    let mut expected = [
        (json!(first_id).to_string(), false),
        (json!(second_id).to_string(), true),
    ];
    expected.sort();
    assert_eq!(standing, expected);
    assert_eq!(
        actions(&app, by_owner).await,
        [
            "revoke_member",
            "revoke_key",
            "add_key",
            "enrol_member",
            "enrol_first_owner"
        ],
        "one entry per change, none for a change that changes nothing"
    );
}

#[sqlx::test(migrations = false)]
async fn no_route_leaves_the_platform_without_a_current_owner(pool: PgPool) {
    let app = app(&pool).await;
    let owner = key();
    let owner_id = first_owner(&pool, &owner).await;
    let by_owner = (&owner, owner_id);
    let id = hex(owner_id.as_bytes());
    let key_id = hex(KeyId::of(owner.verifying_key()).as_bytes());
    for (label, method, target, body) in [
        (
            "revoke the last owner",
            "DELETE",
            format!("/staff/members/{id}"),
            None,
        ),
        (
            "revoke the last owner's last key",
            "DELETE",
            format!("/staff/keys/{key_id}"),
            None,
        ),
        (
            "take the last owner's role",
            "PUT",
            format!("/staff/members/{id}/roles"),
            Some(json!({"roles": ["moderator"]})),
        ),
    ] {
        let (status, body) = call(&app, by_owner, method, &target, body).await;
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::CONFLICT, &json!("last_owner")),
            "{label}"
        );
    }
    let (other_id, other) = member(&app, by_owner, "owner").await;
    // Both owners revoke themselves at the same moment: both requests pass
    // the signature check and wait for the log's lock, held here.
    let held = hold_log(&pool).await;
    let one = spawn_call(
        &app,
        owner,
        owner_id,
        "DELETE",
        format!("/staff/members/{id}"),
        None,
    );
    let other_target = format!("/staff/members/{}", hex(other_id.as_bytes()));
    let two = spawn_call(&app, other, other_id, "DELETE", other_target, None);
    wait_on_log(&pool, 2).await;
    held.commit().await.unwrap_or_else(|err| panic!("{err}"));
    let mut statuses = [
        one.await.unwrap_or_else(|err| panic!("{err}")).0,
        two.await.unwrap_or_else(|err| panic!("{err}")).0,
    ];
    statuses.sort_unstable();
    assert_eq!(statuses, [StatusCode::NO_CONTENT, StatusCode::CONFLICT]);
    let owners: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM staff.members m JOIN staff.roles r USING (staff)
         WHERE r.role = 'owner' AND m.revoked_at IS NULL",
    )
    .fetch_one(&pool)
    .await
    .unwrap_or_default();
    assert_eq!(owners, 1);
}

/// Takes the staff log's lock on a transaction of its own.
async fn hold_log(pool: &PgPool) -> sqlx::Transaction<'static, sqlx::Postgres> {
    let mut held = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("LOCK TABLE staff.log IN EXCLUSIVE MODE")
        .execute(&mut *held)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    held
}

/// Sends a request by `key` of `staff` on a task of its own.
fn spawn_call(
    app: &Router,
    key: SigningKey,
    staff: StaffId,
    method: &'static str,
    target: String,
    body: Option<Value>,
) -> tokio::task::JoinHandle<(StatusCode, Value)> {
    let app = app.clone();
    tokio::spawn(async move { call(&app, (&key, staff), method, &target, body).await })
}

/// Waits until `count` connections wait for a lock, the log's while
/// `hold_log` holds it.
async fn wait_on_log(pool: &PgPool, count: i64) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() AND wait_event_type = 'Lock'",
        )
        .fetch_one(pool)
        .await
        .unwrap_or_default();
        if waiting >= count {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{count} requests never waited for the log"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// The actions of the staff log, oldest first, read from the table.
async fn logged(pool: &PgPool) -> Vec<String> {
    sqlx::query_scalar("SELECT action FROM staff.log ORDER BY seq")
        .fetch_all(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
}

#[sqlx::test(migrations = false)]
async fn a_request_accepted_before_its_signer_is_revoked_changes_nothing(pool: PgPool) {
    let app = app(&pool).await;
    let first = key();
    let first_id = first_owner(&pool, &first).await;
    let (second_id, second) = member(&app, (&first, first_id), "owner").await;
    // The second owner revokes the first, whose enrolment, accepted
    // already, waits for the log's lock behind that revocation.
    let held = hold_log(&pool).await;
    let target = format!("/staff/members/{}", hex(first_id.as_bytes()));
    let revoke = spawn_call(&app, second, second_id, "DELETE", target, None);
    wait_on_log(&pool, 1).await;
    let body = json!({"key": encoded(&key()), "roles": ["owner"]});
    let path = "/staff/members".to_owned();
    let enrol = spawn_call(&app, first, first_id, "POST", path, Some(body));
    wait_on_log(&pool, 2).await;
    held.commit().await.unwrap_or_else(|err| panic!("{err}"));
    let revoke = revoke.await.unwrap_or_else(|err| panic!("{err}"));
    let enrol = enrol.await.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(
        (revoke.0, enrol.0, &enrol.1["code"]),
        (
            StatusCode::NO_CONTENT,
            StatusCode::UNAUTHORIZED,
            &json!("not_staff")
        )
    );
    assert_eq!(
        logged(&pool).await,
        ["enrol_first_owner", "enrol_member", "revoke_member"]
    );
}

#[sqlx::test(migrations = false)]
async fn the_log_appends_only_for_a_current_caller_who_holds_the_actions_permission(pool: PgPool) {
    let app = app(&pool).await;
    let owner = key();
    let owner_id = first_owner(&pool, &owner).await;
    let (moderator_id, moderator) = member(&app, (&owner, owner_id), "moderator").await;
    let mut answers = Vec::new();
    for (staff, key) in [(moderator_id, &moderator), (owner_id, &owner)] {
        let (status, body) = get(&app, key, staff, "/append-set-roles").await;
        answers.push((status, body["code"].clone()));
    }
    assert_eq!(
        answers,
        [
            (StatusCode::UNAUTHORIZED, json!("not_staff")),
            (StatusCode::NO_CONTENT, Value::Null)
        ]
    );
    assert_eq!(
        logged(&pool).await,
        ["enrol_first_owner", "enrol_member", "set_roles"]
    );
}

#[sqlx::test(migrations = false)]
async fn the_log_tells_who_else_did_the_same_lately(pool: PgPool) {
    let _ = app(&pool).await;
    let [me, other, gone] = [7, 8, 9].map(|id| StaffId::from_bytes([id; 16]));
    sqlx::query("INSERT INTO staff.members VALUES ($1, 0, NULL), ($2, 0, 5)")
        .bind(&other.as_bytes()[..])
        .bind(&gone.as_bytes()[..])
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let entry = StaffLogEntry {
        action: StaffAction::CaseRead,
        resource: StaffResource::Case([1; 16]),
    };
    let mut conn = pool.acquire().await.unwrap_or_else(|err| panic!("{err}"));
    let told_other = Some((other, 980));
    // Each entry comes after those before it; `told` is what `me` learns then.
    for (seq, (label, ago, actor, action, case, told)) in [
        ("too long ago", 61, other, "case_read", 1_u8, None),
        ("another action", 50, other, "add_key", 1, None),
        ("another case", 40, other, "case_read", 2, None),
        ("a revoked member", 30, gone, "case_read", 1, None),
        ("somebody else", 20, other, "case_read", 1, told_other),
        ("me", 10, me, "case_read", 1, told_other),
        (
            "another case decided",
            9,
            other,
            "case_decide",
            2,
            told_other,
        ),
        ("decided since", 8, other, "case_decide", 1, None),
    ]
    .into_iter()
    .enumerate()
    {
        sqlx::query(
            "WITH clock AS (UPDATE staff.clock SET value = 1000)
             INSERT INTO staff.log (seq, at, actor, action, resource, previous, hash)
             VALUES ($1 + 1, 1000 - $2, $3, $4, $5, sha256(''), sha256(''))",
        )
        .bind(seq as i64)
        .bind(ago)
        .bind(&actor.as_bytes()[..])
        .bind(action)
        .bind(&[case; 16][..])
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        let last = Log
            .last_by_other(&mut conn, me, entry, StaffAction::CaseDecide, 60)
            .await;
        assert_eq!(last.unwrap_or_else(|err| panic!("{err}")), told, "{label}");
    }
}

#[sqlx::test(migrations = false)]
async fn the_log_names_the_others_who_hold_a_permission_and_can_sign(pool: PgPool) {
    let app = app(&pool).await;
    let owner = key();
    let owner_id = first_owner(&pool, &owner).await;
    let by_owner = (&owner, owner_id);
    let (me, _) = member(&app, by_owner, "moderator").await;
    let (second, _) = member(&app, by_owner, "moderator").await;
    let (without_key, lost) = member(&app, by_owner, "moderator").await;
    let (revoked, _) = member(&app, by_owner, "moderator").await;
    member(&app, by_owner, "auditor").await;
    for gone in [
        format!(
            "/staff/keys/{}",
            hex(KeyId::of(lost.verifying_key()).as_bytes())
        ),
        format!("/staff/members/{}", hex(revoked.as_bytes())),
    ] {
        let (status, answer) = call(&app, by_owner, "DELETE", &gone, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{gone}: {answer}");
    }
    let mut conn = pool.acquire().await.unwrap_or_else(|err| panic!("{err}"));
    let mut others = async |staff| {
        let others = Log
            .others_with(&mut conn, staff, Permission::Moderate)
            .await;
        others.unwrap_or_else(|err| panic!("{err}"))
    };
    let mut expected = [owner_id, second];
    expected.sort_unstable_by_key(|staff| *staff.as_bytes());
    assert_eq!(others(me).await, expected);
    assert!(!others(without_key).await.contains(&without_key));
}

#[sqlx::test(migrations = false)]
async fn the_staff_log_is_an_append_only_chain_read_newest_first(pool: PgPool) {
    let app = app(&pool).await;
    let owner = key();
    let owner_id = first_owner(&pool, &owner).await;
    let by_owner = (&owner, owner_id);
    let (auditor_id, auditor) = member(&app, by_owner, "auditor").await;
    member(&app, by_owner, "moderator").await;
    let (status, page) = get(&app, &auditor, auditor_id, "/staff/log").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["head"], page["entries"][0]["hash"]);
    assert_eq!(page["entries"][0]["seq"], 3);
    assert_eq!(page["entries"][0]["actor"], json!(hex(owner_id.as_bytes())));
    assert_eq!(page["entries"][2]["actor"], Value::Null);
    let head = page["head"].as_str().unwrap_or_default().to_owned();
    assert_eq!(
        ws_staff::check_log(&pool)
            .await
            .ok()
            .map(|chain| match chain {
                Chain::Intact { head } => head.map(|head| hex(&head)),
                Chain::Broken { seq } => panic!("broken at {seq}"),
            }),
        Some(Some(head.clone()))
    );
    let (_, older) = get(&app, &auditor, auditor_id, "/staff/log?before=3").await;
    assert_eq!(older["entries"].as_array().map(Vec::len), Some(2));
    assert_eq!(
        (older["entries"][0]["seq"].clone(), older["head"].clone()),
        (json!(2), json!(head))
    );
    for statement in [
        "UPDATE staff.log SET at = at + 1",
        "DELETE FROM staff.log",
        "TRUNCATE staff.log",
    ] {
        let refused = sqlx::query(statement).execute(&pool).await;
        assert!(refused.is_err(), "{statement}");
    }
    // A login that may drop the trigger changes entries; the chain shows
    // it, first an entry whose hash no longer fits, then one rewritten
    // with its hash by the encoding of the README.
    let run = |statement: &'static str| sqlx::query(statement).execute(&pool);
    run("ALTER TABLE staff.log DISABLE TRIGGER log_append_only")
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    run("UPDATE staff.log SET at = at + 1 WHERE seq = 3")
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(
        ws_staff::check_log(&pool).await.ok(),
        Some(Chain::Broken { seq: 3 })
    );
    let (at, resource): (i64, Vec<u8>) =
        sqlx::query_as("SELECT at + 1, resource FROM staff.log WHERE seq = 1")
            .fetch_one(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    let mut hasher = ws_crypto::ContentHasher::new();
    hasher
        .update(b"whitespace/staff/v1/log-entry")
        .update(&1_i64.to_be_bytes())
        .update(&at.to_be_bytes())
        .update(&[0; 32])
        .update(&[0, 17])
        .update(b"enrol_first_owner")
        .update(&[16])
        .update(&resource);
    sqlx::query("UPDATE staff.log SET at = $1, hash = $2 WHERE seq = 1")
        .bind(at)
        .bind(hasher.finalize().as_bytes().to_vec())
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(
        ws_staff::check_log(&pool).await.ok(),
        Some(Chain::Broken { seq: 2 })
    );
}
