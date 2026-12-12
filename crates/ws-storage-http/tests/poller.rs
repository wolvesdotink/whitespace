//! The delist poll loop of section 7.1 against a fake hub on 127.0.0.1:
//! signed pages, forged and stale pages, cursor resets, outages, the
//! alerts, and the delist page vectors.

#![cfg(unix)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use common::hub::{FakeHub, Reply};
use common::*;
use sqlx::PgPool;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::{ContentId, ProviderId};
use ws_storage::rules::DELIST_ALERT_SECS;
use ws_storage_http::{
    DelistPoller, FetchError, HttpDelistSource, PollOutcome, PollTimings, StorageHttp,
};

const TIMINGS: PollTimings = PollTimings {
    interval: Duration::from_secs(60),
    backoff_base: Duration::from_secs(1),
    backoff_max: Duration::from_secs(300),
    request_timeout: Duration::from_secs(5),
};

fn source(hub: &FakeHub, timeout: Duration) -> Arc<HttpDelistSource> {
    Arc::new(HttpDelistSource::new(&hub.base(), timeout).unwrap())
}

fn poller(
    f: &Fixture,
    hub: &FakeHub,
) -> DelistPoller<
    ws_storage::FsBackend,
    ws_storage::PgStateStore,
    ws_storage::HubKeys,
    ws_storage::ManualClock,
