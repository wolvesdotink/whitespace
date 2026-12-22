//! In-memory payment provider for tests: deterministic ids, a clock the
//! test sets, the refusals of a real provider, and controls for what
//! happens on the provider's side.
//!
//! Gated by `cfg(any(test, feature = "testing"))` so no production build
//! links it. Other crates reach it through `ws-core/testing`.

use std::collections::HashMap;
use std::mem::take;
use std::sync::{Mutex, MutexGuard, PoisonError};

use sha2::{Digest, Sha256};

use crate::money::*;
use crate::payment::*;

/// How long an idempotency key is remembered, in seconds: the 24 hours of
/// section 12 of `docs/decisions/0006-money.md`.
const KEY_LIFETIME: i64 = 24 * 60 * 60;

/// An object with its id and the time the provider created it.
#[derive(Debug)]
struct Stored<T> {
    id: String,
    created: i64,
    object: T,
}

/// The objects of one kind, in the order of their creation.
type Table<T> = Vec<Stored<T>>;

/// A Checkout session, open until it is completed or failed.
#[derive(Debug, Clone)]
struct Session {
    checkout: Checkout,
    amount: Money,
    open: bool,
}

/// What an idempotency key was used for.
#[derive(Debug)]
struct UsedKey {
    /// The operation with every parameter.
    call: String,
    /// The id of the object the call made.
    made: String,
    used: i64,
}

#[derive(Debug, Default)]
struct State {
    secret: Vec<u8>,
    now: i64,
    last_id: u64,
    keys: HashMap<String, UsedKey>,
    accounts: Table<ConnectedAccount>,
    sessions: Table<Session>,
    charges: Table<Charge>,
    transfers: Table<Transfer>,
    reversals: Table<TransferReversal>,
    refunds: Table<Refund>,
    disputes: Table<Dispute>,
    payouts: Table<Payout>,
    refuse_next: bool,
    timeout_after_effect: bool,
}

fn refused<T>(why: &str) -> Result<T, ProviderError> {
    Err(ProviderError::Refused(why.to_owned()))
}

fn find<'t, T>(table: &'t Table<T>, id: &str) -> Result<&'t T, ProviderError> {
    let found = table.iter().find(|stored| stored.id == id);
    found.map(|s| &s.object).ok_or(ProviderError::NotFound)
}

fn find_mut<'t, T>(table: &'t mut Table<T>, id: &str) -> Result<&'t mut T, ProviderError> {
    let found = table.iter_mut().find(|stored| stored.id == id);
    found.map(|s| &mut s.object).ok_or(ProviderError::NotFound)
}

fn since<T: Clone>(table: &Table<T>, created_after: i64) -> Vec<T> {
    let listed = table.iter().filter(|s| s.created > created_after);
    listed.map(|s| s.object.clone()).collect()
}

impl State {
    fn next_id(&mut self, prefix: &str) -> String {
        self.last_id = self.last_id.saturating_add(1);
        format!("{prefix}_{}", self.last_id)
    }

    /// Stores the object that `make` builds for a new id, with the time. A
    /// refusal of `make` stores nothing.
    fn store<T: Clone>(
        &mut self,
        table: fn(&mut Self) -> &mut Table<T>,
        prefix: &str,
        make: impl FnOnce(&Self, String) -> Result<T, ProviderError>,
    ) -> Result<(String, T), ProviderError> {
        let id = self.next_id(prefix);
        let object = make(self, id.clone())?;
        let stored = Stored {
            id: id.clone(),
            created: self.now,
            object: object.clone(),
        };
        table(self).push(stored);
        Ok((id, object))
    }

