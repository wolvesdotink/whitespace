//! What the hub knows about one payment, and the rules that bring it to
//! what the provider says: section 2 of `docs/decisions/0006-money.md`.
//!
//! No function here reads a database or a clock. Each takes one object as
//! the provider answered it, adds the entries its state asks for and the
//! book lacks. Then [`Book::settle`] draws the consequences for the
//! commission and the transfer intents.
//!
//! # Reads that arrive late
//!
//! A read older than one the book has seen does no harm, because no state of
//! an object is ever taken back:
//!
//! - Whatever moved money stays true, so its entry is there already. An
//!   older read only shows fewer movements.
//! - What a refund or a dispute asks of an intent depends on its stage in
//!   [`Book::claims`], which only moves forward, see [`Stage`].

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use uuid::Uuid;
use ws_core::{
    BasisPoints, Charge, ChargeId, ConnectedAccountId, CreateTransfer, Currency, Dispute,
    DisputeStatus, Money, Refund, RefundStatus, Transfer,
};

use crate::store::Seen;
use crate::words::Account::{
    CommissionEarned, FeesPlatform, Losses, PlatformBank, ProviderBalance, RefundsOwed,
};
use crate::words::{Account, Kind, Stage, State, SupportState};

/// The metadata key under which a transfer carries the id of its intent.
pub const INTENT_METADATA: &str = "intent";

/// How many seconds after its charge a payment's first transfer waits: seven
/// days to stop it on an early fraud (section 8 of the decision).
const TRANSFER_DELAY: i64 = 7 * 24 * 60 * 60;

/// How many seconds after it stored `sent` the worker calls again under the
/// same key when it finds no transfer. The provider keeps a key for 24 hours.
pub(crate) const SAME_KEY: i64 = 30 * 60;

/// How many seconds after it stored `sent` the worker takes a transfer it
/// does not find for one that was not made: an hour after the last call
/// under the attempt's key.
pub(crate) const NOT_MADE: i64 = SAME_KEY + 60 * 60;

/// One entry of the ledger, in the payment's currency.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Entry {
    id: Uuid,
    kind: Kind,
    object_id: String,
    debit_account: Account,
    credit_account: Account,
    amount: i64,
    parent: Option<Uuid>,
    commission_rate: Option<u16>,
}

impl Entry {
    /// An entry that moves `amount` between `(debit, credit)`.
    pub(crate) fn new(
        kind: Kind,
        object: &str,
        (debit_account, credit_account): (Account, Account),
        amount: i64,
    ) -> Self {
        Self {
            id: Uuid::now_v7(),
            kind,
            object_id: object.to_owned(),
            debit_account,
            credit_account,
            amount,
            parent: None,
            commission_rate: None,
        }
    }

    fn under(self, parent: &Self) -> Self {
        let parent = Some(parent.id);
        Self { parent, ..self }
    }
}

/// An intent to transfer the payment's rest to its payee.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Intent {
    id: Uuid,
    amount: i64,
    state: State,
    /// How often the hub began to call the provider for it.
    attempt: i32,
    /// When the current attempt began.
    sent_at: i64,
    due_at: i64,
    /// The transfer, once its entry is written.
    transfer_id: Option<String>,
    /// Since when the transfer has to go back.
    reverse_from: Option<i64>,
}

/// A call to the provider that sends an intent.
pub(crate) struct Order {
    intent: Uuid,
    attempt: i32,
    pub(crate) call: CreateTransfer,
}

/// One payment with everything the hub knows about it.
#[derive(Debug, Deserialize)]
pub(crate) struct Book {
    id: Uuid,
    /// `None` for support to the platform.
    payee: Option<Uuid>,
    amount: i64,
    /// The ISO 4217 code.
    pub(crate) currency: String,
    pub(crate) charge_id: Option<String>,
    pub(crate) entries: Vec<Entry>,
    /// The refunds and disputes by their ids, with the furthest stage seen.
    pub(crate) claims: BTreeMap<String, Stage>,
    pub(crate) intents: Vec<Intent>,
    /// Whether an account of the payment is deleted by now.
    left: bool,
    /// Whether the hub refunds the charge, because it landed after that.
    pub(crate) give_back: bool,
    /// Why a person must look at the payment.
    #[serde(skip)]
    pub(crate) staff: Option<&'static str>,
}

