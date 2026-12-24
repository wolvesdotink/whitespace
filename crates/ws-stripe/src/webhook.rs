//! Who signed an event, and which object it is about.

use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aws_lc_rs::constant_time::verify_slices_are_equal;
use aws_lc_rs::hmac;
use serde::Deserialize;
use ws_core::{
    BalanceOwner, CheckoutId, ConnectedAccountId, DisputeId, PayoutId, ProviderError, RefundId,
    SubscriptionId, VerifiedWebhook, WebhookEvent, WebhookEventId, parse_hex,
};

use crate::{Mode, SetupError, Stripe, is_word};

/// How far the time of a signature may lie from the hub's clock. Stripe signs
/// each delivery anew, also a repeated one, and its own libraries allow the
/// same.
pub const MAX_AGE: Duration = Duration::from_secs(5 * 60);

/// The most signatures the hub compares. Stripe sends one for each secret in
/// use, which are two for the time of a change.
const MAX_SIGNATURES: usize = 8;

/// The secret of a webhook endpoint at Stripe. It never prints.
pub struct WebhookSecret(hmac::Key);

impl WebhookSecret {
    /// The secret `text`.
    ///
    /// # Errors
    ///
    /// [`SetupError::WebhookSecret`], without the text, if it is none of
    /// Stripe's.
    pub fn new(text: &str) -> Result<Self, SetupError> {
        if !is_word(text) || text.strip_prefix("whsec_").is_none_or(str::is_empty) {
            return Err(SetupError::WebhookSecret);
        }
        Ok(Self(hmac::Key::new(hmac::HMAC_SHA256, text.as_bytes())))
    }
}

impl fmt::Debug for WebhookSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("WebhookSecret(<redacted>)")
    }
}

impl Stripe {
    /// Verifies the header `Stripe-Signature` over the raw body and says what
    /// the event is about.
    ///
    /// # Errors
    ///
    /// [`ProviderError::Refused`] for a body that no secret signed, for a
    /// signature older than [`MAX_AGE`] and for a body that is no event.
    pub fn verify_webhook(
        &self,
        payload: &[u8],
        signature: &str,
    ) -> Result<VerifiedWebhook, ProviderError> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.map_err(|_| refused("the clock is before 1970"))?;
        self.verify_at(payload, signature, now)
    }

    fn verify_at(
        &self,
        payload: &[u8],
        header: &str,
        now: Duration,
    ) -> Result<VerifiedWebhook, ProviderError> {
        let entries = || {
            header
                .split(',')
                .filter_map(|entry| entry.trim().split_once('='))
        };
        let signed_at = entries().find_map(|(name, value)| (name == "t").then_some(value));
        let signed_at = signed_at.ok_or_else(|| refused("no time in the signature"))?;
        let sent: Vec<[u8; 32]> = entries()
            .filter(|(name, _)| *name == "v1")
            .take(MAX_SIGNATURES)
            .filter_map(|(_, value)| parse_hex(value.as_bytes()))
            .collect();
        let is_signed = self.webhook_secrets.iter().any(|secret| {
            let mut mac = hmac::Context::with_key(&secret.0);
            for part in [signed_at.as_bytes(), b".", payload] {
                mac.update(part);
            }
            let mac = mac.sign();
            sent.iter()
                .any(|sent| verify_slices_are_equal(mac.as_ref(), sent).is_ok())
        });
        if !is_signed {
            return Err(refused("no secret signed this"));
        }
        let signed_at = signed_at.parse().map(Duration::from_secs);
        let signed_at = signed_at.map_err(|_| refused("no time in the signature"))?;
        if now.abs_diff(signed_at) > MAX_AGE {
            return Err(refused("the signature is too old, or the clock is wrong"));
        }
        let event: Event =
            serde_json::from_slice(payload).map_err(|_| refused("the body is no event"))?;
        // In live mode the endpoint for connected accounts gets the events of
        // tests too (docs.stripe.com/connect/webhooks).
        let is_ours = event.livemode == (self.key.mode() == Mode::Live);
        Ok(VerifiedWebhook {
            id: WebhookEventId::new(event.id.clone()),
            event: is_ours
                .then(|| event.about())
                .flatten()
                .unwrap_or(WebhookEvent::Other),
        })
    }
}

fn refused(why: &str) -> ProviderError {
    ProviderError::Refused(why.to_owned())
}

#[derive(Deserialize)]
struct Event {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    livemode: bool,
    /// The connected account it happened on.
    account: Option<String>,
    data: Data,
}

#[derive(Deserialize)]
struct Data {
    object: Object,
}

