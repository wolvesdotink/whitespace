//! Wire-level conformance through a real socket: `HEAD` answers with the
//! headers of the `GET`, `If-Range`, repeated header fields, the order of
//! the lease checks for both framings, and how the server reads framing
//! headers and `Expect: 100-continue`.

#![cfg(unix)]

mod common;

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
