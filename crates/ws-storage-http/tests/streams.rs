//! Requests that stop, stall or outlive their object, each through tower
//! and through a real socket: a client that goes away mid upload, a slow
//! client, a range read cancelled mid stream, an object delisted or
//! expired while it is served, more concurrent uploads than allowed, an
//! upload larger than its grant, and a body that ends early.

#![cfg(unix)]

mod common;

use std::time::Duration;

use axum::http::{StatusCode, header};
use common::wire::{Server, code_of, get_head, upload_head};
use common::*;
use http_body_util::BodyExt;
use sqlx::PgPool;
use tower::ServiceExt;
use ws_protocol::ContentId;
use ws_storage::UploadPolicy;

/// Large enough that a socket cannot buffer all of it.
const LARGE: usize = 16 << 20;

/// Large enough that the socket buffers fill long before its end.
const HUGE: usize = 64 << 20;

/// When the object `id` stops being live by time.
async fn live_until(f: &Fixture, id: ContentId) -> ws_protocol::UnixTime {
    ws_storage::rules::live_until(t(f.retain_until(id).await.unwrap()))
}

mod tower_requests {
    use super::*;

    #[sqlx::test(migrations = false)]
    async fn a_client_that_goes_away_mid_upload(pool: PgPool) {
        let f = fixture(pool).await;
        let router = api(&f, limits()).router();
        let bytes = object(1, 1000);
        let grant = f.grant(&bytes);
        let (sender, body) = channel_body();
        sender.send(Ok(bytes[..400].to_vec().into())).unwrap();
        let request = upload_with_body(&grant, 1000, body);
        let running = tokio::spawn({
            let router = router.clone();
            async move { router.oneshot(request).await }
        });
        wait_for_record(&f, &grant, Some("reserved")).await;
        // The server drops the request when its client goes away.
        running.abort();
        wait_for_record(&f, &grant, None).await;
        drop(sender);
        // The grant is usable again.
        let answer = call(&router, upload_request(&grant, bytes)).await;
        assert_eq!(answer.status, StatusCode::NO_CONTENT, "{answer:?}");
    }

    #[sqlx::test(migrations = false)]
    async fn a_slow_upload_times_out_and_frees_its_grant(pool: PgPool) {
        let f = fixture(pool).await;
        let mut lim = limits();
        lim.upload_idle_timeout = Duration::from_millis(100);
        let router = api(&f, lim).router();
        let bytes = object(2, 1000);
        let grant = f.grant(&bytes);
        let (sender, body) = channel_body();
        sender.send(Ok(bytes[..400].to_vec().into())).unwrap();
        let answer = call(&router, upload_with_body(&grant, 1000, body)).await;
        answer.expect(408, "request_timeout");
        assert_eq!(answer.header(header::CONNECTION), Some("close"));
        wait_for_record(&f, &grant, None).await;
        drop(sender);
    }

    #[sqlx::test(migrations = false)]
    async fn a_body_that_ends_early(pool: PgPool) {
        let f = fixture(pool).await;
        let router = api(&f, limits()).router();
        let bytes = object(3, 1000);
        let grant = f.grant(&bytes);
        let (sender, body) = channel_body();
        sender.send(Ok(bytes[..400].to_vec().into())).unwrap();
        sender
            .send(Err(std::io::Error::other("the connection closed")))
            .unwrap();
        call(&router, upload_with_body(&grant, 1000, body))
            .await
            .expect(422, "size_mismatch");
        wait_for_record(&f, &grant, None).await;
        // A body that ends cleanly but short is the same.
        let (sender, body) = channel_body();
        sender.send(Ok(bytes[..400].to_vec().into())).unwrap();
        drop(sender);
        call(&router, upload_with_body(&grant, 1000, body))
            .await
            .expect(422, "size_mismatch");
        wait_for_record(&f, &grant, None).await;
    }

