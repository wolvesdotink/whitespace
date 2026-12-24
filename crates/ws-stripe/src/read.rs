//! The calls that read. Each names its page under `docs.stripe.com/api/`.

use ws_core::{BalanceTransaction, ProviderError, Refund, RefundId};

use crate::model::{SentMovement, SentRefund};
use crate::{Stripe, in_time, same, word};

/// Every call fails with a [`ProviderError`], as
/// [`PaymentProvider`](ws_core::PaymentProvider) says.
impl Stripe {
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