> {
    DelistPoller::new(
        f.provider.clone(),
        source(hub, TIMINGS.request_timeout),
        TIMINGS,
    )
    .unwrap()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

async fn served(f: &Fixture, id: ContentId) -> bool {
    f.read(id).await.is_ok()
}

#[sqlx::test(migrations = false)]
async fn signed_pages_delist_and_move_the_cursor(pool: PgPool) {
    let f = fixture(pool).await;
    let hub = FakeHub::start().await;
    let a = f.put(&object(1, 100)).await;
    let b = f.put(&object(2, 100)).await;
    let kept = f.put(&object(3, 100)).await;
    hub.reply([
        Reply::Page(f.page(0, &[a], true)),
        Reply::Page(f.page(1, &[b], false)),
        Reply::Page(f.page(2, &[], false)),
    ]);
    let mut poller = poller(&f, &hub);

    let step = poller.poll_once().await;
    match &step.outcome {
        PollOutcome::Applied(applied) => {
            assert_eq!((applied.after, applied.next, applied.more), (0, 1, true));
            assert_eq!(applied.delisted, 1);
            assert!(applied.cursor_stored);
        }
        other => panic!("{other:?}"),
    }
    // More follows: ask again at once.
    assert_eq!(step.wait, Duration::ZERO);
    assert!(!step.alert);
    assert!(!served(&f, a).await);
    assert_eq!(cursor(&f).await, 1);

    let step = poller.poll_once().await;
    assert!(matches!(step.outcome, PollOutcome::Applied(_)));
    assert_eq!(step.wait, TIMINGS.interval);
    assert!(!served(&f, b).await);
    let step = poller.poll_once().await;
    assert!(matches!(step.outcome, PollOutcome::Applied(ref a) if a.delisted == 0));
    assert_eq!(cursor(&f).await, 2);
    assert!(served(&f, kept).await);

    let provider = hex(f.provider_id.as_bytes());
    assert_eq!(
        hub.requests(),
        vec![(provider.clone(), 0), (provider.clone(), 1), (provider, 2)]
    );
}

#[sqlx::test(migrations = false)]
async fn forged_pages_change_nothing(pool: PgPool) {
    let f = fixture(pool).await;
    let hub = FakeHub::start().await;
    let id = f.put(&object(1, 100)).await;
    let other = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let now = f.now();
    hub.reply([
        // Signed by another key.
        Reply::Page(f.page_with(f.provider_id, 0, 1, now, false, &[id], &other)),
        // For another provider.
        Reply::Page(f.page_with(
            ProviderId::from_bytes([9; 32]),
            0,
            1,
            now,
            false,
            &[id],
            &f.hub,
        )),
        // For another cursor: a replay of a later page.
        Reply::Page(f.page_with(f.provider_id, 5, 6, now, false, &[id], &f.hub)),
        // A flipped bit.
        Reply::Page({
            let mut page = f.page(0, &[id], false);
            let last = page.len() - 1;
            page[last] ^= 1;
            page
        }),
        // Not a page at all.
        Reply::Page(b"not an envelope".to_vec()),
    ]);
    let mut poller = poller(&f, &hub);
    let mut codes = Vec::new();
    let mut waits = Vec::new();
    for _ in 0..5 {
        let step = poller.poll_once().await;
        match step.outcome {
            PollOutcome::Refused(code) => codes.push(code),
            other => panic!("{other:?}"),
        }
        waits.push(step.wait.as_secs());
    }
    assert_eq!(
        codes,
        [
            "wrong_signer",
            "wrong_provider",
            "cursor_mismatch",
            "bad_signature",
            "malformed"
        ]
    );
    // Each failure in a row doubles the pause.
    assert_eq!(waits, [1, 2, 4, 8, 16]);
    assert!(served(&f, id).await);
    assert_eq!(cursor(&f).await, 0);
    assert!(hub.requests().iter().all(|(_, after)| *after == 0));
}

#[sqlx::test(migrations = false)]
async fn a_stale_page_is_asked_for_again_once(pool: PgPool) {
    let f = fixture(pool).await;
    let hub = FakeHub::start().await;
    let id = f.put(&object(1, 100)).await;
    let old = t(f.now().as_secs() - 900);
    let stale = f.page_with(f.provider_id, 0, 1, old, false, &[id], &f.hub);
    hub.reply([
        Reply::Page(stale.clone()),
        Reply::Page(stale.clone()),
        Reply::Page(stale.clone()),
        Reply::Page(stale),
        Reply::Page(f.page(0, &[id], false)),
    ]);
    let mut poller = poller(&f, &hub);
    let step = poller.poll_once().await;
    assert_eq!(step.outcome, PollOutcome::Refused("expired"));
    assert_eq!(step.wait, Duration::ZERO);
    let step = poller.poll_once().await;
    assert_eq!(step.outcome, PollOutcome::Refused("expired"));
    assert_eq!(step.wait, Duration::from_secs(1));
    // After the pause, a stale page again gets one retry at once, and the
    // retry that fails again backs off further.
    let step = poller.poll_once().await;
    assert_eq!(step.wait, Duration::ZERO);
    let step = poller.poll_once().await;
    assert_eq!(step.outcome, PollOutcome::Refused("expired"));
    assert_eq!(step.wait, Duration::from_secs(2));
    assert!(served(&f, id).await);
    let step = poller.poll_once().await;
    assert!(matches!(step.outcome, PollOutcome::Applied(_)));
    assert!(!served(&f, id).await);
    assert_eq!(poller.failures(), 0);
}

#[sqlx::test(migrations = false)]
async fn outages_back_off_and_follow_retry_after_up_to_300_seconds(pool: PgPool) {
    let f = fixture(pool).await;
    let hub = FakeHub::start().await;
    hub.reply([
        Reply::Status(503, Some("10")),
        Reply::Status(429, Some("1000")),
        Reply::Status(500, None),
        Reply::Status(503, Some("not a number")),
        Reply::Page(vec![0u8; ws_protocol::limits::MAX_ENVELOPE_LEN + 1]),
        Reply::Status(503, Some("300")),
    ]);
    let mut poller = poller(&f, &hub);
    let mut steps = Vec::new();
    for _ in 0..6 {
        let step = poller.poll_once().await;
        steps.push((step.outcome, step.wait.as_secs()));
    }
    let status = |status, retry_after: Option<u64>| {
        PollOutcome::Failed(FetchError::Status {
            status,
            retry_after: retry_after.map(Duration::from_secs),
        })
    };
    assert_eq!(
        steps,
        vec![
            // Retry-After raises the pause.
            (status(503, Some(10)), 10),
            // Above 300 seconds, it is disregarded.
            (status(429, Some(1000)), 2),
            (status(500, None), 4),
            (status(503, None), 8),
            (PollOutcome::Failed(FetchError::TooLarge), 16),
            (status(503, Some(300)), 300),
        ]
    );
    // The backoff stops at its ceiling.
    let mut capped = DelistPoller::new(
        f.provider.clone(),
        source(&hub, TIMINGS.request_timeout),
        TIMINGS,
    )
    .unwrap();
    let mut last = Duration::ZERO;
    for _ in 0..12 {
        last = capped.poll_once().await.wait;
    }
    assert_eq!(last, TIMINGS.backoff_max);
    assert_eq!(cursor(&f).await, 0);
}

#[sqlx::test(migrations = false)]
async fn a_hub_that_is_down_or_hangs_is_a_failed_poll(pool: PgPool) {
    let f = fixture(pool).await;
    // A port nothing listens on.
    let closed = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap()
    };
    let down = Arc::new(
        HttpDelistSource::new(&format!("http://{closed}"), Duration::from_secs(5)).unwrap(),
    );
    let mut poller = DelistPoller::new(f.provider.clone(), down, TIMINGS).unwrap();
    let step = poller.poll_once().await;
    assert!(matches!(
        step.outcome,
        PollOutcome::Failed(FetchError::Transport(_))
    ));
    assert_eq!(step.wait, Duration::from_secs(1));

    let hub = FakeHub::start().await;
    hub.reply([Reply::Hang]);
    let mut poller = DelistPoller::new(
        f.provider.clone(),
        source(&hub, Duration::from_millis(100)),
        TIMINGS,
    )
    .unwrap();
    let step = poller.poll_once().await;
    assert!(matches!(
        step.outcome,
        PollOutcome::Failed(FetchError::Transport(_))
    ));
}

