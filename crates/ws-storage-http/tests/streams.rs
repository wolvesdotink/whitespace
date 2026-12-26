//! Requests that stop, stall or outlive their object, each through tower
//! and through a real socket: a client that goes away mid upload, a slow
//! client, a range read cancelled mid stream, an object delisted or
//! expired while it is served, more concurrent uploads than allowed, an
//! upload larger than its grant, and a body that ends early.

#![cfg(unix)]

use crate::common;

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
        let router = api(&f, lim).router();
        // A server that gives every client time for its headers, so that
        // only the idle timeout of the body can end the upload.
        let server = Server::start(router.clone(), WAIT_LIMIT).await;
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
        // A client that never finishes its request headers, at a server
        // with a short header timeout.
        let server = Server::start(router, Duration::from_millis(100)).await;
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
}

/// Downloads whose client stops taking bytes, over a transport that tells
/// the test when the server's write is pending and when the server drops
/// the connection.
mod stalled_downloads {
    use super::*;
    use common::gate::{Gate, gated};
    use tokio::io::AsyncWriteExt;

    /// What the server may write before its writes are pending: the head
    /// and a part of the body.
    const BUDGET: usize = 64 << 10;

    /// Serves `http` on a gated connection, asks for `id`, and returns
    /// once a write of the server is pending: the server is blocked on the
    /// client, which takes no more bytes. With a short write deadline, the
    /// connection may already be gone when this returns.
    async fn stalled(http: &Api, id: ContentId) -> (tokio::io::DuplexStream, Gate) {
        let (mut client, io, gate) = gated(BUDGET);
        tokio::spawn(ws_storage_http::serve_connection(
            io,
            http.router(),
            WAIT_LIMIT,
        ));
        client
            .write_all(&get_head(&object_path(id), ""))
            .await
            .unwrap();
        gate.write_pending().await;
        (client, gate)
    }

    /// The connection is gone, and the server wrote nothing past its
    /// budget: the gate never opened.
    async fn closed_while_blocked(gate: &Gate) {
        gate.dropped().await;
        assert_eq!(gate.written(), BUDGET);
    }

    #[sqlx::test(migrations = false)]
    async fn a_delisting_closes_a_stalled_download(pool: PgPool) {
        let f = fixture(pool).await;
        let http = api(&f, limits());
        let id = put_large(&f, &object(6, 1 << 20)).await;
        let (_client, gate) = stalled(&http, id).await;
        // The write deadline is a minute: only the delisting can end it.
        assert!(!gate.is_dropped());
        f.provider.delist(id).await.unwrap();
        closed_while_blocked(&gate).await;
        assert_eq!(http.streams_reset(), 1);
    }

    #[sqlx::test(migrations = false)]
    async fn an_expiry_closes_a_stalled_download(pool: PgPool) {
        let f = fixture(pool).await;
        let http = api(&f, limits());
        let id = put_large(&f, &object(7, 1 << 20)).await;
        let (_client, gate) = stalled(&http, id).await;
        assert!(!gate.is_dropped());
        f.clock.set(live_until(&f, id).await);
        closed_while_blocked(&gate).await;
        assert_eq!(http.streams_reset(), 1);
        // And the object is not found any more.
        call(&http.router(), get(&object_path(id)))
            .await
            .expect(404, "not_found");
    }

    #[sqlx::test(migrations = false)]
    async fn a_client_that_takes_no_bytes_loses_its_download(pool: PgPool) {
        let f = fixture(pool).await;
        let mut lim = limits();
        lim.download_write_timeout = Duration::from_millis(100);
        lim.max_concurrent_downloads = 1;
        let http = api(&f, lim);
        let id = put_large(&f, &object(8, 1 << 20)).await;
        let (_client, gate) = stalled(&http, id).await;
        // The object stays live; only the write-idle deadline ends it.
        closed_while_blocked(&gate).await;
        assert_eq!(http.streams_reset(), 0);
        // Its slot is free again.
        let answer = call(&http.router(), get_range(id, "bytes=0-9")).await;
        assert_eq!(answer.status, StatusCode::PARTIAL_CONTENT);
    }

