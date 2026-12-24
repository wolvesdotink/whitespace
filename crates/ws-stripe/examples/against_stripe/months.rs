//! Monthly support: a page that begins one, and months that pass on a clock of
//! Stripe's.

use time::{Date, Month, OffsetDateTime};
use ws_core::{CheckoutState, PaymentSubscription, SubscriptionId, SubscriptionState};
use ws_fetch::Method;

use crate::{Error, Page, Run, ask, euros, now, text, until};

const DAY: i64 = 24 * 60 * 60;

struct Support {
    customer: String,
    /// As the hub read it before it asked for the second month.
    first: PaymentSubscription,
    /// The group of the second month.
    group: String,
    /// The time that Stripe counted its months from when it began.
    anchor: Option<i64>,
}

impl Run {
    pub(crate) async fn monthly_page(&self, page: &mut Page) -> Result<(), Error> {
        let (group, session) = self.checkout("monthly page", true).await?;
        ask("Pay there with the card 4242 4242 4242 4242")?;
        let read = self.stripe.read_checkout(&session.id).await?;
        let CheckoutState::Paid {
            subscription: Some(id),
            ..
        } = read.state
        else {
            page.put(
                "begins",
                false,
                "the page is not paid, or began no subscription",
            );
            return Ok(());
        };
        let support = self
            .plain(Method::GET, &format!("/v1/subscriptions/{id}"), &[])
            .await?;
        let what = format!("it is cancelled at {}", support["cancel_at"]);
        page.put("ends", support["cancel_at"].is_i64(), what);
        let ended = self.stripe.cancel_subscription(&id).await?;
        let charge = self.stripe.read_charge(&ended.charge_id).await?;
        let what = format!("{}, group {:?}", charge.amount, charge.transfer_group);
        page.put("begins", charge.transfer_group == Some(group), what);
        Ok(())
    }

    /// Supports on clocks of Stripe's that this program moves.
    pub(crate) async fn months(&self, page: &mut Page) -> Result<(), Error> {
        let clock = &self.clock(now()).await?;
        let price = [
            ("currency", "eur"),
            ("unit_amount", "700"),
            ("recurring[interval]", "month"),
            ("product_data[name]", "Support"),
        ];
        let price = self.plain(Method::POST, "/v1/prices", &price).await?;
        let price = text(&price, "id")?;

        let good = self.support("good", clock, price).await?;
        let failing = self.support("failing", clock, price).await?;
        let given_up = self.support("given up", clock, price).await?;
        for support in [&failing, &given_up] {
            self.default_card(&support.customer, "pm_card_chargeCustomerFail")
                .await?;
        }

        // The invoice of a month is charged about an hour after it is made.
        let month = good.first.paid_until;
        self.advance(clock, month + 2 * DAY).await?;
        let second = self.stripe.read_subscription(&good.first.id).await?;
        let charge = self.stripe.read_charge(&second.charge_id).await?;
        let is_new = second.state == SubscriptionState::Active && second.paid_until > month;
        let is_whole = charge.amount == euros(7) && charge.transfer_group == Some(good.group);
        let what = format!(
            "{:?}, {}, group {:?}",
            second.state, charge.amount, charge.transfer_group
        );
        page.put("month", is_new && is_whole, what);

        let read = self.stripe.read_subscription(&failing.first.id).await?;
        let ended = self.stripe.cancel_subscription(&failing.first.id).await?;
        let path = format!("/v1/invoices?subscription={}&limit=1", failing.first.id);
        let invoices = self.plain(Method::GET, &path, &[]).await?;
        let invoice = &invoices["data"][0];
        let is_quiet = invoice["status"] != "paid"
            && invoice["auto_advance"] == false
            && invoice["next_payment_attempt"].is_null();
        let is_shown = read.state == SubscriptionState::Failing
            && ended.state == SubscriptionState::Ended
            && is_quiet;
        let what = format!(
            "{:?}, then {:?}. Its invoice is {}, next try {}",
            read.state, ended.state, invoice["status"], invoice["next_payment_attempt"]
        );
        page.put("cancel", is_shown, what);

        // The hub's own end comes a month after `month`, so it cannot be the
        // one seen here.
        self.advance(clock, month + 25 * DAY).await?;
        let read = self.stripe.read_subscription(&given_up.first.id).await?;
        let what = match read.state {
            SubscriptionState::Ended => "it ended within 25 days".to_owned(),
            other => format!("{other:?} after 25 days. See \"Billing\" in the README"),
        };
        page.put("gives up", read.state == SubscriptionState::Ended, what);

        self.advance(clock, second.paid_until + 2 * DAY).await?;
        let last = self.stripe.read_subscription(&good.first.id).await?;
        let is_over = last.state == SubscriptionState::Ended && last.charge_id == second.charge_id;
        let what = format!("{:?}, last paid until {}", last.state, last.paid_until);
        page.put("unasked", is_over, what);
        self.last_day(price, page).await
    }

