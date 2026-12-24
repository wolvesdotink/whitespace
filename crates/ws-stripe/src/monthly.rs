//! Monthly support as a Stripe subscription with an end.
//!
//! `cancel_at` is the end of the last month the hub asked for. Asking for
//! another one moves it by a month in one call, so a hub that is away charges
//! nobody beyond the month it had asked for. Checkout cannot set an end: the
//! first read of the paid session or of the subscription does, and until then
//! Stripe would charge each month.
//!
//! A subscription's charges carry no `transfer_group`. The group of a month
//! stands in the subscription's metadata, which Stripe copies into the
//! month's invoice when it makes that; from there it goes onto the charge.

use std::collections::HashMap;

use serde::Deserialize;
use time::{Date, Month, OffsetDateTime};
use tokio::time::Instant;
use ws_core::{ChargeId, PaymentSubscription, ProviderError, SubscriptionId, SubscriptionState};

use crate::model::{List, SentCharge};
use crate::{Form, Stripe, in_time, malformed, same, word};

/// The metadata that holds the `transfer_group` of the newest month asked for.
pub(crate) const GROUP: &str = "transfer_group";
/// The metadata that holds when the month before it ends.
const AFTER: &str = "after";

#[derive(Deserialize)]
pub(crate) struct SentSubscription {
    id: String,
    status: String,
    billing_cycle_anchor: i64,
    cancel_at: Option<i64>,
    items: List<Item>,
    metadata: HashMap<String, String>,
}

#[derive(Deserialize)]
struct Item {
    current_period_end: i64,
}

#[derive(Deserialize)]
struct Invoice {
    id: String,
    parent: Option<Parent>,
    lines: List<Line>,
}

#[derive(Deserialize)]
struct Parent {
    subscription_details: Option<Details>,
}

#[derive(Deserialize)]
struct Details {
    metadata: Option<HashMap<String, String>>,
}

#[derive(Deserialize)]
struct Line {
    period: Period,
}

#[derive(Deserialize)]
struct Period {
    end: i64,
}

/// What ties a payment to an invoice, with the payment expanded.
#[derive(Deserialize)]
struct InvoicePayment {
    payment: Payment,
}

/// The same without.
#[derive(Deserialize)]
struct Paid {
    invoice: String,
}

#[derive(Deserialize)]
struct Payment {
    payment_intent: Option<Intent>,
}

#[derive(Deserialize)]
struct Intent {
    latest_charge: Option<String>,
}

impl SentSubscription {
    fn state(&self) -> SubscriptionState {
        match self.status.as_str() {
            "active" => SubscriptionState::Active,
            // The account can be set to leave it `unpaid`, which charges as
            // little as an end.
            "canceled" | "incomplete_expired" | "unpaid" => SubscriptionState::Ended,
            _ => SubscriptionState::Failing,
        }
    }

    fn period_end(&self) -> Result<i64, ProviderError> {
        let item = self.items.data.first().ok_or_else(malformed)?;
        Ok(item.current_period_end)
    }
}

/// Every call fails with a [`ProviderError`], as
/// [`PaymentProvider`](ws_core::PaymentProvider) says.
impl Stripe {
    /// Reads a subscription (`subscriptions/retrieve`) with its newest paid
    /// month (`invoices/list`, `invoice-payment/list`), and gives it an end if
    /// it has none.
    pub async fn read_subscription(
        &self,
        id: &SubscriptionId,
    ) -> Result<PaymentSubscription, ProviderError> {
        let deadline = in_time();
        let sent = self.with_end(id.as_str(), deadline).await?;
        self.paid_month(sent, deadline).await
    }

    /// A subscription, which ends with the month that runs if it had no end
    /// (`subscriptions/update`).
    pub(crate) async fn with_end(
        &self,
        id: &str,
        deadline: Instant,
    ) -> Result<SentSubscription, ProviderError> {
        let sent = self.subscription(id, deadline).await?;
        if sent.cancel_at.is_some() || sent.state() == SubscriptionState::Ended {
            return Ok(sent);
        }
        let path = format!("/v1/subscriptions/{}", word(id)?);
        let form = ending(sent.period_end()?);
        self.post(&path, None, form, None, deadline).await
    }

