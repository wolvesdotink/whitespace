//! Pushes to a service of the test on 127.0.0.1, with keys the test makes.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use aws_lc_rs::signature::{
    ECDSA_P256_SHA256_FIXED, ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair,
    UnparsedPublicKey,
};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{HeaderMap, Request, Response, body::Incoming, service::service_fn};
use hyper_util::rt::{TokioExecutor, TokioIo};
use serde_json::json;
use ws_core::{PushProvider, Wake};
use ws_fetch::Http2Client;

use super::*;

/// The path, the headers and the body of each request a service got.
type Log = Arc<Mutex<Vec<(String, HeaderMap, Bytes)>>>;

/// A push service that gives `answers` in their order.
async fn service(answers: Vec<(u16, Value)>) -> (Http2Client, Log) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let log = Log::default();
    let asked = Arc::clone(&log);
    let answers = Arc::new(Mutex::new(VecDeque::from(answers)));
    tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let service = service_fn(move |request: Request<Incoming>| {
            let (asked, answers) = (Arc::clone(&asked), Arc::clone(&answers));
            async move {
                let (head, body) = request.into_parts();
                let body = body.collect().await.unwrap().to_bytes();
                let path = head.uri.path().to_owned();
                asked.lock().unwrap().push((path, head.headers, body));
                let (status, body) = answers.lock().unwrap().pop_front().unwrap();
                let body = Full::new(Bytes::from(body.to_string()));
                Response::builder().status(status).body(body)
            }
        });
        let http = hyper::server::conn::http2::Builder::new(TokioExecutor::new());
        http.serve_connection(TokioIo::new(tcp), service).await
    });
    (Http2Client::new(&base), log)
}

type Settings = HashMap<&'static str, String>;

/// The settings of a sender, and the public half of its key.
fn settings() -> (Settings, Vec<u8>) {
    let key = EcdsaKeyPair::generate(&ECDSA_P256_SHA256_FIXED_SIGNING).unwrap();
    let (label, text) = ("PRIVATE KEY", STANDARD.encode(key.to_pkcs8v1().unwrap()));
    let file = format!("-----BEGIN {label}-----\n{text}\n-----END {label}-----\n");
    let settings = HashMap::from([
        ("WS_APPLE_PUSH_KEY", STANDARD.encode(file)),
        ("WS_APPLE_PUSH_KEY_ID", "ABC123DEFG".to_owned()),
        ("WS_APPLE_PUSH_TEAM_ID", "DEF123GHIJ".to_owned()),
        ("WS_APPLE_PUSH_TOPIC", "org.example.app".to_owned()),
    ]);
    (settings, key.public_key().as_ref().to_vec())
}

fn sender(settings: &Settings) -> Result<Option<ApplePush>, InvalidSetting> {
    ApplePush::from_vars(|var| settings.get(var).cloned())
}

#[tokio::test]
async fn an_iphone_gets_a_signed_push_that_names_two_texts_and_nothing_else() {
    let (settings, key) = settings();
    let mut push = sender(&settings).unwrap().unwrap();
    let log;
    (push.client, log) = service(vec![(200, Value::Null)]).await;
    assert_eq!(push.wake("00fc").await, Ok(Wake::Taken));
    let (path, headers, body) = &log.lock().unwrap()[0];
    assert_eq!(path, "/3/device/00fc");
    let token = headers["authorization"].to_str().unwrap();
    let token = token.strip_prefix("bearer ").unwrap();
    let decode = |text: &str| URL_SAFE_NO_PAD.decode(text).unwrap();
    let (signed, signature) = token.rsplit_once('.').unwrap();
    let key = UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, key);
    key.verify(signed.as_bytes(), &decode(signature)).unwrap();
    let (header, claims) = signed.split_once('.').unwrap();
    let read = |part| serde_json::from_slice::<Value>(&decode(part)).unwrap();
    let (header, claims) = (read(header), read(claims));
    assert_eq!(header, json!({"alg": "ES256", "kid": "ABC123DEFG"}));
    let made = claims["iat"].as_u64().unwrap();
    assert_eq!(claims, json!({"iss": "DEF123GHIJ", "iat": made}));
    for (name, value) in [
        ("apns-push-type", "alert"),
        ("apns-priority", "10"),
        ("apns-topic", "org.example.app"),
        ("apns-expiration", &(made + 1_209_600).to_string()),
        ("apns-collapse-id", "wake"),
    ] {
        assert_eq!(headers[name], value, "{name}");
    }
    let body: Value = serde_json::from_slice(body).unwrap();
    let alert = json!({"title-loc-key": "push_title", "loc-key": "push_body"});
    assert_eq!(body, json!({"aps": {"alert": alert, "sound": "default"}}));

    // Apple takes a token for an hour, and a new one every 20 minutes. The
    // clock of the system was set back meanwhile.
    let after = |mins: u64| {
        let at = tokio::time::Instant::now() + Duration::from_secs(mins * 60);
        push.provider_token(made - 5, at).unwrap()
    };
    assert_eq!(after(20), token);
    assert_ne!(after(59), token);
}

/// Only the word that the installation is gone ends a target. What a wrong
/// setting at the hub causes never does, or it would end all of them.
#[tokio::test]
async fn apple_ends_a_target_only_when_the_installation_is_gone() {
    let unknown = Some("no known reason");
    let cases = [
        (410, "Unregistered", None),
        (400, "BadDeviceToken", Some("BadDeviceToken")),
        (403, "InvalidProviderToken", Some("InvalidProviderToken")),
        (403, "a word of a stranger", unknown),
        (
            429,
            "TooManyProviderTokenUpdates",
            Some("TooManyProviderTokenUpdates"),
        ),
        (503, "Shutdown", unknown),
    ];
    let mut push = sender(&settings().0).unwrap().unwrap();
    let answers = cases.map(|(status, word, _)| (status, json!({"reason": word})));
    (push.client, _) = service(answers.to_vec()).await;
    for (status, word, kept) in cases {
        let kept = kept.map(|reason| Err(failed(format!("status {status}, {reason}"))));
        let expected = kept.unwrap_or(Ok(Wake::Gone));
        assert_eq!(push.wake("00").await, expected, "{status} {word}");
    }
    assert!(push.accepts("00fc13ad"));
    for token in ["", "00FC", "00f", "00/../x"] {
        assert!(!push.accepts(token), "{token:?}");
    }
}

#[test]
fn a_part_of_the_apple_settings_or_a_bad_one_is_refused_without_its_value() {
    let (good, _) = settings();
    assert!(sender(&HashMap::new()).unwrap().is_none());
    for var in good.keys().copied() {
        let mut part = good.clone();
        part.remove(var);
        assert_eq!(sender(&part).unwrap_err().var, var);
    }
    for (var, bad) in [
        ("WS_APPLE_PUSH_KEY", "/etc/apple.p8"),
        ("WS_APPLE_PUSH_KEY_ID", "abc123defg"),
        ("WS_APPLE_PUSH_TEAM_ID", "DEF123"),
        ("WS_APPLE_PUSH_TOPIC", "org.example/app"),
        ("WS_APPLE_PUSH_ENVIRONMENT", "test"),
    ] {
        let mut settings = good.clone();
        settings.insert(var, bad.to_owned());
        let err = sender(&settings).unwrap_err();
        assert_eq!(err.var, var);
        assert!(!err.reason.contains(bad), "{var}");
    }
}
