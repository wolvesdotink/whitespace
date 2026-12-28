//! Section 5.8: an upload that goes on in further requests, and who may
//! write to it.

#![cfg(unix)]

use crate::common;

use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use common::stall::{Stall, stalling_provider};
use common::wire::Server;
use common::*;
use sqlx::PgPool;
use ws_protocol::ContentId;
use ws_protocol::http::{GRANT_HEADER, UPLOAD_OFFSET_HEADER};
use ws_storage_http::StorageHttp;

/// A part at `offset` that declares `len` bytes and sends `body`.
fn part_with_body(grant: &[u8], offset: usize, len: usize, body: Body) -> Request<Body> {
    let mut request = upload_with_body(grant, len, body);
    let headers = request.headers_mut();
    headers.insert(UPLOAD_OFFSET_HEADER, offset.into());
    request
}

fn part(grant: &[u8], offset: usize, bytes: &[u8]) -> Request<Body> {
    part_with_body(grant, offset, bytes.len(), Body::from(bytes.to_vec()))
}

/// A `HEAD` or `DELETE` of the upload under `grant`.
fn on_upload(method: Method, grant: &[u8]) -> Request<Body> {
    let mut request = request(method, "/v1/uploads");
    let grant = grant_header(grant).parse().unwrap();
    request.headers_mut().insert(GRANT_HEADER, grant);
    request
}

fn offset(answer: &Answer) -> Option<usize> {
    Some(answer.header(UPLOAD_OFFSET_HEADER)?.parse().unwrap())
}

/// A body that sends `bytes` and then loses its connection.
fn cut_after(bytes: &[u8]) -> Body {
    let (sender, body) = channel_body();
    let cut = std::io::Error::other("the connection closed");
    sender.send(Ok(bytes.to_vec().into())).unwrap();
    sender.send(Err(cut)).unwrap();
    body
}

async fn reached(router: &Router, grant: &[u8]) -> usize {
    let answer = call(router, on_upload(Method::HEAD, grant)).await;
    assert_eq!(answer.status, StatusCode::NO_CONTENT, "{answer:?}");
    // An answer that a cache kept would name an old offset.
    assert_eq!(answer.header(header::CACHE_CONTROL), Some("no-store"));
    offset(&answer).unwrap()
}

/// Sends `bytes` at `at`, which the provider keeps for the next part.
async fn keep(router: &Router, grant: &[u8], at: usize, bytes: &[u8]) {
    let answer = call(router, part(grant, at, bytes)).await;
    assert_eq!(answer.status, StatusCode::ACCEPTED, "{answer:?}");
    assert_eq!(offset(&answer), Some(at + bytes.len()));
}

/// Sends the rest of `bytes` from `at`, which stores the object.
async fn complete(router: &Router, grant: &[u8], at: usize, bytes: &[u8]) {
    let answer = call(router, part(grant, at, &bytes[at..])).await;
    assert_eq!(answer.status, StatusCode::NO_CONTENT, "{answer:?}");
    let stored = call(router, get(&object_path(ContentId::of(bytes)))).await;
    assert_eq!(stored.body, bytes);
}

#[sqlx::test(migrations = false)]
async fn an_upload_goes_on_after_the_line_was_cut(pool: PgPool) {
    let f = fixture(pool).await;
    let router = api(&f, limits()).router();
    let server = Server::start(router.clone(), WAIT_LIMIT).await;
    let bytes = object(1, 1000);
    let grant = f.grant(&bytes);
    keep(&router, &grant, 0, &bytes[..300]).await;

    let mut conn = server.connect().await;
    let head = format!(
        "POST /v1/uploads HTTP/1.1\r\nHost: provider\r\n{GRANT_HEADER}: {}\r\n\
         {UPLOAD_OFFSET_HEADER}: 300\r\nContent-Length: 700\r\n\r\n",
        grant_header(&grant)
    );
    conn.send(head.as_bytes()).await;
    conn.send(&bytes[300..500]).await;
    conn.finish_sending().await;
    // The server read all that came before it saw the end.
    let answer = conn.head().await;
    assert_eq!(answer.status, 422);
    assert_eq!(answer.header(UPLOAD_OFFSET_HEADER), Some("500"));

    assert_eq!(reached(&router, &grant).await, 500);
    complete(&router, &grant, 500, &bytes).await;
}

