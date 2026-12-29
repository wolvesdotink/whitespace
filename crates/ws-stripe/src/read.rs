//! The calls that read. Each names its page under `docs.stripe.com/api/`.

use tokio::time::Instant;
use ws_core::{
    BalanceOwner, BalanceTransaction, Charge, ChargeId, Checkout, CheckoutId, ConnectedAccount,
    ConnectedAccountId, Currency, Dispute, DisputeId, Payout, PayoutId, ProviderError, Refund,
    RefundId, Transfer,
};

use crate::act::SESSIONS;
use crate::model::{
    SentAccount, SentBalance, SentBank, SentCharge, SentCheckout, SentDispute, SentMovement,
    SentPayout, SentRefund, SentReversal, SentTransfer,
};
use crate::{Stripe, in_time, on, same, word};

/// Every call fails with a [`ProviderError`], as
/// [`PaymentProvider`](ws_core::PaymentProvider) says.
impl Stripe {
    /// Reads a connected account (`accounts/retrieve`).
    pub async fn read_connected_account(
        &self,
        id: &ConnectedAccountId,
    ) -> Result<ConnectedAccount, ProviderError> {
        let path = format!("/v1/accounts/{}", word(id.as_str())?);
        let deadline = in_time();
        let account: SentAccount = self.get(&path, None, deadline).await?;
        let account = self.with_banks(account, deadline).await?;
        same(account.id == *id, account)
    }

    /// Lists the connected accounts created after `created_after`
    /// (`accounts/list`).
    pub async fn list_connected_accounts(
        &self,
        created_after: i64,
    ) -> Result<Vec<ConnectedAccount>, ProviderError> {
        let path = format!("/v1/accounts?created[gt]={created_after}&limit=100");
        let deadline = in_time();
        let mut accounts = Vec::new();
        for sent in self.list(&path, None, deadline).await? {
            accounts.push(self.with_banks(sent, deadline).await?);
        }
        Ok(accounts)
    }

    /// Reads `account` with all its bank accounts
    /// (`external_accounts/list`): the account names only the first ones.
    async fn with_banks(
        &self,
        mut account: SentAccount,
        deadline: Instant,
    ) -> Result<ConnectedAccount, ProviderError> {
        if let Some(banks) = &mut account.external_accounts
            && banks.has_more
        {
            let id = word(&account.id)?;
            let path = format!("/v1/accounts/{id}/external_accounts?limit=100");
            banks.data = self.list::<SentBank>(&path, None, deadline).await?;
        }
        Ok(account.read())
    }

    /// Reads a Checkout session (`checkout/sessions/retrieve`), and gives the
    /// subscription that it began an end if it has none.
    pub async fn read_checkout(&self, id: &CheckoutId) -> Result<Checkout, ProviderError> {
        let path = format!("{SESSIONS}/{}?expand[]=payment_intent", word(id.as_str())?);
        let deadline = in_time();
        let session: SentCheckout = self.get(&path, None, deadline).await?;
        if let Some(subscription) = session.paid_subscription() {
            self.with_end(subscription, deadline).await?;
        }
        let month = match session.paid_invoice() {
            Some(invoice) => Some(self.charge_of(invoice, deadline).await?),
            None => None,
        };
        let checkout = session.read(month)?;
        same(checkout.id == *id, checkout)
    }

    /// Reads a charge (`charges/retrieve`), and gives that of a month the
    /// group of its month if it has none yet.
    pub async fn read_charge(&self, id: &ChargeId) -> Result<Charge, ProviderError> {
        let path = format!(
            "/v1/charges/{}?expand[]=balance_transaction",
            word(id.as_str())?
        );
        let deadline = in_time();
        let mut charge: SentCharge = self.get(&path, None, deadline).await?;
        if charge.transfer_group.is_none() {
            charge = self.grouped(charge, deadline).await?;
        }
        let charge = charge.read()?;
        same(charge.id == *id, charge)
    }

