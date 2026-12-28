//! ws-ops against a real database with the staff module's verifier and
//! staff log, and a stand-in for the provider on 127.0.0.1: who gets the
//! servers and their load, who reboots one and reads how it ended, who is refused before
//! the provider is asked, what each failure of the provider becomes, what
//! the staff log holds, what a browser of the admin app may do, and the API
//! document.

use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, HeaderValue, Request, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tower::ServiceExt;
use ws_core::{AppState, ModuleRegistry, Program, StaffId};
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_hetzner::{Hetzner, Token};
use ws_ops::config::Actions;
use ws_protocol::identity::{Audience, HttpRequest, RequestDomain, RequestNonce, RequestSignature};
use ws_protocol::{AccountId, UnixTime};
use ws_staff::{FirstOwner, Staff, StaffVerifier};

const SECRET: &str = "made-up-token-0123456789";
const ADMIN: &str = "https://admin.example.org";

fn now() -> u64 {
    // check-allow(test-clock): the verifier checks signatures against the system clock.
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| d.as_secs())
}

fn audience() -> Audience {
    Audience::from_bytes([7; 32])
}

fn key() -> SigningKey {
    SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|err| panic!("{err}"))
}

/// A stand-in for the provider: answers each connection with the next of
/// its answers, and closes the ones after. Counts the connections.
struct Provider {
    base: String,
    asked: Arc<AtomicUsize>,
}

async fn provider(answers: Vec<Vec<u8>>) -> Provider {
    gated(answers, Arc::new(Semaphore::new(Semaphore::MAX_PERMITS))).await
}

/// A stand-in that answers each connection only once `gate` has a permit,
/// and is silent until then.
async fn gated(answers: Vec<Vec<u8>>, gate: Arc<Semaphore>) -> Provider {
    let mut answers = answers.into_iter();
    serving(gate, move |_| answers.next()).await
}

/// A stand-in that answers each request head with what `reply` makes of it.
async fn serving(
    gate: Arc<Semaphore>,
    mut reply: impl FnMut(&str) -> Option<Vec<u8>> + Send + 'static,
) -> Provider {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let asked = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&asked);
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            count.fetch_add(1, Ordering::SeqCst);
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                let mut byte = [0u8; 1];
                if socket.read(&mut byte).await.unwrap_or(0) == 0 {
                    break;
                }
                head.push(byte[0]);
            }
            let _open = gate.acquire().await.unwrap();
            if let Some(answer) = reply(&String::from_utf8_lossy(&head)) {
                let _ = socket.write_all(&answer).await;
            }
        }
    });
    Provider { base, asked }
}

fn answer(status: u16, headers: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status} X\r\n{headers}content-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

fn server(id: u64, status: &str, labels: Value) -> Value {
    json!({
        "id": id, "name": format!("example-{id}"), "status": status,
        "created": "2026-11-02T09:30:00+00:00",
        "server_type": {"name": "cpx22", "cores": 2, "memory": 4.0, "disk": 80},
        "location": {"name": "fsn1", "country": "DE"},
        "labels": labels,
    })
}

fn page(page: u32, next: Option<u32>, total: u64, servers: Vec<Value>) -> Vec<u8> {
    let body = json!({
        "servers": servers,
        "meta": {"pagination": {"page": page, "next_page": next, "total_entries": total}},
    });
    answer(200, "", &body.to_string())
}

fn vol(id: u64, status: &str, server: Value, protected: bool, labels: Value) -> Value {
    json!({
        "id": id, "name": format!("example-vol-{id}"), "status": status,
        "size": 50, "created": "2026-11-02T09:30:00+00:00",
        "server": server,
        "assignee": if server.is_null() { Value::Null } else {
            json!({"id": server, "type": "server"})
        },
        "location": {"name": "fsn1", "country": "DE"},
        "linux_device": "/dev/disk/by-id/scsi-0HC_Volume_100",
        "protection": {"delete": protected},
        "labels": labels,
        "format": "ext4",
    })
}

fn volume_page(page: u32, next: Option<u32>, total: u64, volumes: Vec<Value>) -> Vec<u8> {
    let body = json!({
        "volumes": volumes,
        "meta": {"pagination": {"page": page, "next_page": next, "total_entries": total}},
    });
    answer(200, "", &body.to_string())
}

fn ops(pool: &PgPool, provider: &Provider) -> Router {
    ops_with(pool, provider, Actions::On)
}

fn ops_with(pool: &PgPool, provider: &Provider, actions: Actions) -> Router {
    let token = Token::new(SECRET).unwrap();
    let hetzner = Hetzner::with_base(&provider.base, token).unwrap();
    ws_ops::app(
        ws_ops::state(pool.clone(), audience(), hetzner, actions),
        Some(HeaderValue::from_static(ADMIN)),
    )
}

/// The hub's staff routes on the same database, to enrol and revoke.
async fn hub(pool: &PgPool) -> Router {
    let mut registry = ModuleRegistry::new();
    registry.register(Staff::new()).unwrap();
    registry.migrate(pool).await.unwrap();
    let state = AppState::new(pool.clone())
        .with_staff_verifier(StaffVerifier::new(audience()))
        .with_staff_log(ws_staff::Log);
    registry.router().split_for_parts().0.with_state(state)
}

