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
    DisputeStatus, Money, OBJECT_FOR, PartStage, Refund, RefundStatus, Transfer,
};

use crate::store::Seen;
use crate::words::Account::{
    CommissionEarned, FeesPlatform, Fund, Losses, Payable, PlatformBank, ProviderBalance,
    RefundsOwed, SupportPlatform,
};
use crate::words::{
    Account, Act, BackReason, Kind, NoRefund, ReceivedState, Stage, State, SupportState,
};

/// The metadata key under which a transfer carries the id of its intent.
pub const INTENT_METADATA: &str = "intent";

/// How many seconds after its charge a payment's first transfer waits: seven
/// days to stop it on an early fraud (section 8 of the decision).
pub(crate) const TRANSFER_DELAY: i64 = 7 * 24 * 60 * 60;

/// How many seconds after its transfer was due a payment goes back whose payee
/// still cannot receive it: 60 days after the charge, before the 90 days in
/// which the provider wants funds paid out.
pub(crate) const GIVE_UP: i64 = 60 * 24 * 60 * 60 - TRANSFER_DELAY;

/// The same for a part of signed terms that did not go live: 62 days after the
/// charge. The app says so in the sentences `collaborations.money.*`.
const PART_LIVE_BY: i64 = 62 * 24 * 60 * 60 - TRANSFER_DELAY;

const DAY: i64 = 24 * 60 * 60;

/// How many seconds after its transfer was due the money of a part goes back
/// that is done and that the recipient still cannot receive, or to which the
/// payer objected and about which nobody decided: 83 days after the charge. That
/// leaves the refund a week of the 90 days.
pub(crate) const PART_GIVE_UP: i64 = 83 * 24 * 60 * 60 - TRANSFER_DELAY;

/// For how many seconds the hub asks again for a reversal the provider
/// refuses: the 90 days of the decision.
pub(crate) const REVERSE_FOR: i64 = 90 * 24 * 60 * 60;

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

/// An intent to transfer a part of the payment, or its rest, to a payee.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Intent {
    id: Uuid,
    /// Who gets it: `None` for a fund whose owner the worker has not looked up.
    payee: Option<Uuid>,
    /// Whether it pays them the fund of the project.
    fund: bool,
    /// When the payee's account was deleted, if it was, and whether staff hold
    /// back every transfer to them or of the project. Both are read with the
    /// book.
    #[serde(default, skip_serializing)]
    left: Option<i64>,
    #[serde(default, skip_serializing)]
    suspended: bool,
    /// Whether the payee's account at the provider can receive money. `None`
    /// without a payee.
    #[serde(default, skip_serializing)]
    enabled: Option<bool>,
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
    /// How much of what has to go back staff let the payee keep.
    let_go: i64,
    /// Whether the payee may not have it while it is undecided, see
    /// [`Book::recall`].
    recalled: bool,
}

impl Intent {
    /// Whether the hub stopped asking for the transfer back.
    fn is_given_up(&self, now: i64) -> bool {
        let until = now.saturating_sub(REVERSE_FOR);
        self.reverse_from.is_some_and(|from| from <= until)
    }
}

/// The shares that count for a payment to a project: what each member accepted
/// while it was made. The rest is the fund's.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Split {
    /// The sum of all shares that were declared.
    pub(crate) declared: i64,
    pub(crate) accepted: BTreeMap<Uuid, i64>,
}

impl Split {
    /// What each member gets of `rest`, rounded down, and what the fund gets.
    fn divide(&self, rest: i64) -> (Vec<(Uuid, i64)>, i64) {
        let part = |share: i64| {
            let whole = i128::from(rest).saturating_mul(share.into());
            let part = whole.checked_div(self.declared.into()).unwrap_or(0);
            i64::try_from(part).unwrap_or(0)
        };
        let shares = self.accepted.iter();
        let parts: Vec<_> = shares
            .map(|(member, share)| (*member, part(*share)))
            .collect();
        let given = parts
            .iter()
            .fold(0, |sum: i64, (_, part)| sum.saturating_add(*part));
        (parts, rest.saturating_sub(given))
    }
}

/// What a payee got of a payment, see [`Book::sent`].
#[derive(Debug, Default)]
pub(crate) struct Sent {
    pub(crate) all: i64,
    /// All of it, while a refund or a dispute is undecided.
    pub(crate) undecided: i64,
    /// What the hub is about to take back.
    pub(crate) goes_back: i64,
    /// What the provider refused to take back, for which the hub asks again.
    pub(crate) refused: i64,
}

/// A call to the provider that sends an intent.
pub(crate) struct Order {
    intent: Uuid,
    attempt: i32,
    pub(crate) call: CreateTransfer,
}

/// What a payment for a part of signed terms adds. Its money waits for the
/// part: section 6 of `docs/decisions/0011-collaborations.md`.
#[derive(Debug, Deserialize)]
pub(crate) struct Part {
    /// The rate that both sides signed, in basis points.
    pub(crate) commission_rate: u16,
    /// Whether nobody was to pay for it any more when the hub first heard of
    /// the charge, see [`off`](crate::parts::off).
    #[serde(skip)]
    pub(crate) is_off: bool,
    pub(crate) stage: PartStage,
    /// When it went live, or when the hub saw that the month was over.
    pub(crate) live_at: Option<i64>,
    /// When the month of a partnership ends.
    ends_at: Option<i64>,
    /// Since when the giver's bank asks for the money, while it does.
    pub(crate) asks_since: Option<i64>,
    /// How many days began while it asked before that and the part waited.
    pub(crate) asked_days: i32,
}

impl Part {
    /// Notes whether the giver's bank asks for the money at `now`.
    fn count_the_bank(&mut self, asks: bool, now: i64) {
        if asks {
            self.asks_since.get_or_insert(now);
        } else if let Some(since) = self.asks_since.take() {
            let days = now.div_euclid(DAY).saturating_sub(since.div_euclid(DAY));
            let days = i32::try_from(days.max(0)).unwrap_or(i32::MAX);
            // Once the part is live or objected to, no last day waits any more.
            if self.stage == PartStage::Waits {
                self.asked_days = self.asked_days.saturating_add(days);
            }
        }
    }
}

