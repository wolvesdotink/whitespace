//! In-memory payment provider for tests: deterministic ids, a clock the
//! test sets, the refusals of a real provider, and controls for what
//! happens on the provider's side.
//!
//! Gated by `cfg(any(test, feature = "testing"))` so no production build
//! links it. Other crates reach it through `ws-core/testing`.

use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard, PoisonError};

use sha2::{Digest, Sha256};

use crate::money::*;
use crate::payment::BalanceOwner::{Connected, Platform};
use crate::payment::*;

/// How long an idempotency key is remembered, in seconds: the 24 hours of
/// section 12 of `docs/decisions/0006-money.md`.
const KEY_LIFETIME: i64 = 24 * 60 * 60;

/// How long after its creation a Checkout session can expire, in seconds.
const CHECKOUT_LIFETIME: std::ops::RangeInclusive<i64> = 30 * 60..=24 * 60 * 60;

/// How long a month of a subscription is, in seconds.
const MONTH: i64 = 30 * 24 * 60 * 60;

/// How [`InMemoryProvider::fail_next`] fails a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// The provider refuses the call and keeps the refusal under the key.
    Refused,
    /// The call runs and its answer gets lost: the caller sees
    /// [`ProviderError::Transient`], the key keeps the answer.
    AnswerLost,
    /// The call runs, then the provider answers a server error and keeps
    /// that error under the key.
    ErrorAfterEffect,
    /// The provider answers a server error, keeps it under the key and has
    /// done nothing.
    ErrorWithoutEffect,
    /// The call never began: the caller sees [`ProviderError::Transient`]
    /// and the key stays free.
    NotBegun,
}

/// An object with its id and the time the provider created it.
#[derive(Debug)]
struct Stored<T> {
    id: String,
    created: i64,
    object: T,
}

/// The objects of one kind, in the order of their creation.
type Table<T> = Vec<Stored<T>>;

/// A Checkout session with what it was created from.
#[derive(Debug, Clone)]
struct Session {
    checkout: Checkout,
    params: CreateCheckout,
}

/// A subscription with what it charges.
#[derive(Debug, Clone)]
struct Recurring {
    subscription: PaymentSubscription,
    amount: Money,
    /// The `transfer_group` of the next month, once somebody asked for it.
    next: Option<String>,
}

/// What an idempotency key was used for.
#[derive(Debug)]
struct UsedKey {
    /// The operation with every parameter.
    call: String,
    /// The first answer, a `Result` of what the operation answers.
    answer: Box<dyn Any + Send>,
    used: i64,
}

#[derive(Debug, Default)]
struct State {
    secret: Vec<u8>,
    now: i64,
    last_id: u64,
    keys: HashMap<String, UsedKey>,
    accounts: Table<ConnectedAccount>,
    /// The accounts of organisations.
    organisations: HashSet<String>,
    sessions: Table<Session>,
    subscriptions: Table<Recurring>,
    charges: Table<Charge>,
    transfers: Table<Transfer>,
    refunds: Table<Refund>,
    disputes: Table<Dispute>,
    payouts: Table<(BalanceOwner, Payout)>,
    /// What moved each balance, the platform's and the connected accounts'.
    balances: Table<(BalanceOwner, BalanceTransaction)>,
    fault: Option<Fault>,
}

fn refused<T>(why: &str) -> Result<T, ProviderError> {
    Err(ProviderError::Refused(why.to_owned()))
}

fn server_error<T>() -> Result<T, ProviderError> {
    Err(ProviderError::Transient("the test fails this call".into()))
}