/// The signature header of a staff request by `key` of `staff`.
fn sign(key: &SigningKey, staff: StaffId, method: &str, path: &str, body: &[u8]) -> String {
    RequestSignature::sign_in(
        RequestDomain::Staff,
        key,
        AccountId::from_bytes(*staff.as_bytes()),
        &audience(),
        &HttpRequest::new(method, path, "", body),
        UnixTime::from_secs(now()),
        RequestNonce::generate().unwrap(),
    )
    .unwrap()
    .to_header_value()
}

async fn send(
    app: &Router,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Vec<u8>,
) -> (StatusCode, HeaderMap, Value) {
    let mut request = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(body)).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (
        status,
        headers,
        serde_json::from_slice(&body).unwrap_or(Value::Null),
    )
}

/// A request without a body, signed by `key` of `staff`.
async fn call(
    app: &Router,
    (key, staff): &(SigningKey, StaffId),
    method: &str,
    path: &str,
) -> (StatusCode, HeaderMap, Value) {
    let signature = sign(key, *staff, method, path, b"");
    let header = [("whitespace-signature", signature.as_str())];
    send(app, method, path, &header, Vec::new()).await
}

/// The first owner.
async fn owner(pool: &PgPool) -> (SigningKey, StaffId) {
    let key = key();
    match ws_staff::enrol_first_owner(pool, key.verifying_key()).await {
        Ok(FirstOwner::Enrolled(staff)) => (key, staff),
        other => panic!("{other:?}"),
    }
}

