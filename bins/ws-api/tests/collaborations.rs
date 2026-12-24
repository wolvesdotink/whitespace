//! Two people who agree on terms, over the hub with every module: the
//! signatures verify against the device keys the identity module holds, and
//! the second one makes a project in the projects module. And what each of the
//! two learns of the other in their notifications.

mod common;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Device, Setup, hex};
use common::notifications::{self, a_minute_later};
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

/// The kinds of the notifications of `device` about the request `id`, newest
/// first.
async fn kinds(setup: &Setup, device: &Device, id: &str) -> Vec<String> {
    let told = notifications::told(setup, device, 0).await.into_iter();
    told.filter(|(_, about)| about["request"] == id)
        .map(|(_, about)| about["kind"].as_str().unwrap().to_owned())
        .collect()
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
    let id = request["id"].as_str().unwrap();
    assert_eq!(
        kinds(&setup, &second, id).await,
        ["collaboration_requested"]
    );
    let block = format!("/social/blocks/{}", hex(first.account.as_bytes()));
    for (method, shown) in [("PUT", 0), ("DELETE", 1)] {
        assert!(
            setup
                .call(&second, method, &block)
                .await
                .status
                .is_success()
        );
        assert_eq!(kinds(&setup, &second, id).await.len(), shown);
    }
    let path = format!("/collaborations/requests/{id}");
    let accept = setup.signed(&second, "POST", &format!("{path}/accept"), "");
    assert_eq!(setup.send(accept).await.status, StatusCode::NO_CONTENT);
    assert_eq!(kinds(&setup, &second, id).await, [""; 0]);
    assert_eq!(kinds(&setup, &first, id).await, ["collaboration_accepted"]);

    let mut words = json!({
        "number": 1, "owner": "second", "answer_days": 7, "change_rounds": 2,
        "public_days": 90, "shares_figures": false, "title": "Harbour", "agreed": "",
        "parts": [{ "kind": "post", "by": "second", "shows": "The harbour.",
            "last_day": setup.now().as_secs() / 86_400 + 1 }],
        "note": "",
    });
    let mut answer = told(&setup, &first, &format!("{path}/terms"), &words).await;
    // Events have no order, so this one is handled before the next one is made.
    assert_eq!(kinds(&setup, &second, id).await, ["terms_written"]);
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

    let signed = ["terms_signed", "collaboration_accepted"];
    assert_eq!(kinds(&setup, &first, id).await, signed);
    let signed = ["terms_signed", "terms_written"];
    assert_eq!(kinds(&setup, &second, id).await, signed);
    // A later version moves the notification of the first one up.
    a_minute_later(&setup).await;
    words["number"] = json!(2);
    told(&setup, &first, &format!("{path}/terms"), &words).await;
    let written = ["terms_written", "terms_signed"];
    assert_eq!(kinds(&setup, &second, id).await, written);
}
