//! In-memory payment provider for tests: deterministic ids, enforced
//! invariants, and controls for each scenario the payments module tests.
//!
//! Gated by `cfg(any(test, feature = "testing"))` so no production build
//! links it. Other crates reach it through `ws-core/testing`.

// This module is test-only code behind a feature gate. The hostile-input
// lints of ws-core's lib.rs apply here when the feature is on and cfg(test)
// is off, but every caller is a test. The expects and formats are safe
// because the state comes from the double's own methods, not from strangers.
#![allow(
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    clippy::disallowed_macros,
    reason = "test-only module behind cfg(any(test, feature = testing)): state comes from the double, not from strangers"
)]

use std::collections::HashMap;
use std::sync::Mutex;

use crate::money::{
    BalanceTransactionId, ChargeId, CheckoutId, ConnectedAccountId, DisputeId, Money, PayoutId,
    ProviderError, RefundId, TransferId, TransferReversalId,
};
use crate::payment::{
    AccountStatus, Charge, Checkout, ConnectedAccount, CreateCheckout, CreateTransfer, Dispute,
    DisputeStatus, PaymentProvider, Payout, PayoutStatus, ProviderFuture, Refund, Transfer,
    TransferReversal, WebhookEvent,
};

/// A checkout in the double's state.
#[derive(Debug, Clone)]
pub struct TestCheckout {
    /// The checkout id.
    pub id: CheckoutId,
    /// The charge amount.
    pub amount: Money,
    /// The charge the checkout created, once completed.
    pub charge_id: Option<ChargeId>,
    /// Whether the checkout was completed.
    pub completed: bool,
}

/// Internal state of the in-memory provider.
#[derive(Debug, Default)]
struct State {
    counter: u64,
    accounts: HashMap<String, AccountStatus>,
    checkouts: HashMap<String, TestCheckout>,
    charges: HashMap<String, Charge>,
    transfers: HashMap<String, Transfer>,
    reversals: HashMap<String, TransferReversal>,
    refunds: HashMap<String, Refund>,
    disputes: HashMap<String, Dispute>,
    payouts: HashMap<String, Payout>,
    idempotency: HashMap<String, String>,
    webhook_secret: Vec<u8>,
    // Controls
    fail_next_transfer: bool,
    fail_next_payout: bool,
    timeout_after_effect: bool,
}

impl State {
    fn next_id(&mut self, prefix: &str) -> String {
        self.counter = self.counter.wrapping_add(1);
        format!("{prefix}_{}", self.counter)
    }
}

/// An in-memory payment provider for tests.
///
/// Deterministic: ids count up, the caller passes times through
/// controls. Holds accounts, checkouts, charges, transfers, reversals,
/// refunds, disputes and payouts. Enforces:
///
/// - **Idempotency**: the same key with the same parameters returns the
///   first result; with different parameters it returns
///   [`ProviderError::IdempotencyConflict`].
/// - **Transfer bound**: a transfer cannot exceed what its source charge
///   has left (charge amount minus fee minus prior transfers).
/// - **Reversal bound**: a reversal cannot exceed the transfer.
/// - **Refund bound**: a refund cannot exceed the charge.
/// - **Destination**: a transfer to an account that is not `Enabled` is
///   refused.
///
/// Controls: [`complete_checkout`](Self::complete_checkout),
/// [`fail_checkout`](Self::fail_checkout),
/// [`open_dispute`](Self::open_dispute),
/// [`win_dispute`](Self::win_dispute),
/// [`lose_dispute`](Self::lose_dispute),
/// [`fail_next_transfer`](Self::fail_next_transfer),
/// [`fail_next_payout`](Self::fail_next_payout),
/// [`timeout_after_effect`](Self::timeout_after_effect),
/// [`webhook_payload`](Self::webhook_payload).
pub struct InMemoryProvider {
    state: Mutex<State>,
}

impl std::fmt::Debug for InMemoryProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InMemoryProvider").finish_non_exhaustive()
    }
}