/// A member with `role` that `owner` enrols.
async fn member(hub: &Router, owner: &(SigningKey, StaffId), role: &str) -> (SigningKey, StaffId) {
    let key = key();
    let body =
        json!({"key": URL_SAFE_NO_PAD.encode(key.verifying_key().as_bytes()), "roles": [role]});
    let body = body.to_string().into_bytes();
    let signature = sign(&owner.0, owner.1, "POST", "/staff/members", &body);
    let (status, _, answer) = send(
        hub,
        "POST",
        "/staff/members",
        &[("whitespace-signature", &signature)],
        body,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let hex = answer["staff"].as_str().unwrap();
    let bytes: Vec<u8> = (0..32)
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect();
    (key, StaffId::from_bytes(bytes.try_into().unwrap()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[sqlx::test(migrations = false)]
async fn an_operator_and_an_owner_get_the_servers_from_one_read(pool: PgPool) {
    let hub = hub(&pool).await;
    let owner = owner(&pool).await;
    let operator = member(&hub, &owner, "operator").await;
    let labels = json!({"service": "example", "role": "hub", "note": "text from strangers"});
    let provider = provider(vec![page(
        1,
        None,
        2,
        vec![
            server(4711, "running", labels),
            server(4712, "a-status-of-later", json!({})),
        ],
    )])
    .await;
    let ops = ops(&pool, &provider);

    let view = |id: u64, status: &str, service: Value, role: Value| {
        json!({
            "id": id, "name": format!("example-{id}"), "status": status,
            "server_type": "cpx22", "cores": 2, "memory_gb": 4.0, "disk_gb": 80,
            "location": "fsn1", "country": "DE", "created": 1_793_611_800,
            "service": service, "role": role,
        })
    };
    let expected = json!({"actions": true, "servers": [
        view(4711, "running", json!("example"), json!("hub")),
        view(4712, "unrecognised", Value::Null, Value::Null),
    ]});
    // A request for ws-ops sent to the hub first gets 404 there and is
    // still accepted here.
    let signature = sign(&operator.0, operator.1, "GET", "/ops/servers", b"");
    let first_at_hub = [("whitespace-signature", signature.as_str())];
    let at_hub = send(&hub, "GET", "/ops/servers", &first_at_hub, Vec::new()).await;
    assert_eq!(at_hub.0, StatusCode::NOT_FOUND);
    let (status, _, body) = send(&ops, "GET", "/ops/servers", &first_at_hub, Vec::new()).await;
    assert_eq!(
        (status, &body),
        (StatusCode::OK, &expected),
        "sent to the hub first"
    );
    for (label, who) in [("operator", &operator), ("owner", &owner)] {
        let (status, headers, body) = call(&ops, who, "GET", "/ops/servers").await;
        assert_eq!((status, &body), (StatusCode::OK, &expected), "{label}");
        assert_eq!(headers["cache-control"], "no-store", "{label}");
    }
    assert_eq!(
        provider.asked.load(Ordering::SeqCst),
        1,
        "one read serves every caller"
    );
}

#[sqlx::test(migrations = false)]
async fn callers_who_go_away_cancel_no_read(pool: PgPool) {
    let hub = hub(&pool).await;
    let owner = owner(&pool).await;
    let operator = member(&hub, &owner, "operator").await;
    let gate = Arc::new(Semaphore::new(0));
    let list = page(1, None, 1, vec![server(5, "off", json!({}))]);
    let provider = gated(vec![list], Arc::clone(&gate)).await;
    let ops = ops(&pool, &provider);
    let ask = || {
        let (ops, signature) = (
            ops.clone(),
            sign(&operator.0, operator.1, "GET", "/ops/servers", b""),
        );
        tokio::spawn(async move {
            let header = [("whitespace-signature", signature.as_str())];
            send(&ops, "GET", "/ops/servers", &header, Vec::new()).await
        })
    };

    let first = ask();
    let deadline = Instant::now() + Duration::from_secs(10);
    while provider.asked.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < deadline, "the first caller never asked");
        tokio::task::yield_now().await;
    }
    first.abort();
    let second = ask();
    // Long enough for a second read to connect, were one started.
    let deadline = Instant::now() + Duration::from_millis(500);
    while Instant::now() < deadline && provider.asked.load(Ordering::SeqCst) == 1 {
        tokio::task::yield_now().await;
    }
    second.abort();
    gate.add_permits(1);
    let (status, _, body) = call(&ops, &operator, "GET", "/ops/servers").await;
    assert_eq!(
        (status, &body["servers"][0]["id"]),
        (StatusCode::OK, &json!(5)),
        "{body}"
    );
    assert_eq!(
        provider.asked.load(Ordering::SeqCst),
        1,
        "one read for three callers"
    );
}

#[sqlx::test(migrations = false)]
async fn the_staff_check_refuses_before_the_provider_is_asked(pool: PgPool) {
    let hub = hub(&pool).await;
    let owner = owner(&pool).await;
    let moderator = member(&hub, &owner, "moderator").await;
    let revoked = member(&hub, &owner, "operator").await;
    let path = format!("/staff/members/{}", hex(revoked.1.as_bytes()));
    let (status, _, _) = call(&hub, &owner, "DELETE", &path).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let operator = member(&hub, &owner, "operator").await;
    // A request the hub accepted for one of its own routes.
    let for_hub = sign(&operator.0, operator.1, "GET", "/staff/me", b"");
    let me = [("whitespace-signature", for_hub.as_str())];
    assert_eq!(
        send(&hub, "GET", "/staff/me", &me, Vec::new()).await.0,
        StatusCode::OK
    );
    let provider = provider(Vec::new()).await;
    let ops = ops(&pool, &provider);

    for path in [
        "/ops/servers",
        "/ops/volumes",
        "/ops/programs",
        "/ops/servers/4711/load",
    ] {
        for (label, who, expected) in [
            ("unsigned", None, "401 not_staff"),
            ("a moderator", Some(&moderator), "403 missing_permission"),
            ("a revoked member", Some(&revoked), "401 not_staff"),
        ] {
            let (status, _, body) = match who {
                Some(who) => call(&ops, who, "GET", path).await,
                None => send(&ops, "GET", path, &[], Vec::new()).await,
            };
            let code = body["code"].as_str().unwrap_or_default();
            assert_eq!(
                format!("{} {code}", status.as_u16()),
                expected,
                "{label}, {path}"
            );
        }
    }
    let (status, _, _) = send(&ops, "GET", "/staff/me", &me, Vec::new()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "made for the hub");
    assert_eq!(provider.asked.load(Ordering::SeqCst), 0);
}

/// A writer that keeps every log line in memory.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[sqlx::test(migrations = false)]
async fn each_failure_of_the_provider_is_a_502_with_its_code(pool: PgPool) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .finish();
    let _logs = tracing::subscriber::set_default(subscriber);
    let hub = hub(&pool).await;
    let owner = owner(&pool).await;
    let operator = member(&hub, &owner, "operator").await;
    let reset = now() + 600;
    // Page 2 starts below page 1: the list changed between the two.
    let changed = || {
        vec![
            page(1, Some(2), 2, vec![server(5, "off", json!({}))]),
            page(2, None, 2, vec![server(3, "off", json!({}))]),
        ]
    };
    let once_more = page(1, None, 1, vec![server(5, "off", json!({}))]);
    let limited = answer(429, &format!("ratelimit-reset: {reset}\r\n"), "");
    for (label, answers, code, wait) in [
        (
            "token refused",
            vec![answer(401, "", "")],
            "token_refused",
            1..=61,
        ),
        (
            "token forbidden",
            vec![answer(403, "", "")],
            "token_refused",
            1..=61,
        ),
        (
            "rate limited",
            vec![limited],
            "provider_rate_limited",
            590..=601,
        ),
        (
            "down",
            vec![answer(503, "", "")],
            "provider_unavailable",
            1..=61,
        ),
        (
            "malformed",
            vec![answer(200, "", "not json")],
            "provider_answer_unusable",
            1..=61,
        ),
        (
            "changed twice",
            [changed(), changed()].concat(),
            "servers_changed",
            1..=61,
        ),
    ] {
        let provider = provider(answers).await;
        let ops = ops(&pool, &provider);
        let (status, headers, body) = call(&ops, &operator, "GET", "/ops/servers").await;
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::BAD_GATEWAY, &json!(code)),
            "{label}: {body}"
        );
        let retry: u64 = headers["retry-after"].to_str().unwrap().parse().unwrap();
        assert!(wait.contains(&retry), "{label}: {retry}");
    }
    let provider = provider([changed(), vec![once_more]].concat()).await;
    let (status, _, body) = call(&ops(&pool, &provider), &operator, "GET", "/ops/servers").await;
    assert_eq!(status, StatusCode::OK, "changed once: {body}");
    let logs = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("no list of servers"), "{logs}");
}

