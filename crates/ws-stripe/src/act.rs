//! The calls that change something. Each names its page under
//! `docs.stripe.com/api/`.

use serde::Deserialize;
use ws_core::{
    AccountHolder, BalanceOwner, ChargeId, Checkout, CheckoutId, ConnectedAccountId,
    CreateCheckout, CreateTransfer, Money, Payout, ProviderError, Refund, Transfer, TransferId,
    TransferReversal,
};

use crate::model::{
    REFERENCE, SentCheckout, SentPayout, SentRefund, SentReversal, SentTransfer, web,
};
use crate::monthly::GROUP;
use crate::{Form, Stripe, in_time, malformed, on, same, word};

pub(crate) const SESSIONS: &str = "/v1/checkout/sessions";

/// What the supporter reads beside the amount on Stripe's page, whose
/// language the hub does not know. In German, "Support" alone is a help desk.
const PRODUCT: &str = "Support / Unterstützung";

/// An object of which the hub needs the id alone.
#[derive(Deserialize)]
struct Made {
    id: String,
}

#[derive(Deserialize)]
struct Link {
    url: String,
}

/// Every call fails with a [`ProviderError`], as
/// [`PaymentProvider`](ws_core::PaymentProvider) says.
impl Stripe {
    /// Creates a connected account (`accounts/create`) with the Express
    /// Dashboard, for which the platform pays the fees and bears the losses.
    /// Stripe asks its owner for what the law wants, pays nothing out by
    /// itself and debits no bank account of theirs.
    pub async fn create_connected_account(
        &self,
        holder: AccountHolder,
        country: &str,
        reference: &str,
        idempotency_key: &str,
    ) -> Result<ConnectedAccountId, ProviderError> {
        let mut form = Form::default()
            .with("country", country)
            .with("controller[stripe_dashboard][type]", "express")
            .with("controller[fees][payer]", "application")
            .with("controller[losses][payments]", "application")
            .with("capabilities[transfers][requested]", "true")
            .with("settings[payouts][schedule][interval]", "manual")
            .with("settings[payouts][debit_negative_balances]", "false")
            .with(&format!("metadata[{REFERENCE}]"), reference);
        // Which kind of organisation it is, Stripe's form asks: nobody can
        // change it after the first link.
        if holder == AccountHolder::Person {
            form = form.with("business_type", "individual");
        }
        let made: Made = self
            .post("/v1/accounts", None, form, Some(idempotency_key), in_time())
            .await?;
        Ok(ConnectedAccountId::new(made.id))
    }

    /// Creates an onboarding link (`account_links/create`).
    pub async fn create_account_link(
        &self,
        id: &ConnectedAccountId,
        return_url: &str,
        refresh_url: &str,
    ) -> Result<String, ProviderError> {
        let form = Form::default()
            .with("account", word(id.as_str())?)
            .with("type", "account_onboarding")
            .with("return_url", return_url)
            .with("refresh_url", refresh_url);
        let link: Link = self
            .post("/v1/account_links", None, form, None, in_time())
            .await?;
        web(link.url)
    }

    /// Creates a hosted Checkout session (`checkout/sessions/create`) that
    /// takes cards alone, and wallets that hold them: other ways to pay
    /// settle later or fail later.
    pub async fn create_checkout(
        &self,
        params: &CreateCheckout,
    ) -> Result<Checkout, ProviderError> {
        let price = "line_items[0][price_data]";
        let currency = params.amount.currency().code().to_ascii_lowercase();
        let form = Form::default()
            .with("allowed_payment_method_types[0]", "card")
            .with("line_items[0][quantity]", "1")
            .with(&format!("{price}[currency]"), &currency)
            .with(
                &format!("{price}[unit_amount]"),
                &params.amount.amount().to_string(),
            )
            .with(&format!("{price}[product_data][name]"), PRODUCT)
            .with("expires_at", &params.expires_at.to_string())
            .with("success_url", &params.success_url)
            .with("cancel_url", &params.cancel_url)
            .with("expand[0]", "payment_intent");
        let form = if params.monthly {
            // The charges of a subscription take no group here.
            let group = format!("subscription_data[metadata][{GROUP}]");
            form.with("mode", "subscription")
                .with(&format!("{price}[recurring][interval]"), "month")
                .with(&group, &params.transfer_group)
        } else {
            let group = "payment_intent_data[transfer_group]";
            form.with("mode", "payment")
                .with(group, &params.transfer_group)
        };
        let sent: SentCheckout = self.post(SESSIONS, None, form, None, in_time()).await?;
        // Nobody opens a session whose answer is dropped.
        if sent.total()? != params.amount {
            return Err(malformed());
        }
        // What the hub allows is a filter to Stripe, not an order.
        if !sent.takes_cards_alone() {
            let why = "the page does not take cards alone";
            return Err(ProviderError::Transient(why.to_owned()));
        }
        sent.read(None)
    }

