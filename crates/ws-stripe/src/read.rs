//! The calls that read. Each names its page under `docs.stripe.com/api/`.

use ws_core::{
    BalanceTransaction, Charge, ChargeId, Checkout, CheckoutId, ConnectedAccount,
    ConnectedAccountId, Dispute, DisputeId, ProviderError, Refund, RefundId, Transfer,
};

use crate::act::SESSIONS;
use crate::model::{
    SentAccount, SentCharge, SentCheckout, SentDispute, SentMovement, SentRefund, SentReversal,
    SentTransfer,
};
use crate::{Stripe, in_time, same, word};

/// Every call fails with a [`ProviderError`], as
/// [`PaymentProvider`](ws_core::PaymentProvider) says.
impl Stripe {
    /// Reads a connected account (`accounts/retrieve`).
    pub async fn read_connected_account(
        &self,
        id: &ConnectedAccountId,
    ) -> Result<ConnectedAccount, ProviderError> {
        let path = format!("/v1/accounts/{}", word(id.as_str())?);
        let account: SentAccount = self.get(&path, in_time()).await?;
        let account = account.read();
        same(account.id == *id, account)
    }

    /// Lists the connected accounts created after `created_after`
    /// (`accounts/list`).
    pub async fn list_connected_accounts(
        &self,
        created_after: i64,
    ) -> Result<Vec<ConnectedAccount>, ProviderError> {
        let path = format!("/v1/accounts?created[gt]={created_after}&limit=100");
        let accounts: Vec<SentAccount> = self.list(&path, in_time()).await?;
        Ok(accounts.into_iter().map(SentAccount::read).collect())
    }

    /// Reads a Checkout session (`checkout/sessions/retrieve`).
    pub async fn read_checkout(&self, id: &CheckoutId) -> Result<Checkout, ProviderError> {
        let path = format!("{SESSIONS}/{}?expand[]=payment_intent", word(id.as_str())?);
        let session: SentCheckout = self.get(&path, in_time()).await?;
        let checkout = session.read()?;
        same(checkout.id == *id, checkout)
    }

    /// Reads a charge (`charges/retrieve`).
    pub async fn read_charge(&self, id: &ChargeId) -> Result<Charge, ProviderError> {
        let path = format!(
            "/v1/charges/{}?expand[]=balance_transaction",
            word(id.as_str())?
        );
        let charge: SentCharge = self.get(&path, in_time()).await?;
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
        for mut sent in self.list::<SentTransfer>(&path, deadline).await? {
            if sent.reversals.has_more {
                let path = format!("/v1/transfers/{}/reversals?limit=100", word(&sent.id)?);
                sent.reversals.data = self.list::<SentReversal>(&path, deadline).await?;
            }
            transfers.extend(sent.read()?);
        }
        Ok(transfers)
    }

    /// Reads a refund (`refunds/retrieve`).
    pub async fn read_refund(&self, id: &RefundId) -> Result<Refund, ProviderError> {
        let path = format!("/v1/refunds/{}", word(id.as_str())?);
        let refund: SentRefund = self.get(&path, in_time()).await?;
        let refund = refund.read()?;
        same(refund.id == *id, refund)
    }

    /// Lists the refunds created after `created_after` (`refunds/list`).
    pub async fn list_refunds(&self, created_after: i64) -> Result<Vec<Refund>, ProviderError> {
        let path = format!("/v1/refunds?created[gt]={created_after}&limit=100");
        let refunds: Vec<SentRefund> = self.list(&path, in_time()).await?;
        refunds.into_iter().map(SentRefund::read).collect()
    }

    /// Reads a dispute (`disputes/retrieve`).
    pub async fn read_dispute(&self, id: &DisputeId) -> Result<Dispute, ProviderError> {
        let path = format!("/v1/disputes/{}", word(id.as_str())?);
        let dispute: SentDispute = self.get(&path, in_time()).await?;
        let dispute = dispute.read()?;
        same(dispute.id == *id, dispute)
    }

    /// Lists the disputes created after `created_after` (`disputes/list`), few
    /// at a time: each can hold much evidence.
    pub async fn list_disputes(&self, created_after: i64) -> Result<Vec<Dispute>, ProviderError> {
        let path = format!("/v1/disputes?created[gt]={created_after}&limit=10");
        let disputes: Vec<SentDispute> = self.list(&path, in_time()).await?;
        disputes.into_iter().map(SentDispute::read).collect()
    }

    /// Lists the platform's balance transactions created after
    /// `created_after` (`balance_transactions/list`).
    pub async fn list_balance_transactions(
        &self,
        created_after: i64,
    ) -> Result<Vec<BalanceTransaction>, ProviderError> {
        let path = format!("/v1/balance_transactions?created[gt]={created_after}&limit=100");
        let moved: Vec<SentMovement> = self.list(&path, in_time()).await?;
        moved.into_iter().map(SentMovement::read).collect()
    }
}