/// The status and the body of a reboot of the server `id` that `who` asks for.
async fn reboot(app: &Router, who: &(SigningKey, StaffId), id: &str) -> (StatusCode, Value) {
    let (status, _, body) = call(app, who, "POST", &format!("/ops/servers/{id}/reboot")).await;
    (status, body)
}

/// The provider's answer that it accepted a reboot of server 4711.
fn accepted() -> Vec<u8> {
    let action = json!({"action": {
        "id": 13, "command": "reboot_server", "status": "running", "progress": 0,
        "started": "2026-12-21T09:30:00+00:00", "finished": null,
        "resources": [{"id": 4711, "type": "server"}], "error": null,
    }});
    answer(201, "", &action.to_string())
}

/// The list the reboot tests read: 4711 declared, 4712 made by hand.
fn declared_and_not() -> Vec<u8> {
    let declared = server(
        4711,
        "running",
        json!({"service": "example", "role": "hub"}),
    );
    page(1, None, 2, vec![declared, server(4712, "off", json!({}))])
}

/// The actor and the resource of each `server_reboot` entry of the staff
/// log, in hex, in order.
async fn reboots_logged(pool: &PgPool) -> Vec<(String, String)> {
    let rows: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT actor, resource FROM staff.log WHERE action = 'server_reboot' ORDER BY seq",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    rows.iter().map(|(a, r)| (hex(a), hex(r))).collect()
}

#[sqlx::test(migrations = false)]
async fn two_operators_at_once_and_a_retry_reboot_a_declared_server_once(pool: PgPool) {
    let hub = hub(&pool).await;
    let owner = owner(&pool).await;
    let operator = member(&hub, &owner, "operator").await;
    let provider = provider(vec![declared_and_not(), accepted()]).await;
    let ops = ops(&pool, &provider);

    let action = json!({"action_id": 13, "status": "running"});
    let (first, second) = tokio::join!(
        reboot(&ops, &operator, "4711"),
        reboot(&ops, &owner, "4711"),
    );
    let again = reboot(&ops, &operator, "4711").await;
    for (label, answer) in [("operator", first), ("owner", second), ("again", again)] {
        assert_eq!(answer, (StatusCode::ACCEPTED, action.clone()), "{label}");
    }
    assert_eq!(
        provider.asked.load(Ordering::SeqCst),
        2,
        "one read, one reboot"
    );
    let logged = reboots_logged(&pool).await;
    let actors = [hex(operator.1.as_bytes()), hex(owner.1.as_bytes())];
    assert!(
        matches!(&logged[..], [(actor, resource)]
            if actors.contains(actor) && resource == "0000000000001267"),
        "{logged:?}"
    );
}

#[sqlx::test(migrations = false)]
async fn a_reboot_refused_before_the_provider_is_asked_logs_nothing(pool: PgPool) {
    let hub = hub(&pool).await;
    let owner = owner(&pool).await;
    let operator = member(&hub, &owner, "operator").await;
    let moderator = member(&hub, &owner, "moderator").await;
    let provider = provider(vec![declared_and_not()]).await;
    let ops = ops(&pool, &provider);

    for (label, who, id, expected) in [
        ("a moderator", &moderator, "4711", "403 missing_permission"),
        ("not in the list", &operator, "9", "404 server_not_found"),
        ("not an id", &operator, "abc", "404 server_not_found"),
        ("made by hand", &operator, "4712", "409 server_not_declared"),
    ] {
        let (status, body) = reboot(&ops, who, id).await;
        let code = body["code"].as_str().unwrap_or_default();
        assert_eq!(format!("{} {code}", status.as_u16()), expected, "{label}");
    }
    assert_eq!(provider.asked.load(Ordering::SeqCst), 1, "the list alone");
    assert_eq!(reboots_logged(&pool).await, []);
}

#[sqlx::test(migrations = false)]
async fn with_actions_off_the_list_says_so_and_a_reboot_reaches_nobody(pool: PgPool) {
    let _hub = hub(&pool).await;
    let owner = owner(&pool).await;
    let provider = provider(vec![declared_and_not()]).await;
    let ops = ops_with(&pool, &provider, Actions::Off);

    let (status, body) = reboot(&ops, &owner, "4711").await;
    assert_eq!(
        (status, &body["code"]),
        (StatusCode::FORBIDDEN, &json!("actions_off"))
    );
    assert_eq!(provider.asked.load(Ordering::SeqCst), 0);
    assert_eq!(reboots_logged(&pool).await, []);
    let (status, _, body) = call(&ops, &owner, "GET", "/ops/servers").await;
    assert_eq!(
        (status, &body["actions"], &body["servers"][0]["id"]),
        (StatusCode::OK, &json!(false), &json!(4711))
    );
}

