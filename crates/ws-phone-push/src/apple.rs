//! The Apple Push Notification service: token based, over HTTP/2.

use std::fmt;
use std::sync::{Mutex, PoisonError};

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair};
use serde_json::{Value, json};
use tokio::time::Instant;
use tracing::error;
use ws_core::{PushError, PushKind, PushProvider, Wake, WakeFuture};
use ws_fetch::{Answer, Http2Client};
use zeroize::Zeroizing;

use crate::{
    BODY_KEY, COLLAPSE, InvalidSetting, KEPT_SECS, MAX_ANSWER, PUSH_TIME, TITLE_KEY, failed, now,
    private_key, token,
};

const KEY: &str = "WS_APPLE_PUSH_KEY";
const KEY_ID: &str = "WS_APPLE_PUSH_KEY_ID";
const TEAM_ID: &str = "WS_APPLE_PUSH_TEAM_ID";
const TOPIC: &str = "WS_APPLE_PUSH_TOPIC";
const ENVIRONMENT: &str = "WS_APPLE_PUSH_ENVIRONMENT";

const PRODUCTION: &str = "https://api.push.apple.com";
const SANDBOX: &str = "https://api.sandbox.push.apple.com";

/// How long a provider token is used. Apple refuses one older than an hour,
/// and a new one within 20 minutes of the last.
const TOKEN_SECS: u64 = 40 * 60;

/// The words of an answer that help an operator. The log gets no other.
const REASONS: [&str; 7] = [
    "BadDeviceToken",
    "BadEnvironmentKeyIdInToken",
    "BadTopic",
    "DeviceTokenNotForTopic",
    "ExpiredProviderToken",
    "InvalidProviderToken",
    "TopicDisallowed",
];

/// Sends wake-ups to iPhones.
pub struct ApplePush {
    key: EcdsaKeyPair,
    key_id: String,
    team_id: String,
    topic: String,
    pub(crate) client: Http2Client,
    /// The provider token in use and when it was made.
    token: Mutex<Option<(String, u64)>>,
}

impl ApplePush {
    /// A sender with the `WS_APPLE_PUSH` settings that `get` reads, or
    /// `None` without the four that have no default.
    ///
    /// # Errors
    ///
    /// The first setting that is missing or that it cannot use.
    pub fn from_vars(get: impl Fn(&str) -> Option<String>) -> Result<Option<Self>, InvalidSetting> {
        let key = get(KEY).map(Zeroizing::new);
        let others = [KEY_ID, TEAM_ID, TOPIC].map(|var| (var, get(var)));
        let environment = get(ENVIRONMENT);
        if key.is_none() && others.iter().all(|(_, value)| value.is_none()) {
            return Ok(None);
        }
        let refused = |var, reason| InvalidSetting { var, reason };
        let missing = |var| refused(var, "is not set, and another WS_APPLE_PUSH setting is");
        let key = private_key(&key.ok_or_else(|| missing(KEY))?)
            .and_then(|key| {
                let alg = &ECDSA_P256_SHA256_FIXED_SIGNING;
                EcdsaKeyPair::from_pkcs8(alg, key.secret_pkcs8_der()).ok()
            })
            .ok_or_else(|| refused(KEY, "is not Apple's .p8 key file in base64, on one line"))?;
        let [key_id, team_id, topic] = others.map(|(var, value)| value.ok_or_else(|| missing(var)));
        let (key_id, team_id, topic) = (key_id?, team_id?, topic?);
        for (var, id) in [(KEY_ID, &key_id), (TEAM_ID, &team_id)] {
            let plain = |b: u8| b.is_ascii_uppercase() || b.is_ascii_digit();
            if id.len() != 10 || !id.bytes().all(plain) {
                return Err(refused(var, "is not 10 capital letters and digits"));
            }
        }
        let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'.';
        if !topic.contains('.') || !topic.bytes().all(plain) {
            return Err(refused(TOPIC, "is no bundle id like org.example.app"));
        }
        let host = match environment.as_deref() {
            None | Some("production") => PRODUCTION,
            Some("sandbox") => SANDBOX,
            Some(_) => return Err(refused(ENVIRONMENT, "is neither production nor sandbox")),
        };
        Ok(Some(Self {
            key,
            key_id,
            team_id,
            topic,
            client: Http2Client::new(host),
            token: Mutex::new(None),
        }))
    }

