//! The calls that change something. Each names its page under
//! `docs.stripe.com/api/`.

use serde::Deserialize;
use ws_core::{AccountHolder, ConnectedAccountId, ProviderError};

use crate::model::REFERENCE;
use crate::{Form, Stripe, malformed, word};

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
            .post("/v1/accounts", form, Some(idempotency_key))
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
        let link: Link = self.post("/v1/account_links", form, None).await?;
        web(link.url)
    }
}

/// An address to send a browser to.
fn web(url: String) -> Result<String, ProviderError> {
    let is_web = url.starts_with("https://");
    is_web.then_some(url).ok_or_else(malformed)
}