#[sqlx::test(migrations = false)]
async fn a_ninth_request_at_once_is_refused_and_a_slow_body_takes_no_place(pool: PgPool) {
    let _hub = hub(&pool).await;
    let owner = Arc::new(owner(&pool).await);
    let gate = Arc::new(Semaphore::new(0));
    let provider = gated(vec![declared_and_not()], Arc::clone(&gate)).await;
    let ops = ops(&pool, &provider);
    // Eight callers whose body never comes. The server's 100 says that the
    // service waits for it.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(axum::serve(listener, ops.clone()).into_future());
    let mut slow = Vec::new();
    for _ in 0..8 {
        let mut socket = TcpStream::connect(addr).await.unwrap();
        let head = "GET /ops/servers HTTP/1.1\r\nhost: ops\r\ncontent-length: 9\r\nexpect: 100-continue\r\n\r\n";
        socket.write_all(head.as_bytes()).await.unwrap();
        let mut answer = [0; 12];
        socket.read_exact(&mut answer).await.unwrap();
        assert_eq!(&answer, b"HTTP/1.1 100");
        slow.push(socket);
    }
    // Eight more, who wait for the provider.
    let waiting: Vec<_> = (0..8)
        .map(|_| {
            let (ops, owner) = (ops.clone(), Arc::clone(&owner));
            tokio::spawn(async move { call(&ops, &owner, "GET", "/ops/servers").await.0 })
        })
        .collect();
    // Unsigned, so it gets 401 for as long as a place is free.
    let deadline = Instant::now() + Duration::from_secs(10);
    let refused = loop {
        let answer = send(
            &ops,
            "GET",
            "/ops/servers",
            &[("origin", ADMIN)],
            Vec::new(),
        )
        .await;
        if answer.0 != StatusCode::UNAUTHORIZED {
            break answer;
        }
        assert!(Instant::now() < deadline, "eight callers took no place");
        tokio::task::yield_now().await;
    };
    assert_eq!(refused.0, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(refused.1["retry-after"], "1");
    assert_eq!(refused.1["access-control-allow-origin"], ADMIN);
    gate.add_permits(1);
    for caller in waiting {
        assert_eq!(caller.await.unwrap(), StatusCode::OK);
    }
    let (status, _, _) = send(&ops, "GET", "/ops/servers", &[], vec![0; 2000]).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
}

#[sqlx::test(migrations = false)]
async fn each_refusal_of_a_reboot_has_its_code_and_is_kept_with_its_entry(pool: PgPool) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .finish();
    let _logs = tracing::subscriber::set_default(subscriber);
    let hub = hub(&pool).await;
    let owner = owner(&pool).await;
    let operator = member(&hub, &owner, "operator").await;
    let error = |status| {
        let body = json!({"error": {"code": "x", "message": "text from strangers"}});
        answer(status, "", &body.to_string())
    };
    // The last member: whether the provider may have accepted the reboot,
    // so that the service keeps the outcome as long as an accepted one.
    let cases = [
        ("deleted since", error(404), 404, "server_not_found", false),
        ("an action runs", error(423), 409, "server_busy", false),
        (
            "a read-only token",
            error(403),
            502,
            "token_read_only",
            false,
        ),
        ("token refused", error(401), 502, "token_refused", false),
        (
            "budget spent",
            error(429),
            502,
            "provider_rate_limited",
            false,
        ),
        ("down", error(503), 502, "provider_unavailable", true),
        (
            "unclear",
            answer(201, "", "not json"),
            502,
            "provider_answer_unusable",
            true,
        ),
    ];
    for (n, (label, reply, status, code, unknown)) in cases.into_iter().enumerate() {
        let provider = provider(vec![declared_and_not(), reply]).await;
        let ops = ops(&pool, &provider);
        for attempt in ["first", "again"] {
            let path = "/ops/servers/4711/reboot";
            let (got, headers, body) = call(&ops, &operator, "POST", path).await;
            assert_eq!(
                (
                    got.as_u16(),
                    &body["code"],
                    headers.contains_key("retry-after")
                ),
                (status, &json!(code), true),
                "{label}, {attempt}: {body}"
            );
            let wait = headers["retry-after"].to_str().unwrap().parse::<u64>();
            assert_eq!(wait.unwrap() > 60, unknown, "{label}, {attempt}");
        }
        assert_eq!(provider.asked.load(Ordering::SeqCst), 2, "{label}");
        assert_eq!(reboots_logged(&pool).await.len(), n + 1, "{label}");
    }
    let logs = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("the provider accepted no reboot"), "{logs}");
    assert!(
        !logs.contains(SECRET) && !logs.contains("strangers"),
        "{logs}"
    );
}

/// The provider's answer to a read of action 13, a `command` on `server`.
fn action(command: &str, server: u64, status: &str, error: Value) -> Vec<u8> {
    let action = json!({"action": {
        "id": 13, "command": command, "status": status, "progress": 100,
        "started": "2026-12-21T09:30:00+00:00", "finished": null,
        "resources": [{"id": server, "type": "server"}], "error": error,
    }});
    answer(200, "", &action.to_string())
}

async fn entries(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM staff.log")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn an_operator_reads_a_running_reboot_and_how_it_ended(pool: PgPool) {
    let hub = hub(&pool).await;
    let owner = owner(&pool).await;
    let operator = member(&hub, &owner, "operator").await;
    let failed = json!({"code": "action_failed", "message": "text from strangers"});
    for (label, status, error, code) in [
        ("running", "running", Value::Null, Value::Null),
        ("success", "success", Value::Null, Value::Null),
        ("error", "error", failed, json!("action_failed")),
    ] {
        let reply = action("reboot_server", 4711, status, error);
        let provider = provider(vec![declared_and_not(), accepted(), reply]).await;
        let ops = ops(&pool, &provider);
        let (accepted, _) = reboot(&ops, &operator, "4711").await;
        assert_eq!(accepted, StatusCode::ACCEPTED, "{label}");
        let logged = entries(&pool).await;
        let (got, _, body) = call(&ops, &operator, "GET", "/ops/servers/4711/reboot/13").await;
        let expected = json!({"action_id": 13, "status": status, "error_code": code});
        assert_eq!((got, body), (StatusCode::OK, expected), "{label}");
        assert_eq!(entries(&pool).await, logged, "{label}: a read logs nothing");
    }
}

