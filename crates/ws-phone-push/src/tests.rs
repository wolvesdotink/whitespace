//! Pushes to a service of the test on 127.0.0.1, with keys the test makes.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use aws_lc_rs::encoding::AsDer;
use aws_lc_rs::rsa::KeySize;
use aws_lc_rs::signature::{
    ECDSA_P256_SHA256_FIXED, ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair,
    RSA_PKCS1_2048_8192_SHA256, RsaKeyPair, UnparsedPublicKey, VerificationAlgorithm,
};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{HeaderMap, Request, Response, body::Incoming, service::service_fn};
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto;
use serde_json::json;
use ws_core::{PushProvider, PushText, Wake};
use ws_fetch::Http2Client;

use super::*;
use crate::google::Host;

/// The path, the headers and the body of each request a service got.
type Log = Arc<Mutex<Vec<(String, HeaderMap, Bytes)>>>;

/// A push service that gives `answers` in their order.
async fn service(answers: Vec<(u16, Value)>) -> (String, Log) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let log = Log::default();
    let asked = Arc::clone(&log);
    let answers = Arc::new(Mutex::new(VecDeque::from(answers)));
    tokio::spawn(async move {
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
        loop {
            let (tcp, _) = listener.accept().await.unwrap();
            let service = service.clone();
            tokio::spawn(async move {
                let http = auto::Builder::new(TokioExecutor::new());
                http.serve_connection(TokioIo::new(tcp), service).await
            });
        }
    });
    (base, log)
}

type Settings = HashMap<&'static str, String>;

fn pem(key: &[u8]) -> String {
    let (label, text) = ("PRIVATE KEY", STANDARD.encode(key));
    format!("-----BEGIN {label}-----\n{text}\n-----END {label}-----\n")
}

/// The header and the claims of `token`, if `key` signed it.
fn verified(token: &str, alg: &'static dyn VerificationAlgorithm, key: &[u8]) -> [Value; 2] {
    let decode = |text: &str| URL_SAFE_NO_PAD.decode(text).unwrap();
    let (signed, signature) = token.rsplit_once('.').unwrap();
    let key = UnparsedPublicKey::new(alg, key);
    key.verify(signed.as_bytes(), &decode(signature)).unwrap();
    let (header, claims) = signed.split_once('.').unwrap();
    [header, claims].map(|part| serde_json::from_slice(&decode(part)).unwrap())
}

