//! `ws-load` against a real hub: a change of a table or of a request that
//! the tool does not follow fails here, not on the day of a measurement.

use crate::common;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::routing::post;
use axum::{Json, Router};
use serde_json::json;
use sqlx::PgPool;
use tokio::net::TcpListener;
use ws_core::CancellationToken;
use ws_load::Hub;
use ws_storage_http::Limits;

const VIDEO: &[u8] = include_bytes!("../../../crates/modules/media/tests/fixtures/posted.mp4");

/// Serves `app` as `ws-api` does, at the address it answers.
async fn serve(app: Router, limits: Limits) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await;
    let listener = listener.unwrap_or_else(|err| panic!("{err}"));
    let address = listener.local_addr();
    tokio::spawn(async move {
        let stop = CancellationToken::new();
        ws_api::serve_until(listener, app, &limits, stop, Duration::ZERO, None).await
    });
    address.unwrap_or_else(|err| panic!("{err}"))
}

#[sqlx::test(migrations = false)]
async fn a_filled_hub_answers_everything_that_people_do(pool: PgPool) {
    let (setup, hosted, _dir) = common::storage::start_hosted(&pool, None).await;
    let limits = hosted.connection_limits;
    // As `ws-api` does beside its routes.
    tokio::spawn(ws_api::scan_videos(setup.state.clone()));

    // A hub on another database answers with an id that this one never saw.
    let reserved = async || Json(json!({"account": "ab".repeat(16)}));
    let elsewhere = Router::new()
        .route("/identity/reservations", post(reserved))
        .fallback_service(setup.app.clone());
    let elsewhere = Hub::at(serve(elsewhere, limits).await).await.map(Arc::new);
    let elsewhere = elsewhere.unwrap_or_else(|err| panic!("{err}"));
    let fault = ws_load::fill(&pool, &elsewhere, 40, true, VIDEO).await;
    let fault = fault.err().map(|err| err.to_string()).unwrap_or_default();
    assert!(fault.contains("not the database of the hub"), "{fault}");

    let hub = Hub::at(serve(setup.app.clone(), limits).await).await;
    let hub = Arc::new(hub.unwrap_or_else(|err| panic!("{err}")));
    let filled = ws_load::fill(&pool, &hub, 40, true, VIDEO).await;
    filled.unwrap_or_else(|err| panic!("{err}"));
    let played = ws_load::rehearse(&pool, &hub).await;
    assert!(played.is_ok(), "{:?}", played.err());

    // A hub with accounts, as one that people use, gets nothing.
    let accounts = async || {
        let count = sqlx::query_scalar("SELECT count(*) FROM identity.accounts");
        let count: Result<i64, _> = count.fetch_one(&pool).await;
        count.unwrap_or_else(|err| panic!("{err}"))
    };
    let before = accounts().await;
    let again = ws_load::fill(&pool, &hub, 40, true, VIDEO).await;
    assert!(again.is_err());
    assert_eq!(accounts().await, before);
}

#[tokio::test]
async fn only_a_hub_on_this_machine_is_taken() {
    // Nobody answers at either; the first is refused before it is asked.
    for (address, refused) in [("192.0.2.1:443", true), ("127.0.0.1:1", false)] {
        let address = address.parse().unwrap_or_else(|err| panic!("{err}"));
        let fault = Hub::at(address).await.err().map(|err| err.to_string());
        let fault = fault.unwrap_or_default();
        assert_eq!(fault.contains("not on this machine"), refused, "{fault}");
    }
}