/// The commission on a charge of `gross` with this `fee`: what the rate
/// says, rounded down, and never more than the fee leaves.
fn commission(gross: i64, fee: i64, rate: BasisPoints) -> i64 {
    let (charged, _) = rate.split(gross.unsigned_abs());
    let charged = i64::try_from(charged).unwrap_or(i64::MAX);
    charged.min(gross.saturating_sub(fee))
}

impl Book {
    /// Brings the book to what `seen` says. All but the charge itself needs
    /// a book whose charge is entered.
    pub(crate) fn see(&mut self, seen: &Seen, rate: BasisPoints, now: i64) {
        match seen {
            Seen::Charge(charge) => self.charge(charge, rate),
            Seen::Transfer(transfer) => self.transfer(transfer),
            Seen::ReversalRefused(transfer) => self.reversal_refused(transfer),
            Seen::Refund(refund) => self.refund(refund),
            Seen::RefundSettled(refund) => self.refund_settled(refund),
            Seen::Dispute(dispute) => self.dispute(dispute),
        }
        if self.is_charged() {
            self.settle(now);
        }
    }

    // What the worker does. The provider is called between two of these.

    /// Begins an attempt to send a scheduled intent, and answers the call to
    /// make. `None` means that something else got to the intent first.
    pub(crate) fn send(&mut self, id: Uuid, to: &ConnectedAccountId, now: i64) -> Option<Order> {
        let intent = self.intent_in(id, State::Scheduled)?;
        intent.state = State::Sent;
        intent.attempt = intent.attempt.saturating_add(1);
        intent.sent_at = now;
        self.order(id, to)
    }

    /// The call that sends an intent, the same for the whole attempt.
    fn order(&self, id: Uuid, to: &ConnectedAccountId) -> Option<Order> {
        let intent = self.intents.iter().find(|i| i.id == id)?;
        let currency = Currency::from_code(&self.currency)?;
        Some(Order {
            intent: id,
            attempt: intent.attempt,
            call: CreateTransfer {
                amount: Money::new(intent.amount.unsigned_abs(), currency),
                destination: to.clone(),
                source_transaction: ChargeId::new(self.charge_id.clone()?),
                transfer_group: self.id.to_string(),
                idempotency_key: format!("transfer-{id}-{}", intent.attempt),
                metadata: vec![(INTENT_METADATA.to_owned(), id.to_string())],
            },
        })
    }

    /// The provider listed the payment's transfers at `listed`, and none is
    /// of this `sent` intent. Answers the attempt's call if it is to be made
    /// again.
    pub(crate) fn not_listed(
        &mut self,
        id: Uuid,
        to: Option<&ConnectedAccountId>,
        listed: i64,
    ) -> Option<Order> {
        // The payee is to get nothing now, or has it from another transfer.
        let given_back = self.given_back_by().is_some();
        let stopped = given_back || self.is_undecided() || self.kept().is_some();
        let intent = self.intent_in(id, State::Sent)?;
        let age = listed.saturating_sub(intent.sent_at);
        if age >= NOT_MADE {
            intent.state = State::Scheduled;
            self.settle(listed);
            return None;
        }
        // A list from before this attempt says nothing about it.
        if !(0..SAME_KEY).contains(&age) || stopped {
            return None;
        }
        self.order(id, to?)
    }

    /// The provider refused this attempt.
    pub(crate) fn refused(&mut self, order: &Order, now: i64) {
        let intent = self.intent_in(order.intent, State::Sent);
        if let Some(intent) = intent.filter(|i| i.attempt == order.attempt) {
            intent.state = State::Failed;
            self.settle(now);
        }
    }

    fn intent_in(&mut self, id: Uuid, state: State) -> Option<&mut Intent> {
        let mut intents = self.intents.iter_mut();
        intents.find(|i| i.id == id && i.state == state)
    }

    // What the provider says.