    /// Lets the month after `paid_until` be charged (`subscriptions/update`).
    pub async fn renew_subscription(
        &self,
        id: &SubscriptionId,
        paid_until: i64,
        transfer_group: &str,
    ) -> Result<(), ProviderError> {
        let deadline = in_time();
        let sent = self.subscription(id.as_str(), deadline).await?;
        let refused = |why: &str| Err(ProviderError::Refused(why.to_owned()));
        if sent.metadata.get(AFTER) == Some(&paid_until.to_string()) {
            return match sent.metadata.get(GROUP) {
                Some(group) if group == transfer_group => Ok(()),
                _ => refused("the month has another group"),
            };
        }
        if sent.state() != SubscriptionState::Active || sent.period_end()? != paid_until {
            return refused("the month cannot be renewed");
        }
        let end = month_after(sent.billing_cycle_anchor, paid_until).ok_or_else(malformed)?;
        let form = ending(end)
            .with(&format!("metadata[{GROUP}]"), transfer_group)
            .with(&format!("metadata[{AFTER}]"), &paid_until.to_string());
        let path = format!("/v1/subscriptions/{}", word(id.as_str())?);
        let sent: SentSubscription = self.post(&path, None, form, None, deadline).await?;
        (sent.cancel_at == Some(end))
            .then_some(())
            .ok_or_else(malformed)
    }

    /// Ends a subscription at once (`subscriptions/cancel`). Stripe then stops
    /// collecting the invoices that are open or about to be.
    pub async fn cancel_subscription(
        &self,
        id: &SubscriptionId,
    ) -> Result<PaymentSubscription, ProviderError> {
        let deadline = in_time();
        let path = format!("/v1/subscriptions/{}", word(id.as_str())?);
        match self.delete::<SentSubscription>(&path, deadline).await {
            // One that ended before is no longer there to be ended, but can
            // be read.
            Ok(_) | Err(ProviderError::NotFound) => {}
            Err(error) => return Err(error),
        }
        let sent = self.subscription(id.as_str(), deadline).await?;
        if sent.state() != SubscriptionState::Ended {
            return Err(malformed());
        }
        self.paid_month(sent, deadline).await
    }

    async fn subscription(
        &self,
        id: &str,
        deadline: Instant,
    ) -> Result<SentSubscription, ProviderError> {
        let path = format!("/v1/subscriptions/{}", word(id)?);
        let sent: SentSubscription = self.get(&path, None, deadline).await?;
        same(sent.id == id, sent)
    }

    /// The newest month that is paid. A month begins about an hour before it
    /// is charged, so the subscription's own dates do not say.
    async fn paid_month(
        &self,
        sent: SentSubscription,
        deadline: Instant,
    ) -> Result<PaymentSubscription, ProviderError> {
        let id = word(&sent.id)?;
        let path = format!("/v1/invoices?subscription={id}&status=paid&limit=1");
        let paid: List<Invoice> = self.get(&path, None, deadline).await?;
        let paid = paid.data.into_iter().next().ok_or_else(malformed)?;
        let ends = paid.lines.data.iter().map(|line| line.period.end);
        let paid_until = ends.max().ok_or_else(malformed)?;
        Ok(PaymentSubscription {
            charge_id: self.charge_of(&paid.id, deadline).await?,
            state: sent.state(),
            paid_until,
            id: SubscriptionId::new(sent.id),
        })
    }

    /// The charge that paid an invoice (`invoice-payment/list`).
    pub(crate) async fn charge_of(
        &self,
        invoice: &str,
        deadline: Instant,
    ) -> Result<ChargeId, ProviderError> {
        let invoice = word(invoice)?;
        let path = format!(
            "/v1/invoice_payments?invoice={invoice}&status=paid&limit=1\
             &expand[]=data.payment.payment_intent"
        );
        let paid: List<InvoicePayment> = self.get(&path, None, deadline).await?;
        let paid = paid.data.into_iter().next();
        let charge = paid.and_then(|paid| paid.payment.payment_intent?.latest_charge);
        charge.map(ChargeId::new).ok_or_else(malformed)
    }