impl InMemoryProvider {
    /// Creates a provider with the given webhook secret.
    pub fn new(webhook_secret: &[u8]) -> Self {
        Self {
            state: Mutex::new(State {
                webhook_secret: webhook_secret.to_vec(),
                ..State::default()
            }),
        }
    }

    /// Completes a checkout as paid, creating a charge with the given
    /// fee. Returns the charge id.
    pub fn complete_checkout(
        &self,
        checkout_id: &CheckoutId,
        fee: Money,
    ) -> Result<ChargeId, ProviderError> {
        let mut s = self.state.lock().expect("lock");
        let co = s
            .checkouts
            .get(checkout_id.as_str())
            .ok_or(ProviderError::NotFound)?;
        if co.completed {
            return co
                .charge_id
                .clone()
                .ok_or_else(|| ProviderError::Refused("already failed".into()));
        }
        let amount = co.amount;
        let charge_id = ChargeId::new(s.next_id("ch"));
        let bt_id = BalanceTransactionId::new(s.next_id("bt"));
        let co = s.checkouts.get_mut(checkout_id.as_str()).expect("exists");
        co.completed = true;
        co.charge_id = Some(charge_id.clone());
        let charge = Charge {
            id: charge_id.clone(),
            amount,
            fee,
            balance_transaction_id: bt_id,
            checkout_id: Some(checkout_id.clone()),
        };
        s.charges.insert(charge_id.as_str().to_owned(), charge);
        Ok(charge_id)
    }

    /// Fails a checkout: no charge is created.
    pub fn fail_checkout(&self, checkout_id: &CheckoutId) -> Result<(), ProviderError> {
        let mut s = self.state.lock().expect("lock");
        let co = s
            .checkouts
            .get_mut(checkout_id.as_str())
            .ok_or(ProviderError::NotFound)?;
        co.completed = true;
        Ok(())
    }

    /// Opens a dispute on a charge with the given fee.
    pub fn open_dispute(
        &self,
        charge_id: &ChargeId,
        fee: Money,
    ) -> Result<DisputeId, ProviderError> {
        let mut s = self.state.lock().expect("lock");
        let charge = s
            .charges
            .get(charge_id.as_str())
            .ok_or(ProviderError::NotFound)?
            .clone();
        let id = DisputeId::new(s.next_id("dp"));
        s.disputes.insert(
            id.as_str().to_owned(),
            Dispute {
                id: id.clone(),
                charge_id: charge_id.clone(),
                amount: charge.amount,
                fee,
                status: DisputeStatus::Open,
            },
        );
        Ok(id)
    }

    /// The platform wins the dispute.
    pub fn win_dispute(&self, dispute_id: &DisputeId) -> Result<(), ProviderError> {
        let mut s = self.state.lock().expect("lock");
        let d = s
            .disputes
            .get_mut(dispute_id.as_str())
            .ok_or(ProviderError::NotFound)?;
        d.status = DisputeStatus::Won;
        Ok(())
    }

    /// The platform loses the dispute.
    pub fn lose_dispute(&self, dispute_id: &DisputeId) -> Result<(), ProviderError> {
        let mut s = self.state.lock().expect("lock");
        let d = s
            .disputes
            .get_mut(dispute_id.as_str())
            .ok_or(ProviderError::NotFound)?;
        d.status = DisputeStatus::Lost;
        Ok(())
    }

    /// Makes the next `create_transfer` call fail.
    pub fn fail_next_transfer(&self) {
        self.state.lock().expect("lock").fail_next_transfer = true;
    }

    /// Makes the next `create_platform_payout` call fail.
    pub fn fail_next_payout(&self) {
        self.state.lock().expect("lock").fail_next_payout = true;
    }

    /// Makes the next mutating call time out after the state was changed:
    /// the caller sees a transient error but the effect happened. The
    /// caller resolves it by listing the transfer group.
    pub fn timeout_after_effect(&self) {
        self.state.lock().expect("lock").timeout_after_effect = true;
    }