    /// Enters a charge once its fee is known. Before that it only notes
    /// which charge pays for the payment.
    fn charge(&mut self, charge: &Charge, rate: BasisPoints) {
        if !self.is_amount(charge.amount, self.amount) {
            return self.tell("the charge is not of the payment's amount");
        }
        let id = charge.id.as_str();
        self.give_back |= self.left && self.charge_id.is_none();
        if self.charge_id.get_or_insert_with(|| id.to_owned()) != id {
            return self.tell("the payment has a second charge");
        }
        let Some(settled) = &charge.settled else {
            return;
        };
        let fee = i64::try_from(settled.fee.amount()).ok();
        let fits = settled.fee.currency() == charge.amount.currency();
        let Some(fee) = fee.filter(|fee| fits && *fee <= self.amount) else {
            return self.tell("the fee does not fit the charge");
        };
        if !self.is_charged() {
            let (main, gross) = (self.main(), self.amount);
            let entry = Entry::new(Kind::Charge, id, (ProviderBalance, main), gross);
            let person = self.payee.is_some();
            let bearer = if person { main } else { FeesPlatform };
            let named = settled.balance_transaction_id.as_str();
            self.enter(Entry::new(Kind::Fee, named, (bearer, ProviderBalance), fee).under(&entry));
            if person {
                let amount = commission(gross, fee, rate);
                let accounts = (main, CommissionEarned);
                self.enter(Entry {
                    commission_rate: Some(rate.value()),
                    ..Entry::new(Kind::Commission, id, accounts, amount).under(&entry)
                });
            }
            self.enter(entry);
        }
    }

    /// Confirms the intent the transfer names, and enters the transfer and
    /// its reversal if there is one.
    fn transfer(&mut self, transfer: &Transfer) {
        let (id, main) = (transfer.id.as_str(), self.main());
        let Some(intent) = self.intent_of(transfer) else {
            return self.tell("the transfer follows from no intent of the payment");
        };
        let amount = intent.amount;
        if intent.transfer_id.is_none() {
            intent.transfer_id = Some(id.to_owned());
            intent.state = State::Confirmed;
            let accounts = (main, ProviderBalance);
            self.enter(Entry::new(Kind::Transfer, id, accounts, amount));
        }
        if let Some(reversal) = &transfer.reversal
            && let Some(sent) = self.find(Kind::Transfer, id)
        {
            if reversal.transfer_id != transfer.id || !self.is_amount(reversal.amount, amount) {
                return self.tell("the reversal is not of the whole transfer");
            }
            // A refused reversal settled the payee's account already.
            let refused = self.refusal(id).is_some();
            let accounts = (ProviderBalance, if refused { Losses } else { main });
            let id = reversal.id.as_str();
            self.enter(Entry::new(Kind::TransferReversal, id, accounts, amount).under(&sent));
        }
    }

    /// Enters that the provider refused to reverse the transfer. Nothing to
    /// do if the transfer went back since, or need not go back any more.
    fn reversal_refused(&mut self, transfer: &Transfer) {
        let id = transfer.id.as_str();
        if self.to_reverse().any(|due| due == id) && self.refusal(id).is_none() {
            if let Some(earlier) = self.find(Kind::ReversalFailed, id) {
                // A late win undid the earlier refusal. It holds again.
                self.undo(earlier);
            } else if let Some(sent) = self.find(Kind::Transfer, id) {
                let accounts = (Losses, self.main());
                let failed = Entry::new(Kind::ReversalFailed, id, accounts, sent.amount);
                self.enter(failed.under(&sent));
            }
        }
    }