#[sqlx::test(migrations = false)]
async fn a_not_found_alerts_and_keeps_the_cursor_until_an_operator_resets_it(pool: PgPool) {
    let f = fixture(pool).await;
    let hub = FakeHub::start().await;
    let a = f.put(&object(1, 100)).await;
    let b = f.put(&object(2, 100)).await;
    hub.reply([
        Reply::Page(f.page(0, &[a], false)),
        // The hub lost its list, or the answer is forged.
        Reply::Status(404, None),
        Reply::Status(404, None),
    ]);
    let mut poller = poller(&f, &hub);
    assert!(matches!(
        poller.poll_once().await.outcome,
        PollOutcome::Applied(_)
    ));
    for _ in 0..2 {
        let step = poller.poll_once().await;
        assert!(step.alert);
        assert!(matches!(
            step.outcome,
            PollOutcome::Failed(FetchError::Status { status: 404, .. })
        ));
        assert_eq!(cursor(&f).await, 1);
    }
    // An operator orders recovery: the list is fetched again from the
    // start. Recording a delisting twice changes nothing.
    f.provider.reset_delist_cursor().await.unwrap();
    hub.reply([Reply::Page(f.page(0, &[a, b], false))]);
    let step = poller.poll_once().await;
    assert!(matches!(step.outcome, PollOutcome::Applied(ref p) if p.next == 2));
    assert!(!step.alert);
    assert!(!served(&f, b).await);
    let afters: Vec<u64> = hub.requests().iter().map(|(_, after)| *after).collect();
    assert_eq!(afters, [0, 1, 1, 0]);
}

#[sqlx::test(migrations = false)]
async fn no_fresh_page_for_1800_seconds_alerts(pool: PgPool) {
    let f = fixture(pool).await;
    let hub = FakeHub::start().await;
    hub.reply([Reply::Page(f.page(0, &[], false))]);
    let mut poller = poller(&f, &hub);
    assert!(!poller.poll_once().await.alert);
    f.clock.advance(DELIST_ALERT_SECS - 1);
    assert!(!poller.poll_once().await.alert);
    f.clock.advance(1);
    let step = poller.poll_once().await;
    assert!(step.alert);
    assert!(matches!(step.outcome, PollOutcome::Failed(_)));
    // A fresh page ends the alert.
    hub.reply([Reply::Page(f.page(0, &[], false))]);
    assert!(!poller.poll_once().await.alert);
}

#[sqlx::test(migrations = false)]
async fn the_background_poller_delists_a_served_object(pool: PgPool) {
    let f = fixture(pool).await;
    let hub = FakeHub::start().await;
    let id = f.put(&object(1, 100)).await;
    // A page whose issue time stays fresh while the test runs.
    hub.reply([
        Reply::Status(503, None),
        Reply::Page(f.page(0, &[id], false)),
    ]);
    let timings = PollTimings {
        interval: Duration::from_millis(20),
        backoff_base: Duration::from_millis(20),
        backoff_max: Duration::from_millis(100),
        request_timeout: Duration::from_secs(5),
    };
    let mut config = config(limits());
    config.hub = Some(ws_storage_http::HubConfig {
        base: hub.base(),
        timings,
    });
    let http = StorageHttp::new(f.provider.clone(), config).unwrap();
    let router = http.router();
    assert_eq!(
        call(&router, get(&object_path(id))).await.status,
        StatusCode::OK
    );
    let background = http.start();
    // The object stops being served once its delisting is durable, and
    // the cursor moves only after that, so wait for both.
    wait_until("the object is delisted and the cursor stored", || async {
        call(&router, get(&object_path(id))).await.status == StatusCode::NOT_FOUND
            && cursor(&f).await == 1
    })
    .await;
    assert!(!background.is_finished());
    drop(background);
}