    /// Expires an open Checkout session (`checkout/sessions/expire`).
    pub async fn expire_checkout(&self, id: &CheckoutId) -> Result<Checkout, ProviderError> {
        let path = format!("{SESSIONS}/{}/expire", word(id.as_str())?);
        let form = Form::default().with("expand[0]", "payment_intent");
        let sent: SentCheckout = self.post(&path, None, form, None, in_time()).await?;
        let checkout = sent.read(None)?;
        same(checkout.id == *id, checkout)
    }

    /// Refunds the full charge (`refunds/create`).
    pub async fn create_refund(
        &self,
        charge_id: &ChargeId,
        idempotency_key: &str,
    ) -> Result<Refund, ProviderError> {
        let form = Form::default().with("charge", word(charge_id.as_str())?);
        let sent: SentRefund = self
            .post("/v1/refunds", None, form, Some(idempotency_key), in_time())
            .await?;
        let refund = sent.read()?;
        same(refund.charge_id == *charge_id, refund)
    }

    /// Creates a transfer (`transfers/create`).
    pub async fn create_transfer(
        &self,
        params: &CreateTransfer,
    ) -> Result<Transfer, ProviderError> {
        let mut form = amount(params.amount)
            .with("destination", params.destination.as_str())
            .with("source_transaction", params.source_transaction.as_str())
            .with("transfer_group", &params.transfer_group);
        for (name, value) in &params.metadata {
            form = form.with(&format!("metadata[{}]", word(name)?), value);
        }
        let key = Some(params.idempotency_key.as_str());
        let sent: SentTransfer = self
            .post("/v1/transfers", None, form, key, in_time())
            .await?;
        let transfer = sent.read()?.ok_or_else(malformed)?;
        let is_same = transfer.amount == params.amount
            && transfer.destination == params.destination
            && transfer.source_transaction == params.source_transaction;
        same(is_same, transfer)
    }

    /// Takes `amount` of a transfer back (`transfer_reversals/create`).
    pub async fn reverse_transfer(
        &self,
        transfer_id: &TransferId,
        amount: Money,
        idempotency_key: &str,
    ) -> Result<TransferReversal, ProviderError> {
        let path = format!("/v1/transfers/{}/reversals", word(transfer_id.as_str())?);
        // The transfer has the currency.
        let form = Form::default().with("amount", &amount.amount().to_string());
        let sent: SentReversal = self
            .post(&path, None, form, Some(idempotency_key), in_time())
            .await?;
        let reversal = sent.read()?;
        let is_same = reversal.amount == amount && reversal.transfer_id == *transfer_id;
        same(is_same, reversal)
    }

    /// Pays `amount` out of the balance of `owner` to `bank`, or for the
    /// platform to the one that Stripe has for the currency
    /// (`payouts/create`).
    pub async fn create_payout(
        &self,
        owner: &BalanceOwner,
        bank: Option<&str>,
        amount: &Money,
        idempotency_key: &str,
    ) -> Result<Payout, ProviderError> {
        let mut form = self::amount(*amount);
        if let Some(bank) = bank {
            form = form.with("destination", bank);
        }
        let key = Some(idempotency_key);
        let sent: SentPayout = self
            .post("/v1/payouts", on(owner), form, key, in_time())
            .await?;
        let is_there = bank.is_none() || sent.destination.as_deref() == bank;
        let payout = sent.read()?;
        same(is_there && payout.amount == *amount, payout)
    }
}

fn amount(of: Money) -> Form {
    Form::default()
        .with("amount", &of.amount().to_string())
        .with("currency", &of.currency().code().to_ascii_lowercase())
}