    /// Lists the transfers of `transfer_group` (`transfers/list`), each with
    /// all its reversals (`transfer_reversals/list`): a transfer names only
    /// the ten newest.
    pub async fn list_transfers(
        &self,
        transfer_group: &str,
    ) -> Result<Vec<Transfer>, ProviderError> {
        let is_plain = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_');
        // The hub's groups are its payments' ids. An empty one would list the
        // transfers of every payment.
        if transfer_group.is_empty() || !transfer_group.bytes().all(is_plain) {
            return Err(ProviderError::Refused("no group of the hub's".to_owned()));
        }
        let deadline = in_time();
        let path = format!("/v1/transfers?transfer_group={transfer_group}&limit=100");
        let mut transfers = Vec::new();
        for mut sent in self.list::<SentTransfer>(&path, None, deadline).await? {
            if sent.reversals.has_more {
                let path = format!("/v1/transfers/{}/reversals?limit=100", word(&sent.id)?);
                sent.reversals.data = self.list::<SentReversal>(&path, None, deadline).await?;
            }
            transfers.extend(sent.read()?);
        }
        Ok(transfers)
    }

    /// Reads a refund (`refunds/retrieve`).
    pub async fn read_refund(&self, id: &RefundId) -> Result<Refund, ProviderError> {
        let path = format!("/v1/refunds/{}", word(id.as_str())?);
        let refund: SentRefund = self.get(&path, None, in_time()).await?;
        let refund = refund.read()?;
        same(refund.id == *id, refund)
    }

    /// Lists the refunds created after `created_after` (`refunds/list`).
    pub async fn list_refunds(&self, created_after: i64) -> Result<Vec<Refund>, ProviderError> {
        let path = format!("/v1/refunds?created[gt]={created_after}&limit=100");
        let refunds: Vec<SentRefund> = self.list(&path, None, in_time()).await?;
        refunds.into_iter().map(SentRefund::read).collect()
    }

    /// Reads a dispute (`disputes/retrieve`).
    pub async fn read_dispute(&self, id: &DisputeId) -> Result<Dispute, ProviderError> {
        let path = format!("/v1/disputes/{}", word(id.as_str())?);
        let dispute: SentDispute = self.get(&path, None, in_time()).await?;
        let dispute = dispute.read()?;
        same(dispute.id == *id, dispute)
    }

    /// Lists the disputes created after `created_after` (`disputes/list`), few
    /// at a time: each can hold much evidence.
    pub async fn list_disputes(&self, created_after: i64) -> Result<Vec<Dispute>, ProviderError> {
        let path = format!("/v1/disputes?created[gt]={created_after}&limit=10");
        let disputes: Vec<SentDispute> = self.list(&path, None, in_time()).await?;
        disputes.into_iter().map(SentDispute::read).collect()
    }

    /// The available balance of `owner` in minor units of `currency`
    /// (`balance/balance_retrieve`).
    pub async fn read_available_balance(
        &self,
        owner: &BalanceOwner,
        currency: Currency,
    ) -> Result<i64, ProviderError> {
        let balance: SentBalance = self.get("/v1/balance", on(owner), in_time()).await?;
        Ok(balance.read(currency))
    }

    /// Lists the platform's balance transactions created after
    /// `created_after` (`balance_transactions/list`).
    pub async fn list_balance_transactions(
        &self,
        created_after: i64,
    ) -> Result<Vec<BalanceTransaction>, ProviderError> {
        let path = format!("/v1/balance_transactions?created[gt]={created_after}&limit=100");
        let moved: Vec<SentMovement> = self.list(&path, None, in_time()).await?;
        moved.into_iter().map(SentMovement::read).collect()
    }

    /// Reads a payout of `owner` (`payouts/retrieve`).
    pub async fn read_payout(
        &self,
        owner: &BalanceOwner,
        id: &PayoutId,
    ) -> Result<Payout, ProviderError> {
        let path = format!("/v1/payouts/{}", word(id.as_str())?);
        let payout: SentPayout = self.get(&path, on(owner), in_time()).await?;
        let payout = payout.read()?;
        same(payout.id == *id, payout)
    }

    /// Lists the payouts of `owner` created after `created_after`
    /// (`payouts/list`).
    pub async fn list_payouts(
        &self,
        owner: &BalanceOwner,
        created_after: i64,
    ) -> Result<Vec<Payout>, ProviderError> {
        let path = format!("/v1/payouts?created[gt]={created_after}&limit=100");
        let payouts: Vec<SentPayout> = self.list(&path, on(owner), in_time()).await?;
        payouts.into_iter().map(SentPayout::read).collect()
    }
}
