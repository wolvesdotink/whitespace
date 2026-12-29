//! The payment provider trait: the interface behind which Stripe Connect
//! or any other provider stands.

use std::any::Any;
use std::future::Future;
use std::pin::Pin;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::money::{
    BalanceTransactionId, ChargeId, CheckoutId, ConnectedAccountId, Currency, DisputeId, Money,
    PayoutId, ProviderError, RefundId, SubscriptionId, TransferId, TransferReversalId,
    WebhookEventId,
};

/// A future returned by [`PaymentProvider`] methods.
pub type ProviderFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, ProviderError>> + Send + 'a>>;

/// Whether an account at the provider can receive money, or what is missing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AccountStatus {
    /// The provider waits for details, for which it asks behind a link.
    Pending,
    /// The provider checks what the owner gave, who can only wait.
    InReview,
    /// The account can receive transfers and payouts.
    Enabled,
    /// The provider closed the account, and no link helps.
    Disabled,
}

/// A connected account at the provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectedAccount {
    /// The account id.
    pub id: ConnectedAccountId,
    /// Its status. One the hub does not know counts as `InReview`, so no
    /// money is promised to it.
    pub status: AccountStatus,
    /// What the creator passed, if the hub created it.
    pub reference: Option<String>,
    /// The provider's id of the bank account its payouts go to, if there is
    /// one. It is another id once the owner corrected the details.
    pub bank: Option<String>,
}

/// Whose balance at the provider a call reads or pays out.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(
    any(test, feature = "testing"),
    derive(serde::Serialize, serde::Deserialize)
)]
pub enum BalanceOwner {
    /// The platform.
    Platform,
    /// A recipient's connected account.
    Connected(ConnectedAccountId),
}

/// The state of a Checkout session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckoutState {
    /// The supporter can still pay.
    Open {
        /// The address the supporter opens to pay.
        url: String,
    },
    /// The supporter finished, but the money is not confirmed: the payment
    /// method settles later. The session can still become `Paid`.
    Unpaid,
    /// The session is paid.
    Paid {
        /// The charge the session created.
        charge_id: ChargeId,
        /// The subscription it began, if the session is `monthly`.
        subscription: Option<SubscriptionId>,
    },
    /// The session ended without a payment, by its expiry or by
    /// [`PaymentProvider::expire_checkout`].
    Expired,
}

/// A Checkout session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkout {
    /// The session id.
    pub id: CheckoutId,
    /// Its state.
    pub state: CheckoutState,
}

/// Parameters for creating a Checkout session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateCheckout {
    /// The charge amount.
    pub amount: Money,
    /// The hub's payment id. The charge carries it, and so does every
    /// transfer that draws from the charge.
    pub transfer_group: String,
    /// When an open session expires, in Unix seconds: 30 minutes to 24 hours
    /// after the provider creates it. The shortest time needs a margin for
    /// the call itself.
    pub expires_at: i64,
    /// Where the browser goes after success.
    pub success_url: String,
    /// Where the browser goes after cancellation.
    pub cancel_url: String,
    /// Whether the payment begins a [`PaymentSubscription`], of which it is the
    /// first month.
    pub monthly: bool,
}

/// The amount of a `monthly` session, charged again each month that the hub
/// asked for with
/// [`renew_subscription`](PaymentProvider::renew_subscription). A month that
/// nobody asked for is not charged, and the subscription ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaymentSubscription {
    /// The subscription id.
    pub id: SubscriptionId,
    /// Whether a charge can follow.
    pub state: SubscriptionState,
    /// The charge of the newest month that is paid. Its `transfer_group` is
    /// the one of the session, or what the hub gave the month.
    pub charge_id: ChargeId,
    /// When that month ends and the next charge is due, in Unix seconds.
    pub paid_until: i64,
}

/// The state of a subscription.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SubscriptionState {
    /// The newest month is paid.
    Active,
    /// The month after `paid_until` could not be charged. The provider tries
    /// again for some weeks. Then the month is paid late, or it ends.
    Failing,
    /// Nothing is charged any more.
    Ended,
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
    /// The `transfer_group` of the Checkout session, or `None` for a charge
    /// the hub did not ask for.
    pub transfer_group: Option<String>,
    /// When it was made, in Unix seconds of the provider's clock.
    pub created_at: i64,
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
    /// The `transfer_group` of the charge.
    pub transfer_group: String,
    /// Derived from the intent id and the attempt.
    pub idempotency_key: String,
    /// Carries the intent id, by which the hub finds the transfer again.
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
    /// The reversals, which together take back at most the transfer.
    pub reversals: Vec<TransferReversal>,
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

