//! Events: each change writes exactly one, with the documented payload,
//! and a refused change or a request that changes nothing writes none.
//! The tests that a failed change writes none, and that the event commits
//! with the change, need the test hooks and live in `src/tests`.

use crate::common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;

/// Asserts that the outbox holds exactly `expected` after `before` events.
#[track_caller]
fn assert_new_events(all: &[(String, Value)], before: usize, expected: &[(&str, Value)]) {
    let new: Vec<(&str, &Value)> = all[before..]
        .iter()
        .map(|(topic, payload)| (topic.as_str(), payload))
        .collect();
    let expected: Vec<(&str, &Value)> = expected
        .iter()
        .map(|(topic, payload)| (*topic, payload))
        .collect();
    assert_eq!(new, expected);
}

/// Every string in `value`, at any depth.
fn strings<'a>(value: &'a Value, out: &mut Vec<&'a str>) {
    match value {
        Value::String(text) => out.push(text),
        Value::Array(items) => items.iter().for_each(|item| strings(item, out)),
        Value::Object(map) => map.values().for_each(|item| strings(item, out)),
        _ => {}
    }
}

/// Asserts that the newest event names no handle that the public routes
/// would not show for its account right now: every handle in the payload
/// is a profile's handle, and no handle row that answers 404 appears.
async fn assert_newest_event_shows_only_public_handles(site: &Site) {
    let all = site.all_events().await;
    let (topic, payload) = all.last().unwrap_or_else(|| panic!("no event"));
    let account = payload["account"].as_str().unwrap_or_default();
    let mut texts = Vec::new();
    strings(payload, &mut texts);
    let known: Vec<String> = site.handle_rows().await.into_iter().map(|r| r.0).collect();
    for text in texts {
        if !known.iter().any(|handle| handle == text) {
            continue;
        }
        let reply = site.get(&format!("/profiles/{text}")).await;
        assert_eq!(
            reply.status,
            StatusCode::OK,
            "{topic} names {text}, which the public routes do not show: {payload}"
        );
        assert_eq!(reply.body["account"], account, "{topic}: {payload}");
    }
}

#[sqlx::test(migrations = false)]
async fn each_change_writes_exactly_one_event(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    let id = hex(quill.as_bytes());

    site.put(
        quill,
        &json!({"handle": "quill.fern", "display_name": "Quill"}),
    )
    .await
    .assert_status(StatusCode::CREATED);
    let all = site.all_events().await;
    assert_new_events(
        &all,
        0,
        &[(
            "profiles.profile_created",
            json!({"account": id, "handle": "quill.fern", "changed": ["handle", "display_name"]}),
        )],
    );
    assert_newest_event_shows_only_public_handles(&site).await;

    site.clock.advance(5);
    site.put(
        quill,
        &json!({"handle": "quill.fern", "display_name": "Quill Fern"}),
    )
    .await
    .assert_status(StatusCode::OK);
    let all = site.all_events().await;
    assert_new_events(
        &all,
        1,
        &[(
            "profiles.profile_updated",
            json!({"account": id, "handle": "quill.fern", "changed": ["display_name"]}),
        )],
    );
    assert_newest_event_shows_only_public_handles(&site).await;

    // A rename names the new handle only. The old one is held and
    // answers 404, so the event does not name it.
    site.clock.advance(5);
    site.put(
        quill,
        &json!({"handle": "fern.quill", "display_name": "Quill Fern", "bio": "Moss."}),
    )
    .await
    .assert_status(StatusCode::OK);
    let all = site.all_events().await;
    assert_new_events(
        &all,
        2,
        &[(
            "profiles.profile_updated",
            json!({"account": id, "handle": "fern.quill", "changed": ["handle", "bio"]}),
        )],
    );
    assert_newest_event_shows_only_public_handles(&site).await;

    // The deletion names no handle.
    site.clock.advance(5);
    site.delete(quill)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    let all = site.all_events().await;
    assert_new_events(
        &all,
        3,
        &[("profiles.profile_deleted", json!({"account": id}))],
    );
    assert_newest_event_shows_only_public_handles(&site).await;

    // Created again, with a bio, under the handle it held.
    site.clock.advance(15 * DAY);
    site.put(
        quill,
        &json!({"handle": "quill.fern", "display_name": "Quill", "bio": "Lark."}),
    )
    .await
    .assert_status(StatusCode::CREATED);
    let all = site.all_events().await;
    assert_new_events(
        &all,
        4,
        &[(
            "profiles.profile_created",
            json!({
                "account": id,
                "handle": "quill.fern",
                "changed": ["handle", "display_name", "bio"],
            }),
        )],
    );
    assert_newest_event_shows_only_public_handles(&site).await;

    for (_, payload) in &all {
        assert_no_count_keys(payload);
    }
}

