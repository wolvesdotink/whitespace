//! Signed staff requests of the tests that moderate.

use axum::http::StatusCode;
use serde_json::Value;
use ws_crypto::SigningKey;
use ws_protocol::AccountId;
use ws_protocol::identity::{HttpRequest, RequestDomain, RequestNonce, RequestSignature};
use ws_staff::FirstOwner;

use super::Reply;
use super::devices::{Setup, hex, now, request};

/// The staff id of the hub's first owner with the key `owner`, enrolled now
/// or by the start.
pub async fn enrolled_owner(setup: &Setup, owner: &SigningKey) -> String {
    match ws_staff::enrol_first_owner(setup.state.pool(), owner.verifying_key()).await {
        Ok(FirstOwner::Enrolled(staff) | FirstOwner::Recorded(staff)) => hex(staff.as_bytes()),
        other => panic!("{other:?}"),
    }
}

/// A staff request by `key` of the staff member `staff`, signed now, with
/// the JSON it answers.
pub async fn staff_call(
    setup: &Setup,
    by: (&SigningKey, &str),
    method: &str,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let reply = staff_reply(setup, by, method, path, body).await;
    let json = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
    (reply.status, json)
}

/// As [`staff_call`], with the answer as it came.
pub async fn staff_reply(
    setup: &Setup,
    (key, staff): (&SigningKey, &str),
    method: &str,
    path: &str,
    body: Option<Value>,
) -> Reply {
    let body = body.map(|body| body.to_string()).unwrap_or_default();
    let bytes: Vec<u8> = (0..16)
        .filter_map(|i| u8::from_str_radix(staff.get(2 * i..2 * i + 2)?, 16).ok())
        .collect();
    let account = AccountId::from_bytes(bytes.try_into().unwrap_or_else(|_| panic!("{staff}")));
    let (signed_path, query) = path.split_once('?').unwrap_or((path, ""));
    let signature = RequestSignature::sign_in(
        RequestDomain::Staff,
        key,
        account,
        &setup.audience,
        &HttpRequest::new(method, signed_path, query, body.as_bytes()),
        // The staff verifier reads no hub clock, so the real time also when
        // the test sets the hub's.
        now(),
        RequestNonce::generate().unwrap_or_else(|err| panic!("{err}")),
    )
    .unwrap_or_else(|err| panic!("{err}"))
    .to_header_value();
    setup
        .send(request(method, path, body, Some(&signature)))
        .await
}
