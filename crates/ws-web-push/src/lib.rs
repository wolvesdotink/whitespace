//! [`WebPush`]: a [`PushProvider`] that wakes a browser through its
//! maker's push service, by RFC 8030, signed with the hub's application
//! server key by RFC 8292.
//!
//! A push is a `POST` without a body, the same but for the endpoint and
//! the signature whatever happened. The README says who learns what from
//! it.
//!
//! The endpoint comes from a client, so [`WebPush::accepts`] takes only the
//! hosts of [`SERVICES`] and [`EDGE`], and [`ws_fetch::Fetcher`] adds its
//! rules on top: only global addresses, no redirect, bounded times.

// Bytes from strangers reach this crate. In code outside tests, no index,
// slice, arithmetic, cast or call in the lists of clippy.toml may panic or
// wrap: use get, checked_*, try_from and iterators. See docs/engineering.md,
// "Types that refuse wrong states".
#![cfg_attr(
    not(test),
    warn(
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::string_slice,
        clippy::disallowed_methods,
        clippy::disallowed_macros
    )
)]

use std::fmt;
use std::num::NonZeroU32;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aws_lc_rs::agreement::{ECDH_P256, PrivateKey};
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::json;
use tokio::sync::OnceCell;
use tokio::time::Instant;
use tracing::error;
use ws_core::{PushError, PushKind, PushProvider, PushText, Wake, WakeFuture};
use ws_fetch::{Answer, CheckedAddress, Egress, FetchError, Fetcher, Slots, check_address};

/// The push services of the browsers people use, by host: Google's for
/// Chrome and the browsers built on it, Mozilla's for Firefox, Apple's for
/// Safari and for web apps on an iPhone. No other host gets a request.
pub const SERVICES: [&str; 3] = [
    "fcm.googleapis.com",
    "updates.push.services.mozilla.com",
    "web.push.apple.com",
];

/// Microsoft's push service, for Edge on Windows. Each region has a host of
/// one label under this name, such as `wns2-par02p`.
pub const EDGE: &str = ".notify.windows.com";

/// How long the service keeps a wake-up for a device that is offline: the
/// 14 days a new sign-in leaves its owner to notice it.
const TTL: &str = "1209600";

/// How long a signature holds: half of what RFC 8292 allows at most, so a
/// clock that is some hours off does not end every push.
const SIGNATURE_SECS: u64 = 12 * 3600;

/// The time of one push. A service answers within a second or so, and the
/// fetcher bounds the connection and the head to 10 seconds each.
const PUSH_TIME: Duration = Duration::from_secs(20);

/// The most of an answer that is read. Only its status counts.
const MAX_ANSWER: usize = 4096;

/// The most pushes at once, all of which may go to one service. As many as
/// one round of the notifications module sends.
const SLOTS: NonZeroU32 = NonZeroU32::MIN.saturating_add(31);

/// A setting [`WebPush`] cannot use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum InvalidSetting {
    /// The bytes are no private key of P-256.
    #[error("is not a private key of P-256")]
    Key,
    /// The contact is no address a push service takes.
    #[error("is not a mailto: or https:// address")]
    Contact,
}

/// Sends wake-ups to browsers. It holds the hub's application server key,
/// an ES256 key: the one the push services know the hub by, and good for
/// nothing else. RFC 8292 fixes the algorithm, so it is classical.
pub struct WebPush {
    key: EcdsaKeyPair,
    public_key: String,
    contact: String,
    /// Made at the first push: the API server checks endpoints and never
    /// sends.
    fetcher: OnceCell<Fetcher>,
}