#[sqlx::test(migrations = false)]
async fn a_put_that_changes_nothing_writes_no_event(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    let profile = json!({"handle": "quill.fern", "display_name": "Quill", "bio": "Moss."});
    site.put(quill, &profile)
        .await
        .assert_status(StatusCode::CREATED);
    site.clock.advance(60);
    for same in [
        profile.clone(),
        json!({"handle": "QUILL.FERN", "display_name": " Quill ", "bio": "Moss.\n"}),
    ] {
        site.put(quill, &same).await.assert_status(StatusCode::OK);
    }
    assert_eq!(site.all_events().await.len(), 1);
}

#[sqlx::test(migrations = false)]
async fn refused_requests_write_no_event(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    let moss = account(2);
    site.put_handle(quill, "quill.fern")
        .await
        .assert_status(StatusCode::CREATED);
    site.put_handle(quill, "fern.quill")
        .await
        .assert_status(StatusCode::OK);
    let before = site.all_events().await;

    // Taken, held, reserved, too soon, invalid, malformed.
    site.put_handle(moss, "fern.quill").await.assert_refused(
        StatusCode::CONFLICT,
        "handle_taken",
        Some("/handle"),
    );
    site.put_handle(moss, "quill.fern").await.assert_refused(
        StatusCode::CONFLICT,
        "handle_held",
        Some("/handle"),
    );
    site.put_handle(moss, "admin").await.assert_refused(
        StatusCode::UNPROCESSABLE_ENTITY,
        "handle_reserved",
        Some("/handle"),
    );
    site.put_handle(quill, "third.quill").await.assert_refused(
        StatusCode::CONFLICT,
        "handle_change_too_soon",
        Some("/handle"),
    );
    site.put_handle(moss, "x").await.assert_refused(
        StatusCode::UNPROCESSABLE_ENTITY,
        "too_short",
        Some("/handle"),
    );
    site.send(put_request(moss, "{")).await.assert_refused(
        StatusCode::BAD_REQUEST,
        "malformed",
        None,
    );
    // Unsigned, and a delete of nothing.
    let unsigned = Request::delete("/profiles/me")
        .body(Body::empty())
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(site.send(unsigned).await.status, StatusCode::UNAUTHORIZED);
    site.delete(moss)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "profile_not_found", None);

    assert_eq!(site.all_events().await, before);
    // Moss's refused creations left no trace either.
    site.own(moss)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "profile_not_found", None);
    let accounts: i64 = sqlx::query_scalar("SELECT count(*) FROM profiles.accounts")
        .fetch_one(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(accounts, 1);
}

#[sqlx::test(migrations = false)]
async fn events_reach_a_subscriber(pool: PgPool) {
    // A subscription recorded before the change gets one delivery per
    // event, which shows the event went through ws-core's publish.
    let site = Site::start(pool).await;
    sqlx::query(
        "INSERT INTO ws_core.subscriptions (topic, handler)
         VALUES ('profiles.profile_created', 'probe.on_profile')",
    )
    .execute(&site.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    site.put_handle(account(1), "quill.fern")
        .await
        .assert_status(StatusCode::CREATED);
    let deliveries: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ws_core.deliveries d JOIN ws_core.events e ON e.id = d.event_id
         WHERE e.topic = 'profiles.profile_created' AND d.handler = 'probe.on_profile'",
    )
    .fetch_one(&site.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(deliveries, 1);
}