/// One payment with everything the hub knows about it.
#[derive(Debug, Deserialize)]
pub(crate) struct Book {
    id: Uuid,
    /// `None` for a payment to a project and for support to the platform.
    payee: Option<Uuid>,
    pub(crate) project: Option<Uuid>,
    pub(crate) part: Option<Part>,
    /// `None` until the hub hears of the charge to a project, and after that
    /// for one without an owner.
    pub(crate) split: Option<Split>,
    pub(crate) amount: i64,
    pub(crate) opened_at: i64,
    /// The ISO 4217 code.
    pub(crate) currency: String,
    pub(crate) charge_id: Option<String>,
    pub(crate) entries: Vec<Entry>,
    /// The refunds and disputes by their ids, with the furthest stage seen.
    pub(crate) claims: BTreeMap<String, Stage>,
    pub(crate) intents: Vec<Intent>,
    /// When the account of the giver and of the payee was deleted, if it was.
    giver_left: Option<i64>,
    pub(crate) payee_left: Option<i64>,
    /// When what repeats each month ended of which this is a month, if it did.
    #[serde(default)]
    stopped_at: Option<i64>,
    /// Whether the hub still has to ask for a refund of the charge.
    pub(crate) give_back: bool,
    /// Why it last had to.
    pub(crate) back_reason: Option<BackReason>,
    pub(crate) no_refund: Option<NoRefund>,
    /// Whether staff hold back every transfer to the payee or of the project,
    /// if there is one.
    pub(crate) suspended: Option<bool>,
    /// Why staff were told to look at the payment, until they close the case
    /// or [`Self::look_for_staff`] finds it dealt with.
    #[serde(rename = "staff")]
    pub(crate) case: Option<String>,
    /// What to tell them now.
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
            Seen::Dispute(dispute) => self.dispute(dispute),
        }
        let asks = self.supporter_state() == SupportState::Disputed;
        if let Some(part) = &mut self.part {
            part.count_the_bank(asks, now);
        }
        if self.is_charged() {
            self.settle(now);
        }
    }

    /// What a read can change. Entries are only added.
    pub(crate) fn state(&self) -> (usize, BTreeMap<String, Stage>, Vec<Intent>) {
        (
            self.entries.len(),
            self.claims.clone(),
            self.intents.clone(),
        )
    }

    // What staff do. The worker makes the calls that follow.

    /// Whether staff can do `act` now. No two of them give the supporter the
    /// money twice: while one refund is asked for or under way, or a refund
    /// or a dispute has the money, there is no other.
    pub(crate) fn can(&self, act: Act, now: i64) -> bool {
        let at = |stage| self.claims.values().any(|s| *s == stage);
        let is_refunding = self.give_back || at(Stage::Pending);
        let mut intents = self.intents.iter();
        match act {
            Act::Refund => {
                let is_out = at(Stage::Open)
                    || self.disputes_out().next().is_some()
                    || self.refund_out("")
                    || self.any(|e| e.kind == Kind::RefundSettled);
                self.is_charged() && !is_refunding && !is_out
            }
            Act::SettleRefund => self.refunds_owed() > 0 && !is_refunding,
            Act::SendTransfer => intents.any(|i| match i.state {
                State::Failed => true,
                State::Held => self.no_refund == Some(NoRefund::Refused) && !self.waits_for_part(),
                _ => false,
            }),
            Act::ReverseTransfer => intents.any(|i| i.is_given_up(now)),
            Act::SuspendTransfers => self.suspended == Some(false),
            Act::ResumeTransfers => self.suspended == Some(true),
            Act::CloseCase => {
                // The list is all that shows money staff can still place.
                let is_open = self.refunds_owed() > 0
                    || self.waits_after_refusal()
                    || at(Stage::Failed) && self.given_back_by().is_none();
                !is_open && (self.case.is_some() || intents.any(|i| i.is_given_up(now)))
            }
        }
    }

    /// Does what staff ask for. Answers `false` if it is not possible now.
    pub(crate) fn act(&mut self, act: Act, now: i64) -> bool {
        if !self.can(act, now) {
            return false;
        }
        let failed = self.intents.iter_mut().filter(|i| i.state == State::Failed);
        match act {
            Act::Refund => {
                self.no_refund = None;
                self.go_back(BackReason::Operator);
            }
            Act::SettleRefund => self.settle_refund(),
            Act::SendTransfer => {
                failed.for_each(|i| i.state = State::Scheduled);
                self.no_refund = self.no_refund.and(Some(NoRefund::LetGo));
            }
            Act::ReverseTransfer => {
                let given_up = self.intents.iter_mut().filter(|i| i.is_given_up(now));
                given_up.for_each(|i| i.reverse_from = Some(now));
            }
            Act::SuspendTransfers => self.suspended = Some(true),
            Act::ResumeTransfers => self.suspended = Some(false),
            Act::CloseCase => {
                self.case = None;
                self.let_go(now);
                // The rules would tell staff of the same again.
                return true;
            }
        }
        self.settle(now);
        true
    }

    /// Lets the payee keep what the hub gave up asking for.
    fn let_go(&mut self, now: i64) {
        for at in 0..self.intents.len() {
            let intent = self.intents.get(at).filter(|i| i.is_given_up(now));
            let transfer = intent.and_then(|i| i.transfer_id.as_deref());
            let due = transfer.map(|id| self.to_reverse(id));
            if let (Some(due), Some(intent)) = (due, self.intents.get_mut(at)) {
                (intent.reverse_from, intent.let_go) = (None, due);
            }
        }
    }

    /// Whether the payment holds money whose refund the provider refused.
    fn waits_after_refusal(&self) -> bool {
        let is_held = self.intents.iter().any(|i| i.state == State::Held);
        // A project without an owner has no intent that could hold it.
        let has_nobody = self.project.is_some() && self.split.is_none() && self.entitled() > 0;
        self.no_refund == Some(NoRefund::Refused) && (is_held || has_nobody)
    }

    /// Enters that staff pay the supporter of a failed refund in another way.
    fn settle_refund(&mut self) {
        let mut refunds = self.entries.iter().filter(|e| e.kind == Kind::Refund);
        if let Some(taken) = refunds.next_back().cloned() {
            let accounts = (RefundsOwed, PlatformBank);
            let (id, owed) = (taken.object_id.as_str(), self.refunds_owed());
            self.enter(Entry::new(Kind::RefundSettled, id, accounts, owed).under(&taken));
        }
    }

    // What the worker does. The provider is called between two of these.

    /// Begins an attempt to send a scheduled intent, and answers the call to
    /// make. `to` is `None` while the payee cannot receive. `None` means that
    /// the intent waits, that something else got to it first, or that the
    /// money goes elsewhere: the payee's account was deleted before it was due,
    /// or could not receive it for too long. Then the part of a member goes to
    /// the project's fund, and any other charge goes back. A refund takes the
    /// whole charge, so it never starts here while anybody has a part of it.
    /// While staff hold back the project no part moves to the fund: the hold is
    /// no fault of the member, and the fund is held too.
    ///
    /// The money of a part of signed terms was earned before a deletion. So it
    /// goes back only if the account at the provider cannot receive it, at once
    /// after a deletion and otherwise when its own time is over.
    pub(crate) fn send(
        &mut self,
        id: Uuid,
        to: Option<&ConnectedAccountId>,
        now: i64,
    ) -> Option<Order> {
        let left = self.left();
        let is_held = self.project.is_some() && self.suspended == Some(true);
        let mut intents = self.intents.iter();
        let can_go_back =
            self.no_refund.is_none() && intents.all(|i| i.state != State::Sent && self.has(i) == 0);
        let is_part = self.part.is_some();
        // A loss was divided by the shares, so after one they stay.
        let can_go_to_fund = !self.any(|e| matches!(e.kind, Kind::Refund | Kind::Dispute));
        let intent = self.intent_in(id, State::Scheduled)?;
        let to = to.filter(|_| !intent.suspended);
        let waited = now.saturating_sub(intent.due_at);
        let (is_over, give_up) = if is_part {
            let is_refused = to.is_none() && !intent.suspended;
            (is_refused && intent.left.is_some(), PART_GIVE_UP)
        } else {
            let was_not_due = intent.left.is_some_and(|at| at < intent.due_at);
            (!is_held && was_not_due, GIVE_UP)
        };
        let member = intent.payee.filter(|_| !intent.fund && !is_held);
        if is_over || to.is_none() && waited >= give_up {
            if let (Some(split), Some(member)) = (&mut self.split, member) {
                if can_go_to_fund && split.accepted.remove(&member).is_some() {
                    self.settle_split(&id.to_string());
                    self.settle(now);
                }
                return None;
            } else if can_go_back {
                self.go_back(if is_over {
                    BackReason::AccountDeleted
                } else {
                    BackReason::NotReceived
                });
                self.settle(now);
                return None;
            }
        }
        // It waits while the charge lacks what others have to give back first.
        let intent = self.intent_in(id, State::Scheduled)?;
        let intent = (intent.amount <= left).then_some(intent)?;
        let to = to?;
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
        // The payee is to get less now, or has it from another transfer.
        let to_whom = self.owed_to(self.intents.iter().find(|i| i.id == id)?);
        let (open, undecided) = (self.unpaid(to_whom), self.is_undecided());
        let intent = self.intent_in(id, State::Sent)?;
        let to = to.filter(|_| !intent.suspended);
        let stopped = undecided || open < intent.amount;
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

    /// The provider refused to refund the charge. Asking again may never help,
    /// so the money waits for staff.
    pub(crate) fn refund_refused(&mut self, now: i64) {
        self.tell("refund_refused");
        (self.give_back, self.no_refund) = (false, Some(NoRefund::Refused));
        self.settle(now);
    }

    /// Takes back what `payee` has of a payment that is still undecided when
    /// the money has to leave their account at the provider. A new intent
    /// holds it, and pays them once it is decided for them. What others got of
    /// the payment stays with them.
    pub(crate) fn recall(&mut self, payee: Uuid, now: i64) {
        if self.is_undecided() {
            for intent in &mut self.intents {
                let is_theirs = intent.payee == Some(payee) && intent.transfer_id.is_some();
                intent.recalled |= is_theirs;
            }
            self.settle(now);
        }
    }

    /// Moves a part of signed terms to `to`. Answers `false` if it cannot go
    /// there: live needs money that is there and that nobody asks back, and waits
    /// asks whether it is so of a part that waits. An objection comes in time and
    /// needs money that is not over, done comes after one of the two, and what is
    /// done does not go back. The days of one that goes live count from `at`.
    pub(crate) fn move_part(&mut self, to: PartStage, at: i64, now: i64) -> bool {
        use PartStage::{Back, Done, Live, Objected, Waits};
        let has_money = self.is_charged() && !self.is_undecided() && !self.has_gone_back();
        let is_over = self.part_stage().is_none_or(|(stage, _)| stage == Back);
        let is_late = self.part_until().is_some_and(|until| now >= until);
        let can_decide = self.is_charged() && !is_over && !is_late;
        let Some(part) = &mut self.part else {
            return false;
        };
        let can = match (part.stage, to) {
            (Waits, Waits) | (Waits | Live, Live) => has_money,
            (Waits | Live | Objected, Objected) | (Objected, Done) => can_decide,
            (Live | Done, Done) | (Waits | Live | Objected | Back, Back) => true,
            _ => false,
        };
        if can {
            part.stage = to;
            if to == Live {
                part.live_at.get_or_insert(at);
            }
            if self.is_charged() {
                self.settle(now);
            }
            if to == Back {
                self.return_part(now);
            }
        }
        can
    }

    /// Until when the payer can object to a live part, or staff can decide about
    /// one to which they did.
    pub(crate) fn part_until(&self) -> Option<i64> {
        let part = self.part.as_ref()?;
        match part.stage {
            PartStage::Live => part.live_at.map(|at| at.saturating_add(OBJECT_FOR)),
            PartStage::Objected => {
                let first = self.intents.first()?;
                Some(first.due_at.saturating_add(PART_GIVE_UP))
            }
            PartStage::Waits | PartStage::Done | PartStage::Back => None,
        }
    }

    /// Lets the money of a part go once its days to object are over. Gives it back
    /// if nobody decided about an objection in time, or by the rules of
    /// [`return_part`](Self::return_part). A month of a
    /// partnership goes live by itself at its end, unless whoever delivers left
    /// before that. Answers whether it did now.
    pub(crate) fn look_at_part(&mut self, now: i64) -> bool {
        let until = self.payee_left.map_or(now, |left| left.min(now));
        let month = self.part.as_ref();
        let month = month.filter(|part| part.stage == PartStage::Waits);
        let is_over = month.is_some_and(|part| part.ends_at.is_some_and(|at| at <= until))
            && self.move_part(PartStage::Live, now, now);
        if self.part_until().is_some_and(|until| now >= until) {
            let is_live = (self.part.as_ref()).is_some_and(|part| part.stage == PartStage::Live);
            let to = if is_live {
                PartStage::Done
            } else {
                PartStage::Back
            };
            self.move_part(to, now, now);
        }
        self.return_part(now);
        is_over
    }

    /// Where the part is for its two sides, and since when the giver's bank asks
    /// for its money, if that still matters. They read that it went back or is
    /// about to, and never why. One that went live is not over while a dispute that is lost in part leaves the
    /// recipient something.
    pub(crate) fn part_stage(&self) -> Option<(PartStage, Option<i64>)> {
        let part = self.part.as_ref()?;
        let stage = part.stage;
        let has_rest =
            stage != PartStage::Waits && self.lost_part().is_some() && self.entitled() > 0;
        let is_over = self.give_back || self.has_gone_back() && !has_rest;
        let stage = if is_over { PartStage::Back } else { stage };
        let waits = !matches!(stage, PartStage::Done | PartStage::Back);
        Some((stage, part.asks_since.filter(|_| waits)))
    }

    /// Gives the money of a part back if the part is over without a transfer.
    /// While the giver's bank disputes the charge, or a refund is under way or
    /// failed, it does nothing, so the worker calls it again.
    pub(crate) fn return_part(&mut self, now: i64) {
        let (Some(part), Some(first)) = (&self.part, self.intents.first()) else {
            return;
        };
        let waited = now.saturating_sub(first.due_at);
        let has_left = self.payee_left.is_some();
        let mut intents = self.intents.iter();
        let is_refused = intents.any(|i| i.state == State::Failed);
        let is_public = part.live_at.is_some();
        let why = match part.stage {
            PartStage::Back => BackReason::Operator,
            PartStage::Waits | PartStage::Objected if has_left && !is_public => {
                BackReason::AccountDeleted
            }
            PartStage::Waits if waited >= PART_LIVE_BY => BackReason::NotReceived,
            PartStage::Done if is_refused && (has_left || waited >= PART_GIVE_UP) => {
                BackReason::NotReceived
            }
            PartStage::Waits | PartStage::Live | PartStage::Objected | PartStage::Done => return,
        };
        let mut intents = self.intents.iter();
        let is_here = intents.all(|i| i.state != State::Sent && self.has(i) == 0);
        let has_failed = self.claims.values().any(|stage| *stage == Stage::Failed);
        if is_here && !has_failed && self.no_refund.is_none() && self.can(Act::Refund, now) {
            self.go_back(why);
            self.settle(now);
        } else if self.lost_part().is_some() {
            // The hub refunds only a whole charge. The rest is for staff.
            self.tell("lost_dispute");
        }
    }

    /// Whether the money of a part of signed terms waits for it.
    fn waits_for_part(&self) -> bool {
        let part = self.part.as_ref();
        part.is_some_and(|part| part.stage != PartStage::Done)
    }

    fn go_back(&mut self, why: BackReason) {
        (self.give_back, self.back_reason) = (true, Some(why));
    }

    fn has_left(&self) -> bool {
        self.giver_left.or(self.payee_left).is_some()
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
            return self.tell("charge_amount");
        }
        let id = charge.id.as_str();
        if self.charge_id.is_none() {
            if self.has_left() {
                self.go_back(BackReason::AccountDeleted);
            } else if self.part.as_ref().is_some_and(|part| part.is_off) {
                self.go_back(BackReason::Operator);
            // Whole seconds of two clocks, the provider's and the hub's: a
            // charge within about a second after the stop can stay.
            } else if self.stopped_at.is_some_and(|at| charge.created_at > at) {
                self.go_back(BackReason::Operator);
            }
        }
        if self.charge_id.get_or_insert_with(|| id.to_owned()) != id {
            return self.tell("second_charge");
        }
        let Some(settled) = &charge.settled else {
            return;
        };
        let fee = i64::try_from(settled.fee.amount()).ok();
        let fits = settled.fee.currency() == charge.amount.currency();
        let Some(fee) = fee.filter(|fee| fits && *fee <= self.amount) else {
            return self.tell("fee_amount");
        };
        if !self.is_charged() {
            let (main, gross) = (self.main(), self.amount);
            let entry = Entry::new(Kind::Charge, id, (ProviderBalance, main), gross);
            let is_support = main == SupportPlatform;
            let bearer = if is_support { FeesPlatform } else { main };
            let named = settled.balance_transaction_id.as_str();
            self.enter(Entry::new(Kind::Fee, named, (bearer, ProviderBalance), fee).under(&entry));
            if !is_support {
                let amount = commission(gross, fee, rate);
                let accounts = (main, CommissionEarned);
                self.enter(Entry {
                    commission_rate: Some(rate.value()),
                    ..Entry::new(Kind::Commission, id, accounts, amount).under(&entry)
                });
            }
            self.enter(entry);
            // Nobody owns the project, so nobody gets its fund.
            if self.project.is_some() && self.split.is_none() {
                self.go_back(BackReason::NoOwner);
            }
        }
    }

    /// Confirms the intent the transfer names, and enters the transfer and
    /// its reversal if there is one.
    fn transfer(&mut self, transfer: &Transfer) {
        let id = transfer.id.as_str();
        let Some(at) = self.intent_of(transfer) else {
            return self.tell("unknown_transfer");
        };
        let owed_to = self.intents.get(at).map(|i| self.owed_to(i));
        let (Some(owed_to), Some(intent)) = (owed_to, self.intents.get_mut(at)) else {
            return;
        };
        let amount = intent.amount;
        if intent.transfer_id.is_none() {
            intent.transfer_id = Some(id.to_owned());
            intent.state = State::Confirmed;
            let accounts = (owed_to, ProviderBalance);
            self.enter(Entry::new(Kind::Transfer, id, accounts, amount));
        }
        let Some(sent) = self.find(Kind::Transfer, id) else {
            return;
        };
        // Only a dispute below the charge asks for a part.
        let in_parts = self.any(|e| e.kind == Kind::Dispute && e.amount < self.amount);
        for reversal in &transfer.reversals {
            let part = i64::try_from(reversal.amount.amount()).unwrap_or(i64::MAX);
            if reversal.transfer_id != transfer.id
                || !self.is_amount(reversal.amount, part)
                || part != amount && (part > amount || !in_parts)
            {
                return self.tell("unknown_reversal");
            }
            // A refused reversal settled the payee's account already.
            let refused = self.refusal(id).is_some();
            let accounts = (ProviderBalance, if refused { Losses } else { owed_to });
            let back = reversal.id.as_str();
            self.enter(Entry::new(Kind::TransferReversal, back, accounts, part).under(&sent));
        }
    }

    /// Enters that the provider refused to reverse the transfer. Nothing to
    /// do if the transfer went back since, or need not go back any more.
    fn reversal_refused(&mut self, transfer: &Transfer) {
        let id = transfer.id.as_str();
        let due = self.to_reverse(id);
        if due == 0 || self.refusal(id).is_some() {
            return;
        }
        let Some(sent) = self.find(Kind::Transfer, id) else {
            return;
        };
        match self.find(Kind::ReversalFailed, id) {
            None => {
                let accounts = (Losses, sent.debit_account);
                let failed = Entry::new(Kind::ReversalFailed, id, accounts, due);
                self.enter(failed.under(&sent));
            }
            // A late win undid the earlier refusal. It holds again.
            Some(earlier) if !self.stands(&earlier) && earlier.amount == due => self.undo(earlier),
            Some(_) => self.tell("second_part_refused"),
        }
    }

    /// Enters a refund once it has taken its money, and its failure.
    fn refund(&mut self, refund: &Refund) {
        let id = refund.id.as_str();
        if !self.claims.contains_key(id) {
            // What the hub had to ask for is there, or somebody made it at
            // the provider.
            if !self.give_back {
                self.back_reason = Some(BackReason::Operator);
            }
            self.give_back = false;
        }
        if !self.is_amount(refund.amount, self.amount) {
            // Pending for good, so the money waits for staff.
            self.advance(id, Stage::Pending);
            return self.tell("refund_in_part");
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

    /// Enters what a dispute took, its fee, and what it gave back.
    fn dispute(&mut self, dispute: &Dispute) {
        let id = dispute.id.as_str();
        let mut currencies = dispute.balance_transactions.iter().map(|m| m.currency);
        if dispute.amount.currency().code() != self.currency
            || currencies.any(|currency| currency.code() != self.currency)
        {
            // Open for good, so the money waits for staff.
            self.advance(id, Stage::Open);
            return self.tell("dispute_currency");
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
            self.tell("dispute_status");
        }
        if let Some(entry) = entry {
            if entry.amount < taken || back > 0 && !whole {
                self.tell("dispute_amount");
            } else if back > 0 && self.find(Kind::DisputeWon, id).is_none() {
                self.win(&entry);
            }
        } else if dispute.status == DisputeStatus::Won {
            self.tell("won_nothing");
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
        let part = || self.lost_part().map(|e| e.object_id.clone());
        let cause = by.or_else(part).or_else(|| self.charge_id.clone());
        self.settle_split(&cause.unwrap_or_default());
        let waiting = if self.is_undecided() || self.waits_for_part() {
            State::Held
        } else {
            State::Scheduled
        };
        for intent in &mut self.intents {
            if matches!(intent.state, State::Scheduled | State::Held) {
                intent.state = waiting;
            }
        }
        for (to, _) in self.parts() {
            self.pay_the_rest(to, waiting, now);
        }
        for at in 0..self.intents.len() {
            let transfer = self.intents.get(at).and_then(|i| i.transfer_id.clone());
            let due = transfer.as_deref().map_or(0, |id| self.to_reverse(id));
            let refusal = transfer.and_then(|id| self.refusal(&id));
            if let Some(refusal) = refusal.filter(|_| due == 0) {
                // The payee keeps after all what the provider refused to take.
                self.undo(refusal);
            }
            if let Some(intent) = self.intents.get_mut(at) {
                // What a later loss takes is asked for again.
                intent.let_go = intent.let_go.min(due);
                let is_due = due > intent.let_go;
                intent.reverse_from = is_due.then(|| intent.reverse_from.unwrap_or(now));
            }
        }
        self.look_for_staff(back);
    }

    /// Whether a refund, also one the hub has yet to ask for or was refused, or a dispute
    /// keeps the money waiting. A lost dispute that took nothing the hub can
    /// place, or a failed refund that did not give the charge back, is for staff
    /// to decide, and the money waits until then.
    fn is_undecided(&self) -> bool {
        let undecided = self.claims.values().any(|stage| match stage {
            Stage::Pending | Stage::Failed | Stage::Inquiry | Stage::Open => true,
            Stage::Lost => self.lost_part().is_none(),
            Stage::Taken | Stage::InquiryClosed | Stage::Won => false,
        });
        undecided || self.give_back || self.no_refund == Some(NoRefund::Refused)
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

    /// Moves what a lost dispute took above the charge to the losses. Of a
    /// dispute below the charge it is what the payee was never to get.
    fn settle_excess(&mut self) {
        let lost = |e: &&Entry| self.claims.get(&e.object_id) == Some(&Stage::Lost);
        let lost: Vec<Entry> = self.disputes_out().filter(lost).cloned().collect();
        for taken in lost.iter().filter(|e| e.debit_account != Losses) {
            let accounts = (Losses, taken.debit_account);
            let part = self.lost_part().is_some_and(|part| part.id == taken.id);
            let most = if part { self.rest() } else { self.amount };
            let above = taken.amount.saturating_sub(most);
            let excess = Entry::new(Kind::DisputeExcess, &taken.object_id, accounts, above);
            self.enter(excess.under(taken));
        }
    }

    /// A recipient gets what they are to have once: through transfers they still
    /// have, through an intent that is alive, or through a new intent. An
    /// intent over another amount is cancelled, never changed: its transfer
    /// can turn up.
    fn pay_the_rest(&mut self, to: Account, waiting: State, now: i64) {
        let sent = self.intents.iter().filter(|i| i.state == State::Sent);
        let sent = sent.filter(|i| self.owed_to(i) == to);
        let mut open = sent.fold(self.unpaid(to), |open, i| open.saturating_sub(i.amount));
        for at in 0..self.intents.len() {
            let is_theirs = self.intents.get(at).is_some_and(|i| self.owed_to(i) == to);
            let intent = self.intents.get_mut(at).filter(|i| {
                is_theirs && matches!(i.state, State::Scheduled | State::Held | State::Failed)
            });
            match intent {
                Some(intent) if intent.amount == open => open = 0,
                Some(intent) => intent.state = State::Cancelled,
                None => {}
            }
        }
        if open > 0 {
            // A transfer in place of another stays due when that was.
            let due_at = self.intents.first().map(|first| first.due_at);
            self.intents.push(Intent {
                id: Uuid::now_v7(),
                payee: if let Payable(payee) = to {
                    Some(payee)
                } else {
                    None
                },
                fund: matches!(to, Fund(_)),
                left: None,
                suspended: false,
                enabled: None,
                amount: open,
                state: waiting,
                attempt: 0,
                sent_at: 0,
                due_at: due_at.unwrap_or_else(|| now.saturating_add(TRANSFER_DELAY)),
                transfer_id: None,
                reverse_from: None,
                let_go: 0,
                recalled: false,
            });
        }
    }

    /// Moves to each recipient of a split what they are to have and lack, and
    /// back what they are not to have any more. `cause` names the entries:
    /// the charge, what gave it back, or the intent nobody could receive.
    fn settle_split(&mut self, cause: &str) {
        let pot = self.main();
        if !matches!(pot, Account::Split(_)) {
            return;
        }
        for (to, part) in self.parts() {
            let moved = |e: &Entry| match (e.debit_account, e.credit_account) {
                (from, by) if (from, by) == (pot, to) => e.amount,
                (from, by) if (from, by) == (to, pot) => e.amount.saturating_neg(),
                _ => 0,
            };
            let has = |has: i64, e| has.saturating_add(moved(e));
            let due = part.saturating_sub(self.entries.iter().fold(0, has));
            // What a loss moved goes back, or moves again, as it was.
            let same = self.entries.iter().find(|e| {
                let holds = if self.stands(e) {
                    moved(e)
                } else {
                    moved(e).saturating_neg()
                };
                let is_split = matches!(e.kind, Kind::Split | Kind::SplitReversal);
                is_split && self.claims.contains_key(&e.object_id) && holds == due.saturating_neg()
            });
            if due == 0 {
            } else if let Some(same) = same.cloned() {
                self.undo(same);
            } else {
                let (kind, accounts) = match due {
                    1.. => (Kind::Split, (pot, to)),
                    _ => (Kind::SplitReversal, (to, pot)),
                };
                self.add(Entry::new(kind, cause, accounts, due.saturating_abs()));
            }
        }
    }

    /// The cases the decision leaves to a person. A reason that only says
    /// that the supporter waits for their money goes once they do not: whoever
    /// read it later would pay them again.
    fn look_for_staff(&mut self, back: bool) {
        let is_over = match self.case.as_deref() {
            Some("refund_owed") => self.refunds_owed() == 0,
            Some("refund_failed") => back,
            Some("refund_refused") => back || self.no_refund != Some(NoRefund::Refused),
            _ => false,
        };
        if is_over {
            self.case = None;
        }
        let at = |stage| self.claims.values().any(|s| *s == stage);
        if !back && at(Stage::Lost) && self.lost_part().is_none() {
            self.tell("lost_dispute");
        } else if !back && at(Stage::Failed) {
            self.tell("refund_failed");
        } else if self.is_unclear() {
            self.tell("refund_beside_dispute");
        } else if self.refunds_owed() > 0 {
            self.tell("refund_owed");
        } else if self.waits_after_refusal() {
            // Also money that is held only now, after staff closed the case.
            self.tell("refund_refused");
        }
    }

    /// Whether the refunds and disputes are ones the rules do not add up.
    fn is_unclear(&self) -> bool {
        let disputes = || self.entries.iter().filter(|e| e.kind == Kind::Dispute);
        let below = disputes().any(|e| e.amount < self.amount);
        let several = disputes().count() > 1;
        let failed = self.any(|e| e.kind == Kind::RefundFailed);
        let beside = self.any(|e| e.kind == Kind::Refund && e.debit_account == Losses);
        failed && several || (failed || beside || several) && below
    }

    // What the book says.

    /// How many cents went back to whoever paid, or `None` while their bank asks
    /// for the money. A note of staff that they pay a failed refund in another
    /// way gives nothing back: the hub cannot see whether they did.
    pub(crate) fn given_back(&self) -> Option<i64> {
        let mut stages = self.claims.values();
        if stages.any(|stage| matches!(stage, Stage::Inquiry | Stage::Open)) {
            return None;
        }
        let back = self.entries.iter().fold(0, |back: i64, e| match e.kind {
            Kind::Refund | Kind::Dispute => back.saturating_add(e.amount),
            Kind::RefundFailed | Kind::DisputeWon => back.saturating_sub(e.amount),
            _ => back,
        });
        Some(back.max(0))
    }

    /// What a supporter reads about a payment whose charge is entered.
    pub(crate) fn supporter_state(&self) -> SupportState {
        match self.given_back() {
            None => SupportState::Disputed,
            Some(0) => SupportState::Paid,
            Some(back) if back < self.amount => SupportState::PartlyGivenBack,
            Some(_) => SupportState::GivenBack,
        }
    }

    /// What `payee` reads about a payment whose charge is entered: how much
    /// they get of it for themselves, how much as the fund of a project if they
    /// read that too, and where both are.
    pub(crate) fn received(
        &self,
        payee: Option<Uuid>,
        reads_fund: bool,
    ) -> (i64, Option<i64>, ReceivedState) {
        let mine = payee.map(Payable);
        let is_fund = |i: &Intent| i.fund && i.payee.is_some() && i.payee == payee;
        let reads_fund = reads_fund || self.intents.iter().any(is_fund);
        let fund = self.project.map(Fund).filter(|_| reads_fund);
        let share = mine.map_or(0, |mine| self.part(mine));
        let to: Vec<Account> = mine.into_iter().chain(fund).collect();
        let state = self.received_state(&to);
        (share, fund.map(|fund| self.part(fund)), state)
    }

    fn received_state(&self, to: &[Account]) -> ReceivedState {
        let at = |stage| self.claims.values().any(|s| *s == stage);
        // The newest intent of each that lacks something.
        let waits = to.iter().filter(|to| self.unpaid(**to) > 0);
        let waits = waits.filter_map(|to| {
            let mut intents = self.intents.iter().rev();
            intents.find(|i| self.owed_to(i) == *to)
        });
        let waits: Vec<&Intent> = waits.collect();
        if self.given_back_by().is_some() {
            ReceivedState::GivenBack
        } else if at(Stage::Inquiry) || at(Stage::Open) {
            ReceivedState::Disputed
        } else if self.give_back || at(Stage::Pending) {
            ReceivedState::GoingBack
        } else if self.is_undecided() {
            ReceivedState::Held
        } else if self.project.is_some() && to.iter().all(|to| self.part(*to) == 0) {
            ReceivedState::NoPart
        } else if waits.is_empty() {
            ReceivedState::Transferred
        } else if waits
            .iter()
            .any(|i| i.suspended || i.state == State::Failed)
        {
            ReceivedState::Held
        } else if waits.iter().any(|i| i.enabled == Some(false)) {
            ReceivedState::CannotReceive
        } else {
            ReceivedState::Arriving
        }
    }

    /// When the money the payee waits for is due.
    pub(crate) fn due_at(&self) -> Option<i64> {
        self.intents.last().map(|intent| intent.due_at)
    }

    /// Why money of the charge goes or went back to the supporter, if any does.
    pub(crate) fn gone_back(&self) -> Option<BackReason> {
        if self.is_lost() {
            return Some(BackReason::Bank);
        }
        let is_refunded = self.any(|e| e.kind == Kind::Refund);
        let is_pending = self.claims.values().any(|s| *s == Stage::Pending);
        self.back_reason
            .filter(|_| self.give_back || is_pending || is_refunded)
    }

    /// The payees who get a part of it, but not for a project's fund.
    pub(crate) fn payees(&self) -> Vec<Uuid> {
        let members = self.split.iter().flat_map(|split| split.accepted.keys());
        let members = members.filter(|member| self.part(Payable(**member)) > 0);
        members.copied().chain(self.payee).collect()
    }

    /// Whether a refund or a lost dispute took money of the charge for the
    /// supporter.
    pub(crate) fn has_gone_back(&self) -> bool {
        self.is_lost() || self.any(|e| e.kind == Kind::Refund)
    }

    /// As [`has_gone_back`](Self::has_gone_back), but of a part only if it is
    /// over: a live one goes on with what a dispute left of its money.
    pub(crate) fn is_returned(&self) -> bool {
        let stage = self.part_stage();
        self.has_gone_back() && stage.is_none_or(|(stage, _)| stage == PartStage::Back)
    }

    fn is_lost(&self) -> bool {
        let lost = |e: &Entry| self.claims.get(&e.object_id) == Some(&Stage::Lost);
        self.disputes_out().any(lost)
    }

    /// Who has the payment in their list, also once nothing of it is left for
    /// them: the payees, and the project whose fund waits for its owner, if one
    /// does.
    pub(crate) fn recipients(&self) -> (Vec<Uuid>, Option<Uuid>) {
        let intents = self.intents.iter();
        let payees = intents.filter_map(|i| i.payee).chain(self.payee).collect();
        let waits = self.intents.iter().any(|i| i.fund && i.payee.is_none());
        (payees, self.project.filter(|_| waits))
    }

    /// Whether the fund of a project gets a part of it.
    pub(crate) fn has_fund(&self) -> bool {
        self.project
            .is_some_and(|project| self.part(Fund(project)) > 0)
    }

    /// What was taken from the charge as `kind`, the fee or the commission.
    pub(crate) fn taken(&self, kind: Kind) -> i64 {
        let taken = self.entries.iter().find(|e| e.kind == kind);
        taken.map_or(0, |e| e.amount)
    }

    /// Where the newest transfer of the payment is.
    pub(crate) fn transfer_state(&self) -> Option<State> {
        self.intents.last().map(|intent| intent.state)
    }

    /// The account in which the payment's money stands.
    fn main(&self) -> Account {
        match (self.payee, self.project) {
            (Some(payee), _) => Payable(payee),
            (None, Some(_)) => Account::Split(self.id),
            (None, None) => SupportPlatform,
        }
    }

    /// The account in which what an intent pays stands.
    fn owed_to(&self, intent: &Intent) -> Account {
        let fund = self.project.filter(|_| intent.fund).map(Fund);
        fund.or(intent.payee.map(Payable)).unwrap_or(self.main())
    }

    /// The accounts of the recipients, with what each is to have in the end.
    /// One who lost their share still has an intent, and is to have nothing.
    fn parts(&self) -> Vec<(Account, i64)> {
        let whole = self.entitled();
        let mut parts = match (self.payee, self.project, &self.split) {
            (Some(payee), _, _) => vec![(Payable(payee), whole)],
            (None, Some(project), Some(split)) => {
                let (members, fund) = split.divide(whole);
                let members = members.into_iter().map(|(m, part)| (Payable(m), part));
                members.chain([(Fund(project), fund)]).collect()
            }
            _ => Vec::new(),
        };
        for intent in &self.intents {
            let to = self.owed_to(intent);
            if parts.iter().all(|(known, _)| *known != to) {
                parts.push((to, 0));
            }
        }
        parts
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

    /// The lost dispute that took a part of the charge from the payee.
    fn lost_part(&self) -> Option<&Entry> {
        let main = self.main();
        let mut out = self.disputes_out().filter(|e| {
            let lost = self.claims.get(&e.object_id) == Some(&Stage::Lost);
            lost && e.debit_account == main && e.amount < self.amount
        });
        out.next().filter(|_| !self.is_unclear())
    }

    /// What the charge leaves its payee after the fee and the commission.
    fn rest(&self) -> i64 {
        let main = self.main();
        let shares = self.entries.iter().filter(|e| e.debit_account == main);
        let shares = shares.filter(|e| matches!(e.kind, Kind::Fee | Kind::Commission));
        shares.fold(self.amount, |rest, e| rest.saturating_sub(e.amount))
    }

    /// What the recipients are to have in the end.
    pub(crate) fn entitled(&self) -> i64 {
        if self.given_back_by().is_some() {
            return 0;
        }
        let lost = self.lost_part().map_or(0, |e| e.amount);
        self.rest().saturating_sub(lost).max(0)
    }

    /// What the payee has of an intent's transfer.
    fn has(&self, intent: &Intent) -> i64 {
        let Some(id) = intent.transfer_id.as_deref() else {
            return 0;
        };
        let back = self.reversals(id);
        back.fold(intent.amount, |has, e| has.saturating_sub(e.amount))
    }

    /// What the charge still has for transfers, as the provider counts it: a
    /// lost dispute took its part, and an attempt may have made its transfer.
    fn left(&self) -> i64 {
        let lost = self.lost_part().map_or(0, |e| e.amount);
        let held = self.intents.iter().map(|i| match i.state {
            State::Sent => i.amount,
            _ => self.has(i),
        });
        held.fold(self.amount.saturating_sub(lost), i64::saturating_sub)
    }

    fn part(&self, of: Account) -> i64 {
        let mut parts = self.parts().into_iter();
        parts.find(|(to, _)| *to == of).map_or(0, |(_, part)| part)
    }

    /// What of this payment is in the account of `payee`, unless it left for
    /// their bank, and how much of it may have to go back.
    pub(crate) fn sent(&self, payee: Uuid, now: i64) -> Sent {
        let theirs = || self.intents.iter().filter(|i| i.payee == Some(payee));
        let mut sent = Sent {
            all: theirs().fold(0, |all, i| all.saturating_add(self.has(i))),
            ..Sent::default()
        };
        if self.is_undecided() && self.given_back_by().is_none() {
            sent.undecided = sent.all;
            return sent;
        }
        let asked = theirs().filter(|i| i.reverse_from.is_some());
        for intent in asked.filter(|i| !i.is_given_up(now)) {
            let id = intent.transfer_id.as_deref().unwrap_or_default();
            let due = self.to_reverse(id).saturating_sub(intent.let_go);
            if self.refusal(id).is_some() {
                sent.refused = sent.refused.saturating_add(due);
            } else {
                sent.goes_back = sent.goes_back.saturating_add(due);
            }
        }
        sent
    }

    /// What a recipient is to have and does not have yet, below zero when they
    /// have too much.
    fn unpaid(&self, to: Account) -> i64 {
        let intents = self.intents.iter().filter(|i| self.owed_to(i) == to);
        intents.fold(self.part(to), |open, i| open.saturating_sub(self.has(i)))
    }

    /// How much of a transfer has to go back and has not. Of two transfers
    /// the payee keeps the earlier one.
    fn to_reverse(&self, transfer: &str) -> i64 {
        let is_it = |i: &&Intent| i.transfer_id.as_deref() == Some(transfer);
        let Some(to) = self.intents.iter().find(is_it).map(|i| self.owed_to(i)) else {
            return 0;
        };
        let mut keeps = self.part(to);
        for intent in self.intents.iter().filter(|i| self.owed_to(i) == to) {
            let has = self.has(intent);
            if intent.transfer_id.as_deref() == Some(transfer) {
                if intent.recalled && self.is_undecided() {
                    return has;
                }
                return has.saturating_sub(keeps).max(0);
            }
            keeps = keeps.saturating_sub(has).max(0);
        }
        0
    }

    /// How much of a transfer went back or has to.
    pub(crate) fn to_go_back(&self, transfer: &str) -> i64 {
        let back = self.reversals(transfer);
        back.fold(self.to_reverse(transfer), |sum, e| {
            sum.saturating_add(e.amount)
        })
    }

    /// The entries of what went back of a transfer.
    fn reversals(&self, transfer: &str) -> impl Iterator<Item = &Entry> {
        let sent = self.find(Kind::Transfer, transfer).map(|e| e.id);
        let back = self.entries.iter();
        back.filter(move |e| e.kind == Kind::TransferReversal && e.parent == sent)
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
    pub(crate) fn refunds_owed(&self) -> i64 {
        self.entries.iter().fold(0, |owed: i64, e| {
            let sign = |account| i64::from(account == RefundsOwed);
            let change = sign(e.credit_account).saturating_sub(sign(e.debit_account));
            owed.saturating_add(e.amount.saturating_mul(change))
        })
    }

    /// The entry of a refused reversal, unless a late win undid it or the
    /// money came back later.
    fn refusal(&self, transfer: &str) -> Option<Entry> {
        let refusal = self.find(Kind::ReversalFailed, transfer);
        let later = self.reversals(transfer).any(|e| e.credit_account == Losses);
        refusal.filter(|entry| self.stands(entry) && !later)
    }

    /// The intent the transfer names, if the two agree.
    fn intent_of(&self, transfer: &Transfer) -> Option<usize> {
        let mut metadata = transfer.metadata.iter();
        let (_, named) = metadata.find(|(key, _)| key == INTENT_METADATA)?;
        let id = transfer.id.as_str();
        self.intents.iter().position(|i| {
            i.id.to_string() == *named
                && self.is_amount(transfer.amount, i.amount)
                && i.transfer_id.as_deref().is_none_or(|known| known == id)
        })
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
            payee: Some(Uuid::nil()),
            fund: false,
            left: None,
            suspended: false,
            enabled: None,
            amount: 900,
            state,
            attempt: 1,
            sent_at: 1000,
            due_at: 0,
            transfer_id: transfer_id.map(str::to_owned),
            reverse_from: None,
            let_go: 0,
            recalled: false,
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
                payee: Some(Uuid::nil()),
                project: None,
                part: None,
                split: None,
                amount: 1000,
                opened_at: 0,
                currency: "EUR".to_owned(),
                charge_id: Some("ch_1".to_owned()),
                entries: Vec::new(),
                claims: BTreeMap::new(),
                intents: vec![intent(State::Confirmed, paid), sent],
                giver_left: None,
                payee_left: None,
                stopped_at: None,
                give_back: false,
                back_reason: None,
                no_refund: None,
                suspended: Some(false),
                case: None,
                staff: None,
            };
            let order = book.not_listed(id, Some(&payee), listed);
            assert_eq!(order.is_some(), again, "{label}");
        }
    }
}