/// An amount as it counts on a balance.
fn minor(amount: Money) -> Result<i64, ProviderError> {
    i64::try_from(amount.amount()).or_else(|_| refused("the amount is too large"))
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

fn owned_by<T>(objects: Vec<(BalanceOwner, T)>, owner: &BalanceOwner) -> Vec<T> {
    let owned = objects.into_iter().filter(|(whose, _)| whose == owner);
    owned.map(|(_, object)| object).collect()
}

impl State {
    fn next_id(&mut self, prefix: &str) -> String {
        self.last_id = self.last_id.saturating_add(1);
        format!("{prefix}_{}", self.last_id)
    }

    /// Stores what `make` builds for a new id, with the time.
    fn store<T: Clone>(
        &mut self,
        table: fn(&mut Self) -> &mut Table<T>,
        prefix: &str,
        make: impl FnOnce(String) -> T,
    ) -> T {
        let id = self.next_id(prefix);
        let object = make(id.clone());
        let stored = Stored {
            id,
            created: self.now,
            object: object.clone(),
        };
        table(self).push(stored);
        object
    }

    /// Charges `amount`. The charge has no fee and is not on the balance yet.
    fn charge(&mut self, amount: Money, transfer_group: String) -> ChargeId {
        let created_at = self.now;
        let charge = self.store(
            |s| &mut s.charges,
            "ch",
            |id| Charge {
                created_at,
                id: ChargeId::new(id),
                amount,
                settled: None,
                transfer_group: Some(transfer_group),
            },
        );
        charge.id
    }

    /// A subscription as it is now: one that nobody renewed in time ended.
    fn recurring(&mut self, id: &SubscriptionId) -> Result<&mut Recurring, ProviderError> {
        let now = self.now;
        let found = find_mut(&mut self.subscriptions, id.as_str())?;
        if found.next.is_none() && found.subscription.paid_until <= now {
            found.subscription.state = SubscriptionState::Ended;
        }
        Ok(found)
    }

    /// Moves the balance of `owner` by `amount - fee`.
    fn book(
        &mut self,
        owner: &BalanceOwner,
        kind: BalanceTransactionKind,
        (amount, fee): (i64, i64),
        currency: Currency,
        source: Option<&str>,
    ) -> BalanceTransaction {
        let (_, booked) = self.store(
            |s| &mut s.balances,
            "txn",
            |id| {
                let booked = BalanceTransaction {
                    id: BalanceTransactionId::new(id),
                    kind,
                    amount,
                    fee,
                    currency,
                    source: source.map(str::to_owned),
                };
                (owner.clone(), booked)
            },
        );
        booked
    }

    fn available(&self, owner: &BalanceOwner, currency: Currency) -> i64 {
        let moved = self.balances.iter().map(|s| &s.object);
        moved
            .filter(|(whose, t)| whose == owner && t.currency == currency)
            .fold(0i64, |sum, (_, t)| {
                sum.saturating_add(t.amount).saturating_sub(t.fee)
            })
    }

    /// The amount as it counts on a balance. Refused when the available
    /// balance of `owner` does not cover it.
    fn covered(&self, owner: &BalanceOwner, amount: Money) -> Result<i64, ProviderError> {
        let wanted = minor(amount)?;
        if wanted > self.available(owner, amount.currency()) {
            return refused("the balance is too low");
        }
        Ok(wanted)
    }

    /// Takes a refund's money from the balance.
    fn take_refund(
        &mut self,
        id: &str,
        amount: Money,
    ) -> Result<BalanceTransactionId, ProviderError> {
        let taken = self.covered(&Platform, amount)?.saturating_neg();
        let kind = BalanceTransactionKind::Refund;
        Ok(self
            .book(&Platform, kind, (taken, 0), amount.currency(), Some(id))
            .id)
    }

    /// Runs one call of the provider's interface that changes state. `key`
    /// is the idempotency key with the call it stands for: a repeat of the
    /// call answers what the first one answered, another call conflicts.
    fn change<T: Clone + Send + 'static>(
        &mut self,
        key: Option<(&str, String)>,
        make: impl FnOnce(&mut Self) -> Result<T, ProviderError>,
    ) -> Result<T, ProviderError> {
        if let Some((key, call)) = &key
            && let Some(earlier) = self.keys.get(*key)
            && self.now.saturating_sub(earlier.used) < KEY_LIFETIME
        {
            let answer = earlier.answer.downcast_ref::<Result<T, ProviderError>>();
            let answer = answer.filter(|_| earlier.call == *call).cloned();
            return answer.unwrap_or(Err(ProviderError::IdempotencyConflict));
        }
        let fault = self.fault.take();
        let made = match fault {
            None | Some(Fault::AnswerLost | Fault::ErrorAfterEffect) => make(self),
            Some(Fault::Refused) => refused("the test refuses this call"),
            Some(Fault::ErrorWithoutEffect | Fault::NotBegun) => server_error(),
        };
        let kept = match fault {
            Some(Fault::ErrorAfterEffect) => server_error(),
            _ => made,
        };
        if let Some((key, call)) = key
            && fault != Some(Fault::NotBegun)
        {
            let used = UsedKey {
                call,
                answer: Box::new(kept.clone()),
                used: self.now,
            };
            self.keys.insert(key.to_owned(), used);
        }
        match fault {
            Some(Fault::AnswerLost) => server_error(),
            _ => kept,
        }
    }

    /// What transfers can still draw from a charge: its amount, less what
    /// was transferred and not reversed, less a refund that did not fail and
    /// what lost disputes took. The fee does not count here: it lowers the
    /// platform's balance. Refused while the fee is not settled.
    fn left(&self, charge: &Charge) -> Result<u64, ProviderError> {
        if charge.settled.is_none() {
            return refused("the fee of the charge is not settled");
        }
        let transfers = self.transfers.iter().map(|s| &s.object);
        let refunds = self.refunds.iter().map(|s| &s.object);
        let disputes = self.disputes.iter().map(|s| &s.object);
        let transferred = transfers
            .filter(|t| t.source_transaction == charge.id)
            .map(unreversed);
        let refunded = refunds.filter(|r| refunds_charge(r, &charge.id));
        let lost = disputes.filter(|d| d.charge_id == charge.id && d.status == DisputeStatus::Lost);
        let gone = transferred
            .chain(refunded.map(|r| r.amount.amount()))
            .chain(lost.map(|d| d.amount.amount()));
        Ok(gone.fold(charge.amount.amount(), u64::saturating_sub))
    }

    /// Whether a dispute of the charge is in a state that `stops` tells.
    fn is_disputed(&self, charge: &ChargeId, stops: fn(&DisputeStatus) -> bool) -> bool {
        let mut disputes = self.disputes.iter().map(|s| &s.object);
        disputes.any(|d| d.charge_id == *charge && stops(&d.status))
    }

    fn refuse_disabled(&self, account: &ConnectedAccountId) -> Result<(), ProviderError> {
        if find(&self.accounts, account.as_str())?.status != AccountStatus::Enabled {
            return refused("the account is not enabled");
        }
        Ok(())
    }
}