/// The names that the object of an event holds. Its state is read anew.
#[derive(Deserialize)]
struct Object {
    id: Option<String>,
    transfer_group: Option<String>,
    parent: Option<Parent>,
}

#[derive(Deserialize)]
struct Parent {
    subscription_details: Option<OfSubscription>,
}

#[derive(Deserialize)]
struct OfSubscription {
    subscription: Option<String>,
}

impl Event {
    /// What the hub reads because of it, or `None`.
    fn about(self) -> Option<WebhookEvent> {
        let Object {
            id,
            transfer_group,
            parent,
        } = self.data.object;
        let (of, what) = self.kind.rsplit_once('.')?;
        if let Some(account) = self.account.map(ConnectedAccountId::new) {
            // All else on a connected account follows from what the hub did
            // on the platform's, or is the owner's own affair.
            return match of {
                "account" | "account.application" | "account.external_account" => {
                    Some(WebhookEvent::AccountChanged(account))
                }
                "payout" => Some(WebhookEvent::PayoutChanged {
                    owner: BalanceOwner::Connected(account),
                    payout_id: PayoutId::new(id?),
                }),
                _ => None,
            };
        }
        Some(match of {
            "checkout.session" => WebhookEvent::CheckoutChanged(CheckoutId::new(id?)),
            "customer.subscription" => WebhookEvent::SubscriptionChanged(SubscriptionId::new(id?)),
            "invoice" if matches!(what, "paid" | "payment_failed") => {
                let subscription = parent?.subscription_details?.subscription?;
                WebhookEvent::SubscriptionChanged(SubscriptionId::new(subscription))
            }
            "transfer" => WebhookEvent::TransferChanged(transfer_group?),
            "refund" => WebhookEvent::RefundChanged(RefundId::new(id?)),
            "charge.dispute" => WebhookEvent::DisputeChanged(DisputeId::new(id?)),
            "payout" => WebhookEvent::PayoutChanged {
                owner: BalanceOwner::Platform,
                payout_id: PayoutId::new(id?),
            },
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::SecretKey;

    const SIGNED_AT: u64 = 1_798_765_432;
    /// A body, and what `whsec_made_up` signs it with at [`SIGNED_AT`], as
    /// Python's `hmac` computes it.
    const BODY: &str = r#"{"id":"evt_1","type":"refund.updated","livemode":false,"data":{"object":{"id":"re_1"}}}"#;
    const MAC: &str = "fd3aa8d9b0a59e424e2956a25711cb905ba0e2a10e50d080a2c0acf314f2bd36";

    fn stripe(secrets: &[&str]) -> Stripe {
        let secrets = secrets.iter().map(|text| WebhookSecret::new(text).unwrap());
        let key = SecretKey::new("sk_test_made_up").unwrap();
        Stripe::with_base("http://127.0.0.1:1", key, secrets.collect()).unwrap()
    }

    #[test]
    fn only_a_body_that_a_secret_in_use_signed_lately_is_an_event() {
        let other = "0".repeat(64);
        let late = MAX_AGE.as_secs() + 1;
        let header = format!("t={SIGNED_AT},v1={MAC}");
        let changing: &[&str] = &["whsec_new", "whsec_made_up"];
        let one: &[&str] = &["whsec_made_up"];
        for (secrets, body, header, now, is_event) in [
            (one, BODY, header.clone(), SIGNED_AT, true),
            // As Stripe's page shows it, with what no secret signed.
            (
                one,
                BODY,
                format!("t={SIGNED_AT},v1={other},v1={MAC},v0={other},secret=whsec_x,payload=a2"),
                SIGNED_AT,
                true,
            ),
            (changing, BODY, header.clone(), SIGNED_AT, true),
            (one, BODY, header.clone(), SIGNED_AT + late - 1, true),
            (one, BODY, header.clone(), SIGNED_AT + late, false),
            (one, BODY, header.clone(), SIGNED_AT - late, false),
            (&["whsec_new"], BODY, header.clone(), SIGNED_AT, false),
            (&[], BODY, header.clone(), SIGNED_AT, false),
            (
                one,
                &BODY.replace("re_1", "re_2"),
                header.clone(),
                SIGNED_AT,
                false,
            ),
            (
                one,
                BODY,
                format!("t={},v1={MAC}", SIGNED_AT + 1),
                SIGNED_AT,
                false,
            ),
            (
                one,
                BODY,
                format!("t={SIGNED_AT},v0={MAC}"),
                SIGNED_AT,
                false,
            ),
            (one, BODY, format!("v1={MAC}"), SIGNED_AT, false),
            (one, BODY, String::new(), SIGNED_AT, false),
        ] {
            let at = Duration::from_secs(now);
            let read = stripe(secrets).verify_at(body.as_bytes(), &header, at);
            let expected = VerifiedWebhook {
                id: WebhookEventId::new("evt_1".to_owned()),
                event: WebhookEvent::RefundChanged(RefundId::new("re_1".to_owned())),
            };
            assert_eq!(read.ok(), is_event.then_some(expected), "{header} at {now}");
        }
    }

    #[test]
    fn a_webhook_secret_never_prints_and_is_none_of_another_kind() {
        let secret = WebhookSecret::new("whsec_made_up").unwrap();
        assert!(!format!("{secret:?}").contains("made_up"));
        for text in ["", "whsec_", "sk_test_made_up", "whsec_made up"] {
            assert_eq!(
                WebhookSecret::new(text).err(),
                Some(SetupError::WebhookSecret)
            );
        }
    }

    #[test]
    fn an_event_names_the_object_to_read_and_whose_it_is() {
        use WebhookEvent as Of;
        let example = include_str!("../tests/bodies/event.json");
        let example: Value = serde_json::from_str(example).unwrap();
        let event = |kind: &str, account: Option<&str>, object: Value| {
            let mut sent = example.clone();
            sent["type"] = json!(kind);
            sent["account"] = json!(account);
            sent["data"]["object"] = object;
            let event: Event = serde_json::from_value(sent).unwrap();
            event.about()
        };
        let account = || ConnectedAccountId::new("acct_1".to_owned());
        let payout = |owner| Of::PayoutChanged {
            owner,
            payout_id: PayoutId::new("x_1".to_owned()),
        };
        let subscription = || {
            Some(Of::SubscriptionChanged(SubscriptionId::new(
                "sub_1".to_owned(),
            )))
        };
        let invoice = json!({"id": "in_1", "parent":
            {"type": "subscription_details", "subscription_details": {"subscription": "sub_1"}}});
        for (kind, expected) in [
            (
                "checkout.session.completed",
                Some(Of::CheckoutChanged(CheckoutId::new("x_1".to_owned()))),
            ),
            (
                "checkout.session.expired",
                Some(Of::CheckoutChanged(CheckoutId::new("x_1".to_owned()))),
            ),
            (
                "refund.failed",
                Some(Of::RefundChanged(RefundId::new("x_1".to_owned()))),
            ),
            (
                "charge.dispute.funds_withdrawn",
                Some(Of::DisputeChanged(DisputeId::new("x_1".to_owned()))),
            ),
            ("payout.paid", Some(payout(BalanceOwner::Platform))),
            ("charge.succeeded", None),
            ("setup_intent.created", None),
        ] {
            assert_eq!(event(kind, None, json!({"id": "x_1"})), expected, "{kind}");
        }
        let group = json!({"id": "tr_1", "transfer_group": "payment"});
        assert_eq!(
            event("transfer.reversed", None, group),
            Some(Of::TransferChanged("payment".to_owned()))
        );
        assert_eq!(
            event(
                "customer.subscription.deleted",
                None,
                json!({"id": "sub_1"})
            ),
            subscription()
        );
        assert_eq!(event("invoice.paid", None, invoice.clone()), subscription());
        assert_eq!(
            event("invoice.payment_failed", None, invoice.clone()),
            subscription()
        );
        assert_eq!(event("invoice.created", None, invoice), None);
        for (kind, expected) in [
            ("account.updated", Some(Of::AccountChanged(account()))),
            (
                "account.application.deauthorized",
                Some(Of::AccountChanged(account())),
            ),
            (
                "account.external_account.updated",
                Some(Of::AccountChanged(account())),
            ),
            (
                "payout.failed",
                Some(payout(BalanceOwner::Connected(account()))),
            ),
            // A gift to somebody's own shop is no business of the hub's.
            ("checkout.session.completed", None),
        ] {
            assert_eq!(
                event(kind, Some("acct_1"), json!({"id": "x_1"})),
                expected,
                "{kind}"
            );
        }
    }

    #[test]
    fn an_event_of_the_other_mode_is_about_nothing() {
        let body = BODY.replace("false", "true");
        let secret = WebhookSecret::new("whsec_made_up").unwrap();
        let signed = hmac::sign(&secret.0, format!("{SIGNED_AT}.{body}").as_bytes());
        let header = format!("t={SIGNED_AT},v1={}", ws_core::hex(signed.as_ref()));
        let at = Duration::from_secs(SIGNED_AT);
        let read = stripe(&["whsec_made_up"]).verify_at(body.as_bytes(), &header, at);
        assert_eq!(read.unwrap().event, WebhookEvent::Other);
    }
}