    /// The provider token to use at `now`.
    pub(crate) fn provider_token(&self, now: u64) -> Result<String, PushError> {
        let mut kept = self.token.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((token, made)) = &*kept
            && now.checked_sub(*made).is_some_and(|age| age < TOKEN_SECS)
        {
            return Ok(token.clone());
        }
        let made = token(
            &json!({"alg": "ES256", "kid": self.key_id}),
            &json!({"iss": self.team_id, "iat": now}),
            |text| {
                let signature = self.key.sign(&SystemRandom::new(), text).ok()?;
                Some(signature.as_ref().to_vec())
            },
        )?;
        *kept = Some((made.clone(), now));
        Ok(made)
    }

    async fn push(&self, address: &str) -> Result<Wake, PushError> {
        let now = now()?;
        let authorization = format!("bearer {}", self.provider_token(now)?);
        let expiration = now.saturating_add(KEPT_SECS).to_string();
        let headers = [
            ("authorization", authorization.as_str()),
            // Apple may hold a background push back, and it shows nothing.
            ("apns-push-type", "alert"),
            ("apns-priority", "10"),
            ("apns-topic", &self.topic),
            ("apns-expiration", &expiration),
            ("apns-collapse-id", COLLAPSE),
        ];
        let alert = json!({"title-loc-key": TITLE_KEY, "loc-key": BODY_KEY});
        let body = json!({"aps": {"alert": alert, "sound": "default"}}).to_string();
        let path = format!("/3/device/{address}");
        let deadline = Instant::now().checked_add(PUSH_TIME);
        let deadline = deadline.ok_or_else(|| failed("the clock"))?;
        let sent = self
            .client
            .post(&path, &headers, body.into(), MAX_ANSWER, deadline);
        outcome(&sent.await.map_err(|err| failed(err.code()))?)
    }
}

/// What an answer says, by "Handling notification responses from APNs". Any
/// refusal but a 410 may come from the settings, which would end the
/// targets of everybody, so the target stays and the operator is told.
fn outcome(answer: &Answer) -> Result<Wake, PushError> {
    let status = answer.status;
    match status {
        200 => return Ok(Wake::Taken),
        410 => return Ok(Wake::Gone),
        _ => {}
    }
    let body: Value = serde_json::from_slice(&answer.body).unwrap_or_default();
    let known = body.get("reason").and_then(Value::as_str);
    let known = REASONS.into_iter().find(|reason| known == Some(*reason));
    let reason = known.unwrap_or("no known reason");
    if (400..500).contains(&status) && status != 429 {
        error!(
            status,
            reason, "Apple refuses the WS_APPLE_PUSH settings, or the token of one phone"
        );
    }
    Err(failed(format!("status {status}, {reason}")))
}

impl PushProvider for ApplePush {
    fn kind(&self) -> PushKind {
        PushKind::Apple
    }

    fn public_key(&self) -> Option<&str> {
        None
    }

    /// Lowercase hex, so that one token has one spelling. Apple says not to
    /// rely on its length.
    fn accepts(&self, address: &str) -> bool {
        let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
        !address.is_empty() && address.len().is_multiple_of(2) && address.bytes().all(hex)
    }

    fn wake<'a>(&'a self, address: &'a str) -> WakeFuture<'a> {
        Box::pin(self.push(address))
    }
}

impl fmt::Debug for ApplePush {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApplePush").finish_non_exhaustive()
    }
}