#[sqlx::test(migrations = false)]
async fn delist_page_vectors(pool: PgPool) {
    let vectors: serde_json::Value = serde_json::from_str(include_str!(
        "../../ws-protocol/tests/vectors/storage-http-v1.json"
    ))
    .unwrap();
    let keys: serde_json::Value = serde_json::from_str(include_str!(
        "../../ws-protocol/tests/vectors/storage-v1.json"
    ))
    .unwrap();
    let key = |name: &str| {
        ws_crypto::VerifyingKey::from_bytes(&unhex(
            keys["keys"][name]["verifying_key"].as_str().unwrap(),
        ))
        .unwrap()
    };
    let mut f = fixture(pool).await;
    let hub = FakeHub::start().await;
    for case in vectors["delist_pages"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let after = case["after"].as_u64().unwrap();
        let now = case["now"].as_u64().unwrap();
        // Each case starts from a provider clock at its `now` and a
        // stored cursor at its `after`.
        f.close_provider().await;
        sqlx::query("UPDATE storage.provider_clock SET value = $1")
            .bind(i64::MIN)
            .execute(&f.pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM storage.delist_feed")
            .execute(&f.pool)
            .await
            .unwrap();
        let provider_key = key(case["provider"].as_str().unwrap());
        let provider = (f.setup)(Parts {
            id: ProviderId::of(&provider_key),
            backend: f.backend.clone(),
            store: ws_storage::PgStateStore::new(f.pool.clone()),
            keys: ws_storage::HubKeys::new(key(case["key"].as_str().unwrap())),
            clock: ws_storage::ManualClock::new(t(now)),
        });
        provider.recover().await.unwrap();
        provider.delist_status().await.unwrap();
        sqlx::query("UPDATE storage.delist_feed SET next_cursor = $1")
            .bind(i64::from_ne_bytes((after ^ (1 << 63)).to_ne_bytes()))
            .execute(&f.pool)
            .await
            .unwrap();
        assert_eq!(
            provider.delist_status().await.unwrap().cursor,
            after,
            "{name}"
        );

        hub.reply([Reply::Page(unhex(case["envelope"].as_str().unwrap()))]);
        let mut poller = DelistPoller::new(
            provider.clone(),
            source(&hub, TIMINGS.request_timeout),
            TIMINGS,
        )
        .unwrap();
        let step = poller.poll_once().await;
        let expected = &case["expected"];
        match expected["result"].as_str().unwrap() {
            "ok" => {
                let contents = &expected["contents"];
                match step.outcome {
                    PollOutcome::Applied(applied) => {
                        assert_eq!(applied.after, after, "{name}");
                        assert_eq!(applied.next, contents["next"].as_u64().unwrap(), "{name}");
                        assert_eq!(applied.more, contents["more"].as_bool().unwrap(), "{name}");
                        assert_eq!(
                            applied.delisted,
                            contents["content_ids"].as_array().unwrap().len(),
                            "{name}"
                        );
                    }
                    other => panic!("{name}: {other:?}"),
                }
                assert_eq!(
                    provider.delist_status().await.unwrap().cursor,
                    contents["next"].as_u64().unwrap(),
                    "{name}"
                );
            }
            _ => {
                assert_eq!(
                    step.outcome,
                    PollOutcome::Refused(expected["code"].as_str().unwrap().to_owned().leak()),
                    "{name}"
                );
                assert_eq!(
                    provider.delist_status().await.unwrap().cursor,
                    after,
                    "{name}"
                );
            }
        }
        let (path_id, asked) = hub.requests().pop().unwrap();
        assert_eq!(
            path_id,
            hex(ProviderId::of(&provider_key).as_bytes()),
            "{name}"
        );
        assert_eq!(asked, after, "{name}");
        drop(poller);
        close(provider).await;
    }
}

#[sqlx::test(migrations = false)]
async fn a_request_that_times_out_closes_its_connection(pool: PgPool) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use ws_storage_http::DelistSource;

    let f = fixture(pool).await;
    // A hub that reads the request and then withholds the answer's head,
    // or sends the head and withholds most of the body.
    for partial in [
        &b""[..],
        b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nab",
    ] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let source =
            HttpDelistSource::new(&format!("http://{addr}"), Duration::from_millis(100)).unwrap();
        // The source may give up before the hub read the whole request or
        // sent its part, if the test is slow; the hub then just stops, and
        // the source's connection must close all the same.
        let accept = async {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                let mut chunk = [0u8; 1024];
                match socket.read(&mut chunk).await {
                    Ok(0) | Err(_) => return socket,
                    Ok(n) => request.extend_from_slice(&chunk[..n]),
                }
            }
            let _ = socket.write_all(partial).await;
            socket
        };
        let (result, mut socket) = tokio::join!(source.fetch(f.provider_id, 0), accept);
        assert!(
            matches!(result, Err(FetchError::Transport(_))),
            "{result:?}"
        );
        // The request gave up, so its connection closes: the hub reads the
        // end of the stream.
        let closed = tokio::time::timeout(WAIT_LIMIT, async {
            let mut chunk = [0u8; 64];
            loop {
                match socket.read(&mut chunk).await {
                    Ok(0) | Err(_) => return,
                    Ok(_) => {}
                }
            }
        })
        .await;
        assert!(closed.is_ok(), "the connection outlived its request");
    }
}