    /// A charge of a month that has no group yet, with the group of its
    /// invoice (`charges/update`). A charge without an invoice stays as it is.
    pub(crate) async fn grouped(
        &self,
        charge: SentCharge,
        deadline: Instant,
    ) -> Result<SentCharge, ProviderError> {
        let Some(intent) = charge.payment_intent.as_deref() else {
            return Ok(charge);
        };
        let path = format!(
            "/v1/invoice_payments?payment[type]=payment_intent\
             &payment[payment_intent]={}&limit=1",
            word(intent)?
        );
        let paid: List<Paid> = self.get(&path, None, deadline).await?;
        let Some(paid) = paid.data.into_iter().next() else {
            return Ok(charge);
        };
        let path = format!("/v1/invoices/{}", word(&paid.invoice)?);
        let invoice: Invoice = self.get(&path, None, deadline).await?;
        let details = invoice
            .parent
            .and_then(|parent| parent.subscription_details);
        let group = details.and_then(|details| details.metadata?.remove(GROUP));
        let Some(group) = group else {
            return Ok(charge);
        };
        let path = format!("/v1/charges/{}", word(&charge.id)?);
        let form = Form::default()
            .with("transfer_group", &group)
            .with("expand[0]", "balance_transaction");
        self.post(&path, None, form, None, deadline).await
    }
}

/// Ends a subscription at `at`, the end of one of its months, so that no part
/// of a month is left to charge or to credit.
fn ending(at: i64) -> Form {
    Form::default()
        .with("cancel_at", &at.to_string())
        .with("proration_behavior", "none")
}

/// The end of the month that begins at `start`, one of the ends of a
/// subscription whose months are counted from `anchor`: on the same day of
/// the month and at the same time as `anchor`, or on the last day of a month
/// that has no such day.
fn month_after(anchor: i64, start: i64) -> Option<i64> {
    let anchor = OffsetDateTime::from_unix_timestamp(anchor).ok()?;
    let start = OffsetDateTime::from_unix_timestamp(start).ok()?;
    let on = |year: i32, month: Month| {
        let day = anchor.day().min(month.length(year));
        let date = Date::from_calendar_date(year, month, day).ok()?;
        Some(date.with_time(anchor.time()).assume_utc().unix_timestamp())
    };
    let (year, month) = (start.year(), start.month());
    if on(year, month)? != start.unix_timestamp() {
        return None;
    }
    let next = month.next();
    let year = if next == Month::January {
        year.checked_add(1)?
    } else {
        year
    };
    on(year, next)
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;

    #[test]
    fn a_month_ends_on_the_day_the_first_began_or_on_the_last_one() {
        let anchor = datetime!(2027-01-31 10:20:30 UTC);
        let ends = [
            anchor,
            datetime!(2027-02-28 10:20:30 UTC),
            datetime!(2027-03-31 10:20:30 UTC),
            datetime!(2027-04-30 10:20:30 UTC),
        ];
        let after = |at: OffsetDateTime| month_after(anchor.unix_timestamp(), at.unix_timestamp());
        for pair in ends.windows(2) {
            assert_eq!(
                after(pair[0]),
                Some(pair[1].unix_timestamp()),
                "{}",
                pair[0]
            );
        }
        let december = datetime!(2027-12-31 10:20:30 UTC);
        let january = datetime!(2028-01-31 10:20:30 UTC);
        assert_eq!(after(december), Some(january.unix_timestamp()));
        assert_eq!(
            after(january),
            Some(datetime!(2028-02-29 10:20:30 UTC).unix_timestamp())
        );
        // No end of a month of this subscription.
        assert_eq!(after(datetime!(2027-03-30 10:20:30 UTC)), None);
        assert_eq!(after(datetime!(2027-03-31 10:20:31 UTC)), None);
    }
}