    /// Runs one call of the provider's interface that changes state. `key`
    /// is the idempotency key with the call it stands for: a repeat of the
    /// call answers the object it made, another call conflicts. Only a call
    /// that succeeded uses its key. A timeout comes after both.
    fn change<T: Clone>(
        &mut self,
        key: Option<(&str, String)>,
        table: fn(&mut Self) -> &mut Table<T>,
        prefix: &str,
        make: impl FnOnce(&Self, String) -> Result<T, ProviderError>,
    ) -> Result<T, ProviderError> {
        if let Some((key, call)) = &key
            && let Some(earlier) = self.keys.get(*key)
            && self.now.saturating_sub(earlier.used) < KEY_LIFETIME
        {
            if earlier.call != *call {
                return Err(ProviderError::IdempotencyConflict);
            }
            let made = earlier.made.clone();
            return find(table(self), &made).cloned();
        }
        let refuse = take(&mut self.refuse_next);
        let (made, object) = self.store(table, prefix, |state, id| {
            if refuse {
                return refused("the test refuses this call");
            }
            make(state, id)
        })?;
        if let Some((key, call)) = key {
            let used = self.now;
            let key = key.to_owned();
            self.keys.insert(key, UsedKey { call, made, used });
        }
        if take(&mut self.timeout_after_effect) {
            return Err(ProviderError::Transient("timed out".to_owned()));
        }
        Ok(object)
    }

    /// What a charge has left to transfer: its amount, less its fee, less
    /// what was transferred and not reversed, less what was refunded.
    /// Refused while the fee is not settled.
    fn left(&self, charge: &Charge) -> Result<u64, ProviderError> {
        let Some(settled) = &charge.settled else {
            return refused("the fee of the charge is not settled");
        };
        let transfers = self.transfers.iter().map(|s| &s.object);
        let refunds = self.refunds.iter().map(|s| &s.object);
        let transferred = transfers
            .filter(|t| t.source_transaction == charge.id && !self.is_reversed(&t.id))
            .map(|t| t.amount);
        let refunded = refunds.filter(|r| r.charge_id == charge.id);
        let gone = transferred.chain(refunded.map(|r| r.amount));
        Ok(gone
            .chain([settled.fee])
            .fold(charge.amount.amount(), |left, gone| {
                left.saturating_sub(gone.amount())
            }))
    }

    /// A reversal always takes back the whole transfer.
    fn is_reversed(&self, transfer: &TransferId) -> bool {
        let mut reversals = self.reversals.iter();
        reversals.any(|s| s.object.transfer_id == *transfer)
    }

    fn refuse_disputed(&self, charge: &ChargeId) -> Result<(), ProviderError> {
        let mut disputes = self.disputes.iter().map(|s| &s.object);
        if disputes.any(|d| d.charge_id == *charge && d.status != DisputeStatus::Won) {
            return refused("the charge has an open or lost dispute");
        }
        Ok(())
    }
}

fn refuse_zero(amount: Money) -> Result<(), ProviderError> {
    if amount.amount() == 0 {
        return refused("the amount is zero");
    }
    Ok(())
}

fn refuse_other_currency(amount: Money, charge: Money) -> Result<(), ProviderError> {
    if amount.currency() != charge.currency() {
        return refused("the currency is not the charge's");
    }
    Ok(())
}