    #[sqlx::test(migrations = false)]
    async fn an_upload_larger_than_its_grant(pool: PgPool) {
        let f = fixture(pool).await;
        let mut lim = limits();
        lim.max_object_size = 2000;
        let router = api(&f, lim).router();
        let bytes = object(4, 1000);
        let grant = f.grant(&bytes);
        let mut larger = bytes.clone();
        larger.push(0);
        call(&router, upload_request(&grant, larger))
            .await
            .expect(422, "size_mismatch");
        // A body that sends more than it declared stops at the grant's
        // size.
        let (sender, body) = channel_body();
        sender.send(Ok(object(4, 1001).into())).unwrap();
        drop(sender);
        call(&router, upload_with_body(&grant, 1000, body))
            .await
            .expect(422, "size_mismatch");
        let huge = object(4, 2001);
        call(&router, upload_request(&f.grant(&huge), huge))
            .await
            .expect(413, "too_large");
        assert_eq!(f.record_state(&grant).await, None);
    }

    #[sqlx::test(migrations = false)]
    async fn more_concurrent_uploads_than_allowed(pool: PgPool) {
        let f = Fixture::with_setup(
            pool,
            with_policy(UploadPolicy::new().max_concurrent_uploads(1)),
        )
        .await;
        let mut lim = limits();
        lim.max_concurrent_uploads = 2;
        let router = api(&f, lim).router();
        let mut senders = Vec::new();
        let mut running = Vec::new();
        let bytes = object(12, 1000);
        let grant = f.grant(&bytes);
        for (account, seed) in [([1; 16], 10), ([2; 16], 11)] {
            let held = object(seed, 1000);
            let held_grant = f.grant_with(GrantSpec::new(&f, &held).account(account));
            let (sender, body) = channel_body();
            sender.send(Ok(held[..10].to_vec().into())).unwrap();
            let request = upload_with_body(&held_grant, 1000, body);
            let shared = router.clone();
            running.push(tokio::spawn(async move { call(&shared, request).await }));
            wait_for_record(&f, &held_grant, Some("reserved")).await;
            senders.push((sender, held));
            if account == [1; 16] {
                // The account has its one upload, and the adapter one
                // more.
                let answer = call(&router, upload_request(&grant, bytes.clone())).await;
                answer.expect(429, "rate_limited");
                assert_eq!(answer.header(header::RETRY_AFTER), Some("5"));
            }
        }
        // The adapter has its two.
        let other = f.grant_with(GrantSpec::new(&f, &bytes).account([3; 16]));
        let answer = call(&router, upload_request(&other, bytes.clone())).await;
        answer.expect(503, "unavailable");
        assert_eq!(answer.header(header::RETRY_AFTER), Some("5"));
        // Neither refusal reserved its grant.
        assert_eq!(f.record_state(&grant).await, None);
        assert_eq!(f.record_state(&other).await, None);
        for (sender, held) in senders {
            sender.send(Ok(held[10..].to_vec().into())).unwrap();
        }
        for task in running {
            assert_eq!(join(task).await.status, StatusCode::NO_CONTENT);
        }
        let answer = call(&router, upload_request(&grant, bytes)).await;
        assert_eq!(answer.status, StatusCode::NO_CONTENT);
    }

    #[sqlx::test(migrations = false)]
    async fn a_range_read_cancelled_mid_stream_frees_its_slot(pool: PgPool) {
        let f = fixture(pool).await;
        let mut lim = limits();
        lim.max_concurrent_downloads = 1;
        let router = api(&f, lim).router();
        let bytes = object(5, 1 << 20);
        let id = put_large(&f, &bytes).await;
        let response = router
            .clone()
            .oneshot(get_range(id, "bytes=100-"))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        let mut body = response.into_body();
        let first = body.frame().await.unwrap().unwrap().into_data().unwrap();
        assert_eq!(first[..], bytes[100..100 + first.len()]);
        // The one download slot is taken.
        call(&router, get(&object_path(id)))
            .await
            .expect(503, "unavailable");
        drop(body);
        let answer = call(&router, get(&object_path(id))).await;
        assert_eq!(answer.status, StatusCode::OK);
        assert_eq!(answer.body, bytes);
    }