#[sqlx::test(migrations = false)]
async fn a_read_the_service_does_not_answer_has_its_code(pool: PgPool) {
    let hub = hub(&pool).await;
    let owner = owner(&pool).await;
    let operator = member(&hub, &owner, "operator").await;
    let moderator = member(&hub, &owner, "moderator").await;
    let run = |command, server| action(command, server, "running", Value::Null);
    let fail = |status| answer(status, "", r#"{"error": {"code": "x", "message": "y"}}"#);
    let gone = "404 action_not_found";
    // Refused before the provider is asked for the action; the last member
    // is how many requests the provider saw.
    let before = [
        (
            "a moderator",
            "/ops/servers/4711/reboot/13",
            None,
            "403 missing_permission",
            0,
        ),
        ("not an id", "/ops/servers/4711/reboot/abc", None, gone, 0),
        (
            "a server not listed",
            "/ops/servers/9/reboot/13",
            None,
            gone,
            1,
        ),
        (
            "a server made by hand",
            "/ops/servers/4712/reboot/13",
            None,
            gone,
            1,
        ),
    ];
    // The provider's answers to a read of action 13 of server 4711.
    let after = [
        ("another command", run("reset_server", 4711), gone),
        ("another server", run("reboot_server", 4712), gone),
        ("unknown to the provider", fail(404), gone),
        ("token forbidden", fail(403), "502 token_refused"),
    ];
    let after = after.map(|(label, reply, expected)| {
        (
            label,
            "/ops/servers/4711/reboot/13",
            Some(reply),
            expected,
            2,
        )
    });
    let cases = before.into_iter().chain(after);
    for (label, path, reply, expected, asked) in cases {
        let provider = provider([declared_and_not()].into_iter().chain(reply).collect()).await;
        let ops = ops(&pool, &provider);
        let who = [&operator, &moderator][usize::from(label == "a moderator")];
        let (got, headers, body) = call(&ops, who, "GET", path).await;
        let code = body["code"].as_str().unwrap_or_default();
        assert_eq!(format!("{} {code}", got.as_u16()), expected, "{label}");
        let retry = headers.contains_key("retry-after");
        assert_eq!(retry, expected.starts_with("502"), "{label}");
        assert_eq!(provider.asked.load(Ordering::SeqCst), asked, "{label}");
    }
}

#[sqlx::test(migrations = false)]
async fn a_client_that_asks_again_and_again_costs_one_read_a_minute(pool: PgPool) {
    let hub = hub(&pool).await;
    let owner = owner(&pool).await;
    let operator = member(&hub, &owner, "operator").await;
    let reply = action("reboot_server", 4711, "running", Value::Null);
    let provider = provider(vec![declared_and_not(), reply]).await;
    let ops = ops(&pool, &provider);

    for _ in 0..3 {
        let (got, _, body) = call(&ops, &operator, "GET", "/ops/servers/4711/reboot/13").await;
        assert_eq!((got, &body["status"]), (StatusCode::OK, &json!("running")));
    }
    let (got, headers, body) = call(&ops, &operator, "GET", "/ops/servers/4711/reboot/14").await;
    assert_eq!(
        (got, &body["code"]),
        (StatusCode::TOO_MANY_REQUESTS, &json!("read_too_soon"))
    );
    let retry: u64 = headers["retry-after"].to_str().unwrap().parse().unwrap();
    assert!((1..=61).contains(&retry), "{retry}");
    assert_eq!(
        provider.asked.load(Ordering::SeqCst),
        2,
        "one list, one read"
    );
}

/// A stand-in with the servers 4711 and 4712 that answers a read of the
/// load with samples of `values`, one each five minutes from the start the
/// request names, and any other server with a 404.
async fn measuring(values: Vec<&'static str>) -> Provider {
    let open = Arc::new(Semaphore::new(Semaphore::MAX_PERMITS));
    serving(open, move |head| {
        if !head.contains("/metrics?") {
            return Some(declared_and_not());
        }
        if !head.contains("/servers/4711/") {
            return Some(answer(404, "", ""));
        }
        let start = parameter(head, "start");
        let samples = |values: &[&str]| {
            let at = (start..).step_by(300);
            json!({"values": at.zip(values).collect::<Vec<_>>()})
        };
        let body = json!({"metrics": {
            "start": "", "end": "", "step": 300,
            "time_series": {"cpu": samples(&values), "network.0.bandwidth.out": samples(&values)},
        }});
        Some(answer(200, "", &body.to_string()))
    })
    .await
}

/// The time that the query parameter `name` of a request `head` holds.
fn parameter(head: &str, name: &str) -> i64 {
    let (_, value) = head.split_once(&format!("{name}=")).unwrap();
    let (value, _) = value.split_once(['&', ' ']).unwrap();
    time::OffsetDateTime::parse(value, &time::format_description::well_known::Rfc3339)
        .unwrap()
        .unix_timestamp()
}

#[sqlx::test(migrations = false)]
async fn an_operator_reads_the_load_of_a_server_from_one_read_a_minute(pool: PgPool) {
    let hub = hub(&pool).await;
    let owner = owner(&pool).await;
    let operator = member(&hub, &owner, "operator").await;
    // Two hours with numbers, the second the busier, and none after.
    let values = [["50"; 12], ["150"; 12]].concat();
    let provider = measuring(values).await;
    let ops = ops(&pool, &provider);
    let logged = entries(&pool).await;

    for _ in 0..3 {
        let (status, _, mut body) = call(&ops, &operator, "GET", "/ops/servers/4711/load").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let until = body["until"].as_i64().unwrap();
        assert_eq!(until % 3600, 0, "a full hour");
        let day_before = until - 24 * 3600;
        assert_eq!(
            body["measured"].take(),
            json!({"hours": 2, "average_cores": 1.0, "busiest_cores": 1.5,
                   "busiest_from": day_before + 3600, "sent_bytes": 720_000.0}),
        );
    }
    let asked = || provider.asked.load(Ordering::SeqCst);
    assert_eq!(asked(), 2, "one list, one load");
    // Each server has a read of its own, also one nobody declared.
    for _ in 0..2 {
        let (status, headers, body) = call(&ops, &operator, "GET", "/ops/servers/4712/load").await;
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::NOT_FOUND, &json!("server_not_found"))
        );
        assert!(!headers.contains_key("retry-after"));
    }
    assert_eq!(asked(), 3, "gone at the provider, kept too");
    assert_eq!(entries(&pool).await, logged, "a read logs nothing");
}