#[sqlx::test(migrations = false)]
async fn a_cut_behind_the_last_byte_still_stores_the_object(pool: PgPool) {
    let f = fixture(pool).await;
    let router = api(&f, limits()).router();
    let bytes = object(8, 1000);
    let grant = f.grant(&bytes);
    let answer = call(&router, part_with_body(&grant, 0, 1000, cut_after(&bytes))).await;
    assert_eq!(answer.status, StatusCode::NO_CONTENT, "{answer:?}");
}

/// An upload of 1000 bytes that is in the middle of the write of its bytes
/// 400 to 600, with wrong bytes behind them that its client sent already.
struct InAWrite {
    router: Router,
    stall: Stall,
    bytes: Vec<u8>,
    grant: Vec<u8>,
    sending: tokio::task::JoinHandle<Answer>,
    _client: tokio::sync::mpsc::UnboundedSender<Result<bytes::Bytes, std::io::Error>>,
}

async fn in_a_write(f: &mut Fixture) -> InAWrite {
    let bytes = object(2, 1000);
    let grant = f.grant(&bytes);
    let stall = Stall::write_at(400);
    let provider = stalling_provider(f, &stall).await;
    let router = StorageHttp::new(provider, config(limits()))
        .unwrap()
        .router();
    let (client, body) = channel_body();
    for piece in [&bytes[..400], &bytes[400..600], &[0; 100]] {
        client.send(Ok(piece.to_vec().into())).unwrap();
    }
    let request = part_with_body(&grant, 0, 1000, body);
    let sending = tokio::spawn({
        let router = router.clone();
        async move { call(&router, request).await }
    });
    stall.reached().await;
    InAWrite {
        router,
        stall,
        bytes,
        grant,
        sending,
        _client: client,
    }
}

#[sqlx::test(migrations = false)]
async fn a_request_ends_the_one_before_it(pool: PgPool) {
    let mut f = fixture(pool).await;
    let old = in_a_write(&mut f).await;
    // The next request waits until that write ended, whole.
    let mut next = std::pin::pin!(reached(&old.router, &old.grant));
    assert!(futures_util::poll!(&mut next).is_pending());
    old.stall.release();
    assert_eq!(next.await, 600);
    join(old.sending).await.expect(409, "grant_in_use");
    complete(&old.router, &old.grant, 600, &old.bytes).await;
}

#[sqlx::test(migrations = false)]
async fn a_client_that_goes_away_in_a_write_can_go_on(pool: PgPool) {
    let mut f = fixture(pool).await;
    let old = in_a_write(&mut f).await;
    old.sending.abort();
    assert!(old.sending.await.unwrap_err().is_cancelled());
    let mut next = std::pin::pin!(reached(&old.router, &old.grant));
    assert!(futures_util::poll!(&mut next).is_pending());
    old.stall.release();
    assert_eq!(next.await, 600);
    complete(&old.router, &old.grant, 600, &old.bytes).await;
}