/// What the connected account keeps of a transfer.
fn unreversed(transfer: &Transfer) -> u64 {
    let back = transfer.reversals.iter().map(|r| r.amount.amount());
    back.fold(transfer.amount.amount(), u64::saturating_sub)
}

/// Whether a dispute in this status keeps the charge from being transferred.
fn is_undecided(status: &DisputeStatus) -> bool {
    match status {
        DisputeStatus::Open | DisputeStatus::Unknown(_) => true,
        DisputeStatus::Inquiry
        | DisputeStatus::InquiryClosed
        | DisputeStatus::Won
        | DisputeStatus::Lost => false,
    }
}

/// Whether a dispute in this status keeps the charge from being refunded.
fn holds_money(status: &DisputeStatus) -> bool {
    is_undecided(status) || *status == DisputeStatus::Lost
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

    /// Sets the clock to `now` (Unix seconds), which expires the open
    /// Checkout sessions whose time is up.
    pub fn set_time(&self, now: i64) {
        let mut state = self.state();
        state.now = now;
        for session in state.sessions.iter_mut().map(|s| &mut s.object) {
            let open = matches!(session.checkout.state, CheckoutState::Open { .. });
            if open && session.params.expires_at <= now {
                session.checkout.state = CheckoutState::Expired;
            }
        }
    }

    /// Fails the next call that would change state. A repeat that only
    /// answers an earlier result does not count.
    pub fn fail_next(&self, fault: Fault) {
        self.state().fault = Some(fault);
    }

    /// Whether the account was created for an organisation.
    pub fn is_organisation(&self, id: &ConnectedAccountId) -> bool {
        self.state().organisations.contains(id.as_str())
    }

    /// Sets the status of a connected account.
    pub fn set_account_status(
        &self,
        id: &ConnectedAccountId,
        status: AccountStatus,
    ) -> Result<(), ProviderError> {
        let mut state = self.state();
        find_mut(&mut state.accounts, id.as_str())?.status = status;
        Ok(())
    }

    /// The owner of a connected account names another bank account.
    pub fn change_bank(&self, id: &ConnectedAccountId, bank: &str) -> Result<(), ProviderError> {
        let mut state = self.state();
        find_mut(&mut state.accounts, id.as_str())?.bank = Some(bank.to_owned());
        Ok(())
    }

    /// Moves the platform's balance for a reason of its own: a top-up, a fee
    /// that belongs to no charge, a reserve or a negative balance.
    pub fn move_balance(&self, kind: BalanceTransactionKind, amount: i64, currency: Currency) {
        self.state()
            .book(&Platform, kind, (amount, 0), currency, None);
    }

    /// Completes an open checkout with a payment method that settles later:
    /// it has no charge until [`complete_checkout`](Self::complete_checkout).
    pub fn leave_checkout_unpaid(&self, id: &CheckoutId) -> Result<(), ProviderError> {
        let mut state = self.state();
        let checkout = &mut find_mut(&mut state.sessions, id.as_str())?.checkout;
        end_open(checkout, CheckoutState::Unpaid).map(|_| ())
    }

    /// Completes an open or unpaid checkout as paid, which creates its
    /// charge. The charge has no fee and is not on the balance until
    /// [`settle_charge`](Self::settle_charge).
    pub fn complete_checkout(&self, id: &CheckoutId) -> Result<ChargeId, ProviderError> {
        let mut state = self.state();
        let session = find(&state.sessions, id.as_str())?.clone();
        match session.checkout.state {
            CheckoutState::Open { .. } | CheckoutState::Unpaid => {}
            CheckoutState::Paid { .. } | CheckoutState::Expired => {
                return refused("the checkout has ended");
            }
        }
        let amount = session.params.amount;
        let charge = state.charge(amount, session.params.transfer_group);
        let subscription = session.params.monthly.then(|| {
            let paid_until = state.now.saturating_add(MONTH);
            let begun = state.store(
                |s| &mut s.subscriptions,
                "sub",
                |id| Recurring {
                    subscription: PaymentSubscription {
                        id: SubscriptionId::new(id),
                        state: SubscriptionState::Active,
                        charge_id: charge.clone(),
                        paid_until,
                    },
                    amount,
                    next: None,
                },
            );
            begun.subscription.id
        });
        find_mut(&mut state.sessions, id.as_str())?.checkout.state = CheckoutState::Paid {
            charge_id: charge.clone(),
            subscription,
        };
        Ok(charge)
    }

    /// Charges the month that is due, or tries to if it is not `paid`, also
    /// again after that. Refused before the paid month ends, and once the
    /// subscription ended.
    pub fn charge_month(
        &self,
        id: &SubscriptionId,
        paid: bool,
    ) -> Result<Option<ChargeId>, ProviderError> {
        let mut state = self.state();
        let now = state.now;
        let due = state.recurring(id)?;
        if due.subscription.state == SubscriptionState::Ended {
            return refused("the subscription has ended");
        }
        if now < due.subscription.paid_until {
            return refused("the month is not over");
        }
        if !paid {
            due.subscription.state = SubscriptionState::Failing;
            return Ok(None);
        }
        let (amount, group) = (due.amount, due.next.take().unwrap_or_default());
        let charge = state.charge(amount, group);
        let charged = &mut find_mut(&mut state.subscriptions, id.as_str())?.subscription;
        charged.state = SubscriptionState::Active;
        charged.charge_id = charge.clone();
        charged.paid_until = charged.paid_until.saturating_add(MONTH);
        Ok(Some(charge))
    }

    /// Settles a charge with the provider's `fee`: the rest is on the
    /// platform's balance and available at once.
    pub fn settle_charge(&self, id: &ChargeId, fee: Money) -> Result<(), ProviderError> {
        let mut state = self.state();
        let charge = find(&state.charges, id.as_str())?;
        refuse_other_currency(fee, charge.amount)?;
        if fee.amount() > charge.amount.amount() {
            return refused("the fee is above the charge");
        }
        if charge.settled.is_some() {
            return refused("the charge is settled");
        }
        let moved = (minor(charge.amount)?, minor(fee)?);
        let kind = BalanceTransactionKind::Charge;
        let booked = state.book(&Platform, kind, moved, fee.currency(), Some(id.as_str()));
        find_mut(&mut state.charges, id.as_str())?.settled = Some(SettledCharge {
            fee,
            balance_transaction_id: booked.id,
        });
        Ok(())
    }

    /// Moves a refund to `status`. A waiting one succeeds once the balance
    /// covers it, or fails and gives nothing back. One that succeeded can
    /// fail, which puts the money back on the balance.
    pub fn move_refund(&self, id: &RefundId, status: RefundStatus) -> Result<(), ProviderError> {
        use RefundStatus::{Failed, Pending, Succeeded};
        let mut state = self.state();
        let mut refund = find(&state.refunds, id.as_str())?.clone();
        match (refund.status, status) {
            (Pending, Succeeded) => {
                let taken = state.take_refund(id.as_str(), refund.amount)?;
                refund.balance_transaction_id = Some(taken);
            }
            (Pending, Failed) => {}
            (Succeeded, Failed) => {
                let back = (minor(refund.amount)?, 0);
                let kind = BalanceTransactionKind::Refund;
                state.book(
                    &Platform,
                    kind,
                    back,
                    refund.amount.currency(),
                    Some(id.as_str()),
                );
            }
            (_, Pending) | (Succeeded, Succeeded) | (Failed, Succeeded | Failed) => {
                return refused("a refund does not move this way");
            }
        }
        refund.status = status;
        *find_mut(&mut state.refunds, id.as_str())? = refund;
        Ok(())
    }

    /// Opens an inquiry over `amount`, in minor units of the charge's
    /// currency. It moves no money.
    pub fn open_inquiry(&self, charge: &ChargeId, amount: u64) -> Result<DisputeId, ProviderError> {
        let mut state = self.state();
        let currency = find(&state.charges, charge.as_str())?.amount.currency();
        let dispute = state.store(
            |s| &mut s.disputes,
            "dp",
            |id| Dispute {
                id: DisputeId::new(id),
                charge_id: charge.clone(),
                amount: Money::new(amount, currency),
                status: DisputeStatus::Inquiry,
                balance_transactions: Vec::new(),
            },
        );
        Ok(dispute.id)
    }

    /// Turns an inquiry into a dispute: the platform's balance loses the
    /// disputed amount and `fee`, in minor units, even below zero.
    pub fn escalate_inquiry(&self, id: &DisputeId, fee: i64) -> Result<(), ProviderError> {
        self.move_dispute(id, |dispute| {
            if dispute.status != DisputeStatus::Inquiry {
                return refused("the dispute is not an inquiry");
            }
            dispute.status = DisputeStatus::Open;
            Ok(Some((minor(dispute.amount)?.saturating_neg(), fee)))
        })
    }

    /// Opens a dispute without an inquiry before it.
    pub fn open_dispute(
        &self,
        charge: &ChargeId,
        amount: u64,
        fee: i64,
    ) -> Result<DisputeId, ProviderError> {
        let id = self.open_inquiry(charge, amount)?;
        self.escalate_inquiry(&id, fee)?;
        Ok(id)
    }

    /// Ends an inquiry or a dispute, or puts it into a status the hub does
    /// not know. `Won`, which a lost dispute can still become, gives the
    /// disputed amount back and no fee.
    pub fn end_dispute(&self, id: &DisputeId, end: DisputeStatus) -> Result<(), ProviderError> {
        use DisputeStatus::{Inquiry, InquiryClosed, Lost, Open, Unknown, Won};
        self.move_dispute(id, |dispute| {
            let moved = match (&dispute.status, &end) {
                (Open | Lost, Won) => Some((minor(dispute.amount)?, 0)),
                (Inquiry, InquiryClosed)
                | (Open, Lost)
                | (Inquiry | Open | Lost | Unknown(_), Unknown(_)) => None,
                _ => {
                    return refused("a dispute does not move this way");
                }
            };
            dispute.status = end;
            Ok(moved)
        })
    }

    /// Changes a dispute and books the amount and the fee that `change`
    /// answers, if any.
    fn move_dispute(
        &self,
        id: &DisputeId,
        change: impl FnOnce(&mut Dispute) -> Result<Option<(i64, i64)>, ProviderError>,
    ) -> Result<(), ProviderError> {
        let mut state = self.state();
        let mut dispute = find(&state.disputes, id.as_str())?.clone();
        if let Some(moved) = change(&mut dispute)? {
            let kind = BalanceTransactionKind::Dispute;
            let booked = state.book(
                &Platform,
                kind,
                moved,
                dispute.amount.currency(),
                Some(id.as_str()),
            );
            dispute.balance_transactions.push(booked);
        }
        *find_mut(&mut state.disputes, id.as_str())? = dispute;
        Ok(())
    }

    /// Moves a payout to `status`: the bank pays it in transit, or returns
    /// it in transit or after it was paid, which puts the money back on the
    /// balance.
    pub fn move_payout(&self, id: &PayoutId, status: PayoutStatus) -> Result<(), ProviderError> {
        use PayoutStatus::{Failed, InTransit, Paid};
        let mut state = self.state();
        let (owner, payout) = find(&state.payouts, id.as_str())?.clone();
        if !matches!(
            (payout.status, status),
            (InTransit, Paid) | (InTransit | Paid, Failed)
        ) {
            return refused("a payout does not move this way");
        }
        if status == Failed {
            let back = (minor(payout.amount)?, 0);
            let kind = BalanceTransactionKind::Payout;
            let currency = payout.amount.currency();
            state.book(&owner, kind, back, currency, Some(id.as_str()));
        }
        find_mut(&mut state.payouts, id.as_str())?.1.status = status;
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

/// Whether `refund` gives the charge back, now or once the balance covers it.
fn refunds_charge(refund: &Refund, charge: &ChargeId) -> bool {
    refund.charge_id == *charge && refund.status != RefundStatus::Failed
}

/// Ends an open Checkout session as `end`.
fn end_open(checkout: &mut Checkout, end: CheckoutState) -> Result<Checkout, ProviderError> {
    if !matches!(checkout.state, CheckoutState::Open { .. }) {
        return refused("the checkout is not open");
    }
    checkout.state = end;
    Ok(checkout.clone())
}

impl PaymentProvider for InMemoryProvider {
    fn create_connected_account<'a>(
        &'a self,
        holder: AccountHolder,
        country: &'a str,
        reference: &'a str,
        idempotency_key: &'a str,
    ) -> ProviderFuture<'a, ConnectedAccountId> {
        Box::pin(async move {
            let key = (
                idempotency_key,
                format!("account {holder:?} {country} {reference}"),
            );
            let account = self.state().change(Some(key), |s| {
                Ok(s.store(
                    |s| &mut s.accounts,
                    "acct",
                    |id| ConnectedAccount {
                        id: ConnectedAccountId::new(id),
                        status: AccountStatus::Pending,
                        reference: Some(reference.to_owned()),
                        bank: Some("ba_1".to_owned()),
                    },
                ))
            })?;
            if holder == AccountHolder::Organisation {
                let id = account.id.as_str().to_owned();
                self.state().organisations.insert(id);
            }
            Ok(account.id)
        })
    }

    fn read_connected_account<'a>(
        &'a self,
        id: &'a ConnectedAccountId,
    ) -> ProviderFuture<'a, ConnectedAccount> {
        Box::pin(async move { find(&self.state().accounts, id.as_str()).cloned() })
    }

    fn list_connected_accounts<'a>(
        &'a self,
        created_after: i64,
    ) -> ProviderFuture<'a, Vec<ConnectedAccount>> {
        Box::pin(async move { Ok(since(&self.state().accounts, created_after)) })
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
            let session = self.state().change(None, |s| {
                refuse_zero(params.amount)?;
                let lifetime = params.expires_at.saturating_sub(s.now);
                if !CHECKOUT_LIFETIME.contains(&lifetime) {
                    return refused("the expiry is not 30 minutes to 24 hours away");
                }
                Ok(s.store(
                    |s| &mut s.sessions,
                    "cs",
                    |id| Session {
                        checkout: Checkout {
                            state: CheckoutState::Open {
                                url: format!("https://checkout.example.com/{id}"),
                            },
                            id: CheckoutId::new(id),
                        },
                        params: params.clone(),
                    },
                ))
            })?;
            Ok(session.checkout)
        })
    }

    fn read_checkout<'a>(&'a self, id: &'a CheckoutId) -> ProviderFuture<'a, Checkout> {
        Box::pin(async move {
            let state = self.state();
            Ok(find(&state.sessions, id.as_str())?.checkout.clone())
        })
    }

    fn expire_checkout<'a>(&'a self, id: &'a CheckoutId) -> ProviderFuture<'a, Checkout> {
        Box::pin(async move {
            self.state().change(None, |s| {
                let session = find_mut(&mut s.sessions, id.as_str())?;
                end_open(&mut session.checkout, CheckoutState::Expired)
            })
        })
    }

    fn renew_subscription<'a>(
        &'a self,
        id: &'a SubscriptionId,
        paid_until: i64,
        transfer_group: &'a str,
    ) -> ProviderFuture<'a, ()> {
        Box::pin(async move {
            self.state().change(None, |s| {
                let found = s.recurring(id)?;
                let is_active = found.subscription.state == SubscriptionState::Active;
                if !is_active || found.subscription.paid_until != paid_until {
                    return refused("the month cannot be renewed");
                }
                if found.next.get_or_insert_with(|| transfer_group.to_owned()) != transfer_group {
                    return refused("the month has another group");
                }
                Ok(())
            })
        })
    }

    fn cancel_subscription<'a>(
        &'a self,
        id: &'a SubscriptionId,
    ) -> ProviderFuture<'a, PaymentSubscription> {
        Box::pin(async move {
            self.state().change(None, |s| {
                let found = s.recurring(id)?;
                found.subscription.state = SubscriptionState::Ended;
                Ok(found.subscription.clone())
            })
        })
    }

    fn read_subscription<'a>(
        &'a self,
        id: &'a SubscriptionId,
    ) -> ProviderFuture<'a, PaymentSubscription> {
        Box::pin(async move { Ok(self.state().recurring(id)?.subscription.clone()) })
    }

    fn read_charge<'a>(&'a self, id: &'a ChargeId) -> ProviderFuture<'a, Charge> {
        Box::pin(async move { find(&self.state().charges, id.as_str()).cloned() })
    }

    fn create_transfer<'a>(&'a self, params: &'a CreateTransfer) -> ProviderFuture<'a, Transfer> {
        Box::pin(async move {
            let key = (
                params.idempotency_key.as_str(),
                format!("transfer {params:?}"),
            );
            self.state().change(Some(key), |s| {
                refuse_zero(params.amount)?;
                let charge = find(&s.charges, params.source_transaction.as_str())?;
                refuse_other_currency(params.amount, charge.amount)?;
                if s.is_disputed(&charge.id, is_undecided) {
                    return refused("the charge has an open dispute");
                }
                s.refuse_disabled(&params.destination)?;
                if params.amount.amount() > s.left(charge)? {
                    return refused("the charge has less left");
                }
                // The charge's group wins over the caller's.
                let group = charge.transfer_group.as_ref();
                let transfer_group = group.unwrap_or(&params.transfer_group).clone();
                let sent = s.covered(&Platform, params.amount)?.saturating_neg();
                let transfer = s.store(
                    |s| &mut s.transfers,
                    "tr",
                    |id| Transfer {
                        id: TransferId::new(id),
                        amount: params.amount,
                        destination: params.destination.clone(),
                        source_transaction: params.source_transaction.clone(),
                        transfer_group,
                        metadata: params.metadata.clone(),
                        reversals: Vec::new(),
                    },
                );
                let kind = BalanceTransactionKind::Transfer;
                let currency = params.amount.currency();
                let source = Some(transfer.id.as_str());
                let to = Connected(params.destination.clone());
                let received = (sent.saturating_neg(), 0);
                s.book(&Platform, kind.clone(), (sent, 0), currency, source);
                s.book(&to, kind, received, currency, source);
                Ok(transfer)
            })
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
        amount: Money,
        idempotency_key: &'a str,
    ) -> ProviderFuture<'a, TransferReversal> {
        Box::pin(async move {
            let key = (
                idempotency_key,
                format!("reversal {transfer_id:?} {amount:?}"),
            );
            self.state().change(Some(key), |s| {
                let transfer = find(&s.transfers, transfer_id.as_str())?.clone();
                refuse_zero(amount)?;
                refuse_other_currency(amount, transfer.amount)?;
                if amount.amount() > unreversed(&transfer) {
                    return refused("the transfer has less left");
                }
                let from = Connected(transfer.destination);
                let back = s.covered(&from, amount)?;
                let reversal = TransferReversal {
                    id: TransferReversalId::new(s.next_id("trr")),
                    transfer_id: transfer_id.clone(),
                    amount,
                };
                let kind = BalanceTransactionKind::TransferReversal;
                let currency = amount.currency();
                let source = Some(reversal.id.as_str());
                let taken = (back.saturating_neg(), 0);
                s.book(&from, kind.clone(), taken, currency, source);
                s.book(&Platform, kind, (back, 0), currency, source);
                let reversed = find_mut(&mut s.transfers, transfer_id.as_str())?;
                reversed.reversals.push(reversal.clone());
                Ok(reversal)
            })
        })
    }

    fn create_refund<'a>(
        &'a self,
        charge_id: &'a ChargeId,
        idempotency_key: &'a str,
    ) -> ProviderFuture<'a, Refund> {
        Box::pin(async move {
            let key = (idempotency_key, format!("refund {charge_id:?}"));
            self.state().change(Some(key), |s| {
                let amount = find(&s.charges, charge_id.as_str())?.amount;
                if s.is_disputed(charge_id, holds_money) {
                    return refused("the charge has an open or lost dispute");
                }
                if s.refunds
                    .iter()
                    .any(|r| refunds_charge(&r.object, charge_id))
                {
                    return refused("the charge is refunded");
                }
                let mut refund = s.store(
                    |s| &mut s.refunds,
                    "re",
                    |id| Refund {
                        id: RefundId::new(id),
                        charge_id: charge_id.clone(),
                        amount,
                        status: RefundStatus::Pending,
                        balance_transaction_id: None,
                    },
                );
                // A refund the balance does not cover waits.
                if let Ok(taken) = s.take_refund(refund.id.as_str(), amount) {
                    refund.status = RefundStatus::Succeeded;
                    refund.balance_transaction_id = Some(taken);
                    *find_mut(&mut s.refunds, refund.id.as_str())? = refund.clone();
                }
                Ok(refund)
            })
        })
    }

    fn read_refund<'a>(&'a self, id: &'a RefundId) -> ProviderFuture<'a, Refund> {
        Box::pin(async move { find(&self.state().refunds, id.as_str()).cloned() })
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

    fn read_available_balance<'a>(
        &'a self,
        owner: &'a BalanceOwner,
        currency: Currency,
    ) -> ProviderFuture<'a, i64> {
        Box::pin(async move { Ok(self.state().available(owner, currency)) })
    }

    fn list_balance_transactions<'a>(
        &'a self,
        created_after: i64,
    ) -> ProviderFuture<'a, Vec<BalanceTransaction>> {
        Box::pin(async move {
            let moved = since(&self.state().balances, created_after);
            Ok(owned_by(moved, &Platform))
        })
    }

    fn create_payout<'a>(
        &'a self,
        owner: &'a BalanceOwner,
        amount: &'a Money,
        idempotency_key: &'a str,
    ) -> ProviderFuture<'a, Payout> {
        Box::pin(async move {
            let key = (idempotency_key, format!("payout {owner:?} {amount:?}"));
            self.state().change(Some(key), |s| {
                refuse_zero(*amount)?;
                if let Connected(account) = owner {
                    s.refuse_disabled(account)?;
                }
                let sent = s.covered(owner, *amount)?.saturating_neg();
                let created_at = s.now;
                let (_, payout) = s.store(
                    |s| &mut s.payouts,
                    "po",
                    |id| {
                        let payout = Payout {
                            created_at,
                            id: PayoutId::new(id),
                            amount: *amount,
                            status: PayoutStatus::InTransit,
                        };
                        (owner.clone(), payout)
                    },
                );
                let kind = BalanceTransactionKind::Payout;
                let source = Some(payout.id.as_str());
                s.book(owner, kind, (sent, 0), amount.currency(), source);
                Ok(payout)
            })
        })
    }

    fn read_payout<'a>(
        &'a self,
        owner: &'a BalanceOwner,
        id: &'a PayoutId,
    ) -> ProviderFuture<'a, Payout> {
        Box::pin(async move {
            let (whose, payout) = find(&self.state().payouts, id.as_str())?.clone();
            (whose == *owner)
                .then_some(payout)
                .ok_or(ProviderError::NotFound)
        })
    }

    fn list_payouts<'a>(
        &'a self,
        owner: &'a BalanceOwner,
        created_after: i64,
    ) -> ProviderFuture<'a, Vec<Payout>> {
        Box::pin(async move { Ok(owned_by(since(&self.state().payouts, created_after), owner)) })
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
