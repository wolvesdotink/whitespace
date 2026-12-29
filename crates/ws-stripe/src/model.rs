//! Stripe's objects, as far as the hub reads them, and what they are in the
//! hub's words.

use std::collections::HashMap;

use serde::Deserialize;
use ws_core::{
    AccountStatus, BalanceTransaction, BalanceTransactionId, BalanceTransactionKind, Charge,
    ChargeId, Checkout, CheckoutId, CheckoutState, ConnectedAccount, ConnectedAccountId, Currency,
    Dispute, DisputeId, DisputeStatus, Money, Payout, PayoutId, PayoutStatus, ProviderError,
    Refund, RefundId, RefundStatus, SettledCharge, SubscriptionId, Transfer, TransferId,
    TransferReversal, TransferReversalId,
};

use crate::{is_word, malformed};

/// The key of the metadata that holds the hub's reference to an account.
pub(crate) const REFERENCE: &str = "reference";

/// What becomes a value of the hub, or is not what Stripe documents.
type Read<T> = Result<T, ProviderError>;

fn currency(code: &str) -> Read<Currency> {
    Currency::from_code(&code.to_ascii_uppercase()).ok_or_else(malformed)
}

fn money(amount: u64, code: &str) -> Read<Money> {
    Ok(Money::new(amount, currency(code)?))
}

/// A word of Stripe's that the hub hands on to staff.
fn unknown(word: String) -> String {
    if is_word(&word) {
        word
    } else {
        "unreadable".to_owned()
    }
}

/// An address to send a browser to.
pub(crate) fn web(url: String) -> Result<String, ProviderError> {
    let is_web = url.starts_with("https://");
    is_web.then_some(url).ok_or_else(malformed)
}

#[derive(Deserialize)]
pub(crate) struct List<T> {
    pub(crate) data: Vec<T>,
    pub(crate) has_more: bool,
}

#[derive(Deserialize)]
pub(crate) struct SentAccount {
    pub(crate) id: String,
    #[serde(default)]
    capabilities: HashMap<String, String>,
    payouts_enabled: bool,
    requirements: Requirements,
    #[serde(default)]
    metadata: HashMap<String, String>,
    pub(crate) external_accounts: Option<List<SentBank>>,
}

#[derive(Deserialize)]
struct Requirements {
    disabled_reason: Option<String>,
    currently_due: Option<Vec<String>>,
}

#[derive(Deserialize)]
pub(crate) struct SentBank {
    id: String,
    currency: Option<String>,
    #[serde(default)]
    default_for_currency: Option<bool>,
}