#[sqlx::test(migrations = false)]
async fn a_load_without_numbers_is_null_and_a_failure_has_its_code(pool: PgPool) {
    let hub = hub(&pool).await;
    let owner = owner(&pool).await;
    let operator = member(&hub, &owner, "operator").await;
    let load = "/ops/servers/4711/load";

    let silent = measuring(vec!["NaN"; 288]).await;
    let (status, _, body) = call(&ops(&pool, &silent), &operator, "GET", load).await;
    assert_eq!((status, &body["measured"]), (StatusCode::OK, &Value::Null));

    let fail = |status| Some(answer(status, "", ""));
    for (label, path, reply, expected, asked) in [
        (
            "not an id",
            "/ops/servers/abc/load",
            None,
            "404 server_not_found",
            0,
        ),
        (
            "a server not listed",
            "/ops/servers/9/load",
            None,
            "404 server_not_found",
            1,
        ),
        ("token forbidden", load, fail(403), "502 token_refused", 2),
        ("down", load, fail(503), "502 provider_unavailable", 2),
        (
            "no metrics",
            load,
            fail(200),
            "502 provider_answer_unusable",
            2,
        ),
    ] {
        let provider = provider([declared_and_not()].into_iter().chain(reply).collect()).await;
        let ops = ops(&pool, &provider);
        for _ in 0..2 {
            let (status, headers, body) = call(&ops, &operator, "GET", path).await;
            let code = body["code"].as_str().unwrap_or_default();
            assert_eq!(format!("{} {code}", status.as_u16()), expected, "{label}");
            let retry = headers.contains_key("retry-after");
            assert_eq!(retry, expected.starts_with("502"), "{label}");
        }
        assert_eq!(provider.asked.load(Ordering::SeqCst), asked, "{label}");
    }
}

#[sqlx::test(migrations = false)]
async fn an_operator_reads_which_program_runs_in_which_version(pool: PgPool) {
    let hub = hub(&pool).await;
    let owner = owner(&pool).await;
    let operator = member(&hub, &owner, "operator").await;
    let provider = provider(Vec::new()).await;
    let ops = ops(&pool, &provider);
    for (name, version) in [
        ("ws-worker", "20261201-aaaaaaaaaaaa"),
        ("ws-api", "20261224-bbbbbbbbbbbb-modified"),
    ] {
        let program = Program {
            name,
            host: "example-hub-1".to_owned(),
            version: Some(version),
            started: time::OffsetDateTime::UNIX_EPOCH + time::Duration::days(20_000),
            open_parts: Vec::new(),
        };
        program.report(&pool).await.unwrap();
    }
    sqlx::query(
        "UPDATE ws_core.programs SET last_seen = last_seen - interval '4 minutes' \
         WHERE name = 'ws-worker'",
    )
    .execute(&pool)
    .await
    .unwrap();

    let (status, _, body) = call(&ops, &operator, "GET", "/ops/programs").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let programs = body["programs"].as_array().unwrap();
    let seen: Vec<_> = programs
        .iter()
        .map(|p| (&p["name"], &p["version"], &p["silent"]))
        .collect();
    assert_eq!(
        json!(seen),
        json!([
            ["ws-api", "20261224-bbbbbbbbbbbb-modified", false],
            // Tests are not built by deploy/release.sh.
            ["ws-ops", Value::Null, false],
            ["ws-worker", "20261201-aaaaaaaaaaaa", true],
        ])
    );
    assert_eq!(programs[0]["host"], "example-hub-1");
    assert_eq!(programs[0]["started"], 1_728_000_000);
    let since = |program: &Value| now() - program["last_seen"].as_u64().unwrap();
    assert!(since(&programs[0]) < 60, "{body}");
    assert!((240..300).contains(&since(&programs[2])), "{body}");
    assert_eq!(provider.asked.load(Ordering::SeqCst), 0);
}

