//! Questions to a list of the test on 127.0.0.1. Nothing here reaches Shield.

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use super::*;

/// A list that gives `answers` in their order, one to each request, and then
/// the requests it got.
async fn list(answers: Vec<(u16, String)>) -> (Shield, JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let served = tokio::spawn(async move {
        let mut requests = Vec::new();
        for (status, body) in answers {
            let (mut tcp, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"]}") {
                request.push(tcp.read_u8().await.unwrap());
            }
            requests.push(String::from_utf8(request).unwrap());
            let length = body.len();
            let head = format!("HTTP/1.1 {status} x\r\ncontent-length: {length}\r\n\r\n");
            // A client that has read enough of a long answer hangs up.
            let _ = tcp.write_all((head + &body).as_bytes()).await;
        }
        requests
    });
    (Shield::at(&base, "hub", "pass word").unwrap(), served)
}

/// An answer that says `found` of `fingerprint`.
fn says(fingerprint: [u8; 32], found: Value) -> String {
    json!({ "scanned_hashes": { STANDARD.encode(fingerprint): found } }).to_string()
}

#[tokio::test]
async fn shield_gets_each_fingerprint_alone_with_the_operators_access() {
    let clear = says([1; 32], Value::Null);
    let near = json!({"classification": "csam", "match_type": "near", "near_match_details": null});
    let (shield, served) = list(vec![(200, clear), (200, says([2; 32], near))]).await;
    assert!(!format!("{shield:?}").contains("pass"));

    let found = shield.find(&[[1; 32], [2; 32]]).await.unwrap();
    let known = KnownImage {
        list: "Shield".to_owned(),
        category: "csam".to_owned(),
        exact: false,
    };
    assert_eq!(found, Some(known));
    for (request, fingerprint) in served.await.unwrap().iter().zip([[1; 32], [2; 32]]) {
        let (head, body) = request.split_once("\r\n\r\n").unwrap();
        let head = head.to_ascii_lowercase();
        assert!(head.starts_with("post /v1/pdq/ http/1.1\r\n"), "{head}");
        let access = STANDARD.encode("hub:pass word").to_ascii_lowercase();
        assert!(
            head.contains(&format!("authorization: basic {access}")),
            "{head}"
        );
        let hash = STANDARD.encode(fingerprint);
        assert_eq!(body, json!({ "hashes": [hash] }).to_string());
    }
}

#[tokio::test]
async fn a_picture_is_unknown_only_if_shield_says_so() {
    let word = |word: &str| {
        says(
            [1; 32],
            json!({"classification": word, "match_type": "exact"}),
        )
    };
    for (status, body, expected) in [
        (200, says([1; 32], Value::Null), Ok(None)),
        (200, word("no-known-match"), Ok(None)),
        (200, word("a-new-word"), Ok(Some("a-new-word"))),
        (200, word(""), Err("an answer in an unknown form")),
        (
            200,
            says([1; 32], json!({})),
            Err("an answer in an unknown form"),
        ),
        (
            200,
            says([2; 32], Value::Null),
            Err("an answer in an unknown form"),
        ),
        (
            200,
            r#"{"scanned_hashes": {}}"#.to_owned(),
            Err("an answer in an unknown form"),
        ),
        (
            200,
            "<html>".to_owned(),
            Err("an answer in an unknown form"),
        ),
        (
            401,
            word("no-known-match"),
            Err("it refuses the user name or the password"),
        ),
        (429, word("no-known-match"), Err("status 429")),
        (302, word("no-known-match"), Err("status 302")),
    ] {
        let (shield, _served) = list(vec![(status, body.clone())]).await;
        let found = shield.find(&[[1; 32]]).await;
        let found = found.map(|known| known.map(|known| known.category));
        let expected = expected.map(|word| word.map(str::to_owned)).map_err(failed);
        assert_eq!(found, expected, "{status} {body}");
    }
    let long = word(&"x".repeat(MAX_ANSWER));
    let (shield, _served) = list(vec![(200, long)]).await;
    assert!(shield.find(&[[1; 32]]).await.is_err());
}