impl SentAccount {
    pub(crate) fn read(mut self) -> ConnectedAccount {
        let needs = &self.requirements;
        let is_active = |name| self.capabilities.get(name).is_some_and(|s| s == "active");
        let status = if needs
            .disabled_reason
            .as_ref()
            .is_some_and(|why| why.starts_with("rejected."))
        {
            AccountStatus::Disabled
        } else if is_active("transfers") && self.payouts_enabled {
            AccountStatus::Enabled
        } else if needs
            .currently_due
            .as_ref()
            .is_some_and(|due| !due.is_empty())
        {
            AccountStatus::Pending
        } else {
            AccountStatus::InReview
        };
        let mut banks = self
            .external_accounts
            .map(|list| list.data)
            .unwrap_or_default();
        // Stripe refuses a payout to a bank account of another currency.
        let is_ours = |of: &String| of.eq_ignore_ascii_case(Currency::Eur.code());
        banks.retain(|bank| bank.currency.as_ref().is_some_and(is_ours));
        banks.sort_by_key(|bank| bank.default_for_currency != Some(true));
        ConnectedAccount {
            id: ConnectedAccountId::new(self.id),
            status,
            reference: self.metadata.remove(REFERENCE),
            bank: banks.into_iter().next().map(|bank| bank.id),
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct SentCheckout {
    id: String,
    status: Option<String>,
    payment_status: String,
    amount_total: Option<u64>,
    currency: Option<String>,
    url: Option<String>,
    payment_intent: Option<PaymentIntent>,
    /// The first month of a monthly session.
    invoice: Option<String>,
    subscription: Option<String>,
    #[serde(default)]
    payment_method_types: Vec<String>,
}

#[derive(Deserialize)]
struct PaymentIntent {
    latest_charge: Option<String>,
}

impl SentCheckout {
    /// What the supporter is asked for.
    pub(crate) fn total(&self) -> Read<Money> {
        let total = self.amount_total.zip(self.currency.as_deref());
        let (amount, code) = total.ok_or_else(malformed)?;
        money(amount, code)
    }

    pub(crate) fn takes_cards_alone(&self) -> bool {
        self.payment_method_types == ["card"]
    }

    /// The invoice of a monthly session that is paid, which names no charge
    /// itself.
    pub(crate) fn paid_invoice(&self) -> Option<&str> {
        let invoice = self.invoice.as_deref();
        invoice.filter(|_| self.payment_status == "paid")
    }

    /// The subscription that a monthly session began once it was paid.
    pub(crate) fn paid_subscription(&self) -> Option<&str> {
        let subscription = self.subscription.as_deref();
        subscription.filter(|_| self.payment_status == "paid")
    }

    /// With `month`, the charge of [`paid_invoice`](Self::paid_invoice).
    pub(crate) fn read(self, month: Option<ChargeId>) -> Read<Checkout> {
        let state = match (self.status.as_deref(), self.payment_status.as_str()) {
            (Some("open"), _) => CheckoutState::Open {
                url: web(self.url.unwrap_or_default())?,
            },
            (Some("complete"), "paid") => {
                let charge = self.payment_intent.and_then(|intent| intent.latest_charge);
                let charge = month.or(charge.map(ChargeId::new));
                CheckoutState::Paid {
                    charge_id: charge.ok_or_else(malformed)?,
                    subscription: self.subscription.map(SubscriptionId::new),
                }
            }
            (Some("expired"), _) => CheckoutState::Expired,
            // It is read again until it is one of the others.
            _ => CheckoutState::Unpaid,
        };
        Ok(Checkout {
            id: CheckoutId::new(self.id),
            state,
        })
    }
}

#[derive(Deserialize)]
pub(crate) struct SentCharge {
    pub(crate) id: String,
    amount: u64,
    currency: String,
    balance_transaction: Option<SentMovement>,
    pub(crate) payment_intent: Option<String>,
    pub(crate) transfer_group: Option<String>,
    created: i64,
}

impl SentCharge {
    pub(crate) fn read(self) -> Read<Charge> {
        let amount = money(self.amount, &self.currency)?;
        let settled = self.balance_transaction.map(|moved| {
            // Both amounts are in one currency only if the balance holds that
            // of the charge.
            let fee = u64::try_from(moved.fee).map_err(|_| malformed())?;
            let fee = money(fee, &moved.currency)?;
            if fee.currency() != amount.currency() || Ok(moved.amount) != i64::try_from(self.amount)
            {
                return Err(malformed());
            }
            Ok(SettledCharge {
                fee,
                balance_transaction_id: BalanceTransactionId::new(moved.id),
            })
        });
        Ok(Charge {
            id: ChargeId::new(self.id),
            amount,
            settled: settled.transpose()?,
            transfer_group: self.transfer_group,
            created_at: self.created,
        })
    }
}

#[derive(Deserialize)]
pub(crate) struct SentTransfer {
    pub(crate) id: String,
    amount: u64,
    currency: String,
    destination: String,
    source_transaction: Option<String>,
    transfer_group: Option<String>,
    #[serde(default)]
    metadata: HashMap<String, String>,
    pub(crate) reversals: List<SentReversal>,
}

impl SentTransfer {
    /// `None` for one the hub did not make: it names no charge or no group.
    pub(crate) fn read(self) -> Read<Option<Transfer>> {
        let (Some(source), Some(group)) = (self.source_transaction, self.transfer_group) else {
            return Ok(None);
        };
        let reversals = self.reversals.data.into_iter().map(SentReversal::read);
        Ok(Some(Transfer {
            id: TransferId::new(self.id),
            amount: money(self.amount, &self.currency)?,
            destination: ConnectedAccountId::new(self.destination),
            source_transaction: ChargeId::new(source),
            transfer_group: group,
            metadata: self.metadata.into_iter().collect(),
            reversals: reversals.collect::<Result<_, _>>()?,
        }))
    }
}

#[derive(Deserialize)]
pub(crate) struct SentReversal {
    id: String,
    amount: u64,
    currency: String,
    transfer: String,
}

impl SentReversal {
    pub(crate) fn read(self) -> Read<TransferReversal> {
        Ok(TransferReversal {
            id: TransferReversalId::new(self.id),
            transfer_id: TransferId::new(self.transfer),
            amount: money(self.amount, &self.currency)?,
        })
    }
}

#[derive(Deserialize)]
pub(crate) struct SentRefund {
    id: String,
    amount: u64,
    currency: String,
    charge: Option<String>,
    status: Option<String>,
    balance_transaction: Option<String>,
}

impl SentRefund {
    pub(crate) fn read(self) -> Read<Refund> {
        Ok(Refund {
            id: RefundId::new(self.id),
            charge_id: ChargeId::new(self.charge.ok_or_else(malformed)?),
            amount: money(self.amount, &self.currency)?,
            status: match self.status.as_deref() {
                Some("succeeded") => RefundStatus::Succeeded,
                Some("failed" | "canceled") => RefundStatus::Failed,
                _ => RefundStatus::Pending,
            },
            balance_transaction_id: self.balance_transaction.map(BalanceTransactionId::new),
        })
    }
}

/// A balance transaction.
#[derive(Deserialize)]
pub(crate) struct SentMovement {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    amount: i64,
    fee: i64,
    currency: String,
    source: Option<String>,
}

impl SentMovement {
    pub(crate) fn read(self) -> Read<BalanceTransaction> {
        use BalanceTransactionKind as Kind;
        let is_of = |kinds: &[&str]| {
            let source = self.source.as_deref().unwrap_or_default();
            kinds.iter().any(|kind| source.starts_with(kind))
        };
        let kind = match self.kind.as_str() {
            "charge" | "payment" => Kind::Charge,
            "refund" | "refund_failure" | "payment_refund" => Kind::Refund,
            "transfer" => Kind::Transfer,
            "transfer_refund" => Kind::TransferReversal,
            "payout" | "payout_cancel" | "payout_failure" => Kind::Payout,
            "stripe_fee" | "tax_fee" => Kind::Fee,
            "topup" | "topup_reversal" => Kind::TopUp,
            "reserve_transaction" => Kind::ConnectedReserve,
            "connect_collection_transfer" => Kind::NegativeBalance,
            // What an adjustment is about, only its source says.
            "adjustment" if is_of(&["dp_", "du_"]) => Kind::Dispute,
            "adjustment" if is_of(&["re_", "pyr_"]) => Kind::Refund,
            _ => Kind::Other(unknown(self.kind)),
        };
        Ok(BalanceTransaction {
            id: BalanceTransactionId::new(self.id),
            kind,
            amount: self.amount,
            fee: self.fee,
            currency: currency(&self.currency)?,
            source: self.source,
        })
    }
}

#[derive(Deserialize)]
pub(crate) struct SentBalance {
    available: Vec<Available>,
}

impl SentBalance {
    /// What is available in `currency`. Stripe leaves out a currency the
    /// balance never held.
    pub(crate) fn read(self, currency: Currency) -> i64 {
        let of = |held: &Available| held.currency.eq_ignore_ascii_case(currency.code());
        self.available
            .into_iter()
            .find(of)
            .map_or(0, |held| held.amount)
    }
}

#[derive(Deserialize)]
struct Available {
    amount: i64,
    currency: String,
}

#[derive(Deserialize)]
pub(crate) struct SentDispute {
    id: String,
    amount: u64,
    currency: String,
    charge: String,
    status: String,
    balance_transactions: Vec<SentMovement>,
}

impl SentDispute {
    pub(crate) fn read(self) -> Read<Dispute> {
        let moved = self
            .balance_transactions
            .into_iter()
            .map(SentMovement::read);
        Ok(Dispute {
            id: DisputeId::new(self.id),
            charge_id: ChargeId::new(self.charge),
            amount: money(self.amount, &self.currency)?,
            status: match self.status.as_str() {
                "warning_needs_response" | "warning_under_review" => DisputeStatus::Inquiry,
                "warning_closed" => DisputeStatus::InquiryClosed,
                "needs_response"
                | "under_review"
                | "appeal_needs_response"
                | "appeal_under_review" => DisputeStatus::Open,
                "won" => DisputeStatus::Won,
                "lost" => DisputeStatus::Lost,
                _ => DisputeStatus::Unknown(unknown(self.status)),
            },
            balance_transactions: moved.collect::<Result<_, _>>()?,
        })
    }
}

#[derive(Deserialize)]
pub(crate) struct SentPayout {
    id: String,
    pub(crate) destination: Option<String>,
    amount: u64,
    currency: String,
    created: i64,
    status: String,
}

impl SentPayout {
    pub(crate) fn read(self) -> Read<Payout> {
        Ok(Payout {
            created_at: self.created,
            id: PayoutId::new(self.id),
            amount: money(self.amount, &self.currency)?,
            status: match self.status.as_str() {
                "paid" => PayoutStatus::Paid,
                "failed" | "canceled" => PayoutStatus::Failed,
                _ => PayoutStatus::InTransit,
            },
        })
    }
}