/// A source that never answers.
struct Silent;

impl ws_storage_http::DelistSource for Silent {
    fn fetch(
        &self,
        _provider: ProviderId,
        _after: u64,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Vec<u8>, FetchError>> + Send + '_>>
    {
        Box::pin(std::future::pending())
    }
}

#[sqlx::test(migrations = false)]
async fn a_source_that_never_answers_fails_at_the_deadline(pool: PgPool) {
    let f = fixture(pool).await;
    let timings = PollTimings {
        request_timeout: Duration::from_millis(100),
        ..TIMINGS
    };
    let mut poller = DelistPoller::new(f.provider.clone(), Arc::new(Silent), timings).unwrap();
    let step = tokio::time::timeout(WAIT_LIMIT, poller.poll_once())
        .await
        .expect("the poll outlived its deadline");
    assert!(
        matches!(step.outcome, PollOutcome::Failed(FetchError::Transport(_))),
        "{step:?}"
    );
    assert_eq!(step.wait, TIMINGS.backoff_base);
    assert_eq!(cursor(&f).await, 0);
}

#[sqlx::test(migrations = false)]
async fn the_alert_comes_while_a_fetch_is_outstanding(pool: PgPool) {
    let f = fixture(pool).await;
    let timings = PollTimings {
        request_timeout: ws_storage_http::MAX_POLL_REQUEST_TIMEOUT,
        ..TIMINGS
    };
    let mut poller = DelistPoller::new(f.provider.clone(), Arc::new(Silent), timings).unwrap();
    let mut stale = poller.stale();
    // The feed counts the alert from its first reading.
    assert_eq!(
        f.provider.delist_status().await.unwrap().fresh_since,
        f.now()
    );
    f.clock.advance(DELIST_ALERT_SECS - 1);
    let polling = tokio::spawn(async move { poller.poll_once().await });
    // One second before the alert time, by the provider clock, nothing is
    // due. Then the clock reaches it while the fetch is still outstanding.
    assert!(!*stale.borrow());
    f.clock.advance(1);
    tokio::time::timeout(WAIT_LIMIT, stale.wait_for(|stale| *stale))
        .await
        .expect("no alert while the fetch was outstanding")
        .unwrap();
    assert!(!polling.is_finished());
    polling.abort();
}

#[sqlx::test(migrations = false)]
async fn a_poller_refuses_timings_out_of_range(pool: PgPool) {
    let f = fixture(pool).await;
    for timings in [
        PollTimings {
            request_timeout: ws_storage_http::MAX_POLL_REQUEST_TIMEOUT + Duration::from_secs(1),
            ..TIMINGS
        },
        PollTimings {
            request_timeout: Duration::ZERO,
            ..TIMINGS
        },
        PollTimings {
            interval: ws_storage_http::MAX_POLL_PAUSE + Duration::from_secs(1),
            ..TIMINGS
        },
    ] {
        assert!(
            DelistPoller::new(f.provider.clone(), Arc::new(Silent), timings).is_err(),
            "{timings:?}"
        );
    }
    assert!(DelistPoller::new(f.provider.clone(), Arc::new(Silent), TIMINGS).is_ok());
}
