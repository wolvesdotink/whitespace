//! The payment provider trait: the interface behind which Stripe Connect
//! or any other provider stands, so every test runs against a double and a
//! second provider could follow.

use std::any::Any;
use std::future::Future;
use std::pin::Pin;

use crate::money::{
    BalanceTransactionId, ChargeId, CheckoutId, ConnectedAccountId, DisputeId, Money, PayoutId,
    ProviderError, RefundId, TransferId, TransferReversalId,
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

/// A charge with its fee from the balance transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Charge {
    /// The charge id.
    pub id: ChargeId,
    /// The gross amount.
    pub amount: Money,
    /// The provider's fee, from the balance transaction.
    pub fee: Money,
    /// The balance transaction id.
    pub balance_transaction_id: BalanceTransactionId,
    /// The Checkout session that created the charge, if any.
    pub checkout_id: Option<CheckoutId>,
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
    /// Derived from the intent id; the provider returns the same result
    /// for the same key and parameters within 24 hours.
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
    /// The dispute is open: the charge amount plus a fee were debited.
    Open,
    /// The platform won: the charge amount was returned.
    Won,
    /// The platform lost: the charge stays debited.
    Lost,
}

/// A dispute on a charge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dispute {
    /// The dispute id.
    pub id: DisputeId,
    /// The disputed charge.
    pub charge_id: ChargeId,
    /// The disputed amount (the charge amount).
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

/// A webhook event the provider sent, parsed into the closed set of
/// events the hub handles.
#[derive(Debug, Clone, PartialEq, Eq)]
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

/// The payment provider behind which Stripe Connect (version 1) or
/// another provider stands.
///
/// Every call that creates or changes money carries an idempotency key.
/// The provider returns the same result for the same key and parameters
/// within its window (24 hours for Stripe). After that window the caller
/// lists the objects by their group or charge to find the result.
///
/// # Idempotent calls
///
/// | Method | Key |
/// |---|---|
/// | [`create_transfer`](Self::create_transfer) | `CreateTransfer::idempotency_key` |
/// | [`reverse_transfer`](Self::reverse_transfer) | The `idempotency_key` parameter |
/// | [`create_refund`](Self::create_refund) | The `idempotency_key` parameter |
/// | [`create_platform_payout`](Self::create_platform_payout) | The `idempotency_key` parameter |
///
/// [`create_checkout`](Self::create_checkout) is not idempotent: each
/// call creates a new session. The hub stores the session id and does not
/// create a second one for the same payment.
pub trait PaymentProvider: Any + Send + Sync + 'static {
    /// Creates a connected account for `country` (ISO 3166-1 alpha-2).
    fn create_connected_account<'a>(
        &'a self,
        country: &'a str,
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

    /// Reads a charge with its balance transaction and fee.
    fn read_charge<'a>(&'a self, id: &'a ChargeId) -> ProviderFuture<'a, Charge>;

    /// Lists charges created after `created_after` (Unix seconds), for
    /// reconciliation.
    fn list_charges<'a>(&'a self, created_after: i64) -> ProviderFuture<'a, Vec<Charge>>;

    /// Creates a transfer to a connected account with `source_transaction`
    /// and a `transfer_group`. Idempotent by
    /// `params.idempotency_key`.
    fn create_transfer<'a>(&'a self, params: &'a CreateTransfer) -> ProviderFuture<'a, Transfer>;

    /// Lists transfers with the given `transfer_group`, for resolving a
    /// `sent` intent and for reconciliation.
    fn list_transfers<'a>(&'a self, transfer_group: &'a str) -> ProviderFuture<'a, Vec<Transfer>>;

    /// Reverses the full amount of a transfer. Idempotent by
    /// `idempotency_key`.
    ///
    /// # Errors
    ///
    /// [`ProviderError::Refused`] when the connected account's balance is
    /// insufficient.
    fn reverse_transfer<'a>(
        &'a self,
        transfer_id: &'a TransferId,
        idempotency_key: &'a str,
    ) -> ProviderFuture<'a, TransferReversal>;

    /// Refunds the full charge. Idempotent by `idempotency_key`.
    fn create_refund<'a>(
        &'a self,
        charge_id: &'a ChargeId,
        idempotency_key: &'a str,
    ) -> ProviderFuture<'a, Refund>;

    /// Reads a dispute.
    fn read_dispute<'a>(&'a self, id: &'a DisputeId) -> ProviderFuture<'a, Dispute>;

    /// Lists disputes created after `created_after` (Unix seconds), for
    /// reconciliation.
    fn list_disputes<'a>(&'a self, created_after: i64) -> ProviderFuture<'a, Vec<Dispute>>;

    /// Creates a payout of the platform's own balance to its bank.
    /// Idempotent by `idempotency_key`.
    fn create_platform_payout<'a>(
        &'a self,
        amount: &'a Money,
        idempotency_key: &'a str,
    ) -> ProviderFuture<'a, Payout>;

    /// Lists the platform's payouts created after `created_after` (Unix
    /// seconds), for reconciliation.
    fn list_platform_payouts<'a>(&'a self, created_after: i64) -> ProviderFuture<'a, Vec<Payout>>;

    /// Verifies the webhook signature and parses the event into the closed
    /// set the hub handles.
    fn verify_webhook<'a>(
        &'a self,
        payload: &'a [u8],
        signature: &'a str,
    ) -> ProviderFuture<'a, WebhookEvent>;
}