#[sqlx::test(migrations = false)]
async fn an_operator_reads_the_volumes_from_one_read(pool: PgPool) {
    let hub = hub(&pool).await;
    let owner = owner(&pool).await;
    let operator = member(&hub, &owner, "operator").await;
    let provider = provider(vec![volume_page(
        1,
        None,
        2,
        vec![
            vol(
                100,
                "available",
                json!(4711),
                true,
                json!({"service": "example", "role": "database"}),
            ),
            vol(101, "creating", Value::Null, false, json!({})),
        ],
    )])
    .await;
    let ops = ops(&pool, &provider);
    let logged_before = entries(&pool).await;

    let view =
        |id: u64, status: &str, server: Value, protected: bool, service: Value, role: Value| {
            json!({
                "id": id, "name": format!("example-vol-{id}"), "status": status,
                "size_gb": 50, "location": "fsn1", "country": "DE",
                "created": 1_793_611_800,
                "server": server, "protected": protected,
                "service": service, "role": role,
            })
        };
    let expected = json!({"volumes": [
        view(100, "available", json!(4711), true, json!("example"), json!("database")),
        view(101, "creating", Value::Null, false, Value::Null, Value::Null),
    ]});
    for (label, who) in [("operator", &operator), ("owner", &owner)] {
        let (status, headers, body) = call(&ops, who, "GET", "/ops/volumes").await;
        assert_eq!((status, &body), (StatusCode::OK, &expected), "{label}");
        assert_eq!(headers["cache-control"], "no-store", "{label}");
    }
    assert_eq!(
        provider.asked.load(Ordering::SeqCst),
        1,
        "one volume read serves every caller"
    );
    assert_eq!(
        entries(&pool).await,
        logged_before,
        "a read of volumes logs nothing"
    );
}

#[tokio::test]
async fn only_the_admin_origin_may_call_from_a_browser() {
    // Nothing here reaches the database or the provider.
    let pool = PgPool::connect_lazy("postgres://127.0.0.1:1/none").unwrap();
    let ops = ops(
        &pool,
        &Provider {
            base: "http://127.0.0.1:1/v1".into(),
            asked: Arc::default(),
        },
    );
    let preflight = |origin| {
        [
            ("origin", origin),
            ("access-control-request-method", "GET"),
            ("access-control-request-headers", "whitespace-signature"),
        ]
    };
    let (_, headers, _) = send(
        &ops,
        "OPTIONS",
        "/ops/servers",
        &preflight(ADMIN),
        Vec::new(),
    )
    .await;
    assert_eq!(headers["access-control-allow-origin"], ADMIN);
    assert_eq!(headers["access-control-allow-methods"], "GET,POST");
    assert_eq!(
        headers["access-control-allow-headers"],
        "whitespace-signature,content-type"
    );
    let (status, headers, _) = send(
        &ops,
        "GET",
        "/ops/servers",
        &[("origin", ADMIN)],
        Vec::new(),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(headers["access-control-allow-origin"], ADMIN);
    assert_eq!(
        headers["access-control-expose-headers"],
        "date,retry-after,www-authenticate"
    );
    for (label, request) in [
        ("preflight", preflight("https://other.example.org").to_vec()),
        ("request", vec![("origin", "https://other.example.org")]),
    ] {
        let method = if label == "preflight" {
            "OPTIONS"
        } else {
            "GET"
        };
        let (_, headers, _) = send(&ops, method, "/ops/servers", &request, Vec::new()).await;
        assert!(
            !headers.contains_key("access-control-allow-origin"),
            "{label}"
        );
    }
}

#[test]
fn the_committed_document_is_the_one_the_binary_prints_and_stays_under_ops() {
    let regenerate = "cargo run -p ws-ops -- --print-openapi > api/ops.openapi.json";
    let api = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../api");
    let generated = ws_ops::openapi_json().unwrap();
    let committed = std::fs::read_to_string(api.join("ops.openapi.json")).unwrap_or_default();
    assert!(
        committed == generated,
        "api/ops.openapi.json differs from the code: {regenerate}"
    );
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ws-ops"))
        .arg("--print-openapi")
        .env_clear()
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(String::from_utf8_lossy(&output.stdout), generated);
    // A staff request does not sign the service: the hub's paths and these
    // must never meet.
    let paths = |text: &str| -> Vec<String> {
        let doc: Value = serde_json::from_str(text).unwrap();
        doc["paths"].as_object().unwrap().keys().cloned().collect()
    };
    let ours = paths(&generated);
    assert!(
        !ours.is_empty() && ours.iter().all(|p| p.starts_with(ws_ops::PREFIX)),
        "{ours:?}"
    );
    let hub = paths(&std::fs::read_to_string(api.join("openapi.json")).unwrap());
    let prefix = ws_ops::PREFIX.trim_end_matches('/');
    assert!(
        hub.iter()
            .all(|p| p != prefix && !p.starts_with(ws_ops::PREFIX)),
        "{hub:?}"
    );
}
