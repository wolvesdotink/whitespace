//! Firebase Cloud Messaging, the HTTP v1 API, with a service account.

use std::fmt;
use std::time::Duration;

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{RSA_PKCS1_SHA256, RsaKeyPair};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{Mutex, OnceCell};
use tokio::time::{Instant, timeout_at};
use tracing::error;
use ws_core::{PushError, PushKind, PushProvider, PushText, Wake, WakeFuture};
use ws_fetch::{Answer, HubClient};
use zeroize::Zeroizing;

use crate::{
    COLLAPSE, InvalidSetting, KEPT_SECS, MAX_ANSWER, PUSH_TIME, failed, key_file, names, now,
    private_key, refusal, token,
};

const SERVICE_ACCOUNT: &str = "WS_GOOGLE_PUSH_SERVICE_ACCOUNT";

const TOKENS: &str = "https://oauth2.googleapis.com";
const MESSAGES: &str = "https://fcm.googleapis.com";

/// What the access token is for: sending messages, and nothing else.
const SCOPE: &str = "https://www.googleapis.com/auth/firebase.messaging";

/// How long the request for an access token holds, the most Google takes.
const REQUEST_SECS: u64 = 3600;

/// How long before its end an access token is replaced.
const MARGIN_SECS: u64 = 300;

/// The words of an answer that help an operator. The log gets no other.
const REASONS: [&str; 5] = [
    "INVALID_ARGUMENT",
    "QUOTA_EXCEEDED",
    "SENDER_ID_MISMATCH",
    "UNREGISTERED",
    "invalid_grant",
];

/// What the sender needs of the key file. The file also names addresses,
/// which the hub never calls.
#[derive(Deserialize)]
struct ServiceAccount {
    project_id: String,
    private_key: String,
    client_email: String,
}

#[derive(Deserialize)]
struct Granted {
    access_token: String,
    expires_in: u64,
}

/// One host of Google.
pub(crate) struct Host {
    base: String,
    /// Made at the first push: the API server checks ids and never sends.
    client: OnceCell<HubClient>,
}

impl Host {
    pub(crate) fn new(base: &str) -> Self {
        Self {
            base: base.to_owned(),
            client: OnceCell::new(),
        }
    }

    async fn post(
        &self,
        path: &str,
        headers: &[(&str, &str)],
        body: String,
        deadline: Instant,
    ) -> Result<Answer, PushError> {
        let make = || async {
            let base = self.base.clone();
            // It reads the system's certificate roots from disk.
            tokio::task::spawn_blocking(move || HubClient::new(&base))
                .await
                .map_err(|_| failed("the client"))?
                .map_err(|err| {
                    error!(%err, "no push to an Android phone can be sent");
                    failed(err.code())
                })
        };
        let client = self.client.get_or_try_init(make).await?;
        let sent = client.post(path, headers, body.into(), MAX_ANSWER, deadline);
        sent.await.map_err(|err| failed(err.code()))
    }
}

/// Sends wake-ups to Android phones.
pub struct GooglePush {
    key: RsaKeyPair,
    email: String,
    project: String,
    pub(crate) tokens: Host,
    pub(crate) messages: Host,
    /// The access token in use and when it is replaced.
    access: Mutex<Option<(String, Instant)>>,
}

impl GooglePush {
    /// A sender with the key file in `WS_GOOGLE_PUSH_SERVICE_ACCOUNT`, which
    /// `get` reads, or `None` without it.
    ///
    /// # Errors
    ///
    /// If the setting is no such file.
    pub fn from_vars(get: impl Fn(&str) -> Option<String>) -> Result<Option<Self>, InvalidSetting> {
        let Some(file) = get(SERVICE_ACCOUNT).map(Zeroizing::new) else {
            return Ok(None);
        };
        Self::from_file(&file).map(Some).ok_or(InvalidSetting {
            var: SERVICE_ACCOUNT,
            reason: "is not the JSON key file of a service account in base64, on one line",
        })
    }

    fn from_file(file: &str) -> Option<Self> {
        let account: ServiceAccount = serde_json::from_slice(&key_file(file)?).ok()?;
        let key = private_key(Zeroizing::new(account.private_key).as_bytes())?;
        // The id goes into the path of each push.
        let plain = |b: u8| b.is_ascii_alphanumeric() || b"-.:".contains(&b);
        let project = account.project_id.as_str();
        let named = !matches!(project, "" | "." | "..") && project.bytes().all(plain);
        named.then_some(Self {
            key: RsaKeyPair::from_pkcs8(key.secret_pkcs8_der()).ok()?,
            email: account.client_email,
            project: account.project_id,
            tokens: Host::new(TOKENS),
            messages: Host::new(MESSAGES),
            access: Mutex::new(None),
        })
    }