impl WebPush {
    /// A sender with the private key `key`, a big-endian scalar, that names
    /// `contact`, a `mailto:` or `https://` address, to the push services.
    ///
    /// # Errors
    ///
    /// The [`InvalidSetting`] of the value it cannot use.
    pub fn new(key: &[u8; 32], contact: &str) -> Result<Self, InvalidSetting> {
        let named = ["mailto:", "https://"]
            .iter()
            .any(|scheme| contact.strip_prefix(scheme).is_some_and(|c| !c.is_empty()));
        if !named {
            return Err(InvalidSetting::Contact);
        }
        // Only the key agreement half of the library derives a public key.
        let public = PrivateKey::from_private_key(&ECDH_P256, key)
            .map_err(|_| InvalidSetting::Key)?
            .compute_public_key()
            .map_err(|_| InvalidSetting::Key)?;
        let key = EcdsaKeyPair::from_private_key_and_public_key(
            &ECDSA_P256_SHA256_FIXED_SIGNING,
            key,
            public.as_ref(),
        )
        .map_err(|_| InvalidSetting::Key)?;
        Ok(Self {
            key,
            public_key: URL_SAFE_NO_PAD.encode(public.as_ref()),
            contact: contact.to_owned(),
            fetcher: OnceCell::new(),
        })
    }

    /// The `Authorization` header of a push to `host` at `now`: RFC 8292,
    /// section 3.
    fn authorization(&self, host: &str, now: u64) -> Result<String, PushError> {
        let part = |value: serde_json::Value| URL_SAFE_NO_PAD.encode(value.to_string());
        let token = format!(
            "{}.{}",
            part(json!({"typ": "JWT", "alg": "ES256"})),
            part(json!({
                "aud": format!("https://{host}"),
                "exp": now.saturating_add(SIGNATURE_SECS),
                "sub": self.contact,
            })),
        );
        let signature = self
            .key
            .sign(&SystemRandom::new(), token.as_bytes())
            .map_err(|_| failed("signing"))?;
        let signature = URL_SAFE_NO_PAD.encode(signature.as_ref());
        Ok(format!(
            "vapid t={token}.{signature}, k={}",
            self.public_key
        ))
    }

    async fn push(&self, endpoint: &str) -> Result<Wake, PushError> {
        let (service, target) = parse(endpoint).ok_or_else(|| failed("the endpoint"))?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| failed("the clock"))?;
        let authorization = self.authorization(service.name(), now.as_secs())?;
        // One topic: a wake-up that waits for a device replaces the one
        // before it, so a device that comes back online shows one.
        let headers = [
            ("Authorization", authorization.as_str()),
            ("TTL", TTL),
            ("Urgency", "high"),
            ("Topic", "wake"),
        ];
        let fetcher = self
            .fetcher
            .get_or_try_init(|| async {
                // It reads the system's certificate roots from disk.
                // No stranger names a host here: this crate lists them.
                let new = || Fetcher::new(Slots::new(SLOTS, SLOTS), &Egress::Own);
                tokio::task::spawn_blocking(new)
                    .await
                    .map_err(|_| failed("the fetcher"))?
                    .map_err(|err| {
                        error!(%err, "web push: no push can be sent");
                        failed(err.code())
                    })
            })
            .await?;
        let deadline = Instant::now()
            .checked_add(PUSH_TIME)
            .ok_or_else(|| failed("the clock"))?;
        let answer = fetcher
            .push(&service, target, &headers, MAX_ANSWER, deadline)
            .await;
        outcome(answer)
    }
}

fn failed(why: &str) -> PushError {
    PushError(why.to_owned())
}

/// The service of `endpoint` and the path and query under it, or `None` for
/// one the hub does not send to.
fn parse(endpoint: &str) -> Option<(CheckedAddress, &str)> {
    let rest = endpoint.strip_prefix("https://")?;
    let (host, target) = rest.split_at_checked(rest.find('/')?)?;
    let edge = host.strip_suffix(EDGE).is_some_and(|region| {
        !region.is_empty()
            && region
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    });
    // A target of one slash names no subscription.
    let named = target.len() > 1;
    // What the services use: unreserved characters, escapes and a query.
    let plain = target
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"/-._~:%?=&+".contains(&b));
    if !(named && plain && (edge || SERVICES.contains(&host))) {
        return None;
    }
    let service = check_address(&format!("https://{host}")).ok()?;
    Some((service, target))
}

/// What the status of an answer says, by RFC 8030, sections 5 and 7.3.
fn outcome(answer: Result<Answer, FetchError>) -> Result<Wake, PushError> {
    let status = match answer {
        Ok(answer) => answer.status,
        Err(FetchError::TooLarge(status) | FetchError::Encoded(status)) => status,
        Err(err) => return Err(failed(err.code())),
    };
    match status {
        200..=299 => Ok(Wake::Taken),
        404 | 410 => Ok(Wake::Gone),
        _ => Err(PushError(format!("status {status}"))),
    }
}