    #[sqlx::test(migrations = false)]
    async fn a_delisting_stops_a_download(pool: PgPool) {
        let f = fixture(pool).await;
        let http = api(&f, limits());
        let router = http.router();
        let bytes = object(6, 1 << 20);
        let id = put_large(&f, &bytes).await;
        let response = router.clone().oneshot(get(&object_path(id))).await.unwrap();
        let mut body = response.into_body();
        let first = body.frame().await.unwrap().unwrap().into_data().unwrap();
        assert!(first.len() < bytes.len());
        f.provider.delist(id).await.unwrap();
        // The next poll of the body ends it with an error, before the
        // object's end.
        let next = tokio::time::timeout(WAIT_LIMIT, body.frame())
            .await
            .unwrap()
            .unwrap();
        assert!(next.is_err());
        assert_eq!(http.streams_reset(), 1);
    }

    #[sqlx::test(migrations = false)]
    async fn an_expiry_stops_a_download(pool: PgPool) {
        let f = fixture(pool).await;
        let http = api(&f, limits());
        let router = http.router();
        let bytes = object(7, 1 << 20);
        let id = put_large(&f, &bytes).await;
        let response = router.clone().oneshot(get(&object_path(id))).await.unwrap();
        let mut body = response.into_body();
        body.frame().await.unwrap().unwrap();
        f.clock.set(live_until(&f, id).await);
        // The download notices on its next tick.
        let next = tokio::time::timeout(WAIT_LIMIT, async {
            loop {
                match body.frame().await {
                    Some(Ok(_)) => continue,
                    other => return other,
                }
            }
        })
        .await
        .unwrap();
        assert!(matches!(next, Some(Err(_))), "the body ended cleanly");
        assert_eq!(http.streams_reset(), 1);
    }
}

mod socket_requests {
    use super::*;

    async fn upload_over(server: &Server, grant: &[u8], bytes: &[u8]) -> (u16, Vec<u8>) {
        let mut conn = server.connect().await;
        conn.send(&upload_head(grant, bytes.len())).await;
        conn.send(bytes).await;
        let (head, body) = conn.answer().await;
        (head.status, body)
    }

    #[sqlx::test(migrations = false)]
    async fn a_client_that_goes_away_mid_upload(pool: PgPool) {
        let f = fixture(pool).await;
        let server = Server::start(api(&f, limits()).router(), WAIT_LIMIT).await;
        let bytes = object(1, 100_000);
        let grant = f.grant(&bytes);
        let mut conn = server.connect().await;
        conn.send(&upload_head(&grant, bytes.len())).await;
        conn.send(&bytes[..50_000]).await;
        wait_for_record(&f, &grant, Some("reserved")).await;
        drop(conn);
        wait_for_record(&f, &grant, None).await;
        assert_eq!(upload_over(&server, &grant, &bytes).await.0, 204);
        let mut conn = server.connect().await;
        conn.send(&get_head(&object_path(ContentId::of(&bytes)), ""))
            .await;
        let (head, body) = conn.answer().await;
        assert_eq!(head.status, 200);
        assert_eq!(body, bytes);
    }