/// SHA-256 over the secret and the payload, as hex: a keyed hash of the
/// double's own, not HMAC and not the scheme of any provider.
fn keyed_hash(secret: &[u8], payload: &[u8]) -> String {
    let hash = Sha256::new().chain_update(secret).chain_update(payload);
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// An in-memory payment provider for tests. `crates/ws-core/README.md`
/// lists what it enforces and what it does not.
///
/// Ids count up from 1. The clock stands at 0 until
/// [`set_time`](Self::set_time) moves it. The methods that are not of
/// [`PaymentProvider`] are the test's controls: what the supporter, the
/// bank or the provider itself does.
#[derive(Debug)]
pub struct InMemoryProvider(Mutex<State>);

impl InMemoryProvider {
    /// Creates a provider that signs its webhooks with `webhook_secret`.
    pub fn new(webhook_secret: &[u8]) -> Self {
        Self(Mutex::new(State {
            secret: webhook_secret.to_vec(),
            ..State::default()
        }))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sets the clock to `now` (Unix seconds).
    pub fn set_time(&self, now: i64) {
        self.state().now = now;
    }

    /// Refuses the next call that would change state. The call has no
    /// effect and leaves its idempotency key free. A repeat that only
    /// answers an earlier result does not count.
    pub fn refuse_next(&self) {
        self.state().refuse_next = true;
    }

    /// Lets the next call that changes state take effect and answer
    /// [`ProviderError::Transient`]. A refused call, and a repeat that only
    /// answers an earlier result, do not count.
    pub fn timeout_after_effect(&self) {
        self.state().timeout_after_effect = true;
    }

    /// Sets the status of a connected account.
    pub fn set_account_status(
        &self,
        id: &ConnectedAccountId,
        status: AccountStatus,
    ) -> Result<(), ProviderError> {
        find_mut(&mut self.state().accounts, id.as_str())?.status = status;
        Ok(())
    }

    /// Completes an open checkout as paid, which creates its charge. The
    /// charge has no fee until [`settle_charge`](Self::settle_charge).
    pub fn complete_checkout(&self, id: &CheckoutId) -> Result<ChargeId, ProviderError> {
        let mut state = self.state();
        let amount = close_session(&mut state, id)?;
        let (_, charge) = state.store(
            |s| &mut s.charges,
            "ch",
            |_, charge| {
                Ok(Charge {
                    id: ChargeId::new(charge),
                    amount,
                    settled: None,
                    checkout_id: Some(id.clone()),
                })
            },
        )?;
        Ok(charge.id)
    }

    /// Settles a charge with the provider's `fee`.
    pub fn settle_charge(&self, id: &ChargeId, fee: Money) -> Result<(), ProviderError> {
        let mut state = self.state();
        let balance_transaction_id = BalanceTransactionId::new(state.next_id("txn"));
        let charge = find_mut(&mut state.charges, id.as_str())?;
        refuse_other_currency(fee, charge.amount)?;
        if fee.amount() > charge.amount.amount() {
            return refused("the fee is above the charge");
        }
        if charge.settled.is_some() {
            return refused("the charge is settled");
        }
        charge.settled = Some(SettledCharge {
            fee,
            balance_transaction_id,
        });
        Ok(())
    }

    /// Fails an open checkout: it creates no charge.
    pub fn fail_checkout(&self, id: &CheckoutId) -> Result<(), ProviderError> {
        close_session(&mut self.state(), id).map(|_| ())
    }

    /// Opens a dispute over the whole charge. The provider's `fee` comes on
    /// top, so it can be above the charge.
    pub fn open_dispute(&self, charge: &ChargeId, fee: Money) -> Result<DisputeId, ProviderError> {
        let mut state = self.state();
        let (_, dispute) = state.store(
            |s| &mut s.disputes,
            "dp",
            |s, id| {
                let amount = find(&s.charges, charge.as_str())?.amount;
                refuse_other_currency(fee, amount)?;
                Ok(Dispute {
                    id: DisputeId::new(id),
                    charge_id: charge.clone(),
                    amount,
                    fee,
                    status: DisputeStatus::Open,
                })
            },
        )?;
        Ok(dispute.id)
    }

    /// Ends an open dispute as `Won` or `Lost`.
    pub fn end_dispute(&self, id: &DisputeId, end: DisputeStatus) -> Result<(), ProviderError> {
        let mut state = self.state();
        let dispute = find_mut(&mut state.disputes, id.as_str())?;
        if dispute.status != DisputeStatus::Open || end == DisputeStatus::Open {
            return refused("a dispute does not move this way");
        }
        dispute.status = end;
        Ok(())
    }

    /// Moves a payout to `status`: the bank pays it in transit, or returns
    /// it in transit or after it was paid.
    pub fn move_payout(&self, id: &PayoutId, status: PayoutStatus) -> Result<(), ProviderError> {
        use PayoutStatus::{Failed, InTransit, Paid};
        let mut state = self.state();
        let payout = find_mut(&mut state.payouts, id.as_str())?;
        if !matches!(
            (payout.status, status),
            (InTransit, Paid) | (InTransit | Paid, Failed)
        ) {
            return refused("a payout does not move this way");
        }
        payout.status = status;
        Ok(())
    }

    /// A webhook delivery of `event` under a new event id: the payload and
    /// its signature, a keyed hash of the double's own. To deliver the same
    /// event again, pass the same payload again.
    pub fn webhook_payload(&self, event: &WebhookEvent) -> (Vec<u8>, String) {
        let mut state = self.state();
        let webhook = VerifiedWebhook {
            id: WebhookEventId::new(state.next_id("evt")),
            event: event.clone(),
        };
        let payload = serde_json::to_vec(&webhook).unwrap_or_default();
        let signature = keyed_hash(&state.secret, &payload);
        (payload, signature)
    }
}

/// Ends an open Checkout session and answers its amount.
fn close_session(state: &mut State, id: &CheckoutId) -> Result<Money, ProviderError> {
    let session = find_mut(&mut state.sessions, id.as_str())?;
    if !take(&mut session.open) {
        return refused("the checkout has ended");
    }
    Ok(session.amount)
}

impl PaymentProvider for InMemoryProvider {
    fn create_connected_account<'a>(
        &'a self,
        country: &'a str,
        idempotency_key: &'a str,
    ) -> ProviderFuture<'a, ConnectedAccountId> {
        Box::pin(async move {
            let key = (idempotency_key, format!("account {country:?}"));
            let account = self.state().change(
                Some(key),
                |s| &mut s.accounts,
                "acct",
                |_, id| {
                    Ok(ConnectedAccount {
                        id: ConnectedAccountId::new(id),
                        status: AccountStatus::Pending,
                    })
                },
            )?;
            Ok(account.id)
        })
    }

    fn read_connected_account<'a>(
        &'a self,
        id: &'a ConnectedAccountId,
    ) -> ProviderFuture<'a, ConnectedAccount> {
        Box::pin(async move { find(&self.state().accounts, id.as_str()).cloned() })
    }

    fn create_account_link<'a>(
        &'a self,
        id: &'a ConnectedAccountId,
        _return_url: &'a str,
        _refresh_url: &'a str,
    ) -> ProviderFuture<'a, String> {
        Box::pin(async move {
            find(&self.state().accounts, id.as_str())?;
            Ok(format!("https://connect.example.com/{id}"))
        })
    }

    fn create_checkout<'a>(&'a self, params: &'a CreateCheckout) -> ProviderFuture<'a, Checkout> {
        Box::pin(async move {
            let session = self.state().change(
                None,
                |s| &mut s.sessions,
                "cs",
                |_, id| {
                    refuse_zero(params.amount)?;
                    Ok(Session {
                        checkout: Checkout {
                            url: format!("https://checkout.example.com/{id}"),
                            id: CheckoutId::new(id),
                        },
                        amount: params.amount,
                        open: true,
                    })
                },
            )?;
            Ok(session.checkout)
        })
    }

    fn read_charge<'a>(&'a self, id: &'a ChargeId) -> ProviderFuture<'a, Charge> {
        Box::pin(async move { find(&self.state().charges, id.as_str()).cloned() })
    }

    fn list_charges<'a>(&'a self, created_after: i64) -> ProviderFuture<'a, Vec<Charge>> {
        Box::pin(async move { Ok(since(&self.state().charges, created_after)) })
    }

    fn create_transfer<'a>(&'a self, params: &'a CreateTransfer) -> ProviderFuture<'a, Transfer> {
        Box::pin(async move {
            let key = (
                params.idempotency_key.as_str(),
                format!("transfer {params:?}"),
            );
            self.state().change(
                Some(key),
                |s| &mut s.transfers,
                "tr",
                |s, id| {
                    refuse_zero(params.amount)?;
                    let charge = find(&s.charges, params.source_transaction.as_str())?;
                    refuse_other_currency(params.amount, charge.amount)?;
                    s.refuse_disputed(&charge.id)?;
                    let account = find(&s.accounts, params.destination.as_str())?;
                    if account.status != AccountStatus::Enabled {
                        return refused("the account cannot receive");
                    }
                    if params.amount.amount() > s.left(charge)? {
                        return refused("the charge has less left");
                    }
                    Ok(Transfer {
                        id: TransferId::new(id),
                        amount: params.amount,
                        destination: params.destination.clone(),
                        source_transaction: params.source_transaction.clone(),
                        transfer_group: params.transfer_group.clone(),
                        metadata: params.metadata.clone(),
                    })
                },
            )
        })
    }

    fn list_transfers<'a>(&'a self, transfer_group: &'a str) -> ProviderFuture<'a, Vec<Transfer>> {
        Box::pin(async move {
            let mut transfers = since(&self.state().transfers, i64::MIN);
            transfers.retain(|t| t.transfer_group == transfer_group);
            Ok(transfers)
        })
    }

    fn reverse_transfer<'a>(
        &'a self,
        transfer_id: &'a TransferId,
        idempotency_key: &'a str,
    ) -> ProviderFuture<'a, TransferReversal> {
        Box::pin(async move {
            let key = (idempotency_key, format!("reversal {transfer_id:?}"));
            self.state().change(
                Some(key),
                |s| &mut s.reversals,
                "trr",
                |s, id| {
                    let transfer = find(&s.transfers, transfer_id.as_str())?;
                    if s.is_reversed(transfer_id) {
                        return refused("the transfer is reversed");
                    }
                    Ok(TransferReversal {
                        id: TransferReversalId::new(id),
                        transfer_id: transfer_id.clone(),
                        amount: transfer.amount,
                    })
                },
            )
        })
    }

    fn list_transfer_reversals<'a>(
        &'a self,
        created_after: i64,
    ) -> ProviderFuture<'a, Vec<TransferReversal>> {
        Box::pin(async move { Ok(since(&self.state().reversals, created_after)) })
    }

    fn create_refund<'a>(
        &'a self,
        charge_id: &'a ChargeId,
        idempotency_key: &'a str,
    ) -> ProviderFuture<'a, Refund> {
        Box::pin(async move {
            let key = (idempotency_key, format!("refund {charge_id:?}"));
            self.state().change(
                Some(key),
                |s| &mut s.refunds,
                "re",
                |s, id| {
                    let charge = find(&s.charges, charge_id.as_str())?;
                    s.refuse_disputed(charge_id)?;
                    if s.refunds.iter().any(|r| r.object.charge_id == *charge_id) {
                        return refused("the charge is refunded");
                    }
                    Ok(Refund {
                        id: RefundId::new(id),
                        charge_id: charge_id.clone(),
                        amount: charge.amount,
                    })
                },
            )
        })
    }

    fn list_refunds<'a>(&'a self, created_after: i64) -> ProviderFuture<'a, Vec<Refund>> {
        Box::pin(async move { Ok(since(&self.state().refunds, created_after)) })
    }

    fn read_dispute<'a>(&'a self, id: &'a DisputeId) -> ProviderFuture<'a, Dispute> {
        Box::pin(async move { find(&self.state().disputes, id.as_str()).cloned() })
    }

    fn list_disputes<'a>(&'a self, created_after: i64) -> ProviderFuture<'a, Vec<Dispute>> {
        Box::pin(async move { Ok(since(&self.state().disputes, created_after)) })
    }

    fn create_platform_payout<'a>(
        &'a self,
        amount: &'a Money,
        idempotency_key: &'a str,
    ) -> ProviderFuture<'a, Payout> {
        Box::pin(async move {
            let key = (idempotency_key, format!("payout {amount:?}"));
            self.state().change(
                Some(key),
                |s| &mut s.payouts,
                "po",
                |_, id| {
                    refuse_zero(*amount)?;
                    Ok(Payout {
                        id: PayoutId::new(id),
                        amount: *amount,
                        status: PayoutStatus::InTransit,
                    })
                },
            )
        })
    }

    fn list_platform_payouts<'a>(&'a self, created_after: i64) -> ProviderFuture<'a, Vec<Payout>> {
        Box::pin(async move { Ok(since(&self.state().payouts, created_after)) })
    }

    fn verify_webhook<'a>(
        &'a self,
        payload: &'a [u8],
        signature: &'a str,
    ) -> ProviderFuture<'a, VerifiedWebhook> {
        Box::pin(async move {
            if keyed_hash(&self.state().secret, payload) != signature {
                return refused("the signature is wrong");
            }
            serde_json::from_slice(payload).or_else(|_| refused("the payload does not parse"))
        })
    }
}
