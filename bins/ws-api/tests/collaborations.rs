//! Two people who agree on terms, over the hub with every module: the
//! signatures verify against the device keys the identity module holds, and
//! the second one makes a project in the projects module.

mod common;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Device, Setup, hex};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_protocol::terms::{Side, Terms, TermsSignature};

/// The answer to a request with `body` that `device` signs.
async fn told(setup: &Setup, device: &Device, path: &str, body: &Value) -> Value {
    let request = setup.signed(device, "POST", path, &body.to_string());
    let reply = setup.send(request).await;
    assert!(reply.status.is_success(), "{path}: {:?}", reply.body);
    reply.json()
}

#[sqlx::test(migrations = false)]
async fn two_signatures_make_a_project_of_both(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let (first, second) = (setup.device().await, setup.device().await);
    // No hub lets an account choose everyone yet, so this row stands in for it.
    sqlx::query("INSERT INTO collaborations.sides VALUES ($1, 0)")
        .bind(&second.account.as_bytes()[..])
        .execute(setup.state.pool())
        .await
        .unwrap();
    let request = json!({
        "account": hex(second.account.as_bytes()),
        "title": "A walk",
        "brief": "Ten photos of the harbour.",
        "creation_key": "0a".repeat(16),
    });
    let request = told(&setup, &first, "/collaborations/requests", &request).await;
    let path = format!(
        "/collaborations/requests/{}",
        request["id"].as_str().unwrap()
    );
    let accept = setup.signed(&second, "POST", &format!("{path}/accept"), "");
    assert_eq!(setup.send(accept).await.status, StatusCode::NO_CONTENT);

    let terms = json!({
        "number": 1, "owner": "second", "answer_days": 7, "change_rounds": 2,
        "public_days": 90, "shares_figures": false, "title": "Harbour", "agreed": "",
        "parts": [{ "kind": "post", "by": "second", "shows": "The harbour.",
            "last_day": setup.now().as_secs() / 86_400 + 1 }],
        "note": "",
    });
    let mut answer = told(&setup, &first, &format!("{path}/terms"), &terms).await;
    for (device, side) in [(&first, Side::First), (&second, Side::Second)] {
        assert_eq!(answer["project"], Value::Null);
        let bytes = answer["versions"][0]["terms"].as_str().unwrap();
        let terms = Terms::from_bytes(&URL_SAFE_NO_PAD.decode(bytes).unwrap()).unwrap();
        let signature = TermsSignature::new(device.account, side, setup.now(), terms);
        let envelope = signature.sign(&device.key).unwrap();
        let body = json!({ "number": 1, "signature": URL_SAFE_NO_PAD.encode(envelope.as_bytes()) });
        answer = told(&setup, device, &format!("{path}/signatures"), &body).await;
    }
    assert_eq!(answer["holds"], 1);
    let project = format!("/projects/{}", answer["project"].as_str().unwrap());
    for (device, role) in [(&first, "admin"), (&second, "owner")] {
        let page = setup.call(device, "GET", &project).await.json();
        assert_eq!(
            (&page["name"], &page["role"]),
            (&json!("Harbour"), &json!(role))
        );
        assert_eq!(page["is_private"], true);
    }
}