    /// Produces a signed webhook payload for an event. The signature is
    /// an HMAC-SHA256 hex digest of the payload with the webhook secret.
    pub fn webhook_payload(&self, event: &WebhookEvent) -> (Vec<u8>, String) {
        let payload = serde_json::to_vec(event).expect("serialize");
        let s = self.state.lock().expect("lock");
        let signature = hmac_hex(&s.webhook_secret, &payload);
        (payload, signature)
    }

    /// Enables a connected account so it can receive transfers.
    pub fn enable_account(&self, id: &ConnectedAccountId) {
        let mut s = self.state.lock().expect("lock");
        s.accounts
            .insert(id.as_str().to_owned(), AccountStatus::Enabled);
    }

    /// Disables a connected account.
    pub fn disable_account(&self, id: &ConnectedAccountId) {
        let mut s = self.state.lock().expect("lock");
        s.accounts
            .insert(id.as_str().to_owned(), AccountStatus::Disabled);
    }

    fn check_idempotency(
        s: &mut State,
        key: &str,
        fingerprint: &str,
    ) -> Result<Option<String>, ProviderError> {
        if let Some(prev) = s.idempotency.get(key) {
            if prev == fingerprint {
                return Ok(Some(prev.clone()));
            }
            return Err(ProviderError::IdempotencyConflict);
        }
        s.idempotency.insert(key.to_owned(), fingerprint.to_owned());
        Ok(None)
    }

    fn maybe_timeout(s: &mut State) -> Result<(), ProviderError> {
        if s.timeout_after_effect {
            s.timeout_after_effect = false;
            return Err(ProviderError::Transient("timeout after effect".into()));
        }
        Ok(())
    }

    fn remaining_for_charge(s: &State, charge_id: &str) -> u64 {
        let charge = match s.charges.get(charge_id) {
            Some(c) => c,
            None => return 0,
        };
        let gross = charge.amount.amount();
        let fee = charge.fee.amount();
        let transferred = s
            .transfers
            .values()
            .filter(|t| t.source_transaction.as_str() == charge_id)
            .fold(0u64, |acc, t| acc.saturating_add(t.amount.amount()));
        let reversed = s
            .reversals
            .values()
            .filter(|r| {
                s.transfers
                    .get(r.transfer_id.as_str())
                    .is_some_and(|t| t.source_transaction.as_str() == charge_id)
            })
            .fold(0u64, |acc, r| acc.saturating_add(r.amount.amount()));
        let refunded = s
            .refunds
            .values()
            .filter(|r| r.charge_id.as_str() == charge_id)
            .fold(0u64, |acc, r| acc.saturating_add(r.amount.amount()));
        gross
            .saturating_sub(fee)
            .saturating_sub(transferred)
            .saturating_add(reversed)
            .saturating_add(refunded)
    }
}

fn hmac_hex(key: &[u8], data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(key);
    hasher.update(data);
    let result = hasher.finalize();
    result.iter().map(|b| format!("{b:02x}")).collect()
}

