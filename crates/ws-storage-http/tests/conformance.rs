//! Wire-level conformance through a real socket: `HEAD` answers with the
//! headers of the `GET`, `If-Range`, repeated header fields, entity-tag
//! lists read as bytes, the order of the lease checks for both framings,
//! how the server reads framing headers and `Expect: 100-continue`, and
//! the answers to requests it rejects before dispatch.

#![cfg(unix)]

use crate::common;

use common::wire::{Head, Server, code_of, get_head};
use common::*;
use sqlx::PgPool;
use ws_protocol::ContentId;

/// The headers of an answer without `Date`, sorted, names in lowercase.
fn headers_without_date(head: &Head) -> Vec<(String, String)> {
    let mut headers: Vec<(String, String)> = head
        .headers
        .iter()
        .map(|(name, value)| (name.to_ascii_lowercase(), value.clone()))
        .filter(|(name, _)| name != "date")
        .collect();
    headers.sort();
    headers
}

/// Sends a `GET` and a `HEAD` of `path` with `extra` header lines, and
/// checks that both have the same status and headers, and that only the
/// `GET` has a body, of the length both name. Returns the `GET`'s head
/// and body.
async fn head_matches_get(server: &Server, path: &str, extra: &str) -> (Head, Vec<u8>) {
    let mut conn = server.connect().await;
    conn.send(&get_head(path, extra)).await;
    let (get, body) = conn.answer().await;
    let mut conn = server.connect().await;
    conn.send(format!("HEAD {path} HTTP/1.1\r\nHost: provider\r\n{extra}\r\n").as_bytes())
        .await;
    let head = conn.head().await;
    assert_eq!(head.status, get.status, "{path}");
    assert_eq!(
        headers_without_date(&head),
        headers_without_date(&get),
        "{path}"
    );
    assert!(head.rest.is_empty(), "a HEAD answer with a body");
    assert_eq!(get.content_length(), body.len());
    assert!(!body.is_empty());
    (get, body)
}

#[sqlx::test(migrations = false)]
async fn head_errors_carry_the_headers_of_the_get(pool: PgPool) {
    let mut f = fixture(pool).await;
    let id = f.put(&object(1, 100)).await;
    let server = Server::start(api(&f, limits()).router(), WAIT_LIMIT).await;

    let (get, body) = head_matches_get(&server, &object_path(id), "").await;
    assert_eq!((get.status, body), (200, object(1, 100)));

    let absent = object_path(ContentId::of(b"never stored"));
    let (get, body) = head_matches_get(&server, &absent, "").await;
    assert_eq!((get.status, code_of(&body).as_str()), (404, "not_found"));

    let (get, body) = head_matches_get(&server, &object_path(id), "If-Match: \"other\"\r\n").await;
    assert_eq!(
        (get.status, code_of(&body).as_str()),
        (412, "precondition_failed")
    );

    // Before restart recovery.
    drop(server);
    f.restart().await;
    let server = Server::start(api(&f, limits()).router(), WAIT_LIMIT).await;
    let (get, body) = head_matches_get(&server, &object_path(id), "").await;
    assert_eq!((get.status, code_of(&body).as_str()), (503, "unavailable"));
    assert_eq!(get.header("retry-after"), Some("5"));
}

/// Sends a GET of `path` with `extra` header lines and reads the answer.
async fn get_over(server: &Server, path: &str, extra: &str) -> (Head, Vec<u8>) {
    let mut conn = server.connect().await;
    conn.send(&get_head(path, extra)).await;
    conn.answer().await
}

#[sqlx::test(migrations = false)]
async fn if_range_that_does_not_hold_sends_the_whole_object(pool: PgPool) {
    let f = fixture(pool).await;
    let bytes = object(2, 1000);
    let id = f.put(&bytes).await;
    let server = Server::start(api(&f, limits()).router(), WAIT_LIMIT).await;
    let path = object_path(id);
    let etag = format!("\"{}\"", id.to_text());
    // RFC 9110 section 13.1.5: only the strong entity tag of the object
    // holds. Objects have no modification date, so a date never does.
    for (if_range, partial) in [
        (etag.clone(), true),
        ("\"other\"".to_owned(), false),
        (format!("W/{etag}"), false),
        ("Sat, 01 Jan 2050 00:00:00 GMT".to_owned(), false),
    ] {
        let (head, body) = get_over(
            &server,
            &path,
            &format!("Range: bytes=0-1\r\nIf-Range: {if_range}\r\n"),
        )
        .await;
        if partial {
            assert_eq!(head.status, 206, "{if_range}");
            assert_eq!(head.header("content-range"), Some("bytes 0-1/1000"));
            assert_eq!(body, bytes[..2]);
        } else {
            assert_eq!(head.status, 200, "{if_range}");
            assert_eq!(head.header("content-range"), None, "{if_range}");
            assert_eq!(body, bytes, "{if_range}");
        }
    }
    // A range that covers the whole object is honoured as a range.
    let (head, body) = get_over(&server, &path, "Range: bytes=0-\r\n").await;
    assert_eq!(head.status, 206);
    assert_eq!(head.header("content-range"), Some("bytes 0-999/1000"));
    assert_eq!(body, bytes);
}