    #[sqlx::test(migrations = false)]
    async fn slow_clients(pool: PgPool) {
        let f = fixture(pool).await;
        let mut lim = limits();
        lim.upload_idle_timeout = Duration::from_millis(100);
        let server = Server::start(api(&f, lim).router(), Duration::from_millis(100)).await;
        // An upload that stops sending.
        let bytes = object(2, 1000);
        let grant = f.grant(&bytes);
        let mut conn = server.connect().await;
        conn.send(&upload_head(&grant, bytes.len())).await;
        conn.send(&bytes[..10]).await;
        let (head, body) = conn.answer().await;
        assert_eq!(head.status, 408);
        assert_eq!(head.header("connection"), Some("close"));
        assert_eq!(code_of(&body), "request_timeout");
        assert_eq!(conn.read_to_close().await, 0);
        wait_for_record(&f, &grant, None).await;
        // A client that never finishes its request headers.
        let mut conn = server.connect().await;
        conn.send(b"GET /provider HTTP/1.1\r\nHost: provider\r\n")
            .await;
        conn.read_to_close().await;
    }

    #[sqlx::test(migrations = false)]
    async fn a_body_that_ends_early(pool: PgPool) {
        let f = fixture(pool).await;
        let server = Server::start(api(&f, limits()).router(), WAIT_LIMIT).await;
        let bytes = object(3, 1000);
        let grant = f.grant(&bytes);
        let mut conn = server.connect().await;
        conn.send(&upload_head(&grant, bytes.len())).await;
        conn.send(&bytes[..400]).await;
        conn.finish_sending().await;
        let (head, body) = conn.answer().await;
        assert_eq!(head.status, 422);
        assert_eq!(code_of(&body), "size_mismatch");
        wait_for_record(&f, &grant, None).await;
        assert_eq!(upload_over(&server, &grant, &bytes).await.0, 204);
    }

    #[sqlx::test(migrations = false)]
    async fn an_upload_larger_than_its_grant(pool: PgPool) {
        let f = fixture(pool).await;
        let mut lim = limits();
        lim.max_object_size = 2000;
        let server = Server::start(api(&f, lim).router(), WAIT_LIMIT).await;
        let bytes = object(4, 1000);
        let grant = f.grant(&bytes);
        // The refusal comes before the body is read, and closes the
        // connection.
        for (len, status, code) in [(1001, 422, "size_mismatch"), (2001, 413, "too_large")] {
            let mut conn = server.connect().await;
            conn.send(&upload_head(&grant, len)).await;
            let (head, body) = conn.answer().await;
            assert_eq!(head.status, status);
            assert_eq!(code_of(&body), code);
            assert_eq!(head.header("connection"), Some("close"));
            assert_eq!(conn.read_to_close().await, 0);
        }
        assert_eq!(upload_over(&server, &grant, &bytes).await.0, 204);
    }

    #[sqlx::test(migrations = false)]
    async fn more_concurrent_uploads_than_allowed(pool: PgPool) {
        let f = Fixture::with_setup(
            pool,
            with_policy(UploadPolicy::new().max_concurrent_uploads(1)),
        )
        .await;
        let mut lim = limits();
        lim.max_concurrent_uploads = 2;
        let server = Server::start(api(&f, lim).router(), WAIT_LIMIT).await;
        let mut running = Vec::new();
        let bytes = object(12, 1000);
        for (account, seed) in [([1; 16], 10), ([2; 16], 11)] {
            let held = object(seed, 1000);
            let grant = f.grant_with(GrantSpec::new(&f, &held).account(account));
            let mut conn = server.connect().await;
            conn.send(&upload_head(&grant, held.len())).await;
            conn.send(&held[..10]).await;
            wait_for_record(&f, &grant, Some("reserved")).await;
            running.push((conn, held));
            if account == [1; 16] {
                let (status, body) = upload_over(&server, &f.grant(&bytes), &bytes).await;
                assert_eq!((status, code_of(&body).as_str()), (429, "rate_limited"));
            }
        }
        let other = f.grant_with(GrantSpec::new(&f, &bytes).account([3; 16]));
        let (status, body) = upload_over(&server, &other, &bytes).await;
        assert_eq!((status, code_of(&body).as_str()), (503, "unavailable"));
        for (mut conn, held) in running {
            conn.send(&held[10..]).await;
            assert_eq!(conn.answer().await.0.status, 204);
        }
        assert_eq!(upload_over(&server, &other, &bytes).await.0, 204);
    }