impl PushProvider for WebPush {
    fn kind(&self) -> PushKind {
        PushKind::Web
    }

    fn public_key(&self) -> Option<&str> {
        Some(&self.public_key)
    }

    fn accepts(&self, address: &str) -> bool {
        parse(address).is_some()
    }

    fn wake<'a>(&'a self, address: &'a str, _text: PushText) -> WakeFuture<'a> {
        Box::pin(self.push(address))
    }
}

impl fmt::Debug for WebPush {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebPush")
            .field("public_key", &self.public_key)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use aws_lc_rs::signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey};
    use serde_json::Value;

    use super::*;

    fn sender() -> WebPush {
        WebPush::new(&[7; 32], "https://hub.example").unwrap()
    }

    #[test]
    fn only_an_endpoint_at_a_push_service_is_accepted() {
        let sender = sender();
        for endpoint in [
            "https://fcm.googleapis.com/fcm/send/dQw4:APA91b-_x",
            "https://updates.push.services.mozilla.com/wpush/v2/gAAAAAB",
            "https://web.push.apple.com/QGuQyavXutnMH",
            "https://wns2-par02p.notify.windows.com/w/?token=BQYAAAD%2bx%3d%3d",
        ] {
            assert!(sender.accepts(endpoint), "{endpoint}");
        }
        for endpoint in [
            "",
            "http://fcm.googleapis.com/fcm/send/a",
            "https://fcm.googleapis.com",
            "https://fcm.googleapis.com/",
            "https://fcm.googleapis.com:8443/fcm/send/a",
            "https://fcm.googleapis.com.example.org/a",
            "https://fcm.googleapis.com@127.0.0.1/a",
            "https://FCM.googleapis.com/a",
            "https://127.0.0.1/a",
            "https://localhost/a",
            "https://example.org/fcm.googleapis.com/a",
            "https://.notify.windows.com/a",
            "https://a.b.notify.windows.com/a",
            "https://evilnotify.windows.com/a",
            "https://web.push.apple.com/a\r\nHost: example.org",
            "https://web.push.apple.com/a#b",
        ] {
            assert!(!sender.accepts(endpoint), "{endpoint:?}");
        }
    }

    /// A push service checks the signature with the key the header names,
    /// and reads who signed for which service until when.
    #[test]
    fn a_push_service_can_verify_the_authorization() {
        let sender = sender();
        let header = sender.authorization("web.push.apple.com", 1000).unwrap();
        let (token, key) = header
            .strip_prefix("vapid t=")
            .and_then(|rest| rest.split_once(", k="))
            .unwrap();
        assert_eq!(Some(key), sender.public_key());
        let decode = |text: &str| URL_SAFE_NO_PAD.decode(text).unwrap();
        let (signed, signature) = token.rsplit_once('.').unwrap();
        UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, decode(key))
            .verify(signed.as_bytes(), &decode(signature))
            .unwrap();
        let parts: Vec<Value> = signed
            .split('.')
            .map(|part| serde_json::from_slice(&decode(part)).unwrap())
            .collect();
        let claims = json!({
            "aud": "https://web.push.apple.com",
            "exp": 1000 + SIGNATURE_SECS,
            "sub": "https://hub.example",
        });
        assert_eq!(parts, [json!({"typ": "JWT", "alg": "ES256"}), claims]);
    }

    #[test]
    fn the_status_says_whether_the_target_is_taken_gone_or_to_try_again() {
        for (status, expected) in [
            (201, Ok(Wake::Taken)),
            (404, Ok(Wake::Gone)),
            (410, Ok(Wake::Gone)),
            (307, Err(failed("status 307"))),
            (403, Err(failed("status 403"))),
            (429, Err(failed("status 429"))),
            (503, Err(failed("status 503"))),
        ] {
            for answer in [FetchError::TooLarge(status), FetchError::Encoded(status)] {
                assert_eq!(outcome(Err(answer)), expected, "{status}");
            }
        }
        assert_eq!(outcome(Err(FetchError::Tls)), Err(failed("tls")));
    }
}