/// The settings of a sender, and the public half of its key.
fn settings() -> (Settings, Vec<u8>) {
    let key = EcdsaKeyPair::generate(&ECDSA_P256_SHA256_FIXED_SIGNING).unwrap();
    let file = pem(key.to_pkcs8v1().unwrap().as_ref());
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
    let (base, log) = service(vec![(200, Value::Null); 2]).await;
    push.client = Http2Client::new(&base);
    assert_eq!(push.wake("00fc", PushText::SignIn).await, Ok(Wake::Taken));
    assert_eq!(push.wake("00fc", PushText::News).await, Ok(Wake::Taken));
    let (path, headers, body) = log.lock().unwrap()[0].clone();
    assert_eq!(path, "/3/device/00fc");
    let token = headers["authorization"].to_str().unwrap();
    let token = token.strip_prefix("bearer ").unwrap();
    let [header, claims] = verified(token, &ECDSA_P256_SHA256_FIXED, &key);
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
    let body: Value = serde_json::from_slice(&body).unwrap();
    let alert = json!({"title-loc-key": "push_title", "loc-key": "push_body"});
    assert_eq!(body, json!({"aps": {"alert": alert, "sound": "default"}}));
    let news: Value = serde_json::from_slice(&log.lock().unwrap()[1].2).unwrap();
    let alert = json!({"title-loc-key": "push_news_title", "loc-key": "push_news_body"});
    assert_eq!(news, json!({"aps": {"alert": alert, "sound": "default"}}));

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
    push.client = Http2Client::new(&service(answers.to_vec()).await.0);
    for (status, word, kept) in cases {
        let kept = kept.map(|reason| Err(failed(format!("status {status}, {reason}"))));
        let expected = kept.unwrap_or(Ok(Wake::Gone));
        assert_eq!(
            push.wake("00", PushText::SignIn).await,
            expected,
            "{status} {word}"
        );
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

/// The setting of a sender for `project`, and the public half of its key.
fn service_account(project: &str) -> (String, Vec<u8>) {
    let key = RsaKeyPair::generate(KeySize::Rsa2048).unwrap();
    let file = json!({
        "project_id": project, "private_key": pem(key.as_der().unwrap().as_ref()),
        "client_email": "push@an-app.example", "token_uri": "https://elsewhere.example/token",
    });
    let public = key.public_key().as_ref().to_vec();
    (STANDARD.encode(file.to_string()), public)
}

fn google(setting: &str) -> Result<Option<GooglePush>, InvalidSetting> {
    GooglePush::from_vars(|_| Some(setting.to_owned()))
}

#[tokio::test]
async fn an_android_phone_gets_a_push_that_names_two_texts_and_nothing_else() {
    let (setting, key) = service_account("an-app");
    let mut push = google(&setting).unwrap().unwrap();
    let grant = |token: &str, secs| (200, json!({"access_token": token, "expires_in": secs}));
    // The second token ends too soon to serve a second push.
    let grants = vec![grant("a", 3600), grant("b", 200), grant("c", 3600)];
    let (base, granted) = service(grants).await;
    push.tokens = Host::new(&base);
    let answers = [200, 401, 200, 200].map(|status| (status, Value::Null));
    let (base, log) = service(answers.to_vec()).await;
    push.messages = Host::new(&base);
    assert_eq!(
        push.wake("dQw4_9-x", PushText::SignIn).await,
        Ok(Wake::Taken)
    );
    assert!(
        push.wake("x", PushText::SignIn).await.is_err(),
        "the access token was withdrawn"
    );
    assert_eq!(push.wake("x", PushText::SignIn).await, Ok(Wake::Taken));
    assert_eq!(push.wake("x", PushText::News).await, Ok(Wake::Taken));

    let asked = log.lock().unwrap();
    let used: Vec<_> = asked.iter().map(|(_, h, _)| &h["authorization"]).collect();
    assert_eq!(used, ["Bearer a", "Bearer a", "Bearer b", "Bearer c"]);
    assert_eq!(asked[0].0, "/v1/projects/an-app/messages:send");
    let body: Value = serde_json::from_slice(&asked[0].2).unwrap();
    let texts = json!({"title_loc_key": "push_title", "body_loc_key": "push_body", "tag": "wake"});
    let android = json!({
        "collapse_key": "wake", "priority": "HIGH", "ttl": "1209600s", "notification": texts,
    });
    let message = json!({"fid": "dQw4_9-x", "android": android});
    assert_eq!(body, json!({"message": message}));
    let news: Value = serde_json::from_slice(&asked[3].2).unwrap();
    let texts = &news["message"]["android"]["notification"];
    assert_eq!(texts["title_loc_key"], "push_news_title");
    assert_eq!(texts["body_loc_key"], "push_news_body");

    let (path, _, form) = &granted.lock().unwrap()[0];
    assert_eq!(path, "/token");
    let grant = "grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer&assertion=";
    let assertion = std::str::from_utf8(form).unwrap().strip_prefix(grant);
    let [header, claims] = verified(assertion.unwrap(), &RSA_PKCS1_2048_8192_SHA256, &key);
    assert_eq!(header, json!({"alg": "RS256", "typ": "JWT"}));
    let made = claims["iat"].as_u64().unwrap();
    let expected = json!({
        "iss": "push@an-app.example",
        "scope": "https://www.googleapis.com/auth/firebase.messaging",
        "aud": "https://oauth2.googleapis.com/token",
        "iat": made, "exp": made + 3600,
    });
    assert_eq!(claims, expected);
}

#[tokio::test]
async fn google_ends_a_target_only_when_the_installation_is_gone() {
    let cases = [
        (404, "UNREGISTERED", None),
        (404, "a word of a stranger", Some("no known reason")),
        (400, "INVALID_ARGUMENT", Some("INVALID_ARGUMENT")),
        (403, "SENDER_ID_MISMATCH", Some("SENDER_ID_MISMATCH")),
        (403, "UNREGISTERED", Some("UNREGISTERED")),
        (503, "UNAVAILABLE", Some("no known reason")),
    ];
    let mut push = google(&service_account("an-app").0).unwrap().unwrap();
    let refused = (404, json!({"error": "invalid_grant"}));
    let granted = (200, json!({"access_token": "a", "expires_in": 3600}));
    let broken = (200, json!({"access_token": "a\nb", "expires_in": 3600}));
    push.tokens = Host::new(&service(vec![refused, broken, granted]).await.0);
    let answers = cases.map(|(status, word, _)| {
        let details = json!([{"@type": "x"}, {"errorCode": word}]);
        (status, json!({"error": {"details": details}}))
    });
    push.messages = Host::new(&service(answers.to_vec()).await.0);
    let refused = Err(failed("status 404, invalid_grant"));
    assert_eq!(
        push.wake("x", PushText::SignIn).await,
        refused,
        "no access token"
    );
    let broken = Err(failed("no access token"));
    assert_eq!(
        push.wake("x", PushText::SignIn).await,
        broken,
        "not one a header takes"
    );
    for (status, word, kept) in cases {
        let kept = kept.map(|reason| Err(failed(format!("status {status}, {reason}"))));
        let expected = kept.unwrap_or(Ok(Wake::Gone));
        assert_eq!(
            push.wake("x", PushText::SignIn).await,
            expected,
            "{status} {word}"
        );
    }
    assert!(push.accepts("dQw4_9-x"));
    // The second is a registration token.
    for id in ["", "dQw4:APA91b-x", "a/b", "a\"b"] {
        assert!(!push.accepts(id), "{id:?}");
    }
}

#[test]
fn a_service_account_that_is_none_is_refused_without_its_value() {
    assert!(GooglePush::from_vars(|_| None).unwrap().is_none());
    for bad in [
        "/etc/account.json",
        &service_account("a/b").0,
        &service_account("..").0,
    ] {
        let err = google(bad).unwrap_err();
        assert_eq!(err.var, "WS_GOOGLE_PUSH_SERVICE_ACCOUNT");
        assert!(!err.reason.contains(bad));
    }
}
