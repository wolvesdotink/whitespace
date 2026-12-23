//! An account's notifications, after every event was handled.

use axum::http::StatusCode;
use serde_json::Value;

use super::devices::{Device, Setup};
use super::run_outbox;

/// The id and the subject of each notification of `device` newer than
/// `newer_than`, after every event was handled.
pub async fn told(setup: &Setup, device: &Device, newer_than: i64) -> Vec<(i64, Value)> {
    run_outbox(setup.state.pool()).await;
    let path = format!("/notifications/mine?newer_than={newer_than}");
    let reply = setup.call(device, "GET", &path).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    let list = reply.json()["notifications"].as_array().cloned();
    list.unwrap_or_default()
        .into_iter()
        .map(|entry| (entry["id"].as_i64().unwrap_or(0), entry["about"].clone()))
        .collect()
}

/// Moves every notification into the past, instead of waiting.
pub async fn a_minute_later(setup: &Setup) {
    sqlx::query("UPDATE notifications.notifications SET made_at = made_at - 60")
        .execute(setup.state.pool())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
}
