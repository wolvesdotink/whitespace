//! The boxes through which a device that is signed in lets a new one in.

use crate::common;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_protocol::limits::{MAX_APPROVAL_ANSWER_LEN, MAX_APPROVAL_OFFER_LEN};

const LIFETIME: u64 = 600;

fn name(byte: u8) -> String {
    hex(&[byte; 32])
}

async fn ask(hub: &Hub, method: Method, path: &str, body: Value) -> Reply {
    let request = Request::builder()
        .method(method)
        .uri(format!("/identity/approval-boxes/{path}"));
    hub.send(request.body(Body::from(body.to_string())).unwrap())
        .await
}

async fn put(hub: &Hub, name: &str, number: u8, message: &[u8]) -> Reply {
    let path = format!("{name}/messages/{number}");
    ask(hub, Method::PUT, &path, json!({"message": b64(message)})).await
}

async fn read(hub: &Hub, name: &str) -> Reply {
    ask(hub, Method::GET, name, Value::Null).await
}

async fn empty(hub: &Hub, name: &str) {
    ask(hub, Method::DELETE, name, Value::Null)
        .await
        .assert_status(StatusCode::NO_CONTENT);
}

#[sqlx::test(migrations = false)]
async fn two_devices_exchange_three_messages_in_their_order(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let name = name(1);
    let missing = |reply: Reply| reply.assert_refused(StatusCode::NOT_FOUND, "approval_not_found");
    missing(read(&hub, &name).await);
    missing(put(&hub, &name, 2, b"nonce").await);
    let offer = vec![1; MAX_APPROVAL_OFFER_LEN];
    let answer = vec![3; MAX_APPROVAL_ANSWER_LEN];
    let messages = [&offer[..], b"nonce", &answer];
    for (number, message) in (1u8..).zip(messages) {
        let sent = put(&hub, &name, number, message).await;
        sent.assert_status(StatusCode::CREATED);
        // A device whose connection broke sends it again.
        let again = put(&hub, &name, number, message).await;
        again.assert_status(StatusCode::OK);
        let there: Vec<_> = messages[..number.into()].iter().map(|m| b64(m)).collect();
        let seen = read(&hub, &name).await;
        assert_eq!(
            seen.assert_status(StatusCode::OK),
            &json!({"messages": there})
        );
        if number == 1 {
            missing(put(&hub, &name, 3, &answer).await);
        }
    }
}

#[sqlx::test(migrations = false)]
async fn a_name_takes_no_second_offer_also_after_the_answer_the_end_and_its_time(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let name = name(2);
    let used = |reply: Reply| reply.assert_refused(StatusCode::CONFLICT, "approval_used");
    let missing = |reply: Reply| reply.assert_refused(StatusCode::NOT_FOUND, "approval_not_found");
    put(&hub, &name, 1, b"offer")
        .await
        .assert_status(StatusCode::CREATED);
    used(put(&hub, &name, 1, b"thief").await);
    put(&hub, &name, 2, b"answer")
        .await
        .assert_status(StatusCode::CREATED);
    used(put(&hub, &name, 1, b"thief").await);
    used(put(&hub, &name, 2, b"thief").await);

    empty(&hub, &name).await;
    missing(read(&hub, &name).await);
    used(put(&hub, &name, 1, b"thief").await);
    used(put(&hub, &name, 1, b"offer").await);
    missing(put(&hub, &name, 2, b"answer").await);

    // One that nobody emptied, once its time is over.
    let late = self::name(3);
    put(&hub, &late, 1, b"offer")
        .await
        .assert_status(StatusCode::CREATED);
    hub.clock.set(T0 + LIFETIME - 1);
    read(&hub, &late).await.assert_status(StatusCode::OK);
    hub.clock.set(T0 + LIFETIME);
    missing(read(&hub, &late).await);
    missing(put(&hub, &late, 2, b"answer").await);
    used(put(&hub, &late, 1, b"thief").await);
}

#[sqlx::test(migrations = false)]
async fn a_box_refuses_other_names_places_and_long_messages(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let good = name(4);
    let bad = StatusCode::BAD_REQUEST;
    for path in ["AB", &format!("{good}0"), &name(0xab).to_uppercase()] {
        read(&hub, path).await.assert_refused(bad, "malformed");
    }
    for path in ["0", "4", "x"].map(|number| format!("{good}/messages/{number}")) {
        let reply = ask(&hub, Method::PUT, &path, json!({"message": "AA"})).await;
        reply.assert_refused(bad, "malformed");
    }
    let too_long = [
        (1, vec![1; MAX_APPROVAL_OFFER_LEN + 1]),
        (2, vec![1; MAX_APPROVAL_ANSWER_LEN + 1]),
    ];
    for (number, message) in too_long {
        let reply = put(&hub, &good, number, &message).await;
        reply.assert_refused(bad, "over_limit");
    }
}