/// The status of a refund.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RefundStatus {
    /// The refund waits, for the platform's available balance or for a bank.
    /// A status the hub does not know counts as pending, so it is read again.
    Pending,
    /// The provider sent the money. The refund can still become `Failed`.
    Succeeded,
    /// The refund failed or was cancelled: the supporter has nothing, and
    /// what had left the platform's balance is back on it.
    Failed,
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
    /// The refund's status.
    pub status: RefundStatus,
    /// The balance transaction that took the money, or `None` while the
    /// refund has taken none. A refund that fails without one gives nothing
    /// back.
    pub balance_transaction_id: Option<BalanceTransactionId>,
}

/// The status of a dispute. It does not say whether money moved:
/// [`Dispute::balance_transactions`] does.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DisputeStatus {
    /// The bank asks about the charge. An inquiry takes no money and can
    /// become `Open`.
    Inquiry,
    /// The inquiry ended without a dispute.
    InquiryClosed,
    /// The dispute is undecided, an appeal included.
    Open,
    /// The platform won.
    Won,
    /// The platform lost. The bank can still change this to `Won`.
    Lost,
    /// A status the hub does not know, in the provider's word. Nobody can
    /// say what became of the money: hold it and tell staff.
    Unknown(String),
}

/// A dispute on a charge, or an inquiry before one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dispute {
    /// The dispute id.
    pub id: DisputeId,
    /// The disputed charge.
    pub charge_id: ChargeId,
    /// The disputed amount, which can be below or above the charge.
    pub amount: Money,
    /// The dispute's status.
    pub status: DisputeStatus,
    /// What the provider books under the dispute itself: the funds withdrawn
    /// (a negative amount) with the first fee, and the funds reinstated (a
    /// positive one). Empty while no money moved. A fee for countering the
    /// dispute or a later one of the card network is not here: it is a
    /// [`BalanceTransactionKind::Fee`] that only
    /// [`list_balance_transactions`](PaymentProvider::list_balance_transactions)
    /// shows.
    pub balance_transactions: Vec<BalanceTransaction>,
}

/// What a balance transaction is about.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum BalanceTransactionKind {
    /// A charge.
    Charge,
    /// A refund, or its money back after it failed.
    Refund,
    /// A transfer to a connected account.
    Transfer,
    /// A transfer reversal.
    TransferReversal,
    /// Funds or a fee of a dispute, taken or given back.
    Dispute,
    /// A platform payout, or its money back after it failed.
    Payout,
    /// A fee of the provider that belongs to no charge. It names no dispute,
    /// also where one caused it.
    Fee,
    /// Money the platform's owner added to the balance.
    TopUp,
    /// Money set aside for the negative balance of a connected account, or
    /// released again. It stays the platform's.
    ConnectedReserve,
    /// Money the provider took for good to settle the negative balance of a
    /// connected account.
    NegativeBalance,
    /// Anything the hub does not know, in the provider's word. It moved
    /// money, so it needs staff.
    Other(String),
}

/// One movement of the platform's balance, which changes by `amount - fee`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BalanceTransaction {
    /// The balance transaction id.
    pub id: BalanceTransactionId,
    /// What it is about.
    pub kind: BalanceTransactionKind,
    /// The gross amount in minor units, negative when it left the balance.
    pub amount: i64,
    /// The fee in minor units, negative when the provider returned one.
    pub fee: i64,
    /// The currency of both.
    pub currency: Currency,
    /// The id of the object it follows from, of the kind `kind` names, if
    /// there is one.
    pub source: Option<String>,
}

/// Whom the provider checks before a connected account can receive money.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AccountHolder {
    /// A person.
    Person,
    /// A legal entity, and the people who act for it.
    Organisation,
}

/// The status of a payout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PayoutStatus {
    /// The payout reached the bank.
    Paid,
    /// The bank returned the payout or it was cancelled, which can happen
    /// after it was `Paid`: the money is back on the balance.
    Failed,
    /// The payout is on its way. A status the hub does not know counts as in
    /// transit, so it is read again.
    InTransit,
}

/// A payout from a balance to its owner's bank.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Payout {
    /// When the provider made it, in Unix seconds.
    pub created_at: i64,
    /// The payout id.
    pub id: PayoutId,
    /// The payout amount.
    pub amount: Money,
    /// The payout's status.
    pub status: PayoutStatus,
}