    /// Two months of a support that begins on 31 January. The first ends on
    /// the last day of February, on which the hub's end for it lies too.
    async fn last_day(&self, price: &str, page: &mut Page) -> Result<(), Error> {
        let year = OffsetDateTime::now_utc().year() + 1;
        let start = Date::from_calendar_date(year, Month::January, 31)?.with_hms(12, 0, 0)?;
        let clock = &self.clock(start.assume_utc().unix_timestamp()).await?;
        let support = self.support("last day", clock, price).await?;
        let id = &support.first.id;
        let path = format!("/v1/subscriptions/{id}");
        let asked = self.plain(Method::GET, &path, &[]).await?;
        let anchor = asked["billing_cycle_anchor"].as_i64();

        self.advance(clock, support.first.paid_until + 2 * DAY)
            .await?;
        let second = self.stripe.read_subscription(id).await?;
        let charge = self.stripe.read_charge(&second.charge_id).await?;
        let end = OffsetDateTime::from_unix_timestamp(second.paid_until)?.date();
        let is_kept = anchor.is_some() && anchor == support.anchor;
        let is_whole = charge.amount == euros(7) && (end.month(), end.day()) == (Month::March, 31);
        let what = format!(
            "its months count from {anchor:?}, and from {:?} before. The second took {} to {end}",
            support.anchor, charge.amount
        );
        page.put("last day", is_kept && is_whole, what);
        Ok(())
    }

    async fn clock(&self, at: i64) -> Result<String, Error> {
        let (path, at) = ("/v1/test_helpers/test_clocks", at.to_string());
        let clock = self
            .plain(Method::POST, path, &[("frozen_time", at.as_str())])
            .await?;
        Ok(text(&clock, "id")?.to_owned())
    }

    /// A support on `clock` that began as Stripe's page would begin it, with
    /// its second month asked for.
    async fn support(&self, name: &str, clock: &str, price: &str) -> Result<Support, Error> {
        let customer = [("test_clock", clock)];
        let customer = self.plain(Method::POST, "/v1/customers", &customer).await?;
        let customer = text(&customer, "id")?.to_owned();
        self.default_card(&customer, "pm_card_visa").await?;
        let (first, group) = (self.name(name), self.name(&format!("{name} 2")));
        let made = [
            ("customer", customer.as_str()),
            ("items[0][price]", price),
            ("metadata[transfer_group]", first.as_str()),
        ];
        let made = self.plain(Method::POST, "/v1/subscriptions", &made).await?;
        let id = SubscriptionId::new(text(&made, "id")?.to_owned());
        let first = self.stripe.read_subscription(&id).await?;
        self.stripe
            .renew_subscription(&id, first.paid_until, &group)
            .await?;
        Ok(Support {
            customer,
            first,
            group,
            anchor: made["billing_cycle_anchor"].as_i64(),
        })
    }

    async fn default_card(&self, customer: &str, card: &str) -> Result<(), Error> {
        let path = format!("/v1/payment_methods/{card}/attach");
        let card = self
            .plain(Method::POST, &path, &[("customer", customer)])
            .await?;
        let form = [(
            "invoice_settings[default_payment_method]",
            text(&card, "id")?,
        )];
        self.plain(Method::POST, &format!("/v1/customers/{customer}"), &form)
            .await?;
        Ok(())
    }

    async fn advance(&self, clock: &str, to: i64) -> Result<(), Error> {
        let path = format!("/v1/test_helpers/test_clocks/{clock}");
        let to = to.to_string();
        let form = [("frozen_time", to.as_str())];
        self.plain(Method::POST, &format!("{path}/advance"), &form)
            .await?;
        let ready = until(300, async || {
            let clock = self.plain(Method::GET, &path, &[]).await?;
            Ok((clock["status"] == "ready").then_some(()))
        });
        ready
            .await?
            .ok_or_else(|| "Stripe's clock did not arrive".into())
    }
}
