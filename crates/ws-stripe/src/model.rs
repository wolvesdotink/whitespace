//! Stripe's objects, as far as the hub reads them, and what they are in the
//! hub's words.

use serde::Deserialize;
use ws_core::{
    BalanceTransaction, BalanceTransactionId, BalanceTransactionKind, ChargeId, Currency, Money,
    ProviderError, Refund, RefundId, RefundStatus,
};

use crate::{is_word, malformed};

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
