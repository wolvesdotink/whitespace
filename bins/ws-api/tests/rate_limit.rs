//! The rate limit layer in the complete application: the production
//! registry, real signatures and a clock the tests move.

use crate::common;

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode};
use common::Reply;
use common::devices::{Device, Setup, hex, request};
use serde_json::json;
use sqlx::PgPool;
use utoipa::openapi::security::SecurityRequirement;
use ws_api::config::{ClassLimits, Limits, Quota, RateLimits};
use ws_api::rate_limit::ManualClock;
use ws_core::LimitClass;

fn quota(requests: u32, per_secs: u32) -> Option<Quota> {
    Some(Quota::new(requests, per_secs).unwrap_or_else(|err| panic!("{err}")))
}

/// Limits with every budget off but those of `classes`.
fn limits(classes: &[(LimitClass, ClassLimits)]) -> Limits {
    let rate = classes
        .iter()
        .fold(RateLimits::off(), |rate, &(class, limits)| {
            rate.with_class(class, limits)
        });
    Limits {
        rate,
        ..Limits::default()
    }
}

fn client(requests: u32, per_secs: u32) -> ClassLimits {
    ClassLimits {
        client: quota(requests, per_secs),
        account: None,
    }
}

fn account(requests: u32, per_secs: u32) -> ClassLimits {
    ClassLimits {
        client: None,
        account: quota(requests, per_secs),
    }
}

async fn start(pool: PgPool, limits: Limits) -> (Setup, ManualClock) {
    let clock = ManualClock::new();
    let setup = Setup::start_limited(pool, limits, Arc::new(clock.clone())).await;
    (setup, clock)
}

/// `request` as if it came over a connection from `peer`.
fn from(peer: &str, mut request: Request<Body>) -> Request<Body> {
    let ip: IpAddr = peer.parse().unwrap_or_else(|err| panic!("{peer}: {err}"));
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::new(ip, 40_000)));
    request
}

fn get(path: &str) -> Request<Body> {
    request("GET", path, String::new(), None)
}

#[track_caller]
fn assert_limited(reply: &Reply, retry_after: u64) {
    let problem = reply.assert_problem(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(problem["code"], "rate_limited", "{problem}");
    assert_eq!(reply.header("retry-after"), retry_after.to_string());
    assert_eq!(reply.header("cache-control"), "no-store");
}

fn profile(handle: &str) -> String {
    json!({"handle": handle, "display_name": "Fern"}).to_string()
}

#[sqlx::test(migrations = false)]
async fn public_lookups_are_limited_per_client(pool: PgPool) {
    let (setup, clock) = start(pool, limits(&[(LimitClass::HandleLookup, client(3, 60))])).await;
    for _ in 0..3 {
        let reply = setup
            .send(from("198.51.100.1", get("/profiles/nobody.here")))
            .await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND);
    }
    // One request every 20 seconds after the burst.
    let reply = setup
        .send(from("198.51.100.1", get("/profiles/nobody.here")))
        .await;
    assert_limited(&reply, 20);
    // The class covers lookups by account too.
    let by_account = format!("/profiles/by-account/{}", "00".repeat(16));
    let reply = setup.send(from("198.51.100.1", get(&by_account))).await;
    assert_limited(&reply, 20);
    // Another client has its own budget, and another class is not touched.
    let reply = setup
        .send(from("198.51.100.2", get("/profiles/nobody.here")))
        .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    let reply = setup.send(from("198.51.100.1", get("/healthz"))).await;
    assert_eq!(reply.status, StatusCode::OK);
    // A refused request costs nothing: after the wait it passes.
    clock.advance(Duration::from_secs(19));
    let reply = setup
        .send(from("198.51.100.1", get("/profiles/nobody.here")))
        .await;
    assert_limited(&reply, 1);
    clock.advance(Duration::from_secs(1));
    let reply = setup
        .send(from("198.51.100.1", get("/profiles/nobody.here")))
        .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = false)]
async fn ipv6_clients_are_grouped_by_their_64(pool: PgPool) {
    let (setup, _clock) = start(pool, limits(&[(LimitClass::PostRead, client(1, 60))])).await;
    let path = format!("/posts/{}", "00".repeat(33));
    let reply = setup.send(from("2001:db8:5:6::1", get(&path))).await;
    assert_ne!(reply.status, StatusCode::TOO_MANY_REQUESTS);
    let reply = setup.send(from("2001:db8:5:6:ffff::9", get(&path))).await;
    assert_limited(&reply, 60);
    let reply = setup.send(from("2001:db8:5:7::1", get(&path))).await;
    assert_ne!(reply.status, StatusCode::TOO_MANY_REQUESTS);
}