    /// What the server may write before its writes are pending, when it
    /// stalls on the last chunk: the head and a part of that chunk.
    const SMALL_BUDGET: usize = 1 << 10;

    /// A range the provider reads as one chunk, so its first chunk is its
    /// last.
    const ONE_CHUNK: usize = 16 << 10;

    /// Serves `http` on a gated connection and asks for the first
    /// [`ONE_CHUNK`] bytes of `id`. Returns once a write of the server is
    /// pending with the whole range in its hands: the server took the
    /// last chunk from the body, which it then drops, and holds most of
    /// it in its own buffer. With a short write deadline, the connection
    /// may already be gone when this returns.
    async fn stalled_on_the_last_chunk(
        http: &Api,
        id: ContentId,
    ) -> (tokio::io::DuplexStream, Gate) {
        let (mut client, io, gate) = gated(SMALL_BUDGET);
        tokio::spawn(ws_storage_http::serve_connection(
            io,
            http.router(),
            WAIT_LIMIT,
        ));
        let range = format!("Range: bytes=0-{}\r\n", ONE_CHUNK - 1);
        client
            .write_all(&get_head(&object_path(id), &range))
            .await
            .unwrap();
        gate.write_pending().await;
        assert_eq!(http.bytes_sent(), ONE_CHUNK as u64);
        (client, gate)
    }

    #[sqlx::test(migrations = false)]
    async fn a_delisting_closes_a_download_stalled_on_its_last_chunk(pool: PgPool) {
        let f = fixture(pool).await;
        let mut lim = limits();
        lim.max_concurrent_downloads = 1;
        // Only the delisting can end the stalled answer.
        lim.download_write_timeout = WAIT_LIMIT * 2;
        let http = api(&f, lim);
        let id = put_large(&f, &object(9, 1 << 20)).await;
        let other = f.put(&object(13, 100)).await;
        let (_client, gate) = stalled_on_the_last_chunk(&http, id).await;
        assert!(!gate.is_dropped());
        // The stalled answer still holds the one download slot.
        call(&http.router(), get_range(other, "bytes=0-9"))
            .await
            .expect(503, "unavailable");
        f.provider.delist(id).await.unwrap();
        gate.dropped().await;
        assert_eq!(gate.written(), SMALL_BUDGET);
        assert_eq!(http.streams_reset(), 1);
        // The slot is free again.
        let answer = call(&http.router(), get_range(other, "bytes=0-9")).await;
        assert_eq!(answer.status, StatusCode::PARTIAL_CONTENT);
    }

    #[sqlx::test(migrations = false)]
    async fn an_expiry_closes_a_download_stalled_on_its_last_chunk(pool: PgPool) {
        let f = fixture(pool).await;
        let http = api(&f, limits());
        let id = put_large(&f, &object(10, 1 << 20)).await;
        let (_client, gate) = stalled_on_the_last_chunk(&http, id).await;
        assert!(!gate.is_dropped());
        f.clock.set(live_until(&f, id).await);
        gate.dropped().await;
        assert_eq!(gate.written(), SMALL_BUDGET);
        assert_eq!(http.streams_reset(), 1);
    }

    #[sqlx::test(migrations = false)]
    async fn the_write_deadline_closes_a_download_stalled_on_its_last_chunk(pool: PgPool) {
        let f = fixture(pool).await;
        let mut lim = limits();
        lim.download_write_timeout = Duration::from_millis(100);
        lim.max_concurrent_downloads = 1;
        let http = api(&f, lim);
        let id = put_large(&f, &object(11, 1 << 20)).await;
        let (_client, gate) = stalled_on_the_last_chunk(&http, id).await;
        // The write-idle deadline closes it, and frees the slot.
        gate.dropped().await;
        assert_eq!(gate.written(), SMALL_BUDGET);
        assert_eq!(http.streams_reset(), 0);
        let answer = call(&http.router(), get_range(id, "bytes=0-9")).await;
        assert_eq!(answer.status, StatusCode::PARTIAL_CONTENT);
    }