/// A webhook event from the provider, in the closed set the hub handles.
///
/// It only says which object changed. Events come late, twice and out of
/// order, so the handler reads the object and acts on its state.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    any(test, feature = "testing"),
    derive(serde::Serialize, serde::Deserialize)
)]
pub enum WebhookEvent {
    /// A Checkout session was completed, was paid later or expired.
    CheckoutChanged(CheckoutId),
    /// A month was paid or could not be, or the subscription ended.
    SubscriptionChanged(SubscriptionId),
    /// A transfer with this `transfer_group` was created or reversed.
    TransferChanged(String),
    /// A refund was created, succeeded or failed.
    RefundChanged(RefundId),
    /// A dispute or an inquiry was opened, was decided, or moved money.
    DisputeChanged(DisputeId),
    /// A connected account changed, or left the platform.
    AccountChanged(ConnectedAccountId),
    /// A payout was paid or failed.
    PayoutChanged {
        /// Whose payout it is, which reading it needs.
        owner: BalanceOwner,
        /// The payout.
        payout_id: PayoutId,
    },
    /// Anything else the provider tells. The hub does nothing with it but
    /// says that it arrived, or the provider would repeat it for days.
    Other,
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
/// [`create_payout`](Self::create_payout). For 24 hours, the provider keeps the first answer under the key, refusals and server errors
/// included: the same call answers it again and runs nothing, even if the
/// object changed since. Any other call under the key is
/// [`ProviderError::IdempotencyConflict`]. Only a call that failed before it
/// began leaves its key free. A key names no account of the hub.
///
/// So a caller repeats an unknown outcome
/// ([`ProviderError::Transient`]) under the same key, and lists what exists
/// when that does not settle it. It repeats a refusal, once its cause is
/// gone, under a new key. After 24 hours it lists what exists before it
/// repeats any call.
///
/// [`create_checkout`](Self::create_checkout) takes none: each call creates
/// a session, and one nobody opens charges nobody. Nor do the two that change
/// a subscription: a repeat finds done what the first call did.
///
/// # Lists
///
/// `created_after` is in Unix seconds, and an object created in that very
/// second is left out. A list has no particular order.
pub trait PaymentProvider: Any + Send + Sync + 'static {
    /// Creates a connected account of `holder` in `country` (ISO 3166-1 alpha-2). The
    /// provider pays nothing out of it by itself: the hub starts each payout
    /// with [`create_payout`](Self::create_payout). `reference` stays with
    /// the account, so the hub finds it again when the answer gets lost.
    fn create_connected_account<'a>(
        &'a self,
        holder: AccountHolder,
        country: &'a str,
        reference: &'a str,
        idempotency_key: &'a str,
    ) -> ProviderFuture<'a, ConnectedAccountId>;
    /// Reads the connected account.
    fn read_connected_account<'a>(
        &'a self,
        id: &'a ConnectedAccountId,
    ) -> ProviderFuture<'a, ConnectedAccount>;
    /// Lists the connected accounts created after `created_after`.
    fn list_connected_accounts<'a>(
        &'a self,
        created_after: i64,
    ) -> ProviderFuture<'a, Vec<ConnectedAccount>>;
    /// Creates an onboarding link, which works once and for a few minutes.
    /// It ends at `return_url`, finished or not, or at `refresh_url` once it
    /// no longer works.
    fn create_account_link<'a>(
        &'a self,
        id: &'a ConnectedAccountId,
        return_url: &'a str,
        refresh_url: &'a str,
    ) -> ProviderFuture<'a, String>;
    /// Creates a hosted Checkout session on the platform's account.
    fn create_checkout<'a>(&'a self, params: &'a CreateCheckout) -> ProviderFuture<'a, Checkout>;
    /// Reads a Checkout session.
    fn read_checkout<'a>(&'a self, id: &'a CheckoutId) -> ProviderFuture<'a, Checkout>;
    /// Expires an open Checkout session, so nobody can pay it any more. A
    /// session in any other state is refused: read it to see which.
    fn expire_checkout<'a>(&'a self, id: &'a CheckoutId) -> ProviderFuture<'a, Checkout>;
    /// Lets the subscription charge the month after `paid_until`, and only
    /// that one, on a charge with this `transfer_group`. Refused if the
    /// newest paid month ends at another time, if the subscription ended or
    /// is failing, and if the month has another group.
    fn renew_subscription<'a>(
        &'a self,
        id: &'a SubscriptionId,
        paid_until: i64,
        transfer_group: &'a str,
    ) -> ProviderFuture<'a, ()>;
    /// Ends a subscription at once: no charge follows, also none that was
    /// asked for or is tried again. What was paid stays paid.
    fn cancel_subscription<'a>(
        &'a self,
        id: &'a SubscriptionId,
    ) -> ProviderFuture<'a, PaymentSubscription>;
    /// Reads a subscription.
    fn read_subscription<'a>(
        &'a self,
        id: &'a SubscriptionId,
    ) -> ProviderFuture<'a, PaymentSubscription>;
    /// Reads a charge.
    fn read_charge<'a>(&'a self, id: &'a ChargeId) -> ProviderFuture<'a, Charge>;
    /// Creates a transfer. The provider refuses one above the platform's
    /// available balance.
    fn create_transfer<'a>(&'a self, params: &'a CreateTransfer) -> ProviderFuture<'a, Transfer>;
    /// Lists the transfers with the given `transfer_group`, reversed ones
    /// included.
    fn list_transfers<'a>(&'a self, transfer_group: &'a str) -> ProviderFuture<'a, Vec<Transfer>>;
    /// Takes `amount` of a transfer back, at most what earlier reversals
    /// left of it. The provider can refuse it while the connected account
    /// holds less.
    fn reverse_transfer<'a>(
        &'a self,
        transfer_id: &'a TransferId,
        amount: Money,
        idempotency_key: &'a str,
    ) -> ProviderFuture<'a, TransferReversal>;
    /// Refunds the full charge. The provider keeps the charge's fee.
    fn create_refund<'a>(
        &'a self,
        charge_id: &'a ChargeId,
        idempotency_key: &'a str,
    ) -> ProviderFuture<'a, Refund>;
    /// Reads a refund.
    fn read_refund<'a>(&'a self, id: &'a RefundId) -> ProviderFuture<'a, Refund>;
    /// Lists the refunds created after `created_after`.
    fn list_refunds<'a>(&'a self, created_after: i64) -> ProviderFuture<'a, Vec<Refund>>;
    /// Reads a dispute.
    fn read_dispute<'a>(&'a self, id: &'a DisputeId) -> ProviderFuture<'a, Dispute>;
    /// Lists the disputes created after `created_after`, inquiries included.
    fn list_disputes<'a>(&'a self, created_after: i64) -> ProviderFuture<'a, Vec<Dispute>>;
    /// The available balance of `owner` in minor units of `currency`: what
    /// a transfer, a refund, a reversal or a payout can draw on. It can be
    /// negative.
    fn read_available_balance<'a>(
        &'a self,
        owner: &'a BalanceOwner,
        currency: Currency,
    ) -> ProviderFuture<'a, i64>;
    /// Lists the platform's balance transactions created after
    /// `created_after`.
    fn list_balance_transactions<'a>(
        &'a self,
        created_after: i64,
    ) -> ProviderFuture<'a, Vec<BalanceTransaction>>;
    /// Pays `amount` out of the balance of `owner` to its bank. The provider
    /// refuses more than the available balance. For a connected account `bank`
    /// is the [`ConnectedAccount::bank`] that the caller read, so that a change
    /// after that read sends nothing elsewhere: the provider refuses one that
    /// is not there any more. The platform names none.
    fn create_payout<'a>(
        &'a self,
        owner: &'a BalanceOwner,
        bank: Option<&'a str>,
        amount: &'a Money,
        idempotency_key: &'a str,
    ) -> ProviderFuture<'a, Payout>;
    /// Reads a payout of `owner`.
    fn read_payout<'a>(
        &'a self,
        owner: &'a BalanceOwner,
        id: &'a PayoutId,
    ) -> ProviderFuture<'a, Payout>;
    /// Lists the payouts of `owner` created after `created_after`.
    fn list_payouts<'a>(
        &'a self,
        owner: &'a BalanceOwner,
        created_after: i64,
    ) -> ProviderFuture<'a, Vec<Payout>>;
    /// Verifies the signature of a webhook over the raw bytes and parses its
    /// event. `Refused` stands for a wrong signature and for a payload that
    /// is none of the provider's.
    fn verify_webhook<'a>(
        &'a self,
        payload: &'a [u8],
        signature: &'a str,
    ) -> ProviderFuture<'a, VerifiedWebhook>;
}