impl serde::Serialize for WebhookEvent {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(None)?;
        match self {
            Self::CheckoutCompleted {
                checkout_id,
                charge_id,
            } => {
                map.serialize_entry("type", "checkout.session.completed")?;
                map.serialize_entry("checkout_id", checkout_id.as_str())?;
                map.serialize_entry("charge_id", charge_id.as_str())?;
            }
            Self::TransferCreated {
                transfer_id,
                destination,
                amount,
                transfer_group,
                metadata,
            } => {
                map.serialize_entry("type", "transfer.created")?;
                map.serialize_entry("transfer_id", transfer_id.as_str())?;
                map.serialize_entry("destination", destination.as_str())?;
                map.serialize_entry("amount", &amount.amount())?;
                map.serialize_entry("currency", amount.currency().code())?;
                map.serialize_entry("transfer_group", transfer_group)?;
                map.serialize_entry("metadata", metadata)?;
            }
            Self::DisputeCreated {
                dispute_id,
                charge_id,
                amount,
                fee,
            } => {
                map.serialize_entry("type", "charge.dispute.created")?;
                map.serialize_entry("dispute_id", dispute_id.as_str())?;
                map.serialize_entry("charge_id", charge_id.as_str())?;
                map.serialize_entry("amount", &amount.amount())?;
                map.serialize_entry("fee", &fee.amount())?;
                map.serialize_entry("currency", amount.currency().code())?;
            }
            Self::DisputeWon {
                dispute_id,
                charge_id,
                amount,
            } => {
                map.serialize_entry("type", "charge.dispute.won")?;
                map.serialize_entry("dispute_id", dispute_id.as_str())?;
                map.serialize_entry("charge_id", charge_id.as_str())?;
                map.serialize_entry("amount", &amount.amount())?;
                map.serialize_entry("currency", amount.currency().code())?;
            }
            Self::DisputeLost {
                dispute_id,
                charge_id,
                amount,
            } => {
                map.serialize_entry("type", "charge.dispute.lost")?;
                map.serialize_entry("dispute_id", dispute_id.as_str())?;
                map.serialize_entry("charge_id", charge_id.as_str())?;
                map.serialize_entry("amount", &amount.amount())?;
                map.serialize_entry("currency", amount.currency().code())?;
            }
            Self::PayoutPaid { payout_id, amount } => {
                map.serialize_entry("type", "payout.paid")?;
                map.serialize_entry("payout_id", payout_id.as_str())?;
                map.serialize_entry("amount", &amount.amount())?;
                map.serialize_entry("currency", amount.currency().code())?;
            }
            Self::PayoutFailed { payout_id, amount } => {
                map.serialize_entry("type", "payout.failed")?;
                map.serialize_entry("payout_id", payout_id.as_str())?;
                map.serialize_entry("amount", &amount.amount())?;
                map.serialize_entry("currency", amount.currency().code())?;
            }
        }
        map.end()
    }
}