#[sqlx::test(migrations = false)]
async fn repeated_field_lines_count_as_one_list(pool: PgPool) {
    let f = fixture(pool).await;
    let bytes = object(3, 1000);
    let id = f.put(&bytes).await;
    let server = Server::start(api(&f, limits()).router(), WAIT_LIMIT).await;
    let path = object_path(id);
    let etag = format!("\"{}\"", id.to_text());

    // The tag in the second If-None-Match line matches.
    let (head, _) = get_over(
        &server,
        &path,
        &format!("If-None-Match: \"other\"\r\nIf-None-Match: {etag}\r\n"),
    )
    .await;
    assert_eq!(head.status, 304);
    // The tag in the second If-Match line matches.
    let (head, body) = get_over(
        &server,
        &path,
        &format!("If-Match: \"other\"\r\nIf-Match: {etag}\r\n"),
    )
    .await;
    assert_eq!(head.status, 200);
    assert_eq!(body, bytes);
    // Neither line matches.
    let (head, body) = get_over(
        &server,
        &path,
        "If-Match: \"other\"\r\nIf-Match: \"more\"\r\n",
    )
    .await;
    assert_eq!(
        (head.status, code_of(&body).as_str()),
        (412, "precondition_failed")
    );
    // Two Range lines are two ranges: the whole object (section 8.2).
    let (head, body) = get_over(&server, &path, "Range: bytes=0-1\r\nRange: bytes=5-6\r\n").await;
    assert_eq!(head.status, 200);
    assert_eq!(head.header("content-range"), None);
    assert_eq!(body, bytes);
    // Also when both name the same range.
    let (head, _) = get_over(&server, &path, "Range: bytes=0-1\r\nRange: bytes=0-1\r\n").await;
    assert_eq!(head.status, 200);
}

/// Sends a GET of `path` whose head ends with the raw `extra` header
/// bytes, and reads the answer.
async fn get_raw(server: &Server, path: &str, extra: &[u8]) -> (Head, Vec<u8>) {
    let mut request = format!("GET {path} HTTP/1.1\r\nHost: provider\r\n").into_bytes();
    request.extend_from_slice(extra);
    request.extend_from_slice(b"\r\n");
    let mut conn = server.connect().await;
    conn.send(&request).await;
    conn.answer().await
}

#[sqlx::test(migrations = false)]
async fn entity_tag_lists_are_read_as_bytes(pool: PgPool) {
    let f = fixture(pool).await;
    let bytes = object(4, 1000);
    let id = f.put(&bytes).await;
    let server = Server::start(api(&f, limits()).router(), WAIT_LIMIT).await;
    let path = object_path(id);
    let etag = id.to_text();
    let line = |field: &str, list: &[u8]| {
        let mut out = format!("{field}: ").into_bytes();
        out.extend_from_slice(list);
        out.extend_from_slice(b"\r\n");
        out
    };
    // An opaque tag with obs-text, a comma, then the object's tag.
    let obs_text = [&b"\"\xff\", \""[..], etag.as_bytes(), b"\""].concat();
    let (head, _) = get_raw(&server, &path, &line("If-None-Match", &obs_text)).await;
    assert_eq!(head.status, 304);
    let (head, body) = get_raw(&server, &path, &line("If-Match", &obs_text)).await;
    assert_eq!((head.status, body), (200, bytes.clone()));
    // A quoted comma and empty list members.
    let commas = format!(", \"a,b\" ,, \"{etag}\",");
    let (head, _) = get_raw(&server, &path, &line("If-None-Match", commas.as_bytes())).await;
    assert_eq!(head.status, 304);
    let (head, _) = get_raw(&server, &path, &line("If-Match", commas.as_bytes())).await;
    assert_eq!(head.status, 200);
    // `W/` in uppercase is a weak tag, which If-None-Match compares
    // weakly and If-Match never matches. In lowercase it is no tag.
    let weak = format!("W/\"{etag}\"");
    let (head, _) = get_raw(&server, &path, &line("If-None-Match", weak.as_bytes())).await;
    assert_eq!(head.status, 304);
    let (head, body) = get_raw(&server, &path, &line("If-Match", weak.as_bytes())).await;
    assert_eq!(
        (head.status, code_of(&body).as_str()),
        (412, "precondition_failed")
    );
    let lower = format!("w/\"{etag}\"");
    let (head, _) = get_raw(&server, &path, &line("If-None-Match", lower.as_bytes())).await;
    assert_eq!(head.status, 200);
    // `*` counts only as the whole field value.
    let (head, _) = get_raw(&server, &path, &line("If-None-Match", b"*")).await;
    assert_eq!(head.status, 304);
    let (head, body) = get_raw(&server, &path, &line("If-Match", b"*, \"other\"")).await;
    assert_eq!(
        (head.status, code_of(&body).as_str()),
        (412, "precondition_failed")
    );
}