    #[sqlx::test(migrations = false)]
    async fn a_range_read_cancelled_mid_stream_frees_its_slot(pool: PgPool) {
        let f = fixture(pool).await;
        let mut lim = limits();
        lim.max_concurrent_downloads = 1;
        let server = Server::start(api(&f, lim).router(), WAIT_LIMIT).await;
        let bytes = object(5, LARGE);
        let id = put_large(&f, &bytes).await;
        let mut conn = server.connect_small().await;
        conn.send(&get_head(&object_path(id), "Range: bytes=10-\r\n"))
            .await;
        let head = conn.head().await;
        assert_eq!(head.status, 206);
        assert_eq!(
            head.header("content-range"),
            Some(format!("bytes 10-{}/{}", LARGE - 1, LARGE).as_str())
        );
        let more = conn.read_up_to(1000).await;
        let mut got = head.rest.clone();
        got.extend_from_slice(&more);
        assert_eq!(got[..], bytes[10..10 + got.len()]);
        drop(conn);
        // Once the server sees the connection gone, the slot is free.
        wait_until("the download slot is free", || async {
            let mut conn = server.connect().await;
            conn.send(&get_head(&object_path(id), "Range: bytes=0-9\r\n"))
                .await;
            conn.answer().await.0.status == 206
        })
        .await;
    }

    /// A client that reads the head and a little, then stops reading. It
    /// returns once the server has stopped handing bytes to the socket,
    /// whose buffers are full: from then on only the adapter's own watch
    /// of the object can end the answer.
    async fn stalled_download(server: &Server, http: &Api, id: ContentId) -> common::wire::Conn {
        let mut conn = server.connect_small().await;
        conn.send(&get_head(&object_path(id), "")).await;
        let head = conn.head().await;
        assert_eq!(head.status, 200);
        assert_eq!(head.content_length(), HUGE);
        conn.read_up_to(1000).await;
        let mut last = 0;
        let mut same = 0;
        wait_until("the server stops writing", || {
            let sent = http.bytes_sent();
            same = if sent == last && sent > 0 {
                same + 1
            } else {
                0
            };
            last = sent;
            let stalled = same >= 20;
            async move { stalled }
        })
        .await;
        assert!(http.bytes_sent() < HUGE as u64, "the whole object was sent");
        conn
    }

    #[sqlx::test(migrations = false)]
    async fn a_delisting_closes_a_stalled_download(pool: PgPool) {
        let f = fixture(pool).await;
        let http = api(&f, limits());
        let server = Server::start(http.router(), WAIT_LIMIT).await;
        let id = put_large(&f, &object(6, HUGE)).await;
        let mut conn = stalled_download(&server, &http, id).await;
        f.provider.delist(id).await.unwrap();
        // The connection closes while the client reads nothing.
        wait_until("the stream is reset", || async {
            http.streams_reset() == 1
        })
        .await;
        let received = 1000 + conn.read_to_close().await;
        assert!(received < HUGE, "the whole object arrived");
    }

    #[sqlx::test(migrations = false)]
    async fn an_expiry_closes_a_stalled_download(pool: PgPool) {
        let f = fixture(pool).await;
        let http = api(&f, limits());
        let server = Server::start(http.router(), WAIT_LIMIT).await;
        let id = put_large(&f, &object(7, HUGE)).await;
        let mut conn = stalled_download(&server, &http, id).await;
        f.clock.set(live_until(&f, id).await);
        wait_until("the stream is reset", || async {
            http.streams_reset() == 1
        })
        .await;
        let received = 1000 + conn.read_to_close().await;
        assert!(received < HUGE, "the whole object arrived");
        // And the object is not found any more.
        let mut conn = server.connect().await;
        conn.send(&get_head(&object_path(id), "")).await;
        assert_eq!(conn.answer().await.0.status, 404);
    }
}
