//! `ws-ops` for the browser test of the admin app (`apps/admin/e2e`). Not
//! for production.
//!
//! It serves the service's router on an ephemeral port of 127.0.0.1 over
//! the database `DATABASE_URL` names, which is the test hub's, and checks
//! staff requests for the audience of the hub root key
//! `WS_TEST_OPS_HUB_ROOT_KEY` (base64url, as the test hub prints it), so the
//! test hub's staff are the service's. `WS_OPS_ADMIN_ORIGIN` is the admin
//! app's origin, as for `ws-ops`. The provider is a stand-in on another
//! port of 127.0.0.1, as in `tests/servers.rs`, that answers every read
//! of servers with the same list of two servers, one with the labels
//! `infra/` sets and one without, every read of volumes with one volume
//! attached to server 4711, the declared one of the stand-in, protected,
//! with the labels `infra/` gives it, every read of the load of server 4711
//! with a day in which one hour was busier than the others, and of any other
//! server with no number, every reboot with an accepted action of the first server that
//! is `running`, and every read of an action with that action ended in
//! `success`: it ends by the time anyone reads it, so a test needs no clock.
//! Actions are on, so that the test can reboot. No token reaches it but a made-up one, and nothing is sent to the
//! provider's real address. A made-up worker reports a version of its own, so the
//! programs of the page differ: the service itself is built without one.
//!
//! Once it accepts connections it prints one line of JSON to stdout,
//! `{"url":"http://127.0.0.1:PORT"}`, and when stdin closes it stops.

#![expect(
    clippy::print_stdout,
    reason = "the example tells the test that starts it its address on stdout"
)]

use std::io::Read;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::json;
use sqlx::PgPool;
use time::format_description::well_known::Rfc3339;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use ws_core::Program;
use ws_crypto::VerifyingKey;
use ws_hetzner::{Hetzner, Token};
use ws_ops::config::Actions;
use ws_protocol::KeyId;
use ws_protocol::identity::Audience;

type Error = Box<dyn std::error::Error + Send + Sync>;

/// The provider's page of servers the stand-in answers with.
fn servers_page() -> String {
    let server = |id: u64, name: &str, status: &str, labels| {
        json!({
            "id": id, "name": name, "status": status,
            "created": "2026-11-02T09:30:00+00:00",
            "server_type": {"name": "cpx22", "cores": 2, "memory": 4.0, "disk": 80},
            "location": {"name": "fsn1", "country": "DE"},
            "labels": labels,
        })
    };
    respond(
        "200 OK",
        &json!({
            "servers": [
                server(4711, "example-hub-1", "running", json!({"service": "example", "role": "hub"})),
                server(4712, "made-by-hand", "off", json!({})),
            ],
            "meta": {"pagination": {"page": 1, "next_page": null, "total_entries": 2}},
        }),
    )
}

/// The provider's page of volumes: one volume attached to server 4711,
/// the declared one of the stand-in, protected, with the labels `infra/`
/// gives it.
fn volumes_page() -> String {
    respond(
        "200 OK",
        &json!({
            "volumes": [json!({
                "id": 200, "name": "example-database-data", "status": "available",
                "size": 50, "created": "2026-11-02T09:30:00+00:00",
                "server": 4711,
                "assignee": {"id": 4711, "type": "server"},
                "location": {"name": "fsn1", "country": "DE"},
                "linux_device": "/dev/disk/by-id/scsi-0HC_Volume_200",
                "protection": {"delete": true},
                "labels": {"service": "example", "role": "database"},
                "format": "ext4",
            })],
            "meta": {"pagination": {"page": 1, "next_page": null, "total_entries": 1}},
        }),
    )
}