/// The largest lease batch body, section 6.1.
const LEASE_CAP: usize = 8_659_044;

#[sqlx::test(migrations = false)]
async fn an_oversized_lease_body_is_too_large_whatever_its_framing(pool: PgPool) {
    let f = fixture(pool).await;
    let server = Server::start(api(&f, limits()).router(), WAIT_LIMIT).await;
    let head = |framing: &str| {
        format!(
            "POST /v1/leases HTTP/1.1\r\nHost: provider\r\nContent-Type: text/plain\r\n{framing}\r\n"
        )
    };

    // With Content-Length: refused before the body is read.
    let mut conn = server.connect().await;
    conn.send(head(&format!("Content-Length: {}\r\n", LEASE_CAP + 1)).as_bytes())
        .await;
    let (answer, body) = conn.answer().await;
    assert_eq!((answer.status, code_of(&body).as_str()), (413, "too_large"));

    // Chunked: refused once the body passes the cap while it is read. The
    // client sends one byte more than the cap and then waits.
    let mut conn = server.connect().await;
    conn.send(head("Transfer-Encoding: chunked\r\n").as_bytes())
        .await;
    conn.send(format!("{:x}\r\n", LEASE_CAP + 1).as_bytes())
        .await;
    // A server that answers early may close before it took every byte.
    let _ = conn.try_send(&vec![0u8; LEASE_CAP + 1]).await;
    let (answer, body) = conn.answer().await;
    assert_eq!((answer.status, code_of(&body).as_str()), (413, "too_large"));

    // Within the cap, the media type is checked after the body was read,
    // in both framings.
    for framing in ["Content-Length: 3\r\n", "Transfer-Encoding: chunked\r\n"] {
        let mut conn = server.connect().await;
        conn.send(head(framing).as_bytes()).await;
        if framing.starts_with("Content-Length") {
            conn.send(&[1, 0, 0]).await;
        } else {
            conn.send(b"3\r\n\x01\x00\x00\r\n0\r\n\r\n").await;
        }
        let (answer, body) = conn.answer().await;
        assert_eq!(
            (answer.status, code_of(&body).as_str()),
            (415, "unsupported_media_type"),
            "{framing}"
        );
    }
}

/// The head of an upload request under `grant` with the given framing
/// lines, in place of the one `Content-Length` line.
fn upload_head_with(grant: &[u8], framing: &str) -> Vec<u8> {
    format!(
        "POST /v1/uploads HTTP/1.1\r\nHost: provider\r\n{}: {}\r\n\
         Content-Type: application/octet-stream\r\n{framing}\r\n",
        ws_protocol::http::GRANT_HEADER,
        grant_header(grant)
    )
    .into_bytes()
}

#[sqlx::test(migrations = false)]
async fn framing_headers_of_an_upload(pool: PgPool) {
    let f = fixture(pool).await;
    let server = Server::start(api(&f, limits()).router(), WAIT_LIMIT).await;

    // Transfer-Encoding with Content-Length: the server reads the body as
    // chunked and drops the length (RFC 9112 section 6.3), so the upload
    // has no Content-Length and gets 411 (section 5.2).
    let bytes = object(1, 1000);
    let grant = f.grant(&bytes);
    let mut conn = server.connect().await;
    conn.send(&upload_head_with(
        &grant,
        "Transfer-Encoding: chunked\r\nContent-Length: 1000\r\n",
    ))
    .await;
    let (head, body) = conn.answer().await;
    assert_eq!(
        (head.status, code_of(&body).as_str()),
        (411, "length_required")
    );
    assert_eq!(head.header("connection"), Some("close"));
    assert_eq!(f.record_state(&grant).await, None);

    // Two Content-Length lines with the same value are one length.
    let mut conn = server.connect().await;
    conn.send(&upload_head_with(
        &grant,
        "Content-Length: 1000\r\nContent-Length: 1000\r\n",
    ))
    .await;
    conn.send(&bytes).await;
    assert_eq!(conn.answer().await.0.status, 204);

    // Conflicting values, in two lines or in one, are refused by the HTTP
    // server before the router sees the request: 400 without a problem
    // body, and the connection closes. No grant is reserved.
    let other = object(2, 1000);
    let other_grant = f.grant(&other);
    for framing in [
        "Content-Length: 1000\r\nContent-Length: 999\r\n",
        "Content-Length: 1000, 999\r\n",
        "Content-Length: 1000, 1000\r\n",
    ] {
        let mut conn = server.connect().await;
        conn.send(&upload_head_with(&other_grant, framing)).await;
        let (head, body) = conn.answer().await;
        assert_eq!(head.status, 400, "{framing}");
        assert!(body.is_empty(), "{framing}");
        assert_eq!(head.header("connection"), Some("close"), "{framing}");
        assert_eq!(conn.read_to_close().await, 0, "{framing}");
    }
    assert_eq!(f.record_state(&other_grant).await, None);
}

