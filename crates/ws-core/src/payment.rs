//! The payment provider trait: the interface behind which Stripe Connect
//! or any other provider stands.

use std::any::Any;
use std::future::Future;
use std::pin::Pin;

use crate::money::{
    BalanceTransactionId, ChargeId, CheckoutId, ConnectedAccountId, DisputeId, Money, PayoutId,
    ProviderError, RefundId, TransferId, TransferReversalId, WebhookEventId,
};

/// A future returned by [`PaymentProvider`] methods.
pub type ProviderFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, ProviderError>> + Send + 'a>>;

/// The status of a connected account at the provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AccountStatus {
    /// Onboarding is not complete.
    Pending,
    /// The account can receive transfers.
    Enabled,
    /// The provider restricted or disabled the account.
    Disabled,
}

/// A connected account at the provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectedAccount {
    /// The account id.
    pub id: ConnectedAccountId,
    /// Its status.
    pub status: AccountStatus,
}

/// The result of creating a Checkout session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkout {
    /// The session id.
    pub id: CheckoutId,
    /// The URL the supporter opens to pay.
    pub url: String,
}

/// Parameters for creating a Checkout session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateCheckout {
    /// The charge amount.
    pub amount: Money,
    /// Where the browser goes after success.
    pub success_url: String,
    /// Where the browser goes after cancellation.
    pub cancel_url: String,
}

/// A charge, with its fee once the provider settled it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Charge {
    /// The charge id.
    pub id: ChargeId,
    /// The gross amount.
    pub amount: Money,
    /// The provider's fee with its balance transaction, or `None` while
    /// the provider has not settled them: the caller reads the charge again
    /// later.
    pub settled: Option<SettledCharge>,
    /// The Checkout session that created the charge, if any.
    pub checkout_id: Option<CheckoutId>,
}

/// The fee and balance transaction of a settled charge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettledCharge {
    /// The provider's fee.
    pub fee: Money,
    /// The balance transaction id.
    pub balance_transaction_id: BalanceTransactionId,
}

/// Parameters for creating a transfer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateTransfer {
    /// The amount to transfer.
    pub amount: Money,
    /// The connected account to transfer to.
    pub destination: ConnectedAccountId,
    /// The charge the transfer draws from.
    pub source_transaction: ChargeId,
    /// Groups the transfers of one charge.
    pub transfer_group: String,
    /// Derived from the intent id.
    pub idempotency_key: String,
    /// Carries the intent id so a webhook can find the intent.
    pub metadata: Vec<(String, String)>,
}

/// A transfer to a connected account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transfer {
    /// The transfer id.
    pub id: TransferId,
    /// The transferred amount.
    pub amount: Money,
    /// The receiving connected account.
    pub destination: ConnectedAccountId,
    /// The charge it draws from.
    pub source_transaction: ChargeId,
    /// The transfer group.
    pub transfer_group: String,
    /// The metadata the creator passed.
    pub metadata: Vec<(String, String)>,
}

/// A reversal of a transfer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferReversal {
    /// The reversal id.
    pub id: TransferReversalId,
    /// The reversed transfer.
    pub transfer_id: TransferId,
    /// The reversed amount.
    pub amount: Money,
}

/// A refund of a charge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refund {
    /// The refund id.
    pub id: RefundId,
    /// The refunded charge.
    pub charge_id: ChargeId,
    /// The refunded amount.
    pub amount: Money,
}

/// The status of a dispute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DisputeStatus {
    /// The dispute is open.
    Open,
    /// The platform won.
    Won,
    /// The platform lost.
    Lost,
}

/// A dispute on a charge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dispute {
    /// The dispute id.
    pub id: DisputeId,
    /// The disputed charge.
    pub charge_id: ChargeId,
    /// The disputed amount.
    pub amount: Money,
    /// The dispute fee the provider charged.
    pub fee: Money,
    /// The dispute's status.
    pub status: DisputeStatus,
}

/// The status of a platform payout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PayoutStatus {
    /// The payout reached the bank.
    Paid,
    /// The bank returned the payout.
    Failed,
    /// The payout is in transit.
    InTransit,
}

/// A payout from the platform's balance to its bank.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Payout {
    /// The payout id.
    pub id: PayoutId,
    /// The payout amount.
    pub amount: Money,
    /// The payout's status.
    pub status: PayoutStatus,
}

/// A webhook event from the provider, in the closed set the hub handles.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    any(test, feature = "testing"),
    derive(serde::Serialize, serde::Deserialize)
)]
pub enum WebhookEvent {
    /// A Checkout session completed: the charge succeeded.
    CheckoutCompleted {
        /// The session.
        checkout_id: CheckoutId,
        /// The charge the session created.
        charge_id: ChargeId,
    },
    /// The provider confirmed a transfer to a connected account.
    TransferCreated {
        /// The transfer.
        transfer_id: TransferId,
        /// The receiving account.
        destination: ConnectedAccountId,
        /// The amount.
        amount: Money,
        /// The transfer group.
        transfer_group: String,
        /// The metadata the creator passed.
        metadata: Vec<(String, String)>,
    },
    /// A dispute was opened on a charge.
    DisputeCreated {
        /// The dispute.
        dispute_id: DisputeId,
        /// The disputed charge.
        charge_id: ChargeId,
        /// The disputed amount.
        amount: Money,
        /// The dispute fee.
        fee: Money,
    },
    /// The platform won the dispute.
    DisputeWon {
        /// The dispute.
        dispute_id: DisputeId,
        /// The charge.
        charge_id: ChargeId,
        /// The amount returned.
        amount: Money,
    },
    /// The platform lost the dispute.
    DisputeLost {
        /// The dispute.
        dispute_id: DisputeId,
        /// The charge.
        charge_id: ChargeId,
        /// The lost amount.
        amount: Money,
    },
    /// A platform payout reached the bank.
    PayoutPaid {
        /// The payout.
        payout_id: PayoutId,
        /// The amount.
        amount: Money,
    },
    /// A platform payout failed.
    PayoutFailed {
        /// The payout.
        payout_id: PayoutId,
        /// The amount.
        amount: Money,
    },
}