impl PaymentProvider for InMemoryProvider {
    fn create_connected_account<'a>(
        &'a self,
        _country: &'a str,
    ) -> ProviderFuture<'a, ConnectedAccountId> {
        Box::pin(async move {
            let mut s = self.state.lock().expect("lock");
            let id = ConnectedAccountId::new(s.next_id("acct"));
            s.accounts
                .insert(id.as_str().to_owned(), AccountStatus::Pending);
            Ok(id)
        })
    }

    fn read_connected_account<'a>(
        &'a self,
        id: &'a ConnectedAccountId,
    ) -> ProviderFuture<'a, ConnectedAccount> {
        Box::pin(async move {
            let s = self.state.lock().expect("lock");
            let status = s
                .accounts
                .get(id.as_str())
                .copied()
                .ok_or(ProviderError::NotFound)?;
            Ok(ConnectedAccount {
                id: id.clone(),
                status,
            })
        })
    }

    fn create_account_link<'a>(
        &'a self,
        id: &'a ConnectedAccountId,
        _return_url: &'a str,
        _refresh_url: &'a str,
    ) -> ProviderFuture<'a, String> {
        Box::pin(async move {
            let s = self.state.lock().expect("lock");
            if !s.accounts.contains_key(id.as_str()) {
                return Err(ProviderError::NotFound);
            }
            Ok(format!("https://connect.example.com/setup/{}", id))
        })
    }

    fn create_checkout<'a>(&'a self, params: &'a CreateCheckout) -> ProviderFuture<'a, Checkout> {
        Box::pin(async move {
            let mut s = self.state.lock().expect("lock");
            let id = CheckoutId::new(s.next_id("cs"));
            let url = format!("https://checkout.example.com/{}", id);
            s.checkouts.insert(
                id.as_str().to_owned(),
                TestCheckout {
                    id: id.clone(),
                    amount: params.amount,
                    charge_id: None,
                    completed: false,
                },
            );
            Ok(Checkout { id, url })
        })
    }

    fn read_charge<'a>(&'a self, id: &'a ChargeId) -> ProviderFuture<'a, Charge> {
        Box::pin(async move {
            let s = self.state.lock().expect("lock");
            s.charges
                .get(id.as_str())
                .cloned()
                .ok_or(ProviderError::NotFound)
        })
    }

    fn list_charges<'a>(&'a self, _created_after: i64) -> ProviderFuture<'a, Vec<Charge>> {
        Box::pin(async move {
            let s = self.state.lock().expect("lock");
            Ok(s.charges.values().cloned().collect())
        })
    }

    fn create_transfer<'a>(&'a self, params: &'a CreateTransfer) -> ProviderFuture<'a, Transfer> {
        Box::pin(async move {
            let mut s = self.state.lock().expect("lock");

            if s.fail_next_transfer {
                s.fail_next_transfer = false;
                return Err(ProviderError::Refused("transfer failed by control".into()));
            }

            let fingerprint = format!(
                "{}:{}:{}:{}",
                params.amount.amount(),
                params.destination,
                params.source_transaction,
                params.transfer_group
            );
            if let Some(_prev) =
                Self::check_idempotency(&mut s, &params.idempotency_key, &fingerprint)?
            {
                let transfer = s
                    .transfers
                    .values()
                    .find(|t| {
                        t.source_transaction == params.source_transaction
                            && t.destination == params.destination
                            && t.transfer_group == params.transfer_group
                    })
                    .cloned()
                    .ok_or(ProviderError::NotFound)?;
                return Ok(transfer);
            }

            let acct_status = s
                .accounts
                .get(params.destination.as_str())
                .copied()
                .ok_or(ProviderError::NotFound)?;
            if acct_status != AccountStatus::Enabled {
                return Err(ProviderError::Refused("account not enabled".into()));
            }

            let remaining = Self::remaining_for_charge(&s, params.source_transaction.as_str());
            if params.amount.amount() > remaining {
                return Err(ProviderError::Refused(
                    "transfer exceeds charge balance".into(),
                ));
            }

            let id = TransferId::new(s.next_id("tr"));
            let transfer = Transfer {
                id: id.clone(),
                amount: params.amount,
                destination: params.destination.clone(),
                source_transaction: params.source_transaction.clone(),
                transfer_group: params.transfer_group.clone(),
                metadata: params.metadata.clone(),
            };
            s.transfers.insert(id.as_str().to_owned(), transfer.clone());

            Self::maybe_timeout(&mut s)?;

            Ok(transfer)
        })
    }

    fn list_transfers<'a>(&'a self, transfer_group: &'a str) -> ProviderFuture<'a, Vec<Transfer>> {
        Box::pin(async move {
            let s = self.state.lock().expect("lock");
            Ok(s.transfers
                .values()
                .filter(|t| t.transfer_group == transfer_group)
                .cloned()
                .collect())
        })
    }

    fn reverse_transfer<'a>(
        &'a self,
        transfer_id: &'a TransferId,
        idempotency_key: &'a str,
    ) -> ProviderFuture<'a, TransferReversal> {
        Box::pin(async move {
            let mut s = self.state.lock().expect("lock");

            let fingerprint = format!("reverse:{transfer_id}");
            if let Some(_prev) = Self::check_idempotency(&mut s, idempotency_key, &fingerprint)? {
                return s
                    .reversals
                    .values()
                    .find(|r| r.transfer_id == *transfer_id)
                    .cloned()
                    .ok_or(ProviderError::NotFound);
            }

            let transfer = s
                .transfers
                .get(transfer_id.as_str())
                .cloned()
                .ok_or(ProviderError::NotFound)?;

            let already_reversed: u64 = s
                .reversals
                .values()
                .filter(|r| r.transfer_id == *transfer_id)
                .map(|r| r.amount.amount())
                .sum();
            if already_reversed >= transfer.amount.amount() {
                return Err(ProviderError::Refused("fully reversed".into()));
            }

            let id = TransferReversalId::new(s.next_id("trr"));
            let reversal = TransferReversal {
                id: id.clone(),
                transfer_id: transfer_id.clone(),
                amount: transfer.amount,
            };
            s.reversals.insert(id.as_str().to_owned(), reversal.clone());
            Ok(reversal)
        })
    }

    fn create_refund<'a>(
        &'a self,
        charge_id: &'a ChargeId,
        idempotency_key: &'a str,
    ) -> ProviderFuture<'a, Refund> {
        Box::pin(async move {
            let mut s = self.state.lock().expect("lock");

            let fingerprint = format!("refund:{charge_id}");
            if let Some(_prev) = Self::check_idempotency(&mut s, idempotency_key, &fingerprint)? {
                return s
                    .refunds
                    .values()
                    .find(|r| r.charge_id == *charge_id)
                    .cloned()
                    .ok_or(ProviderError::NotFound);
            }

            let charge = s
                .charges
                .get(charge_id.as_str())
                .cloned()
                .ok_or(ProviderError::NotFound)?;

            let already_refunded: u64 = s
                .refunds
                .values()
                .filter(|r| r.charge_id == *charge_id)
                .map(|r| r.amount.amount())
                .sum();
            if already_refunded >= charge.amount.amount() {
                return Err(ProviderError::Refused("fully refunded".into()));
            }

            let id = RefundId::new(s.next_id("re"));
            let refund = Refund {
                id: id.clone(),
                charge_id: charge_id.clone(),
                amount: charge.amount,
            };
            s.refunds.insert(id.as_str().to_owned(), refund.clone());
            Ok(refund)
        })
    }

    fn read_dispute<'a>(&'a self, id: &'a DisputeId) -> ProviderFuture<'a, Dispute> {
        Box::pin(async move {
            let s = self.state.lock().expect("lock");
            s.disputes
                .get(id.as_str())
                .cloned()
                .ok_or(ProviderError::NotFound)
        })
    }

    fn list_disputes<'a>(&'a self, _created_after: i64) -> ProviderFuture<'a, Vec<Dispute>> {
        Box::pin(async move {
            let s = self.state.lock().expect("lock");
            Ok(s.disputes.values().cloned().collect())
        })
    }

    fn create_platform_payout<'a>(
        &'a self,
        amount: &'a Money,
        idempotency_key: &'a str,
    ) -> ProviderFuture<'a, Payout> {
        Box::pin(async move {
            let mut s = self.state.lock().expect("lock");

            if s.fail_next_payout {
                s.fail_next_payout = false;
                return Err(ProviderError::Refused("payout failed by control".into()));
            }

            let fingerprint = format!("payout:{}:{}", amount.amount(), amount.currency());
            if let Some(_prev) = Self::check_idempotency(&mut s, idempotency_key, &fingerprint)? {
                return s
                    .payouts
                    .values()
                    .find(|p| p.amount == *amount)
                    .cloned()
                    .ok_or(ProviderError::NotFound);
            }

            let id = PayoutId::new(s.next_id("po"));
            let payout = Payout {
                id: id.clone(),
                amount: *amount,
                status: PayoutStatus::Paid,
            };
            s.payouts.insert(id.as_str().to_owned(), payout.clone());
            Ok(payout)
        })
    }

    fn list_platform_payouts<'a>(&'a self, _created_after: i64) -> ProviderFuture<'a, Vec<Payout>> {
        Box::pin(async move {
            let s = self.state.lock().expect("lock");
            Ok(s.payouts.values().cloned().collect())
        })
    }

    fn verify_webhook<'a>(
        &'a self,
        payload: &'a [u8],
        signature: &'a str,
    ) -> ProviderFuture<'a, WebhookEvent> {
        Box::pin(async move {
            let s = self.state.lock().expect("lock");
            let expected = hmac_hex(&s.webhook_secret, payload);
            if expected != signature {
                return Err(ProviderError::Refused("bad signature".into()));
            }
            drop(s);
            let event: serde_json::Value = serde_json::from_slice(payload)
                .map_err(|e| ProviderError::Refused(format!("bad payload: {e}")))?;
            parse_webhook_event(&event)
        })
    }
}