    /// Enters a refund once it has taken its money, and its failure.
    fn refund(&mut self, refund: &Refund) {
        let id = refund.id.as_str();
        if !self.is_amount(refund.amount, self.amount) {
            // Pending for good, so the money waits for staff.
            self.advance(id, Stage::Pending);
            return self.tell("the refund is not of the whole charge");
        }
        let took = refund.balance_transaction_id.is_some();
        let stage = match refund.status {
            RefundStatus::Failed => Stage::Failed,
            RefundStatus::Pending | RefundStatus::Succeeded if took => Stage::Taken,
            RefundStatus::Pending | RefundStatus::Succeeded => Stage::Pending,
        };
        if took {
            let accounts = (self.bearer(), ProviderBalance);
            self.enter(Entry::new(Kind::Refund, id, accounts, self.amount));
        }
        if stage == Stage::Failed
            && let Some(taken) = self.find(Kind::Refund, id)
        {
            // A dispute, another refund or staff may have given the
            // supporter the money.
            let has_it = self.disputes_out().next().is_some()
                || self.refund_out(id)
                || self.any(|e| e.kind == Kind::RefundSettled);
            let accounts = (ProviderBalance, if has_it { Losses } else { RefundsOwed });
            self.enter(Entry::new(Kind::RefundFailed, id, accounts, taken.amount).under(&taken));
        }
        self.advance(id, stage);
    }

    /// Enters that staff paid the supporter of a failed refund in another
    /// way.
    fn refund_settled(&mut self, refund: &Refund) {
        let (id, owed) = (refund.id.as_str(), self.refunds_owed());
        if self.find(Kind::RefundSettled, id).is_none() {
            let Some(taken) = self.find(Kind::Refund, id).filter(|_| owed > 0) else {
                return self.tell("the payment owes no refund");
            };
            let accounts = (RefundsOwed, PlatformBank);
            self.enter(Entry::new(Kind::RefundSettled, id, accounts, owed).under(&taken));
        }
    }

    /// Enters what a dispute took, its fee, and what it gave back.
    fn dispute(&mut self, dispute: &Dispute) {
        let id = dispute.id.as_str();
        let mut currencies = dispute.balance_transactions.iter().map(|m| m.currency);
        if dispute.amount.currency().code() != self.currency
            || currencies.any(|currency| currency.code() != self.currency)
        {
            // Open for good, so the money waits for staff.
            self.advance(id, Stage::Open);
            return self.tell("the dispute is in another currency");
        }
        let (mut taken, mut back) = (0i64, 0i64);
        for moved in &dispute.balance_transactions {
            taken = taken.saturating_sub(moved.amount.min(0));
            back = back.saturating_add(moved.amount.max(0));
            let accounts = if moved.fee < 0 {
                (ProviderBalance, FeesPlatform)
            } else {
                (FeesPlatform, ProviderBalance)
            };
            let (named, fee) = (moved.id.as_str(), moved.fee.saturating_abs());
            self.enter(Entry::new(Kind::DisputeFee, named, accounts, fee));
        }
        let accounts = (self.bearer(), ProviderBalance);
        self.enter(Entry::new(Kind::Dispute, id, accounts, taken));
        let entry = self.find(Kind::Dispute, id);
        let whole = entry
            .as_ref()
            .is_some_and(|e| e.amount == taken && back == taken);
        let stage = match &dispute.status {
            DisputeStatus::Inquiry => Stage::Inquiry,
            DisputeStatus::InquiryClosed => Stage::InquiryClosed,
            DisputeStatus::Lost => Stage::Lost,
            // A win counts once its money is back.
            DisputeStatus::Won if whole => Stage::Won,
            DisputeStatus::Open | DisputeStatus::Won | DisputeStatus::Unknown(_) => Stage::Open,
        };
        self.advance(id, stage);
        if let DisputeStatus::Unknown(_) = dispute.status {
            self.tell("the dispute has a status the hub does not know");
        }
        if let Some(entry) = entry {
            if entry.amount < taken || back > 0 && !whole {
                self.tell("the dispute took money twice or gave back another amount");
            } else if back > 0 && self.find(Kind::DisputeWon, id).is_none() {
                self.win(&entry);
            }
        } else if dispute.status == DisputeStatus::Won {
            self.tell("the dispute is won and took no money");
        }
    }

    // The rules.

