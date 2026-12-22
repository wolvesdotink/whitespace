//! In-memory payment provider for tests: deterministic ids, enforced
//! invariants, and controls for each scenario the payments module tests.
//!
//! Gated by `cfg(any(test, feature = "testing"))` so no production build
//! links it. Other crates reach it through `ws-core/testing`.

#![allow(
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    clippy::disallowed_macros,
    reason = "test-only module behind cfg(any(test, feature = testing)): state comes from the double, not from strangers"
)]

use std::collections::HashMap;
use std::sync::Mutex;

use crate::money::*;
use crate::payment::*;

#[derive(Debug, Default)]
struct State {
    counter: u64,
    accounts: HashMap<String, AccountStatus>,
    checkouts: HashMap<String, (Money, Option<ChargeId>, bool)>,
    charges: HashMap<String, Charge>,
    transfers: HashMap<String, Transfer>,
    reversals: HashMap<String, TransferReversal>,
    refunds: HashMap<String, Refund>,
    disputes: HashMap<String, Dispute>,
    payouts: HashMap<String, Payout>,
    idempotency: HashMap<String, String>,
    secret: Vec<u8>,
    fail_transfer: bool,
    fail_payout: bool,
    timeout_effect: bool,
}

impl State {
    fn id(&mut self, prefix: &str) -> String {
        self.counter += 1;
        format!("{prefix}_{}", self.counter)
    }
    fn idem(&mut self, key: &str, fp: &str) -> Result<bool, ProviderError> {
        if let Some(prev) = self.idempotency.get(key) {
            return if prev == fp {
                Ok(true)
            } else {
                Err(ProviderError::IdempotencyConflict)
            };
        }
        self.idempotency.insert(key.to_owned(), fp.to_owned());
        Ok(false)
    }
    fn timeout(&mut self) -> Result<(), ProviderError> {
        if self.timeout_effect {
            self.timeout_effect = false;
            Err(ProviderError::Transient("timeout after effect".into()))
        } else {
            Ok(())
        }
    }
    fn remaining(&self, cid: &str) -> u64 {
        let c = match self.charges.get(cid) {
            Some(c) => c,
            None => return 0,
        };
        let t = self
            .transfers
            .values()
            .filter(|t| t.source_transaction.as_str() == cid)
            .fold(0u64, |a, t| a.saturating_add(t.amount.amount()));
        let rv = self
            .reversals
            .values()
            .filter(|r| {
                self.transfers
                    .get(r.transfer_id.as_str())
                    .is_some_and(|t| t.source_transaction.as_str() == cid)
            })
            .fold(0u64, |a, r| a.saturating_add(r.amount.amount()));
        let rf = self
            .refunds
            .values()
            .filter(|r| r.charge_id.as_str() == cid)
            .fold(0u64, |a, r| a.saturating_add(r.amount.amount()));
        c.amount
            .amount()
            .saturating_sub(c.fee.amount())
            .saturating_sub(t)
            .saturating_add(rv)
            .saturating_add(rf)
    }
}

/// An in-memory payment provider for tests.
///
/// Deterministic: ids count up from 1. Enforces idempotency, transfer/
/// reversal/refund bounds and destination checks. See the module docs.
pub struct InMemoryProvider(Mutex<State>);

impl std::fmt::Debug for InMemoryProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InMemoryProvider").finish_non_exhaustive()
    }
}

impl InMemoryProvider {
    /// Creates a provider with the given webhook secret.
    pub fn new(webhook_secret: &[u8]) -> Self {
        Self(Mutex::new(State {
            secret: webhook_secret.to_vec(),
            ..State::default()
        }))
    }
    fn s(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().expect("lock")
    }

    /// Completes a checkout as paid, creating a charge with `fee`.
    pub fn complete_checkout(
        &self,
        co_id: &CheckoutId,
        fee: Money,
    ) -> Result<ChargeId, ProviderError> {
        let mut s = self.s();
        let (amount, existing, done) = s
            .checkouts
            .get(co_id.as_str())
            .ok_or(ProviderError::NotFound)?;
        if *done {
            return existing
                .clone()
                .ok_or_else(|| ProviderError::Refused("already failed".into()));
        }
        let amount = *amount;
        let cid = ChargeId::new(s.id("ch"));
        let bt = BalanceTransactionId::new(s.id("bt"));
        let e = s.checkouts.get_mut(co_id.as_str()).expect("exists");
        e.1 = Some(cid.clone());
        e.2 = true;
        s.charges.insert(
            cid.as_str().to_owned(),
            Charge {
                id: cid.clone(),
                amount,
                fee,
                balance_transaction_id: bt,
                checkout_id: Some(co_id.clone()),
            },
        );
        Ok(cid)
    }