/// A webhook event whose signature was verified.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    any(test, feature = "testing"),
    derive(serde::Serialize, serde::Deserialize)
)]
pub struct VerifiedWebhook {
    /// The provider's id of the event, the same in every delivery of it, so
    /// the hub can drop a repeat.
    pub id: WebhookEventId,
    /// The event.
    pub event: WebhookEvent,
}

/// The payment provider behind which Stripe Connect (version 1) or
/// another provider stands.
///
/// # Idempotent calls
///
/// The calls that take an idempotency key:
/// [`create_connected_account`](Self::create_connected_account),
/// [`create_transfer`](Self::create_transfer),
/// [`reverse_transfer`](Self::reverse_transfer),
/// [`create_refund`](Self::create_refund) and
/// [`create_platform_payout`](Self::create_platform_payout). For 24 hours,
/// the same call under the same key answers the object the first one made,
/// and any other call under it is [`ProviderError::IdempotencyConflict`]. A
/// refused call leaves its key free. After 24 hours, list what exists before
/// repeating a call. A key names no account of the hub.
///
/// [`create_checkout`](Self::create_checkout) takes none: each call creates
/// a session, and one nobody opens charges nobody.
///
/// # Lists
///
/// `created_after` is in Unix seconds, and an object created in that very
/// second is left out. A list has no particular order.
pub trait PaymentProvider: Any + Send + Sync + 'static {
    /// Creates a connected account for `country` (ISO 3166-1 alpha-2).
    fn create_connected_account<'a>(
        &'a self,
        country: &'a str,
        idempotency_key: &'a str,
    ) -> ProviderFuture<'a, ConnectedAccountId>;
    /// Reads the connected account.
    fn read_connected_account<'a>(
        &'a self,
        id: &'a ConnectedAccountId,
    ) -> ProviderFuture<'a, ConnectedAccount>;
    /// Creates an onboarding link for a connected account.
    fn create_account_link<'a>(
        &'a self,
        id: &'a ConnectedAccountId,
        return_url: &'a str,
        refresh_url: &'a str,
    ) -> ProviderFuture<'a, String>;
    /// Creates a hosted Checkout session on the platform's account.
    fn create_checkout<'a>(&'a self, params: &'a CreateCheckout) -> ProviderFuture<'a, Checkout>;
    /// Reads a charge.
    fn read_charge<'a>(&'a self, id: &'a ChargeId) -> ProviderFuture<'a, Charge>;
    /// Lists the charges created after `created_after`, the ones whose fee
    /// is not settled included.
    fn list_charges<'a>(&'a self, created_after: i64) -> ProviderFuture<'a, Vec<Charge>>;
    /// Creates a transfer.
    fn create_transfer<'a>(&'a self, params: &'a CreateTransfer) -> ProviderFuture<'a, Transfer>;
    /// Lists transfers with the given `transfer_group`.
    fn list_transfers<'a>(&'a self, transfer_group: &'a str) -> ProviderFuture<'a, Vec<Transfer>>;
    /// Reverses the full amount of a transfer.
    fn reverse_transfer<'a>(
        &'a self,
        transfer_id: &'a TransferId,
        idempotency_key: &'a str,
    ) -> ProviderFuture<'a, TransferReversal>;
    /// Lists the transfer reversals created after `created_after`.
    fn list_transfer_reversals<'a>(
        &'a self,
        created_after: i64,
    ) -> ProviderFuture<'a, Vec<TransferReversal>>;
    /// Refunds the full charge.
    fn create_refund<'a>(
        &'a self,
        charge_id: &'a ChargeId,
        idempotency_key: &'a str,
    ) -> ProviderFuture<'a, Refund>;
    /// Lists the refunds created after `created_after`.
    fn list_refunds<'a>(&'a self, created_after: i64) -> ProviderFuture<'a, Vec<Refund>>;
    /// Reads a dispute.
    fn read_dispute<'a>(&'a self, id: &'a DisputeId) -> ProviderFuture<'a, Dispute>;
    /// Lists the disputes created after `created_after`.
    fn list_disputes<'a>(&'a self, created_after: i64) -> ProviderFuture<'a, Vec<Dispute>>;
    /// Creates a payout of the platform's balance.
    fn create_platform_payout<'a>(
        &'a self,
        amount: &'a Money,
        idempotency_key: &'a str,
    ) -> ProviderFuture<'a, Payout>;
    /// Lists the platform's payouts created after `created_after`.
    fn list_platform_payouts<'a>(&'a self, created_after: i64) -> ProviderFuture<'a, Vec<Payout>>;
    /// Verifies the signature of a webhook and parses its event.
    fn verify_webhook<'a>(
        &'a self,
        payload: &'a [u8],
        signature: &'a str,
    ) -> ProviderFuture<'a, VerifiedWebhook>;
}