    /// Gives back what the dispute took, to the account that is short of it
    /// now.
    fn win(&mut self, taken: &Entry) {
        let (id, bearer) = (taken.object_id.as_str(), taken.debit_account);
        // While another dispute is out, that one has the money.
        let another = self.disputes_out().any(|e| e.object_id != id);
        let to = if another || self.refund_out("") || self.any(|e| e.kind == Kind::RefundSettled) {
            Losses
        } else if self.any(|e| e.kind == Kind::Refund) {
            // The refund failed, so the supporter has nothing any more.
            RefundsOwed
        } else {
            self.main()
        };
        // What the dispute took above the charge goes back to the account
        // that bore it, unless that became a loss.
        let excess = self.find(Kind::DisputeExcess, id);
        let above_to = match excess {
            Some(_) if to != bearer => Losses,
            _ => bearer,
        };
        let most = if above_to == to {
            i64::MAX
        } else {
            self.amount
        };
        let part = taken.amount.min(most);
        for (to, amount) in [(to, part), (above_to, taken.amount.saturating_sub(part))] {
            let won = Entry::new(Kind::DisputeWon, id, (ProviderBalance, to), amount);
            self.add(won.under(taken));
        }
        if let Some(excess) = excess.filter(|_| to == bearer) {
            self.undo(excess);
        }
    }

    /// Brings the commission, the losses and the intents to what the claims
    /// say.
    fn settle(&mut self, now: i64) {
        let by = self.given_back_by();
        let back = by.is_some();
        self.settle_shares(by.as_deref());
        self.settle_excess();
        let waiting = if self.is_undecided() {
            State::Held
        } else {
            State::Scheduled
        };
        for intent in &mut self.intents {
            intent.state = match intent.state {
                State::Scheduled | State::Held | State::Failed if back => State::Cancelled,
                State::Scheduled | State::Held => waiting,
                State::Sent | State::Confirmed | State::Failed | State::Cancelled => intent.state,
            };
        }
        if !back {
            self.pay_the_rest(waiting, now);
        }
        let due: Vec<String> = self.to_reverse().map(str::to_owned).collect();
        for intent in &mut self.intents {
            let asked = intent.transfer_id.as_ref().is_some_and(|t| due.contains(t));
            intent.reverse_from = asked.then(|| intent.reverse_from.unwrap_or(now));
        }
        self.look_for_staff(back);
    }

    /// Whether a refund, also one the hub has yet to ask for, or a dispute
    /// keeps the money waiting. A lost dispute or a failed refund that did not
    /// give the charge back is for staff to decide, and the money waits until
    /// then.
    fn is_undecided(&self) -> bool {
        let undecided = self.claims.values().any(|stage| match stage {
            Stage::Pending | Stage::Failed | Stage::Inquiry | Stage::Open | Stage::Lost => true,
            Stage::Taken | Stage::InquiryClosed | Stage::Won => false,
        });
        undecided || self.give_back
    }

    /// The platform takes over the fee and returns the commission when the
    /// charge is given back, and a late win undoes both.
    fn settle_shares(&mut self, by: Option<&str>) {
        let main = self.main();
        for (share, returned, account) in [
            (Kind::Fee, Kind::FeeRetained, FeesPlatform),
            (Kind::Commission, Kind::CommissionReversal, CommissionEarned),
        ] {
            let mut entries = self.entries.iter();
            let given = entries.find(|e| e.kind == returned && self.stands(e));
            // The platform bore the fee of support to itself.
            let mut entries = self.entries.iter();
            let taken = entries.find(|e| e.kind == share && e.debit_account == main);
            match (by, given.cloned(), taken.cloned()) {
                (None, Some(given), _) => self.undo(given),
                (Some(by), None, Some(taken)) => {
                    let entry = Entry::new(returned, by, (account, main), taken.amount);
                    self.enter(entry.under(&taken));
                }
                _ => {}
            }
        }
    }

    /// Moves what a lost dispute took above the charge to the losses.
    fn settle_excess(&mut self) {
        let lost = |e: &&Entry| self.claims.get(&e.object_id) == Some(&Stage::Lost);
        let lost: Vec<Entry> = self.disputes_out().filter(lost).cloned().collect();
        for taken in lost.iter().filter(|e| e.debit_account != Losses) {
            let accounts = (Losses, taken.debit_account);
            let above = taken.amount.saturating_sub(self.amount);
            let excess = Entry::new(Kind::DisputeExcess, &taken.object_id, accounts, above);
            self.enter(excess.under(taken));
        }
    }