    /// Fails a checkout: no charge is created.
    pub fn fail_checkout(&self, id: &CheckoutId) -> Result<(), ProviderError> {
        let mut s = self.s();
        let e = s
            .checkouts
            .get_mut(id.as_str())
            .ok_or(ProviderError::NotFound)?;
        e.2 = true;
        Ok(())
    }

    /// Opens a dispute on a charge with `fee`.
    pub fn open_dispute(&self, cid: &ChargeId, fee: Money) -> Result<DisputeId, ProviderError> {
        let mut s = self.s();
        let c = s
            .charges
            .get(cid.as_str())
            .ok_or(ProviderError::NotFound)?
            .clone();
        let id = DisputeId::new(s.id("dp"));
        s.disputes.insert(
            id.as_str().to_owned(),
            Dispute {
                id: id.clone(),
                charge_id: cid.clone(),
                amount: c.amount,
                fee,
                status: DisputeStatus::Open,
            },
        );
        Ok(id)
    }

    /// The platform wins the dispute.
    pub fn win_dispute(&self, id: &DisputeId) -> Result<(), ProviderError> {
        self.s()
            .disputes
            .get_mut(id.as_str())
            .ok_or(ProviderError::NotFound)?
            .status = DisputeStatus::Won;
        Ok(())
    }

    /// The platform loses the dispute.
    pub fn lose_dispute(&self, id: &DisputeId) -> Result<(), ProviderError> {
        self.s()
            .disputes
            .get_mut(id.as_str())
            .ok_or(ProviderError::NotFound)?
            .status = DisputeStatus::Lost;
        Ok(())
    }

    /// Makes the next `create_transfer` call fail.
    pub fn fail_next_transfer(&self) {
        self.s().fail_transfer = true;
    }
    /// Makes the next `create_platform_payout` call fail.
    pub fn fail_next_payout(&self) {
        self.s().fail_payout = true;
    }
    /// Makes the next mutating call time out after the state was changed.
    pub fn timeout_after_effect(&self) {
        self.s().timeout_effect = true;
    }

    /// Enables a connected account so it can receive transfers.
    pub fn enable_account(&self, id: &ConnectedAccountId) {
        self.s()
            .accounts
            .insert(id.as_str().to_owned(), AccountStatus::Enabled);
    }
    /// Disables a connected account.
    pub fn disable_account(&self, id: &ConnectedAccountId) {
        self.s()
            .accounts
            .insert(id.as_str().to_owned(), AccountStatus::Disabled);
    }

    /// Produces a signed webhook payload for an event.
    pub fn webhook_payload(&self, event: &WebhookEvent) -> (Vec<u8>, String) {
        let payload = event_to_json(event);
        let sig = hmac_hex(&self.s().secret, &payload);
        (payload, sig)
    }
}