#[sqlx::test(migrations = false)]
async fn profile_writes_are_limited_per_account(pool: PgPool) {
    let (setup, clock) = start(pool, limits(&[(LimitClass::ProfileWrite, account(2, 600))])).await;
    let fern = setup.device().await;
    let moss = setup.device().await;
    // The second write repeats the handle: a new handle within 14 days is
    // refused by the module itself.
    for handle in ["fern.one", "fern.one"] {
        let reply = setup
            .send(from(
                "198.51.100.1",
                setup.signed(&fern, "PUT", "/profiles/me", &profile(handle)),
            ))
            .await;
        assert!(reply.status.is_success(), "{:?}", reply.body);
    }
    // Probing a third handle has to wait 300 seconds, from any address.
    let reply = setup
        .send(from(
            "203.0.113.9",
            setup.signed(&fern, "PUT", "/profiles/me", &profile("fern.three")),
        ))
        .await;
    assert_limited(&reply, 300);
    // The refusal came after the signature verified and before the
    // handler: the handle is still free for another account.
    let reply = setup
        .send(from(
            "198.51.100.1",
            setup.signed(&moss, "PUT", "/profiles/me", &profile("fern.three")),
        ))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    // Deleting counts against the same budget.
    let reply = setup
        .send(from(
            "198.51.100.1",
            setup.signed(&fern, "DELETE", "/profiles/me", ""),
        ))
        .await;
    assert_limited(&reply, 300);
    clock.advance(Duration::from_secs(300));
    let reply = setup
        .send(from(
            "198.51.100.1",
            setup.signed(&fern, "PUT", "/profiles/me", &profile("fern.one")),
        ))
        .await;
    assert!(reply.status.is_success(), "{:?}", reply.body);
}

