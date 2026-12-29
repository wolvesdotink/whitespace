//! [`Stripe`] as the hub's [`PaymentProvider`]: each call is the method of the
//! same name.

use std::future::ready;

use ws_core::{
    AccountHolder, BalanceOwner, BalanceTransaction, Charge, ChargeId, Checkout, CheckoutId,
    ConnectedAccount, ConnectedAccountId, CreateCheckout, CreateTransfer, Currency, Dispute,
    DisputeId, Money, PaymentProvider, PaymentSubscription, Payout, PayoutId, ProviderFuture,
    Refund, RefundId, SubscriptionId, Transfer, TransferId, TransferReversal, VerifiedWebhook,
};

use crate::Stripe;

impl PaymentProvider for Stripe {
    fn create_connected_account<'a>(
        &'a self,
        holder: AccountHolder,
        country: &'a str,
        reference: &'a str,
        idempotency_key: &'a str,
    ) -> ProviderFuture<'a, ConnectedAccountId> {
        Box::pin(self.create_connected_account(holder, country, reference, idempotency_key))
    }

    fn read_connected_account<'a>(
        &'a self,
        id: &'a ConnectedAccountId,
    ) -> ProviderFuture<'a, ConnectedAccount> {
        Box::pin(self.read_connected_account(id))
    }

    fn list_connected_accounts<'a>(
        &'a self,
        created_after: i64,
    ) -> ProviderFuture<'a, Vec<ConnectedAccount>> {
        Box::pin(self.list_connected_accounts(created_after))
    }

    fn create_account_link<'a>(
        &'a self,
        id: &'a ConnectedAccountId,
        return_url: &'a str,
        refresh_url: &'a str,
    ) -> ProviderFuture<'a, String> {
        Box::pin(self.create_account_link(id, return_url, refresh_url))
    }

    fn create_checkout<'a>(&'a self, params: &'a CreateCheckout) -> ProviderFuture<'a, Checkout> {
        Box::pin(self.create_checkout(params))
    }

    fn read_checkout<'a>(&'a self, id: &'a CheckoutId) -> ProviderFuture<'a, Checkout> {
        Box::pin(self.read_checkout(id))
    }

    fn expire_checkout<'a>(&'a self, id: &'a CheckoutId) -> ProviderFuture<'a, Checkout> {
        Box::pin(self.expire_checkout(id))
    }

    fn renew_subscription<'a>(
        &'a self,
        id: &'a SubscriptionId,
        paid_until: i64,
        transfer_group: &'a str,
    ) -> ProviderFuture<'a, ()> {
        Box::pin(self.renew_subscription(id, paid_until, transfer_group))
    }

    fn cancel_subscription<'a>(
        &'a self,
        id: &'a SubscriptionId,
    ) -> ProviderFuture<'a, PaymentSubscription> {
        Box::pin(self.cancel_subscription(id))
    }

    fn read_subscription<'a>(
        &'a self,
        id: &'a SubscriptionId,
    ) -> ProviderFuture<'a, PaymentSubscription> {
        Box::pin(self.read_subscription(id))
    }

    fn read_charge<'a>(&'a self, id: &'a ChargeId) -> ProviderFuture<'a, Charge> {
        Box::pin(self.read_charge(id))
    }

    fn create_transfer<'a>(&'a self, params: &'a CreateTransfer) -> ProviderFuture<'a, Transfer> {
        Box::pin(self.create_transfer(params))
    }

    fn list_transfers<'a>(&'a self, transfer_group: &'a str) -> ProviderFuture<'a, Vec<Transfer>> {
        Box::pin(self.list_transfers(transfer_group))
    }

    fn reverse_transfer<'a>(
        &'a self,
        transfer_id: &'a TransferId,
        amount: Money,
        idempotency_key: &'a str,
    ) -> ProviderFuture<'a, TransferReversal> {
        Box::pin(self.reverse_transfer(transfer_id, amount, idempotency_key))
    }

    fn create_refund<'a>(
        &'a self,
        charge_id: &'a ChargeId,
        idempotency_key: &'a str,
    ) -> ProviderFuture<'a, Refund> {
        Box::pin(self.create_refund(charge_id, idempotency_key))
    }

    fn read_refund<'a>(&'a self, id: &'a RefundId) -> ProviderFuture<'a, Refund> {
        Box::pin(self.read_refund(id))
    }

    fn list_refunds<'a>(&'a self, created_after: i64) -> ProviderFuture<'a, Vec<Refund>> {
        Box::pin(self.list_refunds(created_after))
    }

    fn read_dispute<'a>(&'a self, id: &'a DisputeId) -> ProviderFuture<'a, Dispute> {
        Box::pin(self.read_dispute(id))
    }

    fn list_disputes<'a>(&'a self, created_after: i64) -> ProviderFuture<'a, Vec<Dispute>> {
        Box::pin(self.list_disputes(created_after))
    }

    fn read_available_balance<'a>(
        &'a self,
        owner: &'a BalanceOwner,
        currency: Currency,
    ) -> ProviderFuture<'a, i64> {
        Box::pin(self.read_available_balance(owner, currency))
    }

    fn list_balance_transactions<'a>(
        &'a self,
        created_after: i64,
    ) -> ProviderFuture<'a, Vec<BalanceTransaction>> {
        Box::pin(self.list_balance_transactions(created_after))
    }

    fn create_payout<'a>(
        &'a self,
        owner: &'a BalanceOwner,
        bank: Option<&'a str>,
        amount: &'a Money,
        idempotency_key: &'a str,
    ) -> ProviderFuture<'a, Payout> {
        Box::pin(self.create_payout(owner, bank, amount, idempotency_key))
    }

    fn read_payout<'a>(
        &'a self,
        owner: &'a BalanceOwner,
        id: &'a PayoutId,
    ) -> ProviderFuture<'a, Payout> {
        Box::pin(self.read_payout(owner, id))
    }

    fn list_payouts<'a>(
        &'a self,
        owner: &'a BalanceOwner,
        created_after: i64,
    ) -> ProviderFuture<'a, Vec<Payout>> {
        Box::pin(self.list_payouts(owner, created_after))
    }

    fn verify_webhook<'a>(
        &'a self,
        payload: &'a [u8],
        signature: &'a str,
    ) -> ProviderFuture<'a, VerifiedWebhook> {
        Box::pin(ready(self.verify_webhook(payload, signature)))
    }
}