fn hmac_hex(key: &[u8], data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(key);
    h.update(data);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn event_to_json(e: &WebhookEvent) -> Vec<u8> {
    use serde_json::json;
    let v = match e {
        WebhookEvent::CheckoutCompleted {
            checkout_id,
            charge_id,
        } => {
            json!({"type":"checkout.session.completed","checkout_id":checkout_id.as_str(),"charge_id":charge_id.as_str()})
        }
        WebhookEvent::TransferCreated {
            transfer_id,
            destination,
            amount,
            transfer_group,
            metadata,
        } => {
            json!({"type":"transfer.created","transfer_id":transfer_id.as_str(),"destination":destination.as_str(),
                   "amount":amount.amount(),"currency":amount.currency().code(),"transfer_group":transfer_group,"metadata":metadata})
        }
        WebhookEvent::DisputeCreated {
            dispute_id,
            charge_id,
            amount,
            fee,
        } => {
            json!({"type":"charge.dispute.created","dispute_id":dispute_id.as_str(),"charge_id":charge_id.as_str(),
                   "amount":amount.amount(),"fee":fee.amount(),"currency":amount.currency().code()})
        }
        WebhookEvent::DisputeWon {
            dispute_id,
            charge_id,
            amount,
        } => {
            json!({"type":"charge.dispute.won","dispute_id":dispute_id.as_str(),"charge_id":charge_id.as_str(),
                   "amount":amount.amount(),"currency":amount.currency().code()})
        }
        WebhookEvent::DisputeLost {
            dispute_id,
            charge_id,
            amount,
        } => {
            json!({"type":"charge.dispute.lost","dispute_id":dispute_id.as_str(),"charge_id":charge_id.as_str(),
                   "amount":amount.amount(),"currency":amount.currency().code()})
        }
        WebhookEvent::PayoutPaid { payout_id, amount } => {
            json!({"type":"payout.paid","payout_id":payout_id.as_str(),"amount":amount.amount(),"currency":amount.currency().code()})
        }
        WebhookEvent::PayoutFailed { payout_id, amount } => {
            json!({"type":"payout.failed","payout_id":payout_id.as_str(),"amount":amount.amount(),"currency":amount.currency().code()})
        }
    };
    serde_json::to_vec(&v).expect("serialize")
}

fn parse_event(payload: &[u8]) -> Result<WebhookEvent, ProviderError> {
    let v: serde_json::Value = serde_json::from_slice(payload)
        .map_err(|e| ProviderError::Refused(format!("bad payload: {e}")))?;
    let s = |name| {
        v.get(name)
            .and_then(|s| s.as_str())
            .map(|s| s.to_owned())
            .ok_or_else(|| ProviderError::Refused(format!("missing {name}")))
    };
    let cur = || {
        Currency::from_code(&s("currency")?)
            .ok_or_else(|| ProviderError::Refused("bad currency".into()))
    };
    let money = || {
        Ok(Money::new(
            v.get("amount")
                .and_then(|a| a.as_u64())
                .ok_or_else(|| ProviderError::Refused("missing amount".into()))?,
            cur()?,
        ))
    };
    match v
        .get("type")
        .and_then(|t| t.as_str())
        .ok_or_else(|| ProviderError::Refused("missing type".into()))?
    {
        "checkout.session.completed" => Ok(WebhookEvent::CheckoutCompleted {
            checkout_id: CheckoutId::new(s("checkout_id")?),
            charge_id: ChargeId::new(s("charge_id")?),
        }),
        "transfer.created" => {
            let md = v
                .get("metadata")
                .and_then(|m| m.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|p| {
                            let a = p.as_array()?;
                            Some((
                                a.first()?.as_str()?.to_owned(),
                                a.get(1)?.as_str()?.to_owned(),
                            ))
                        })
                        .collect()
                })
                .unwrap_or_default();
            Ok(WebhookEvent::TransferCreated {
                transfer_id: TransferId::new(s("transfer_id")?),
                destination: ConnectedAccountId::new(s("destination")?),
                amount: money()?,
                transfer_group: s("transfer_group")?,
                metadata: md,
            })
        }
        "charge.dispute.created" => Ok(WebhookEvent::DisputeCreated {
            dispute_id: DisputeId::new(s("dispute_id")?),
            charge_id: ChargeId::new(s("charge_id")?),
            amount: money()?,
            fee: Money::new(
                v.get("fee")
                    .and_then(|f| f.as_u64())
                    .ok_or_else(|| ProviderError::Refused("missing fee".into()))?,
                cur()?,
            ),
        }),
        "charge.dispute.won" => Ok(WebhookEvent::DisputeWon {
            dispute_id: DisputeId::new(s("dispute_id")?),
            charge_id: ChargeId::new(s("charge_id")?),
            amount: money()?,
        }),
        "charge.dispute.lost" => Ok(WebhookEvent::DisputeLost {
            dispute_id: DisputeId::new(s("dispute_id")?),
            charge_id: ChargeId::new(s("charge_id")?),
            amount: money()?,
        }),
        "payout.paid" => Ok(WebhookEvent::PayoutPaid {
            payout_id: PayoutId::new(s("payout_id")?),
            amount: money()?,
        }),
        "payout.failed" => Ok(WebhookEvent::PayoutFailed {
            payout_id: PayoutId::new(s("payout_id")?),
            amount: money()?,
        }),
        other => Err(ProviderError::Refused(format!("unknown event: {other}"))),
    }
}