#[sqlx::test(migrations = false)]
async fn expect_100_continue_on_an_upload(pool: PgPool) {
    let f = fixture(pool).await;
    let server = Server::start(api(&f, limits()).router(), WAIT_LIMIT).await;
    let expect = |len: usize| format!("Content-Length: {len}\r\nExpect: 100-continue\r\n");

    // A refusal before the body comes as the final answer, without
    // 100 Continue (section 5.3, step 5).
    let bytes = object(1, 1000);
    let grant = f.grant(&bytes);
    let mut conn = server.connect().await;
    conn.send(&upload_head_with(&grant, &expect(999))).await;
    let (head, body) = conn.answer().await;
    assert_eq!(
        (head.status, code_of(&body).as_str()),
        (422, "size_mismatch")
    );

    // An upload that passes the checks gets 100 Continue, then its answer.
    let mut conn = server.connect().await;
    conn.send(&upload_head_with(&grant, &expect(1000))).await;
    let interim = conn.head().await;
    assert_eq!(interim.status, 100);
    assert!(interim.rest.is_empty());
    conn.send(&bytes).await;
    assert_eq!(conn.answer().await.0.status, 204);

    // A client that gets 100 Continue and sends nothing is stopped at the
    // grant's completion deadline, its expires at plus 300 seconds.
    let late = object(2, 1000);
    let mut spec = GrantSpec::new(&f, &late);
    spec.fields.issued_at = t(f.now().as_secs() - 1000);
    // The deadline is one second after now.
    spec.fields.expires_at = t(f.now().as_secs() - 299);
    let late_grant = f.grant_with(spec);
    let mut conn = server.connect().await;
    conn.send(&upload_head_with(&late_grant, &expect(1000)))
        .await;
    assert_eq!(conn.head().await.status, 100);
    f.clock.set(t(f.now().as_secs() + 1));
    let (head, body) = conn.answer().await;
    assert_eq!((head.status, code_of(&body).as_str()), (403, "expired"));
    assert_eq!(head.header("connection"), Some("close"));
    wait_for_record(&f, &late_grant, None).await;
}

#[sqlx::test(migrations = false)]
async fn requests_rejected_before_dispatch(pool: PgPool) {
    let f = fixture(pool).await;
    let router = api(&f, limits()).router();
    // A server that gives every client time for its headers, so that each
    // request below is answered whenever it arrives.
    let server = Server::start(router.clone(), WAIT_LIMIT).await;
    // Section 9: HTTP the server cannot parse gets the HTTP server's own
    // 4xx answer, without a problem body and without CORS headers, and
    // the connection closes.
    let too_large = format!(
        "GET /provider HTTP/1.1\r\nHost: provider\r\nX-Padding: {}\r\n\r\n",
        "a".repeat(ws_storage_http::MAX_CONNECTION_BUFFER + 1)
    );
    for (request, status) in [
        (
            b"GET /provider HTTP/1.1\r\nHost: provider\r\nno colon\r\n\r\n".to_vec(),
            400,
        ),
        (
            b"GET /provider HTTP/1.1 extra\r\nHost: provider\r\n\r\n".to_vec(),
            400,
        ),
        (too_large.into_bytes(), 431),
    ] {
        let mut conn = server.connect().await;
        // A server that answers early may close before it took every byte.
        let _ = conn.try_send(&request).await;
        let (head, body) = conn.answer().await;
        assert_eq!(head.status, status);
        assert!(body.is_empty());
        assert_eq!(head.header("access-control-allow-origin"), None);
        assert_eq!(conn.read_to_close().await, 0);
    }
    // A client that does not finish its header section in time loses its
    // connection without an answer.
    let server = Server::start(router, std::time::Duration::from_millis(100)).await;
    let mut conn = server.connect().await;
    conn.send(b"GET /provider HTTP/1.1\r\nHost: provider\r\n")
        .await;
    assert_eq!(conn.read_to_close().await, 0);
}