    /// A charge that is not given back pays its payee once: through a
    /// transfer they still have, through an intent that is alive, or through
    /// a new intent.
    fn pay_the_rest(&mut self, waiting: State, now: i64) {
        let kept = self.kept();
        let mut intents = std::mem::take(&mut self.intents);
        let unsent = |i: &Intent| i.transfer_id.is_none();
        let alive = |i: &Intent| unsent(i) && i.state != State::Cancelled;
        let paid = kept.is_some() || intents.iter().any(alive);
        let mut refusal = None;
        for intent in intents.iter_mut().filter(|_| kept.is_some()) {
            if Some(intent.id) == kept {
                intent.state = State::Confirmed;
                refusal = intent.transfer_id.as_deref().and_then(|t| self.refusal(t));
            } else if unsent(intent) && intent.state != State::Sent {
                intent.state = State::Cancelled;
            }
        }
        self.intents = intents;
        if let Some(refusal) = refusal {
            self.undo(refusal);
        }
        if paid {
            return;
        }
        let shares = self.entries.iter();
        let shares = shares.filter(|e| matches!(e.kind, Kind::Fee | Kind::Commission));
        let rest = shares.fold(self.amount, |rest, e| rest.saturating_sub(e.amount));
        if self.payee.is_some() && rest > 0 {
            // A transfer in place of one that went back stays due when that was.
            let due_at = self.intents.first().map(|first| first.due_at);
            self.intents.push(Intent {
                id: Uuid::now_v7(),
                amount: rest,
                state: waiting,
                attempt: 0,
                sent_at: 0,
                due_at: due_at.unwrap_or_else(|| now.saturating_add(TRANSFER_DELAY)),
                transfer_id: None,
                reverse_from: None,
            });
        }
    }

    /// The cases the decision leaves to a person.
    fn look_for_staff(&mut self, back: bool) {
        let at = |stage| self.claims.values().any(|s| *s == stage);
        let disputes = || self.entries.iter().filter(|e| e.kind == Kind::Dispute);
        let below = disputes().any(|e| e.amount < self.amount);
        let several = disputes().count() > 1;
        let failed = self.any(|e| e.kind == Kind::RefundFailed);
        let beside = self.any(|e| e.kind == Kind::Refund && e.debit_account == Losses);
        if !back && at(Stage::Lost) {
            self.tell("a lost dispute did not give the charge back");
        } else if !back && at(Stage::Failed) {
            self.tell("a refund failed before it took money");
        } else if failed && several || (failed || beside || several) && below {
            self.tell("the refund and the disputes do not add up to the charge");
        } else if self.refunds_owed() > 0 {
            self.tell("the supporter is owed a failed refund");
        }
    }

    // What the book says.

    /// What a supporter reads about a payment whose charge is entered.
    pub(crate) fn supporter_state(&self) -> SupportState {
        let mut stages = self.claims.values();
        if stages.any(|stage| matches!(stage, Stage::Inquiry | Stage::Open)) {
            return SupportState::Disputed;
        }
        let back = self.entries.iter().fold(0, |back: i64, e| match e.kind {
            Kind::Refund | Kind::RefundSettled | Kind::Dispute => back.saturating_add(e.amount),
            Kind::RefundFailed | Kind::DisputeWon => back.saturating_sub(e.amount),
            _ => back,
        });
        if back <= 0 {
            SupportState::Paid
        } else if back < self.amount {
            SupportState::PartlyGivenBack
        } else {
            SupportState::GivenBack
        }
    }

    /// The account in which the payment's money stands.
    fn main(&self) -> Account {
        let payee = self.payee.map(Account::Payable);
        payee.unwrap_or(Account::SupportPlatform)
    }

    /// Whether the charge is entered. Everything else waits for it.
    pub(crate) fn is_charged(&self) -> bool {
        self.any(|e| e.kind == Kind::Charge)
    }