/// The provider's answer to the read of a load that `head` asks for: of
/// server 4711 a sample each hour of the day it names, a tenth of a core busy
/// and 1.5 cores in the third hour, and of any other server none.
fn metrics(head: &str) -> Result<String, Error> {
    let start = head
        .split_once("start=")
        .and_then(|(_, rest)| rest.split_once('&'))
        .map_or("", |(start, _)| start);
    let start = time::OffsetDateTime::parse(start, &Rfc3339)?.unix_timestamp();
    let hours = if head.starts_with("GET /v1/servers/4711/") {
        0..24
    } else {
        0..0
    };
    let samples = |value: fn(i64) -> &'static str| {
        let of = |hour| json!([start + hour * 3600, value(hour)]);
        json!({"values": hours.clone().map(of).collect::<Vec<_>>()})
    };
    Ok(respond(
        "200 OK",
        &json!({"metrics": {"start": "", "end": "", "step": 3600, "time_series": {
            "cpu": samples(|hour| if hour == 2 { "150" } else { "10" }),
            "network.0.bandwidth.out": samples(|_| "50000"),
        }}}),
    ))
}

/// The provider's answer to a reboot of the declared server, with `status`
/// and `finished`.
fn reboot_action(status: &str, finished: Option<&str>) -> serde_json::Value {
    json!({"action": {
        "id": 13, "command": "reboot_server", "status": status, "progress": 0,
        "started": "2026-12-21T09:30:00+00:00", "finished": finished,
        "resources": [{"id": 4711, "type": "server"}], "error": null,
    }})
}

fn respond(status: &str, body: &serde_json::Value) -> String {
    let body = body.to_string();
    format!(
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\
         connection: close\r\n\r\n{body}",
        body.len()
    )
}

/// Starts the stand-in for the provider and answers its base URL.
async fn provider() -> Result<String, Error> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}/v1", listener.local_addr()?);
    let servers = servers_page();
    let volumes = volumes_page();
    let accepted = respond("201 Created", &reboot_action("running", None));
    let ended = respond(
        "200 OK",
        &reboot_action("success", Some("2026-12-21T09:30:40+00:00")),
    );
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && socket.read(&mut byte).await.unwrap_or(0) == 1 {
                head.extend_from_slice(&byte);
            }
            let text = String::from_utf8_lossy(&head);
            let load = text
                .contains("/metrics?")
                .then(|| metrics(&text).unwrap_or_default());
            let answer = if let Some(load) = &load {
                load
            } else if head.starts_with(b"POST ") {
                &accepted
            } else if head.starts_with(b"GET /v1/actions/") {
                &ended
            } else if head.starts_with(b"GET /v1/volumes") {
                &volumes
            } else {
                &servers
            };
            let _ = socket.write_all(answer.as_bytes()).await;
        }
    });
    Ok(base)
}

fn var(name: &str) -> Result<String, Error> {
    std::env::var(name).map_err(|_| format!("{name} is not set").into())
}

async fn run() -> Result<(), Error> {
    let root_key =
        VerifyingKey::from_bytes(&URL_SAFE_NO_PAD.decode(var("WS_TEST_OPS_HUB_ROOT_KEY")?)?)?;
    let audience = Audience::from_bytes(*KeyId::of(&root_key).as_bytes());
    let origin = var("WS_OPS_ADMIN_ORIGIN")?.parse()?;
    let pool = PgPool::connect(&var("DATABASE_URL")?).await?;
    let worker = Program {
        name: "ws-worker",
        host: "example-hub-1".to_owned(),
        version: Some("20261201-aaaaaaaaaaaa"),
        started: time::OffsetDateTime::from_unix_timestamp(1_793_611_800)?,
        open_parts: Vec::new(),
    };
    let reporting = tokio::spawn(worker.keep_reporting(pool.clone()));
    let hetzner = Hetzner::with_base(&provider().await?, Token::new("stand-in-token")?)?;
    let app = ws_ops::app(
        ws_ops::state(pool.clone(), audience, hetzner, Actions::On),
        Some(origin),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    println!(
        "{}",
        json!({ "url": format!("http://{}", listener.local_addr()?) })
    );
    let (closed, stdin_closed) = tokio::sync::oneshot::channel::<()>();
    // Reading stdin blocks, so it runs on a thread of its own.
    std::thread::spawn(move || {
        let _ = std::io::stdin().read_to_end(&mut Vec::new());
        let _ = closed.send(());
    });
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = stdin_closed.await;
        })
        .await?;
    reporting.abort();
    pool.close().await;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Error> {
    run().await
}