impl PaymentProvider for InMemoryProvider {
    fn create_connected_account<'a>(
        &'a self,
        _country: &'a str,
    ) -> ProviderFuture<'a, ConnectedAccountId> {
        Box::pin(async move {
            let mut s = self.s();
            let id = ConnectedAccountId::new(s.id("acct"));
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
            let s = self.s();
            let st = s
                .accounts
                .get(id.as_str())
                .copied()
                .ok_or(ProviderError::NotFound)?;
            Ok(ConnectedAccount {
                id: id.clone(),
                status: st,
            })
        })
    }
    fn create_account_link<'a>(
        &'a self,
        id: &'a ConnectedAccountId,
        _ret: &'a str,
        _ref: &'a str,
    ) -> ProviderFuture<'a, String> {
        Box::pin(async move {
            let s = self.s();
            if !s.accounts.contains_key(id.as_str()) {
                return Err(ProviderError::NotFound);
            }
            Ok(format!("https://connect.example.com/{id}"))
        })
    }
    fn create_checkout<'a>(&'a self, p: &'a CreateCheckout) -> ProviderFuture<'a, Checkout> {
        Box::pin(async move {
            let mut s = self.s();
            let id = CheckoutId::new(s.id("cs"));
            let url = format!("https://checkout.example.com/{id}");
            s.checkouts
                .insert(id.as_str().to_owned(), (p.amount, None, false));
            Ok(Checkout { id, url })
        })
    }
    fn read_charge<'a>(&'a self, id: &'a ChargeId) -> ProviderFuture<'a, Charge> {
        Box::pin(async move {
            self.s()
                .charges
                .get(id.as_str())
                .cloned()
                .ok_or(ProviderError::NotFound)
        })
    }
    fn list_charges<'a>(&'a self, _after: i64) -> ProviderFuture<'a, Vec<Charge>> {
        Box::pin(async move { Ok(self.s().charges.values().cloned().collect()) })
    }
    fn create_transfer<'a>(&'a self, p: &'a CreateTransfer) -> ProviderFuture<'a, Transfer> {
        Box::pin(async move {
            let mut s = self.s();
            if s.fail_transfer {
                s.fail_transfer = false;
                return Err(ProviderError::Refused("transfer failed by control".into()));
            }
            let fp = format!(
                "{}:{}:{}:{}",
                p.amount.amount(),
                p.destination,
                p.source_transaction,
                p.transfer_group
            );
            if s.idem(&p.idempotency_key, &fp)? {
                return s
                    .transfers
                    .values()
                    .find(|t| {
                        t.source_transaction == p.source_transaction
                            && t.destination == p.destination
                            && t.transfer_group == p.transfer_group
                    })
                    .cloned()
                    .ok_or(ProviderError::NotFound);
            }
            let st = s
                .accounts
                .get(p.destination.as_str())
                .copied()
                .ok_or(ProviderError::NotFound)?;
            if st != AccountStatus::Enabled {
                return Err(ProviderError::Refused("account not enabled".into()));
            }
            if p.amount.amount() > s.remaining(p.source_transaction.as_str()) {
                return Err(ProviderError::Refused(
                    "transfer exceeds charge balance".into(),
                ));
            }
            let id = TransferId::new(s.id("tr"));
            let t = Transfer {
                id: id.clone(),
                amount: p.amount,
                destination: p.destination.clone(),
                source_transaction: p.source_transaction.clone(),
                transfer_group: p.transfer_group.clone(),
                metadata: p.metadata.clone(),
            };
            s.transfers.insert(id.as_str().to_owned(), t.clone());
            s.timeout()?;
            Ok(t)
        })
    }
    fn list_transfers<'a>(&'a self, group: &'a str) -> ProviderFuture<'a, Vec<Transfer>> {
        Box::pin(async move {
            Ok(self
                .s()
                .transfers
                .values()
                .filter(|t| t.transfer_group == group)
                .cloned()
                .collect())
        })
    }
    fn reverse_transfer<'a>(
        &'a self,
        tid: &'a TransferId,
        ik: &'a str,
    ) -> ProviderFuture<'a, TransferReversal> {
        Box::pin(async move {
            let mut s = self.s();
            let fp = format!("reverse:{tid}");
            if s.idem(ik, &fp)? {
                return s
                    .reversals
                    .values()
                    .find(|r| r.transfer_id == *tid)
                    .cloned()
                    .ok_or(ProviderError::NotFound);
            }
            let tr = s
                .transfers
                .get(tid.as_str())
                .cloned()
                .ok_or(ProviderError::NotFound)?;
            let done: u64 = s
                .reversals
                .values()
                .filter(|r| r.transfer_id == *tid)
                .map(|r| r.amount.amount())
                .sum();
            if done >= tr.amount.amount() {
                return Err(ProviderError::Refused("fully reversed".into()));
            }
            let id = TransferReversalId::new(s.id("trr"));
            let r = TransferReversal {
                id: id.clone(),
                transfer_id: tid.clone(),
                amount: tr.amount,
            };
            s.reversals.insert(id.as_str().to_owned(), r.clone());
            Ok(r)
        })
    }
    fn create_refund<'a>(&'a self, cid: &'a ChargeId, ik: &'a str) -> ProviderFuture<'a, Refund> {
        Box::pin(async move {
            let mut s = self.s();
            let fp = format!("refund:{cid}");
            if s.idem(ik, &fp)? {
                return s
                    .refunds
                    .values()
                    .find(|r| r.charge_id == *cid)
                    .cloned()
                    .ok_or(ProviderError::NotFound);
            }
            let ch = s
                .charges
                .get(cid.as_str())
                .cloned()
                .ok_or(ProviderError::NotFound)?;
            let done: u64 = s
                .refunds
                .values()
                .filter(|r| r.charge_id == *cid)
                .map(|r| r.amount.amount())
                .sum();
            if done >= ch.amount.amount() {
                return Err(ProviderError::Refused("fully refunded".into()));
            }
            let id = RefundId::new(s.id("re"));
            let r = Refund {
                id: id.clone(),
                charge_id: cid.clone(),
                amount: ch.amount,
            };
            s.refunds.insert(id.as_str().to_owned(), r.clone());
            Ok(r)
        })
    }
    fn read_dispute<'a>(&'a self, id: &'a DisputeId) -> ProviderFuture<'a, Dispute> {
        Box::pin(async move {
            self.s()
                .disputes
                .get(id.as_str())
                .cloned()
                .ok_or(ProviderError::NotFound)
        })
    }
    fn list_disputes<'a>(&'a self, _after: i64) -> ProviderFuture<'a, Vec<Dispute>> {
        Box::pin(async move { Ok(self.s().disputes.values().cloned().collect()) })
    }
    fn create_platform_payout<'a>(
        &'a self,
        amount: &'a Money,
        ik: &'a str,
    ) -> ProviderFuture<'a, Payout> {
        Box::pin(async move {
            let mut s = self.s();
            if s.fail_payout {
                s.fail_payout = false;
                return Err(ProviderError::Refused("payout failed by control".into()));
            }
            let fp = format!("payout:{}:{}", amount.amount(), amount.currency());
            if s.idem(ik, &fp)? {
                return s
                    .payouts
                    .values()
                    .find(|p| p.amount == *amount)
                    .cloned()
                    .ok_or(ProviderError::NotFound);
            }
            let id = PayoutId::new(s.id("po"));
            let p = Payout {
                id: id.clone(),
                amount: *amount,
                status: PayoutStatus::Paid,
            };
            s.payouts.insert(id.as_str().to_owned(), p.clone());
            Ok(p)
        })
    }
    fn list_platform_payouts<'a>(&'a self, _after: i64) -> ProviderFuture<'a, Vec<Payout>> {
        Box::pin(async move { Ok(self.s().payouts.values().cloned().collect()) })
    }
    fn verify_webhook<'a>(
        &'a self,
        payload: &'a [u8],
        sig: &'a str,
    ) -> ProviderFuture<'a, WebhookEvent> {
        Box::pin(async move {
            let expected = hmac_hex(&self.s().secret, payload);
            if expected != sig {
                return Err(ProviderError::Refused("bad signature".into()));
            }
            parse_event(payload)
        })
    }
}
