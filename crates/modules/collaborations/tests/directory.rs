//! The directory of people who are open to work together, over HTTP.

use crate::common;

use axum::http::StatusCode;
use common::{Site, TestGraph, account};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::AppState;

fn words() -> Value {
    json!({"topics": ["music", "film"], "languages": ["de", "en"], "work": "both"})
}

/// What `seed` reads of their own part.
async fn own(site: &Site, seed: u8) -> Value {
    let reply = site.ask("GET", account(seed), "/directory/entry").await;
    reply.assert_status(StatusCode::OK).clone()
}

#[sqlx::test(migrations = false)]
async fn only_who_joins_stands_in_it_and_says_what(pool: PgPool) {
    let site = Site::start(pool, 2).await;
    site.set_band(1, 2).await;
    // The band shows before the choice.
    let before = json!({"entry": null, "band": "from_10000"});
    assert_eq!(own(&site, 1).await, before);
    let joined = json!({"entry": words(), "band": "from_10000"});
    let reply = site.join(1, words()).await;
    assert_eq!(*reply.assert_status(StatusCode::OK), joined);
    assert_eq!(own(&site, 1).await, joined);
    assert_eq!(own(&site, 2).await["entry"], Value::Null);

    for (name, value) in [
        ("topics", json!([])),
        ("topics", json!(["film", "film"])),
        ("topics", json!(["film", "music", "art", "food"])),
        ("topics", json!(["friends"])),
        ("languages", json!([])),
        ("languages", json!(["de", "en", "fr", "it", "es", "pl"])),
        ("languages", json!(["de", "de"])),
        ("languages", json!(["DE"])),
        ("languages", json!(["de-AT"])),
        ("work", json!("any")),
    ] {
        let mut odd = words();
        odd[name] = value;
        let reply = site.join(1, odd).await;
        reply.assert_refused(StatusCode::BAD_REQUEST, "malformed");
    }
    // It lists people, so nobody joins for an organisation.
    let path = format!("/directory/entry?organisation={}", "0a".repeat(16));
    let reply = site.tell("PUT", account(1), &path, words()).await;
    reply.assert_refused(StatusCode::BAD_REQUEST, "malformed");
    assert_eq!(own(&site, 1).await, joined);

    for _ in 0..2 {
        let reply = site.ask("DELETE", account(1), "/directory/entry").await;
        reply.assert_status(StatusCode::NO_CONTENT);
        assert_eq!(own(&site, 1).await, before);
    }
}

#[sqlx::test(migrations = false)]
async fn a_band_changes_with_the_month_and_at_no_other_time(pool: PgPool) {
    let site = Site::start(pool, 2).await;
    let state = AppState::new(site.pool.clone()).with_follow_graph(TestGraph);
    let round = async || ws_collaborations::take_bands(&state).await.unwrap();
    for seed in [1, 2] {
        site.join(seed, words()).await.assert_status(StatusCode::OK);
        site.set_band(seed, 3).await;
    }
    let mut changed = words();
    changed["work"] = json!("unpaid");
    let reply = site.join(1, changed.clone()).await;
    let old = json!({"entry": changed, "band": "under_1000"});
    assert_eq!(*reply.assert_status(StatusCode::OK), old);
    round().await;
    assert_eq!(own(&site, 1).await, old);

    // The month of the first one ends.
    site.run(&[
        "UPDATE collaborations.directory SET band_month = band_month - interval '1 month'
         WHERE account = decode(repeat('01', 16), 'hex')",
    ])
    .await;
    assert_eq!(own(&site, 1).await, old);
    round().await;
    assert_eq!(own(&site, 1).await["band"], "from_100000");
    assert_eq!(own(&site, 2).await["band"], "under_1000");
    site.set_band(1, 4).await;
    round().await;
    assert_eq!(own(&site, 1).await["band"], "from_100000");
}