    /// The access token in use, or a new one, which one push asks for while
    /// the others wait.
    async fn access_token(&self, deadline: Instant) -> Result<String, PushError> {
        let lock = timeout_at(deadline, self.access.lock());
        let mut kept = lock.await.map_err(|_| failed("the access token"))?;
        if let Some((token, until)) = &*kept
            && Instant::now() < *until
        {
            return Ok(token.clone());
        }
        let now = now()?;
        let claims = json!({
            "iss": self.email, "scope": SCOPE, "aud": format!("{TOKENS}/token"),
            "iat": now, "exp": now.saturating_add(REQUEST_SECS),
        });
        let header = json!({"alg": "RS256", "typ": "JWT"});
        let assertion = token(&header, &claims, |text| {
            let mut signature = vec![0; self.key.public_modulus_len()];
            let (key, random) = (&self.key, SystemRandom::new());
            let signed = key.sign(&RSA_PKCS1_SHA256, &random, text, &mut signature);
            signed.ok().map(|()| signature)
        })?;
        let grant = "urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer";
        let form = format!("grant_type={grant}&assertion={assertion}");
        let headers = [("content-type", "application/x-www-form-urlencoded")];
        let answer = self.tokens.post("/token", &headers, form, deadline).await?;
        if answer.status != 200 {
            let body: Value = serde_json::from_slice(&answer.body).unwrap_or_default();
            let word = body.get("error").and_then(Value::as_str);
            return Err(refusal("Google", answer.status, known(word)));
        }
        let granted: Granted =
            serde_json::from_slice(&answer.body).map_err(|_| failed("no access token"))?;
        // A kept token that no header takes would stop every push until its end.
        let sent = &granted.access_token;
        if sent.is_empty() || !sent.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(failed("no access token"));
        }
        let secs = granted.expires_in.min(REQUEST_SECS);
        let left = Duration::from_secs(secs.saturating_sub(MARGIN_SECS));
        let until = Instant::now().checked_add(left);
        *kept = until.map(|until| (granted.access_token.clone(), until));
        Ok(granted.access_token)
    }

    async fn push(&self, address: &str, text: PushText) -> Result<Wake, PushError> {
        let deadline = Instant::now().checked_add(PUSH_TIME);
        let deadline = deadline.ok_or_else(|| failed("the clock"))?;
        let token = self.access_token(deadline).await?;
        let authorization = format!("Bearer {token}");
        let headers = [
            ("authorization", authorization.as_str()),
            ("content-type", "application/json"),
        ];
        let (title, body) = names(text);
        let android = json!({
            "collapse_key": COLLAPSE, "priority": "HIGH", "ttl": format!("{KEPT_SECS}s"),
            "notification": {"title_loc_key": title, "body_loc_key": body, "tag": COLLAPSE},
        });
        let body = json!({"message": {"fid": address, "android": android}}).to_string();
        let path = format!("/v1/projects/{}/messages:send", self.project);
        let answer = self.messages.post(&path, &headers, body, deadline).await?;
        if answer.status == 401
            // Whoever holds the lock replaces the token already.
            && let Ok(mut kept) = self.access.try_lock()
        {
            // Withdrawn before its end. The next push asks for another.
            kept.take_if(|(used, _)| *used == token);
        }
        outcome(&answer)
    }
}

/// The word, if it is one of [`REASONS`].
fn known(word: Option<&str>) -> Option<&'static str> {
    REASONS.into_iter().find(|reason| Some(*reason) == word)
}

/// What an answer says, by the `ErrorCode` page of the FCM reference. Only a
/// 404 with the word `UNREGISTERED` ends a target. A 404 without it can mean
/// that there is no such project, and any other refusal may come from the
/// setting too.
fn outcome(answer: &Answer) -> Result<Wake, PushError> {
    let body: Value = serde_json::from_slice(&answer.body).unwrap_or_default();
    let details = body.pointer("/error/details").and_then(Value::as_array);
    let word = details
        .and_then(|details| details.iter().find_map(|detail| detail.get("errorCode")))
        .and_then(Value::as_str);
    match (answer.status, known(word)) {
        (200, _) => Ok(Wake::Taken),
        (404, Some("UNREGISTERED")) => Ok(Wake::Gone),
        (status, reason) => Err(refusal("Google", status, reason)),
    }
}

impl PushProvider for GooglePush {
    fn kind(&self) -> PushKind {
        PushKind::Google
    }

    fn public_key(&self) -> Option<&str> {
        None
    }

    /// The characters of base64url, which installation ids are made of.
    /// Google states no length. A registration token, which FCM refuses in
    /// the field `fid`, has a colon.
    fn accepts(&self, address: &str) -> bool {
        let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
        !address.is_empty() && address.bytes().all(plain)
    }

    fn wake<'a>(&'a self, address: &'a str, text: PushText) -> WakeFuture<'a> {
        Box::pin(self.push(address, text))
    }
}

impl fmt::Debug for GooglePush {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GooglePush").finish_non_exhaustive()
    }
}