    #[sqlx::test(migrations = false)]
    async fn a_download_frees_its_slot_once_the_transport_took_its_last_byte(pool: PgPool) {
        let f = fixture(pool).await;
        let mut lim = limits();
        lim.max_concurrent_downloads = 1;
        let http = api(&f, lim);
        let bytes = object(12, 1000);
        let id = f.put(&bytes).await;
        let (client, io, _gate) = gated(1 << 20);
        tokio::spawn(ws_storage_http::serve_connection(
            io,
            http.router(),
            WAIT_LIMIT,
        ));
        // Two downloads in a row on one connection: the second finds the
        // slot of the first free.
        let mut conn = common::wire::Conn::over(client);
        for _ in 0..2 {
            conn.send(&get_head(&object_path(id), "")).await;
            let (head, body) = conn.answer().await;
            assert_eq!(head.status, 200);
            assert_eq!(body, bytes);
        }
    }
}

/// A download whose last chunk is at least as large as the server's
/// buffer, so the server flushes that chunk before it drops the body.
mod large_last_chunk {
    use super::*;
    use common::wire::Conn;
    use std::pin::Pin;
    use std::sync::{Arc, Mutex};
    use std::task::{Context, Poll, Waker};
    use tokio::io::{AsyncRead, AsyncWrite, DuplexStream, ReadBuf};

    /// What the server's end and the test share.
    #[derive(Default)]
    struct Shared {
        /// Every byte the server wrote.
        written: Vec<u8>,
        /// Whether a flush found the whole first answer written.
        drained: bool,
        /// Whether flushes after that one may go on.
        released: bool,
        /// The flush that waits for the release.
        waiting: Option<Waker>,
    }

    /// The server's end. The first flush that finds the whole first
    /// answer written succeeds and tells the test. Every flush after it is
    /// pending until the test releases it. So between that flush and the
    /// release, the server cannot complete anything by a flush, and the
    /// test can end the object there.
    struct HeldAfterDrain {
        inner: DuplexStream,
        shared: Arc<Mutex<Shared>>,
        drained: tokio::sync::mpsc::UnboundedSender<()>,
    }

    /// Whether `written` holds a whole answer with a `Content-Length`.
    fn whole_answer(written: &[u8]) -> bool {
        let Some(end) = written.windows(4).position(|w| w == b"\r\n\r\n") else {
            return false;
        };
        let head = String::from_utf8_lossy(&written[..end]).to_ascii_lowercase();
        let len: usize = head
            .lines()
            .find_map(|line| line.strip_prefix("content-length:"))
            .map_or(0, |value| value.trim().parse().unwrap());
        written.len() >= end + 4 + len
    }

    impl AsyncRead for HeldAfterDrain {
        fn poll_read(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<std::io::Result<()>> {
            Pin::new(&mut self.inner).poll_read(cx, buf)
        }
    }

    impl AsyncWrite for HeldAfterDrain {
        fn poll_write(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<std::io::Result<usize>> {
            let written = Pin::new(&mut self.inner).poll_write(cx, buf);
            if let Poll::Ready(Ok(n)) = written {
                self.shared
                    .lock()
                    .unwrap()
                    .written
                    .extend_from_slice(&buf[..n]);
            }
            written
        }

        fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            {
                let mut shared = self.shared.lock().unwrap();
                if shared.drained && !shared.released {
                    shared.waiting = Some(cx.waker().clone());
                    return Poll::Pending;
                }
                if !shared.drained && whole_answer(&shared.written) {
                    shared.drained = true;
                    let _ = self.drained.send(());
                }
            }
            Pin::new(&mut self.inner).poll_flush(cx)
        }

        fn poll_shutdown(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
        ) -> Poll<std::io::Result<()>> {
            Pin::new(&mut self.inner).poll_shutdown(cx)
        }
    }