#[sqlx::test(migrations = false)]
async fn a_refused_part_changes_nothing(pool: PgPool) {
    let f = fixture(pool).await;
    let router = api(&f, limits()).router();
    let bytes = object(3, 1000);
    let grant = f.grant(&bytes);
    keep(&router, &grant, 0, &bytes[..300]).await;
    let longer_than_it_says = Body::from(vec![0; 200]);
    for (request, status, code) in [
        (part(&grant, 0, &bytes), 409, "offset_mismatch"),
        (part(&grant, 299, &[0; 100]), 409, "offset_mismatch"),
        (part(&grant, 301, &[0; 100]), 409, "offset_mismatch"),
        (part(&grant, 300, &[0; 701]), 422, "size_mismatch"),
        (
            part_with_body(&grant, 300, 100, longer_than_it_says),
            422,
            "size_mismatch",
        ),
    ] {
        let answer = call(&router, request).await;
        answer.expect(status, code);
        assert_eq!(offset(&answer), Some(300));
        assert_eq!(answer.header(header::CONNECTION), Some("close"));
    }
    let mut signed = part(&grant, 300, &[0; 100]);
    let headers = signed.headers_mut();
    headers.insert(UPLOAD_OFFSET_HEADER, "+300".parse().unwrap());
    call(&router, signed).await.expect(400, "malformed");
    // The hash finds any byte of the refused ones.
    complete(&router, &grant, 300, &bytes).await;
}

#[sqlx::test(migrations = false)]
async fn a_repeated_last_part_begins_no_upload(pool: PgPool) {
    let f = fixture(pool).await;
    let router = api(&f, limits()).router();
    for (seed, at) in [(4, 300), (5, 0)] {
        let bytes = object(seed, 1000);
        let grant = f.grant(&bytes);
        if at > 0 {
            keep(&router, &grant, 0, &bytes[..at]).await;
        }
        complete(&router, &grant, at, &bytes).await;
        let answer = call(&router, part(&grant, at, &bytes[at..])).await;
        if at > 0 {
            answer.expect(409, "offset_mismatch");
            assert_eq!(offset(&answer), Some(0));
        } else {
            answer.expect(409, "grant_in_use");
        }
        assert_eq!(reached(&router, &grant).await, 0);
        // Nothing waits, and nothing more counts against the account.
        let reserved = "SELECT count(*) FROM storage.grant_records WHERE state = 'reserved'";
        assert_eq!(f.sql_count(reserved).await, 0);
        assert_eq!(f.files().staging, Vec::<String>::new());
    }
}

#[sqlx::test(migrations = false)]
async fn an_upload_without_a_byte_or_given_up_leaves_nothing(pool: PgPool) {
    let f = fixture(pool).await;
    let router = api(&f, limits()).router();
    let bytes = object(6, 1000);
    let grant = f.grant(&bytes);
    let answer = call(&router, part_with_body(&grant, 0, 1000, cut_after(&[]))).await;
    answer.expect(422, "size_mismatch");
    assert_eq!(offset(&answer), None);
    assert_eq!(f.record_state(&grant).await, None);
    keep(&router, &grant, 0, &bytes[..300]).await;
    // The second time there is none.
    for _ in 0..2 {
        let answer = call(&router, on_upload(Method::DELETE, &grant)).await;
        assert_eq!(answer.status, StatusCode::NO_CONTENT, "{answer:?}");
        assert_eq!(f.record_state(&grant).await, None);
        assert_eq!(f.files().staging, Vec::<String>::new());
    }
    complete(&router, &grant, 0, &bytes).await;
}

#[sqlx::test(migrations = false)]
async fn an_upload_waits_only_so_long(pool: PgPool) {
    let f = fixture(pool).await;
    let mut lim = limits();
    lim.upload_wait = Duration::from_millis(50);
    lim.upload_gap = Duration::ZERO;
    let router = api(&f, lim).router();
    let bytes = object(7, 1000);
    let grant = f.grant(&bytes);
    keep(&router, &grant, 0, &bytes[..300]).await;
    wait_for_record(&f, &grant, None).await;
    let answer = call(&router, part(&grant, 300, &bytes[300..])).await;
    answer.expect(409, "offset_mismatch");
    assert_eq!(offset(&answer), Some(0));
}