#[sqlx::test(migrations = false)]
async fn one_accounts_limit_does_not_touch_another(pool: PgPool) {
    let (setup, _clock) = start(pool, limits(&[(LimitClass::AccountRead, account(1, 60))])).await;
    let fern = setup.device().await;
    let moss = setup.device().await;
    let reply = setup
        .send(from(
            "198.51.100.1",
            setup.signed(&fern, "GET", "/social/me", ""),
        ))
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    let reply = setup
        .send(from(
            "198.51.100.1",
            setup.signed(&fern, "GET", "/social/me", ""),
        ))
        .await;
    assert_limited(&reply, 60);
    // Same address, same class, another account.
    let reply = setup
        .send(from(
            "198.51.100.1",
            setup.signed(&moss, "GET", "/social/me", ""),
        ))
        .await;
    assert_eq!(reply.status, StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn a_device_key_cannot_use_up_what_another_needs_for_the_keys_of_the_account(pool: PgPool) {
    let (setup, _clock) = start(pool, limits(&[(LimitClass::OwnKeys, account(1, 60))])).await;
    let thief = setup.device().await;
    let owner = setup.second_device(&thief).await;
    let path = path_for("/identity/accounts/{account}/keys", &thief);
    let read = async |device: &Device| setup.send(setup.signed(device, "GET", &path, "")).await;
    assert_eq!(read(&thief).await.status, StatusCode::OK);
    assert_limited(&read(&thief).await, 60);
    assert_eq!(read(&owner).await.status, StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn one_group_gets_a_fifth_of_the_messages_an_account_may_send(pool: PgPool) {
    let budget = [(LimitClass::MessageSend, account(10, 3600))];
    let (setup, _clock) = start(pool, limits(&budget)).await;
    let sender = setup.device().await;
    let send = async |group: &str| {
        let path = format!("/messaging/groups/{group}/messages");
        setup.send(setup.signed(&sender, "POST", &path, "")).await
    };
    let groups = ["0", "1", "2", "3", "4", "5"].map(|digit| digit.repeat(64));
    for group in &groups[..5] {
        for _ in 0..2 {
            assert_eq!(send(group).await.status, StatusCode::BAD_REQUEST);
        }
        // The same group in another spelling.
        assert_limited(&send(&format!("%3{group}")).await, 1800);
    }
    assert_limited(&send(&groups[5]).await, 360);
}

#[sqlx::test(migrations = false)]
async fn an_account_spends_the_size_of_what_it_puts_into_the_queues_of_groups(pool: PgPool) {
    let mut limits = limits(&[]);
    // A KiB each second.
    limits.rate.messaging = quota(30, 30);
    let (setup, _clock) = start(pool, limits).await;
    let [sender, other] = [setup.device().await, setup.device().await];
    let send = async |device: &Device, path: &str, kib: usize| {
        let body = " ".repeat(kib * 1024);
        setup.send(setup.signed(device, "POST", path, &body)).await
    };
    let group = format!("/messaging/groups/{}", "0".repeat(64));
    let messages = format!("{group}/messages");
    let commits = format!("{group}/commits");
    // What is smaller than a real message counts as one, 6 KiB.
    for (path, kib) in [(&messages[..], 1), (&commits, 10), ("/messaging/groups", 9)] {
        let taken = send(&sender, path, kib).await;
        assert_eq!(taken.status, StatusCode::BAD_REQUEST);
    }
    assert_limited(&send(&sender, &messages, 7).await, 2);
    let taken = send(&other, &messages, 30).await;
    assert_eq!(taken.status, StatusCode::BAD_REQUEST);
}

/// A request whose signature does not verify for the account it names.
fn forged(
    setup: &Setup,
    victim: &Device,
    signer: &Device,
    method: &str,
    path: &str,
) -> Request<Body> {
    let body = profile("forged.handle");
    let signature = setup.sign(signer, victim.account, method, path, &body);
    request(method, path, body, Some(&signature))
}

#[sqlx::test(migrations = false)]
async fn a_request_that_does_not_verify_spends_no_account_budget(pool: PgPool) {
    let (setup, _clock) = start(pool, limits(&[(LimitClass::ProfileWrite, account(1, 600))])).await;
    let victim = setup.device().await;
    let attacker = setup.device().await;
    for _ in 0..5 {
        // Signed by another account's key, naming the victim.
        let reply = setup
            .send(from(
                "203.0.113.9",
                forged(&setup, &victim, &attacker, "PUT", "/profiles/me"),
            ))
            .await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{:?}", reply.body);
        // Signed by the victim's key over another body.
        let signature = setup.sign(&victim, victim.account, "PUT", "/profiles/me", "{}");
        let reply = setup
            .send(from(
                "203.0.113.9",
                request(
                    "PUT",
                    "/profiles/me",
                    profile("forged.handle"),
                    Some(&signature),
                ),
            ))
            .await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{:?}", reply.body);
    }
    // The victim still has their whole budget.
    let reply = setup
        .send(from(
            "198.51.100.1",
            setup.signed(&victim, "PUT", "/profiles/me", &profile("victim.handle")),
        ))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
}

#[sqlx::test(migrations = false)]
async fn the_client_budget_refuses_before_the_signature_is_checked(pool: PgPool) {
    let (setup, _clock) = start(pool, limits(&[(LimitClass::ProfileWrite, client(2, 60))])).await;
    let victim = setup.device().await;
    let attacker = setup.device().await;
    for _ in 0..2 {
        let reply = setup
            .send(from(
                "203.0.113.9",
                forged(&setup, &victim, &attacker, "PUT", "/profiles/me"),
            ))
            .await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    }
    // The third gets 429, not 401: nothing verified it. A request without
    // any signature is refused the same way.
    let reply = setup
        .send(from(
            "203.0.113.9",
            forged(&setup, &victim, &attacker, "PUT", "/profiles/me"),
        ))
        .await;
    assert_limited(&reply, 30);
    let reply = setup
        .send(from(
            "203.0.113.9",
            request("PUT", "/profiles/me", profile("x.y"), None),
        ))
        .await;
    assert_limited(&reply, 30);
    // The victim, from another address, is not affected.
    let reply = setup
        .send(from(
            "198.51.100.1",
            setup.signed(&victim, "PUT", "/profiles/me", &profile("victim.handle")),
        ))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
}

#[sqlx::test(migrations = false)]
async fn device_enrolment_spends_the_account_budget_after_its_own_check(pool: PgPool) {
    let (setup, _clock) = start(pool, limits(&[(LimitClass::DeviceKeys, account(1, 3600))])).await;
    let fern = setup.device().await;
    // An enrolment signed by a key the certificate does not certify fails
    // the module's own check and spends nothing.
    let (_, mut forged) = setup.enrolment(&fern);
    let (other, _) = setup.enrolment(&fern);
    let path = format!(
        "/identity/accounts/{}/certificates",
        hex(fern.account.as_bytes())
    );
    let body = axum::body::to_bytes(std::mem::take(forged.body_mut()), usize::MAX)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let body = String::from_utf8_lossy(&body).into_owned();
    let signature = setup.sign(&other, fern.account, "POST", &path, &body);
    let reply = setup
        .send(request("POST", &path, body, Some(&signature)))
        .await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{:?}", reply.body);
    // The first real enrolment passes, the next waits an hour.
    setup.second_device(&fern).await;
    let (_, enrol) = setup.enrolment(&fern);
    let reply = setup.send(enrol).await;
    assert_limited(&reply, 3600);
}

/// The path, body and signature of `request`, to send it again.
async fn replayable(mut request: Request<Body>) -> (String, String, String) {
    let path = request.uri().path().to_owned();
    let signature = request
        .headers()
        .get("whitespace-signature")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_else(|| panic!("not signed"))
        .to_owned();
    let body = axum::body::to_bytes(std::mem::take(request.body_mut()), usize::MAX)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    (path, String::from_utf8_lossy(&body).into_owned(), signature)
}

#[sqlx::test(migrations = false)]
async fn a_replayed_enrolment_spends_no_account_budget(pool: PgPool) {
    let (setup, _clock) = start(pool, limits(&[(LimitClass::DeviceKeys, account(2, 3600))])).await;
    let fern = setup.device().await;
    let (_, enrol) = setup.enrolment(&fern);
    let (path, body, signature) = replayable(enrol).await;
    let reply = setup
        .send(request("POST", &path, body.clone(), Some(&signature)))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    // An observer replays the captured enrolment within its time window.
    // The device is recorded, so the replays spend nothing and are refused
    // as replays.
    for _ in 0..10 {
        let reply = setup
            .send(request("POST", &path, body.clone(), Some(&signature)))
            .await;
        let problem = reply.assert_problem(StatusCode::UNAUTHORIZED);
        assert_eq!(problem["code"], "replayed", "{problem}");
    }
    // The budget is where the one enrolment left it: a new device enrols,
    // and only the one after it waits.
    setup.second_device(&fern).await;
    let (_, enrol) = setup.enrolment(&fern);
    let reply = setup.send(enrol).await;
    assert_limited(&reply, 1800);
}

#[sqlx::test(migrations = false)]
async fn a_re_enrolment_of_a_recorded_device_spends_no_account_budget(pool: PgPool) {
    let (setup, _clock) = start(pool, limits(&[(LimitClass::DeviceKeys, account(2, 3600))])).await;
    let fern = setup.device().await;
    let (second, enrol) = setup.enrolment(&fern);
    let (path, body, _) = replayable(enrol).await;
    let reply = setup
        .send(request(
            "POST",
            &path,
            body.clone(),
            Some(&setup.sign(&second, fern.account, "POST", &path, &body)),
        ))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    // The holder of the device key signs the same enrolment anew, each
    // time with a fresh nonce. The device is recorded, so each is answered
    // 200 and spends nothing.
    for _ in 0..10 {
        let signature = setup.sign(&second, fern.account, "POST", &path, &body);
        let reply = setup
            .send(request("POST", &path, body.clone(), Some(&signature)))
            .await;
        assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    }
    // The budget is where the one enrolment left it: a new device enrols,
    // and only the one after it waits.
    setup.second_device(&fern).await;
    let (_, enrol) = setup.enrolment(&fern);
    let reply = setup.send(enrol).await;
    assert_limited(&reply, 1800);
}

/// The class of the export slots in `crates/modules/identity/src/store.rs`,
/// ASCII "idex", and how many there are.
const EXPORT_SLOT_CLASS: i32 = 0x6964_6578;
const EXPORT_SLOTS: i32 = 4;

#[sqlx::test(migrations = false)]
async fn a_refused_export_does_not_spend_the_export_budget(pool: PgPool) {
    let (setup, _clock) = start(
        pool.clone(),
        limits(&[(LimitClass::AccountExport, account(1, 3600))]),
    )
    .await;
    let fern = setup.device().await;

    // Every slot is taken: the export is refused as busy, twice.
    let mut slots = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    for slot in 0..EXPORT_SLOTS {
        sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
            .bind(EXPORT_SLOT_CLASS)
            .bind(slot)
            .execute(&mut *slots)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }
    for _ in 0..2 {
        let (reply, _) = setup.export(&fern).await;
        let problem = reply.assert_problem(StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(problem["code"], "export_busy", "{problem}");
    }
    slots.rollback().await.unwrap_or_else(|err| panic!("{err}"));

    // Another export of the account seems to run: 409, which costs
    // nothing either.
    let mut running = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("SELECT 1 FROM identity.account_ids WHERE account = $1 FOR NO KEY UPDATE")
        .bind(&fern.account.as_bytes()[..])
        .execute(&mut *running)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let (reply, _) = setup.export(&fern).await;
    let problem = reply.assert_problem(StatusCode::CONFLICT);
    assert_eq!(problem["code"], "export_in_progress", "{problem}");
    running
        .rollback()
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    // The budget of one export is whole: the first export that runs
    // spends it, and the next waits an hour.
    let (reply, opened) = setup.export(&fern).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert!(opened.is_some());
    let (reply, _) = setup.export(&fern).await;
    assert_limited(&reply, 3600);
}

#[sqlx::test(migrations = false)]
async fn an_export_over_its_budget_is_refused_before_it_waits_for_a_slot(pool: PgPool) {
    let (setup, _clock) = start(
        pool.clone(),
        limits(&[(LimitClass::AccountExport, account(1, 3600))]),
    )
    .await;
    let fern = setup.device().await;
    let (reply, _) = setup.export(&fern).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);

    // Every slot is held, and the budget is spent. The export is refused
    // for its budget, with the wait of the budget, before it looks for a
    // slot: not `export_busy`, which would send the app back at once.
    let mut slots = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    for slot in 0..EXPORT_SLOTS {
        sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
            .bind(EXPORT_SLOT_CLASS)
            .bind(slot)
            .execute(&mut *slots)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }
    for _ in 0..3 {
        let (reply, _) = setup.export(&fern).await;
        assert_limited(&reply, 3600);
    }
    slots.rollback().await.unwrap_or_else(|err| panic!("{err}"));
}

#[sqlx::test(migrations = false)]
async fn the_forwarded_header_counts_only_with_trusted_hops(pool: PgPool) {
    let classes = [(LimitClass::Health, client(1, 60))];
    let forwarded = |entry: &str| {
        let mut request = from("10.0.0.1", get("/healthz"));
        request.headers_mut().insert(
            "x-forwarded-for",
            entry.parse().unwrap_or_else(|err| panic!("{err}")),
        );
        request
    };

    // No trusted hop: the header is the client's to write and changes
    // nothing. Every request is the peer's.
    let (setup, _clock) = start(pool.clone(), limits(&classes)).await;
    let reply = setup.send(forwarded("198.51.100.1")).await;
    assert_eq!(reply.status, StatusCode::OK);
    let reply = setup.send(forwarded("198.51.100.2")).await;
    assert_limited(&reply, 60);

    // One trusted proxy: the entry it appended is the client.
    let mut one_hop = limits(&classes);
    one_hop.rate.trusted_proxy_hops = 1;
    let (setup, _clock) = start(pool, one_hop).await;
    let reply = setup.send(forwarded("198.51.100.1")).await;
    assert_eq!(reply.status, StatusCode::OK);
    let reply = setup.send(forwarded("198.51.100.2")).await;
    assert_eq!(reply.status, StatusCode::OK);
    // An entry the client wrote before the proxy's does not help.
    let reply = setup.send(forwarded("192.0.2.50, 198.51.100.1")).await;
    assert_limited(&reply, 60);
}

#[sqlx::test(migrations = false)]
async fn behind_a_proxy_no_request_counts_as_the_proxy(pool: PgPool) {
    let mut one_hop = limits(&[(LimitClass::Health, client(1, 60))]);
    one_hop.rate.trusted_proxy_hops = 1;
    let (setup, _clock) = start(pool, one_hop).await;
    let via_proxy = |value: Option<&[u8]>| {
        let mut request = from("10.0.0.1", get("/readyz"));
        if let Some(value) = value {
            request.headers_mut().insert(
                "x-forwarded-for",
                axum::http::HeaderValue::from_bytes(value).unwrap_or_else(|err| panic!("{err}")),
            );
        }
        request
    };
    // nginx joined a byte the client sent and the client's address into
    // one line. The request counts as that address, so the client spends
    // only its own budget.
    let reply = setup.send(via_proxy(Some(b"\x80, 198.51.100.7"))).await;
    assert_eq!(reply.status, StatusCode::OK);
    for _ in 0..2 {
        let reply = setup.send(via_proxy(Some(b"\x80, 198.51.100.7"))).await;
        assert_limited(&reply, 60);
    }
    // Requests without the header share a key of their own, never the
    // proxy's, so they cannot spend the budget of the proxy's address.
    let reply = setup.send(via_proxy(None)).await;
    assert_eq!(reply.status, StatusCode::OK);
    let reply = setup.send(via_proxy(None)).await;
    assert_limited(&reply, 60);
    // The proxy's own address still has its whole budget.
    let reply = setup.send(via_proxy(Some(b"10.0.0.1"))).await;
    assert_eq!(reply.status, StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn a_full_table_evicts_the_client_closest_to_a_full_budget(pool: PgPool) {
    let mut limits = limits(&[(LimitClass::Health, client(2, 600))]);
    limits.rate.max_keys = 2;
    let (setup, clock) = start(pool, limits).await;
    let health = |peer: &str| from(peer, get("/healthz"));
    // The heavy client spends its whole burst, the light one half.
    for _ in 0..2 {
        assert_eq!(
            setup.send(health("203.0.113.1")).await.status,
            StatusCode::OK
        );
    }
    assert_eq!(
        setup.send(health("198.51.100.1")).await.status,
        StatusCode::OK
    );
    clock.advance(Duration::from_secs(1));
    // A third client evicts the light one, which owed the least.
    assert_eq!(
        setup.send(health("198.51.100.2")).await.status,
        StatusCode::OK
    );
    // New clients do not reset the heavy one: it keeps owing.
    for peer in ["198.51.100.3", "198.51.100.4", "198.51.100.5"] {
        assert_eq!(setup.send(health(peer)).await.status, StatusCode::OK);
        let reply = setup.send(health("203.0.113.1")).await;
        assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS, "after {peer}");
    }
}

#[sqlx::test(migrations = false)]
async fn unmatched_paths_and_the_api_document_are_limited_too(pool: PgPool) {
    let (setup, _clock) = start(pool, limits(&[(LimitClass::Other, client(2, 60))])).await;
    let reply = setup.send(from("198.51.100.1", get("/nowhere"))).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    let reply = setup.send(from("198.51.100.1", get("/openapi.json"))).await;
    assert_eq!(reply.status, StatusCode::OK);
    let reply = setup.send(from("198.51.100.1", get("/nowhere"))).await;
    assert_limited(&reply, 30);
}

/// Whether a 429 says that the budget of the signer can refuse too.
fn names_the_signer(description: &str) -> bool {
    ["its account did", "its device key did"]
        .iter()
        .any(|signer| description.contains(signer))
}

#[test]
fn every_documented_route_has_a_class_and_documents_429() {
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    let doc = ws_api::openapi(&registry).unwrap_or_else(|err| panic!("{err}"));
    let classes = ws_api::rate_limit::route_classes(&doc).unwrap_or_else(|err| panic!("{err}"));
    let mut operations = 0;
    let mut spending = std::collections::BTreeSet::new();
    for (path, item) in &doc.paths.paths {
        for (method, operation) in ws_core::operations(item) {
            operations += 1;
            let Some(utoipa::openapi::RefOr::T(response)) =
                operation.responses.responses.get("429")
            else {
                panic!("{method} {path} does not document 429");
            };
            let class = classes[&(
                method.parse().unwrap_or_else(|err| panic!("{err}")),
                path.clone(),
            )];
            // Taking a reading pass is no signature.
            let signed = operation
                .security
                .as_ref()
                .is_some_and(|security| !security.contains(&SecurityRequirement::default()));
            // Only a signed route of a class with an account budget names
            // the account in its 429.
            let spends = signed && class.has_account_budget();
            assert_eq!(
                names_the_signer(&response.description),
                spends,
                "{method} {path}: {}",
                response.description
            );
            if spends {
                spending.insert(class);
            }
            // A signed route outside such a class is account creation,
            // whose account does not exist yet, or a staff route, whose
            // signer is no account.
            if signed && !spends {
                assert!(
                    matches!(class, LimitClass::AccountCreation | LimitClass::Staff),
                    "{method} {path}"
                );
            }
        }
    }
    assert_eq!(classes.len(), operations);
    // A moderator reads what this route takes, so it has the budget of the report.
    let complaint = (
        Method::POST,
        "/moderation/open-reports/complaint".to_owned(),
    );
    assert_eq!(classes[&complaint], LimitClass::OpenReport);
    // Every class with an account budget has a route that spends it.
    for class in LimitClass::ALL {
        assert_eq!(
            spending.contains(class),
            class.has_account_budget(),
            "{class}"
        );
    }
    // Every class but the two the server assigns itself is in use.
    for class in LimitClass::ALL {
        let used = classes.values().any(|used| used == class);
        let assigned = matches!(class, LimitClass::Other | LimitClass::Preflight);
        assert_eq!(used, !assigned, "{class}");
    }
}

/// The path of `template` for `device`: its account for `{account}`, and a
/// well-formed id for every other parameter.
fn path_for(template: &str, device: &Device) -> String {
    template
        .split('/')
        .map(|segment| match segment {
            "{account}" => hex(device.account.as_bytes()),
            // A post id is 33 bytes, a manifest id 32.
            "{post_id}" => "00".repeat(33),
            "{manifest_id}" => "00".repeat(32),
            other if other.starts_with('{') => "x".to_owned(),
            other => other.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Every route whose 429 says its account can be refused must spend the
/// account budget. A route that takes `UnspentSignedRequest` and never
/// spends would pass every other test, so each such route gets two valid
/// signed requests under a budget of one that is full again, and the
/// second must be refused for the account.
#[sqlx::test(migrations = false)]
async fn every_route_that_names_the_account_spends_its_budget(pool: PgPool) {
    let classes: Vec<_> = LimitClass::ALL
        .iter()
        .filter(|class| class.has_account_budget())
        .map(|class| (*class, account(1, 3600)))
        .collect();
    let (setup, clock) = start(pool, limits(&classes)).await;
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    let doc = ws_api::openapi(&registry).unwrap_or_else(|err| panic!("{err}"));
    let mut checked = std::collections::BTreeSet::new();
    let device = setup.device().await;
    for (template, item) in &doc.paths.paths {
        for (method, operation) in ws_core::operations(item) {
            let Some(utoipa::openapi::RefOr::T(response)) =
                operation.responses.responses.get("429")
            else {
                continue;
            };
            if !names_the_signer(&response.description) {
                continue;
            }
            // The budget is one request an hour, so it is full again.
            clock.advance(Duration::from_secs(3600));
            let path = path_for(template, &device);
            let second = if template.ends_with("/certificates") {
                // Enrolment verifies with the key it enrols.
                setup.second_device(&device).await;
                setup.send(setup.enrolment(&device).1).await
            } else if template.ends_with("/export") {
                // The export spends only once it runs.
                let (reply, _) = setup.export(&device).await;
                assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
                setup.export(&device).await.0
            } else {
                let first = setup.send(setup.signed(&device, method, &path, "")).await;
                assert!(
                    first.status != StatusCode::UNAUTHORIZED
                        && first.status != StatusCode::TOO_MANY_REQUESTS,
                    "{method} {template}: {} {:?}",
                    first.status,
                    first.body
                );
                setup.send(setup.signed(&device, method, &path, "")).await
            };
            assert_eq!(
                second.status,
                StatusCode::TOO_MANY_REQUESTS,
                "{method} {template} did not spend its account budget: {:?}",
                second.body
            );
            assert_limited(&second, 3600);
            let class = ws_core::operation_class(operation)
                .ok()
                .flatten()
                .unwrap_or_else(|| panic!("{method} {template} has no class"));
            checked.insert(class);
        }
    }
    // Every class with an account budget has such a route.
    for class in LimitClass::ALL {
        assert_eq!(
            checked.contains(class),
            class.has_account_budget(),
            "{class}"
        );
    }
}

/// Each class gets a budget of one request in `BASE + index` seconds, so
/// the `Retry-After` of the second request names the class that counted
/// it.
const BASE: u64 = 1000;

fn fingerprinted() -> Limits {
    let classes: Vec<_> = LimitClass::ALL
        .iter()
        .map(|class| {
            let secs = u32::try_from(BASE).unwrap_or(0) + class.index() as u32;
            (*class, client(1, secs))
        })
        .collect();
    limits(&classes)
}

/// The class that counted `method` on `path`, sent twice from `peer`.
async fn counted_class(setup: &Setup, peer: &str, method: &str, path: &str) -> LimitClass {
    let _ = setup
        .send(from(peer, request(method, path, String::new(), None)))
        .await;
    let reply = setup
        .send(from(peer, request(method, path, String::new(), None)))
        .await;
    assert_eq!(
        reply.status,
        StatusCode::TOO_MANY_REQUESTS,
        "{method} {path}"
    );
    let secs: u64 = reply
        .header("retry-after")
        .parse()
        .unwrap_or_else(|err| panic!("{method} {path}: {err}"));
    let index = usize::try_from(secs - BASE).unwrap_or(usize::MAX);
    LimitClass::ALL
        .get(index)
        .copied()
        .unwrap_or_else(|| panic!("{method} {path}: no class waits {secs} s"))
}

/// A concrete path for an OpenAPI path template: every parameter becomes
/// `x`.
fn concrete(template: &str) -> String {
    template
        .split('/')
        .map(|segment| {
            if segment.starts_with('{') && segment.ends_with('}') {
                "x"
            } else {
                segment
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

#[sqlx::test(migrations = false)]
async fn every_route_is_counted_in_its_documented_class(pool: PgPool) {
    let (setup, _clock) = start(pool, fingerprinted()).await;
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    let doc = ws_api::openapi(&registry).unwrap_or_else(|err| panic!("{err}"));
    let classes = ws_api::rate_limit::route_classes(&doc).unwrap_or_else(|err| panic!("{err}"));
    let mut peers = (0u32..).map(|n| format!("10.{}.{}.{}", n >> 16, (n >> 8) & 0xff, n & 0xff));
    let mut peer = || peers.next().unwrap_or_default();
    let mut checked = 0;
    for ((method, template), documented) in &classes {
        // The router's matched path must be the documented template, or
        // the route would count as `other`.
        let path = concrete(template);
        let counted = counted_class(&setup, &peer(), method.as_str(), &path).await;
        assert_eq!(counted, *documented, "{method} {template}");
        // HEAD counts as the GET it runs.
        if method == "GET" {
            let counted = counted_class(&setup, &peer(), "HEAD", &path).await;
            assert_eq!(counted, *documented, "HEAD {template}");
        }
        // A method the route does not have gets 405 and counts as other,
        // and so does OPTIONS.
        for other in ["PATCH", "OPTIONS"] {
            let counted = counted_class(&setup, &peer(), other, &path).await;
            assert_eq!(counted, LimitClass::Other, "{other} {template}");
        }
        checked += 1;
    }
    assert!(checked >= 30, "only {checked} routes");
    // Paths no route matches count as other.
    let counted = counted_class(&setup, &peer(), "GET", "/nowhere/at/all").await;
    assert_eq!(counted, LimitClass::Other);
}

/// The status and body of `GET path` sent over TCP to `server`, from
/// `local` if given, or `None` if the platform cannot bind that address.
async fn get_over_tcp(
    server: SocketAddr,
    local: Option<IpAddr>,
    path: &str,
) -> Option<(u16, String)> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let socket = if server.is_ipv4() {
        tokio::net::TcpSocket::new_v4()
    } else {
        tokio::net::TcpSocket::new_v6()
    }
    .unwrap_or_else(|err| panic!("{err}"));
    if let Some(local) = local {
        socket.bind(SocketAddr::new(local, 0)).ok()?;
    }
    let mut stream = socket
        .connect(server)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    stream
        .write_all(
            format!("GET {path} HTTP/1.1\r\nhost: hub\r\nconnection: close\r\n\r\n").as_bytes(),
        )
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let mut answer = Vec::new();
    stream
        .read_to_end(&mut answer)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let text = String::from_utf8_lossy(&answer);
    let status = text
        .strip_prefix("HTTP/1.1 ")
        .and_then(|rest| rest.get(..3))
        .and_then(|code| code.parse().ok())
        .unwrap_or_else(|| panic!("no status line: {text}"));
    let body = text
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_owned())
        .unwrap_or_default();
    Some((status, body))
}

async fn status_over_tcp(server: SocketAddr, local: Option<IpAddr>, path: &str) -> Option<u16> {
    get_over_tcp(server, local, path)
        .await
        .map(|(status, _)| status)
}

/// Serves `app` on `listener` with the accept loop of `ws-api`.
fn serve(
    listener: tokio::net::TcpListener,
    app: axum::Router,
    shutdown: &ws_core::CancellationToken,
) -> tokio::task::JoinHandle<()> {
    let storage = ws_storage_http::Limits::default();
    tokio::spawn(ws_api::serve(
        listener,
        app,
        ws_storage_http::ConnectionAdmission::new(&storage),
        storage.header_read_timeout,
        shutdown.clone(),
    ))
}

#[sqlx::test(migrations = false)]
async fn the_accept_loop_tells_clients_apart_by_their_address(pool: PgPool) {
    let (setup, _clock) = start(pool, limits(&[(LimitClass::Health, client(1, 60))])).await;
    // The hub, and a route outside its layers that echoes the peer the
    // accept loop handed to the request, which the limiter reads too.
    let app = axum::Router::new()
        .route(
            "/peer",
            axum::routing::get(|ConnectInfo(peer): ConnectInfo<SocketAddr>| async move {
                peer.ip().to_string()
            }),
        )
        .merge(setup.app.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let server = listener.local_addr().unwrap_or_else(|err| panic!("{err}"));
    let shutdown = ws_core::CancellationToken::new();
    let mut serving = vec![serve(listener, app.clone(), &shutdown)];
    let loopback = Some(IpAddr::from([127, 0, 0, 1]));
    assert_eq!(
        get_over_tcp(server, loopback, "/peer").await,
        Some((200, "127.0.0.1".to_owned())),
        "the request does not carry its peer"
    );
    assert_eq!(
        status_over_tcp(server, loopback, "/healthz").await,
        Some(200)
    );
    // The budget of 127.0.0.1 is spent. If the accept loop lost the peer,
    // every client would share one key and this would hold for all.
    assert_eq!(
        status_over_tcp(server, loopback, "/healthz").await,
        Some(429)
    );
    // Another address has its own budget: 127.0.0.2 where it can be bound,
    // else ::1 over a second listener of the same hub.
    let other = match status_over_tcp(server, Some(IpAddr::from([127, 0, 0, 2])), "/healthz").await
    {
        Some(status) => status,
        None => {
            let listener = tokio::net::TcpListener::bind("[::1]:0")
                .await
                .unwrap_or_else(|err| panic!("neither 127.0.0.2 nor ::1 can be bound: {err}"));
            let v6 = listener.local_addr().unwrap_or_else(|err| panic!("{err}"));
            serving.push(serve(listener, app, &shutdown));
            assert_eq!(
                get_over_tcp(v6, None, "/peer").await,
                Some((200, "::1".to_owned()))
            );
            status_over_tcp(v6, None, "/healthz")
                .await
                .unwrap_or_else(|| panic!("no answer over ::1"))
        }
    };
    assert_eq!(other, 200, "another address has its own budget");
    shutdown.cancel();
    for task in serving {
        task.await.unwrap_or_else(|err| panic!("{err}"));
    }
}

/// A module that forgot to classify its route.
struct Unlimited;

/// Answers.
#[utoipa::path(get, path = "/open", responses((status = 200)))]
async fn open() {}

impl ws_core::Module for Unlimited {
    fn name(&self) -> &'static str {
        "unlimited"
    }

    fn routes(&self) -> utoipa_axum::router::OpenApiRouter<ws_core::AppState> {
        utoipa_axum::router::OpenApiRouter::default().routes(utoipa_axum::routes!(open))
    }
}

#[sqlx::test(migrations = false)]
async fn a_route_without_a_class_stops_the_start(pool: PgPool) {
    let mut registry = ws_core::ModuleRegistry::new();
    registry
        .register(Unlimited)
        .unwrap_or_else(|err| panic!("{err}"));
    match ws_api::app(&registry, ws_core::AppState::new(pool), Limits::default()) {
        Err(ws_api::RouteError::Unclassified(route)) => {
            assert_eq!(
                (route.method, route.path.as_str()),
                ("GET", "/unlimited/open")
            );
        }
        Err(err) => panic!("refused for another reason: {err}"),
        Ok(_) => panic!("an unclassified route was accepted"),
    }
}