    /// The server takes the last chunk, larger than its buffer, flushes
    /// it, and only then drops the body. The object ends after that flush,
    /// while no further flush can complete anything: the download already
    /// completed with the flush that drained its last chunk, so the
    /// connection stays open and answers the next request.
    #[sqlx::test(migrations = false)]
    async fn a_large_last_chunk_completes_with_the_flush_that_drains_it(pool: PgPool) {
        let f = fixture(pool).await;
        let http = api(&f, limits());
        // One chunk of the provider, larger than the server's buffer.
        let len = ws_storage_http::MAX_CONNECTION_BUFFER + (36 << 10);
        assert!(len <= ws_storage::CHUNK_LEN);
        let bytes = object(16, len);
        let id = put_large(&f, &bytes).await;
        let other = f.put(&object(17, 100)).await;
        let (client, server) = tokio::io::duplex(4 << 20);
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (drained, mut on_drained) = tokio::sync::mpsc::unbounded_channel();
        let io = HeldAfterDrain {
            inner: server,
            shared: Arc::clone(&shared),
            drained,
        };
        tokio::spawn(ws_storage_http::serve_connection(
            io,
            http.router(),
            WAIT_LIMIT,
        ));
        let mut conn = Conn::over(client);
        conn.send(&get_head(&object_path(id), "")).await;
        tokio::time::timeout(WAIT_LIMIT, on_drained.recv())
            .await
            .expect("no flush drained the answer")
            .unwrap();
        // The object ends after the flush that drained the last chunk.
        f.provider.delist(id).await.unwrap();
        {
            let mut shared = shared.lock().unwrap();
            shared.released = true;
            if let Some(waker) = shared.waiting.take() {
                waker.wake();
            }
        }
        let (head, body) = conn.answer().await;
        assert_eq!(head.status, 200);
        assert!(body == bytes, "the body differs");
        assert!(
            conn.try_send(&get_head(&object_path(other), "")).await,
            "the connection closed"
        );
        let (head, _) = conn.answer().await;
        assert_eq!(head.status, 200);
        assert_eq!(http.streams_reset(), 0);
    }
}

/// Downloads whose storage is slow while their client keeps reading.
mod storage_stalls {
    use super::*;
    use common::gate::gated;
    use common::stall::{Stall, StallingBackend};
    use common::wire::Conn;
    use tokio::io::AsyncWriteExt;
    use ws_storage::{CHUNK_LEN, HubKeys, PgStateStore, Provider, ProviderOptions};
    use ws_storage_http::StorageHttp;

    #[sqlx::test(migrations = false)]
    async fn a_slow_storage_read_does_not_end_a_download_whose_client_reads(pool: PgPool) {
        let mut f = fixture(pool).await;
        let bytes = object(14, 3 * CHUNK_LEN);
        let id = put_large(&f, &bytes).await;
        let witness = put_large(&f, &object(15, 1 << 20)).await;
        // The same provider, over a backend that holds the read of the
        // second chunk.
        f.close_provider().await;
        let stall = Stall::at(CHUNK_LEN as u64);
        let provider = Provider::with_options(
            f.provider_id,
            StallingBackend {
                inner: f.backend.clone(),
                stall: stall.clone(),
            },
            PgStateStore::new(f.pool.clone()),
            HubKeys::new(f.hub.verifying_key().clone()),
            f.clock.clone(),
            ProviderOptions {
                uploads: UploadPolicy::new(),
                watch: WATCH,
                ..ProviderOptions::default()
            },
        )
        .unwrap();
        provider.recover().await.unwrap();
        let mut lim = limits();
        lim.download_write_timeout = Duration::from_millis(100);
        let http = StorageHttp::new(provider, config(lim)).unwrap();

        // A client that reads the whole answer as it comes.
        let (client, io, gate) = gated(64 << 20);
        tokio::spawn(ws_storage_http::serve_connection(
            io,
            http.router(),
            WAIT_LIMIT,
        ));
        let mut conn = Conn::over(client);
        conn.send(&get_head(&object_path(id), "")).await;
        let reading = tokio::spawn(async move {
            let answer = conn.answer().await;
            (conn, answer)
        });
        stall.reached().await;

        // The witness: a download that starts after the read was held and
        // whose client takes no bytes. Its write deadline closes it, so by
        // then the read has been held longer than the deadline.
        let (mut stuck, stuck_io, stuck_gate) = gated(64 << 10);
        tokio::spawn(ws_storage_http::serve_connection(
            stuck_io,
            http.router(),
            WAIT_LIMIT,
        ));
        stuck
            .write_all(&get_head(&object_path(witness), ""))
            .await
            .unwrap();
        stuck_gate.write_pending().await;
        stuck_gate.dropped().await;

        // The reading client still gets every byte.
        stall.release();
        let (_conn, (head, body)) = join(reading).await;
        assert_eq!(head.status, 200);
        assert_eq!(body.len(), bytes.len());
        assert!(body == bytes, "the body differs");
        // The connection stays open for the next request.
        assert!(!gate.is_dropped());
    }
}

/// The limits of section 10 that bound what unauthenticated clients and
/// lease batches can hold.
mod limits {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;