#[sqlx::test(migrations = false)]
async fn a_request_without_a_byte_makes_no_wait_longer(pool: PgPool) {
    let f = fixture(pool).await;
    let mut lim = limits();
    lim.upload_wait = Duration::from_millis(100);
    lim.upload_gap = Duration::ZERO;
    let router = api(&f, lim).router();
    let bytes = object(24, 1000);
    let grant = f.grant(&bytes);
    keep(&router, &grant, 0, &bytes[..300]).await;
    wait_until("the upload is gone", || async {
        call(&router, part(&grant, 299, &[0; 100])).await;
        reached(&router, &grant).await == 0
    })
    .await;
}

#[sqlx::test(migrations = false)]
async fn no_upload_waits_past_its_deadline(pool: PgPool) {
    let f = fixture(pool).await;
    let router = api(&f, limits()).router();
    // One that has a second left goes by itself.
    let bytes = object(25, 1000);
    let mut spec = GrantSpec::new(&f, &bytes);
    spec.fields.issued_at = t(f.now().as_secs() - 1000);
    spec.fields.expires_at = t(f.now().as_secs() - 299);
    let grant = f.grant_with(spec);
    keep(&router, &grant, 0, &bytes[..300]).await;
    wait_for_record(&f, &grant, None).await;

    // The next request ends the others.
    let objects = [26, 27].map(|seed| object(seed, 1000));
    let grants = objects.each_ref().map(|bytes| f.grant(bytes));
    let deadline = f.now().as_secs() + GRANT_LIFETIME + 300;
    for (grant, bytes) in grants.iter().zip(&objects) {
        keep(&router, grant, 0, &bytes[..300]).await;
    }
    f.clock.set(t(deadline));
    assert_eq!(reached(&router, &grants[0]).await, 0);
    let answer = call(&router, part(&grants[1], 299, &[0; 100])).await;
    answer.expect(403, "expired");
    assert_eq!(offset(&answer), None);
    for grant in &grants {
        assert_eq!(f.record_state(grant).await, None);
    }
    assert_eq!(f.files().staging, Vec::<String>::new());
}

#[sqlx::test(migrations = false)]
async fn an_upload_between_two_parts_makes_place_for_no_other(pool: PgPool) {
    let f = fixture(pool).await;
    let mut lim = limits();
    lim.max_concurrent_uploads = 2;
    lim.max_waiting_uploads = 1;
    lim.max_waiting_uploads_per_account = 1;
    let router = api(&f, lim).router();
    let objects = [20, 21, 22, 23].map(|seed| object(seed, 1000));
    let grants = objects.each_ref().map(|bytes| f.grant(bytes));
    for at in 0..3 {
        keep(&router, &grants[at], 0, &objects[at][..300]).await;
    }
    // As many as may send and wait at once: a new one is refused.
    call(&router, part(&grants[3], 0, &objects[3]))
        .await
        .expect(503, "unavailable");
    for at in 0..3 {
        complete(&router, &grants[at], 300, &objects[at]).await;
    }
    complete(&router, &grants[3], 0, &objects[3]).await;
}

#[sqlx::test(migrations = false)]
async fn the_longest_waiting_upload_goes_first(pool: PgPool) {
    let f = fixture(pool).await;
    let mut lim = limits();
    lim.max_waiting_uploads_per_account = 2;
    lim.max_waiting_uploads = 3;
    lim.upload_gap = Duration::ZERO;
    let router = api(&f, lim).router();
    let mut grants = Vec::new();
    // The third is one too many for its account, the fifth for all.
    for (account, gone) in [(1, None), (1, None), (1, Some(0)), (2, None), (3, Some(1))] {
        let bytes = object(10 + grants.len() as u8, 1000);
        let grant = f.grant_with(GrantSpec::new(&f, &bytes).account([account; 16]));
        keep(&router, &grant, 0, &bytes[..300]).await;
        grants.push(grant);
        if let Some(gone) = gone {
            wait_for_record(&f, &grants[gone], None).await;
        }
    }
    for grant in &grants[2..] {
        assert_eq!(reached(&router, grant).await, 300);
    }
}