    /// What gave the supporter the charge back at the payee's cost: a
    /// refund, also one that failed later, or a lost dispute over all of it
    /// while the payee bears one.
    fn given_back_by(&self) -> Option<String> {
        let refund = self.entries.iter().find(|e| e.kind == Kind::Refund);
        let mut disputes = self.disputes_out().filter(|e| {
            let lost = self.claims.get(&e.object_id) == Some(&Stage::Lost);
            lost && e.amount.min(self.disputed()) >= self.amount
        });
        let by = refund.or_else(|| disputes.next());
        by.map(|e| e.object_id.clone())
    }

    /// Who bears what a refund or a dispute takes now. The payee bears it
    /// once.
    fn bearer(&self) -> Account {
        if self.refunds_owed() > 0 {
            RefundsOwed
        } else if self.given_back_by().is_some() || self.disputed() > 0 {
            Losses
        } else {
            self.main()
        }
    }

    /// What the disputes took from the payee, less what their wins gave it.
    fn disputed(&self) -> i64 {
        let main = self.main();
        self.entries.iter().fold(0, |sum: i64, e| match e.kind {
            Kind::Dispute if e.debit_account == main => sum.saturating_add(e.amount),
            Kind::DisputeWon if e.credit_account == main => sum.saturating_sub(e.amount),
            _ => sum,
        })
    }

    /// The entries of the disputes whose money is not back.
    fn disputes_out(&self) -> impl Iterator<Item = &Entry> {
        let taken = self.entries.iter().filter(|e| e.kind == Kind::Dispute);
        taken.filter(|e| self.find(Kind::DisputeWon, &e.object_id).is_none())
    }

    /// Whether a refund other than `id` took its money and has not failed.
    fn refund_out(&self, id: &str) -> bool {
        let mut taken = self.entries.iter().filter(|e| e.kind == Kind::Refund);
        taken.any(|e| e.object_id != id && self.find(Kind::RefundFailed, &e.object_id).is_none())
    }

    /// What the payment owes its supporter after a failed refund.
    fn refunds_owed(&self) -> i64 {
        self.entries.iter().fold(0, |owed: i64, e| {
            let sign = |account| i64::from(account == RefundsOwed);
            let change = sign(e.credit_account).saturating_sub(sign(e.debit_account));
            owed.saturating_add(e.amount.saturating_mul(change))
        })
    }

    /// The intent whose transfer the payee has. After a late win there can
    /// be two such transfers, and the payee keeps the earlier one.
    fn kept(&self) -> Option<Uuid> {
        let has_it = |i: &&Intent| {
            let transfer = i.transfer_id.as_deref();
            transfer.is_some_and(|t| !self.is_reversed(t))
        };
        self.intents.iter().find(has_it).map(|i| i.id)
    }

    /// The transfers the payee must not keep and that have not gone back:
    /// each one of a charge given back, and a second one of any other.
    fn to_reverse(&self) -> impl Iterator<Item = &str> {
        let back = self.given_back_by().is_some();
        let kept = self.kept().filter(|_| !back);
        let due = self.intents.iter().filter(move |i| Some(i.id) != kept);
        due.filter_map(|i| i.transfer_id.as_deref())
            .filter(|transfer| !self.is_reversed(transfer))
    }

    fn is_reversed(&self, transfer: &str) -> bool {
        let sent = self.find(Kind::Transfer, transfer).map(|e| e.id);
        self.any(|e| e.kind == Kind::TransferReversal && e.parent == sent)
    }

    /// The entry of a refused reversal, unless a late win undid it.
    fn refusal(&self, transfer: &str) -> Option<Entry> {
        let refusal = self.find(Kind::ReversalFailed, transfer);
        refusal.filter(|entry| self.stands(entry))
    }

    /// The intent the transfer names, if the two agree.
    fn intent_of(&mut self, transfer: &Transfer) -> Option<&mut Intent> {
        let mut metadata = transfer.metadata.iter();
        let (_, named) = metadata.find(|(key, _)| key == INTENT_METADATA)?;
        let id = transfer.id.as_str();
        let at = self.intents.iter().position(|i| {
            i.id.to_string() == *named
                && self.is_amount(transfer.amount, i.amount)
                && i.transfer_id.as_deref().is_none_or(|known| known == id)
        });
        self.intents.get_mut(at?)
    }

    fn is_amount(&self, money: Money, amount: i64) -> bool {
        i64::try_from(money.amount()) == Ok(amount) && money.currency().code() == self.currency
    }