    #[sqlx::test(migrations = false)]
    async fn a_connection_over_the_cap_is_unavailable(pool: PgPool) {
        let f = fixture(pool).await;
        let mut lim = limits();
        lim.max_connections = 1;
        let server = Server::start_with(api(&f, lim).router(), lim).await;
        // The first connection holds the one place, sending nothing yet.
        let mut first = server.connect().await;
        let mut second = server.connect().await;
        second.send(&get_head("/provider", "")).await;
        let (head, body) = second.answer().await;
        assert_eq!((head.status, code_of(&body).as_str()), (503, "unavailable"));
        assert_eq!(head.header("retry-after"), Some("5"));
        assert_eq!(head.header("connection"), Some("close"));
        assert_eq!(head.header("access-control-allow-origin"), Some("*"));
        assert_eq!(second.read_to_close().await, 0);
        // The first connection is served.
        first.send(&get_head("/provider", "")).await;
        assert_eq!(first.answer().await.0.status, 200);
    }

    fn lease_request(body: Body) -> Request<Body> {
        Request::post("/v1/leases")
            .header(
                header::CONTENT_TYPE,
                "application/vnd.whitespace.lease-batch",
            )
            .body(body)
            .unwrap()
    }

    #[sqlx::test(migrations = false)]
    async fn a_lease_batch_over_the_cap_is_unavailable(pool: PgPool) {
        let f = fixture(pool).await;
        let mut lim = limits();
        lim.max_concurrent_lease_batches = 1;
        let router = api(&f, lim).router();
        let (sender, first_poll, body) = watched_body();
        let running = tokio::spawn({
            let router = router.clone();
            async move { call(&router, lease_request(body)).await }
        });
        // The first batch is being read, and holds the one place.
        tokio::time::timeout(WAIT_LIMIT, first_poll)
            .await
            .unwrap()
            .unwrap();
        let answer = call(&router, lease_request(Body::from(vec![1u8, 0, 0]))).await;
        answer.expect(503, "unavailable");
        assert_eq!(answer.header(header::RETRY_AFTER), Some("5"));
        // Once the first batch ends, the next one is taken.
        drop(sender);
        join(running).await.expect(400, "malformed");
        call(&router, lease_request(Body::from(vec![1u8, 0, 0])))
            .await
            .expect(400, "malformed");
    }

    #[sqlx::test(migrations = false)]
    async fn a_lease_body_that_takes_too_long_in_all_times_out(pool: PgPool) {
        let f = fixture(pool).await;
        let mut lim = limits();
        // The idle timeout is past the time the test waits for an answer:
        // only the total deadline can end the request.
        lim.upload_idle_timeout = WAIT_LIMIT * 2;
        lim.lease_body_timeout = Duration::from_millis(100);
        let router = api(&f, lim).router();
        let (sender, body) = channel_body();
        sender.send(Ok(vec![1u8].into())).unwrap();
        let answer = call(&router, lease_request(body)).await;
        answer.expect(408, "request_timeout");
        drop(sender);
    }
}