fn parse_webhook_event(v: &serde_json::Value) -> Result<WebhookEvent, ProviderError> {
    let typ = v
        .get("type")
        .and_then(|t| t.as_str())
        .ok_or_else(|| ProviderError::Refused("missing type".into()))?;
    match typ {
        "checkout.session.completed" => Ok(WebhookEvent::CheckoutCompleted {
            checkout_id: CheckoutId::new(str_field(v, "checkout_id")?),
            charge_id: ChargeId::new(str_field(v, "charge_id")?),
        }),
        "transfer.created" => {
            let metadata_val = v.get("metadata").and_then(|m| m.as_array());
            let metadata = metadata_val
                .map(|arr| {
                    arr.iter()
                        .filter_map(|pair| {
                            let a = pair.as_array()?;
                            Some((
                                a.first()?.as_str()?.to_owned(),
                                a.get(1)?.as_str()?.to_owned(),
                            ))
                        })
                        .collect()
                })
                .unwrap_or_default();
            Ok(WebhookEvent::TransferCreated {
                transfer_id: TransferId::new(str_field(v, "transfer_id")?),
                destination: ConnectedAccountId::new(str_field(v, "destination")?),
                amount: money_fields(v)?,
                transfer_group: str_field(v, "transfer_group")?,
                metadata,
            })
        }
        "charge.dispute.created" => Ok(WebhookEvent::DisputeCreated {
            dispute_id: DisputeId::new(str_field(v, "dispute_id")?),
            charge_id: ChargeId::new(str_field(v, "charge_id")?),
            amount: money_fields(v)?,
            fee: Money::new(
                v.get("fee")
                    .and_then(|f| f.as_u64())
                    .ok_or_else(|| ProviderError::Refused("missing fee".into()))?,
                currency_field(v)?,
            ),
        }),
        "charge.dispute.won" => Ok(WebhookEvent::DisputeWon {
            dispute_id: DisputeId::new(str_field(v, "dispute_id")?),
            charge_id: ChargeId::new(str_field(v, "charge_id")?),
            amount: money_fields(v)?,
        }),
        "charge.dispute.lost" => Ok(WebhookEvent::DisputeLost {
            dispute_id: DisputeId::new(str_field(v, "dispute_id")?),
            charge_id: ChargeId::new(str_field(v, "charge_id")?),
            amount: money_fields(v)?,
        }),
        "payout.paid" => Ok(WebhookEvent::PayoutPaid {
            payout_id: PayoutId::new(str_field(v, "payout_id")?),
            amount: money_fields(v)?,
        }),
        "payout.failed" => Ok(WebhookEvent::PayoutFailed {
            payout_id: PayoutId::new(str_field(v, "payout_id")?),
            amount: money_fields(v)?,
        }),
        other => Err(ProviderError::Refused(format!("unknown event: {other}"))),
    }
}

fn str_field(v: &serde_json::Value, name: &str) -> Result<String, ProviderError> {
    v.get(name)
        .and_then(|s| s.as_str())
        .map(|s| s.to_owned())
        .ok_or_else(|| ProviderError::Refused(format!("missing {name}")))
}

fn currency_field(v: &serde_json::Value) -> Result<crate::money::Currency, ProviderError> {
    let code = str_field(v, "currency")?;
    crate::money::Currency::from_code(&code)
        .ok_or_else(|| ProviderError::Refused(format!("unknown currency: {code}")))
}

fn money_fields(v: &serde_json::Value) -> Result<Money, ProviderError> {
    let amount = v
        .get("amount")
        .and_then(|a| a.as_u64())
        .ok_or_else(|| ProviderError::Refused("missing amount".into()))?;
    let currency = currency_field(v)?;
    Ok(Money::new(amount, currency))
}