    fn any(&self, test: impl Fn(&Entry) -> bool) -> bool {
        self.entries.iter().any(test)
    }

    fn find(&self, kind: Kind, object: &str) -> Option<Entry> {
        let entries = self.entries.iter();
        let mut of_kind = entries.filter(|e| e.kind == kind);
        of_kind.find(|e| e.object_id == object).cloned()
    }

    /// The undo of an entry, if there is one.
    fn undone_by(&self, entry: &Entry) -> Option<Entry> {
        self.find(Kind::Undo, &entry.id.to_string())
    }

    /// Whether an entry holds: nothing undid it, or its undo was undone.
    fn stands(&self, entry: &Entry) -> bool {
        self.undone_by(entry).is_none_or(|undo| !self.stands(&undo))
    }

    // How the book changes.

    /// Adds an entry unless the book has one of its kind for its object.
    fn enter(&mut self, entry: Entry) {
        if self.find(entry.kind, &entry.object_id).is_none() {
            self.add(entry);
        }
    }

    /// Adds an entry. An amount of zero moves nothing and adds none.
    fn add(&mut self, entry: Entry) {
        if entry.amount > 0 {
            self.entries.push(entry);
        }
    }

    /// Turns an entry around: undoes it, or undoes its undo.
    fn undo(&mut self, mut last: Entry) {
        while let Some(undo) = self.undone_by(&last) {
            last = undo;
        }
        let (id, accounts) = (
            last.id.to_string(),
            (last.credit_account, last.debit_account),
        );
        self.enter(Entry::new(Kind::Undo, &id, accounts, last.amount).under(&last));
    }

    /// Moves a refund or a dispute forward to `stage`, never back.
    fn advance(&mut self, id: &str, stage: Stage) {
        let furthest = self.claims.entry(id.to_owned()).or_insert(stage);
        *furthest = stage.max(*furthest);
    }

    pub(crate) fn tell(&mut self, why: &'static str) {
        self.staff.get_or_insert(why);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_commission_is_rounded_down_and_leaves_the_fee() {
        for (gross, fee, rate, expected) in [
            (1000, 55, 1000, 100),
            (200, 28, 1000, 20),
            (209, 28, 1000, 20),
            (9, 0, 1000, 0),
            (1000, 55, 0, 0),
            (100, 95, 1000, 5),
            (100, 100, 1000, 0),
            (i64::MAX, 0, 10_000, i64::MAX),
        ] {
            let rate = BasisPoints::new(rate).unwrap();
            let label = format!("{gross} less {fee} at {rate}");
            assert_eq!(commission(gross, fee, rate), expected, "{label}");
        }
    }

    #[test]
    fn a_sent_intent_is_called_again_only_while_its_attempt_is_young_and_nobody_was_paid() {
        let intent = |state, transfer_id: Option<&str>| Intent {
            id: Uuid::now_v7(),
            amount: 900,
            state,
            attempt: 1,
            sent_at: 1000,
            due_at: 0,
            transfer_id: transfer_id.map(str::to_owned),
            reverse_from: None,
        };
        let payee = ConnectedAccountId::new("acct_1".to_owned());
        for (label, listed, paid, again) in [
            ("at once", 1000, None, true),
            ("a list from before the attempt", 999, None, false),
            ("the key is too old", 1000 + SAME_KEY, None, false),
            (
                "the payee has it from another transfer",
                1000,
                Some("tr_1"),
                false,
            ),
        ] {
            let sent = intent(State::Sent, None);
            let id = sent.id;
            let mut book = Book {
                id: Uuid::now_v7(),
                payee: Some(Uuid::now_v7()),
                amount: 1000,
                currency: "EUR".to_owned(),
                charge_id: Some("ch_1".to_owned()),
                entries: Vec::new(),
                claims: BTreeMap::new(),
                intents: vec![intent(State::Confirmed, paid), sent],
                left: false,
                give_back: false,
                staff: None,
            };
            let order = book.not_listed(id, Some(&payee), listed);
            assert_eq!(order.is_some(), again, "{label}");
        }
    }
}
