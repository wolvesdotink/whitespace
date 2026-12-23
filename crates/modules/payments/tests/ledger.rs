//! The ledger on Postgres, against the provider double: one payment's
//! events in many orders, and what the document says of the plain ones.

mod common;

use std::sync::Arc;

use common::{Team, member};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;
use ws_core::payment_double::InMemoryProvider;
use ws_core::{
    AccountStatus, BalanceOwner, BalanceTransactionKind, BasisPoints, ChargeId, ConnectedAccountId,
    CreateCheckout, CreateTransfer, Currency, DisputeId, DisputeStatus, FixedRate, ModuleRegistry,
    Money, PaymentProvider, PayoutId, PayoutStatus, RefundId, RefundStatus, Transfer, TransferId,
    TransferReversal, TransferReversalId, WebhookEventId,
};
use ws_payments::{
    INTENT_METADATA, Outcome, PaymentService, Payments, Recipient, Seen, apply,
    apply_balance_transaction, apply_platform_payout, needs_staff, open_payment, refund_step,
    transfer_step,
};
use ws_protocol::{AccountId, UnixTime};

const START: i64 = 1_800_000_000;
const SEVEN_DAYS: i64 = 7 * 24 * 60 * 60;
const FEE: u64 = 55;
const DISPUTE_FEE: i64 = 2000;
const RATE: FixedRate = FixedRate::new(BasisPoints::new(1000).unwrap());

const fn eur(amount: u64) -> Money {
    Money::new(amount, Currency::Eur)
}

/// Something that happens to a payment, at the provider or in the hub. One
/// that is not possible now does nothing.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Op {
    /// The transfer worker stores `sent` and sends what is scheduled.
    Transfer,
    /// It sends without that, so a refund or a dispute can cancel the intent
    /// although its transfer exists.
    TransferUnmarked,
    /// The hub tries to reverse what has to go back.
    Reverse,
    /// The payee's balance goes to their bank, so a reversal is refused.
    PayOut,
    /// The bank returns it.
    PayOutReturns,
    Refund,
    /// A refund the balance does not cover.
    RefundWaits,
    RefundTaken,
    RefundFails,
    RefundSettled,
    Inquiry,
    InquiryCloses,
    /// A dispute over this amount, or an inquiry that becomes one.
    Dispute(u64),
    Lose,
    /// Also after it was lost.
    Win,
    /// The payee cannot receive the money for 60 days.
    GiveUp,
    /// Staff ask for a refund, which the provider can refuse.
    AskRefund,
    CloseCase,
    /// Staff hold back the transfers to the payee, or let them go on.
    Suspend,
    /// The money has to leave the payee's account at the provider while it
    /// is undecided.
    Recall,
    /// A dispute gets a status the hub does not know.
    DisputeUnknown,
    /// The hub hears of what it has not seen only when the story ends.
    HearLater,
    /// The hub reads and applies everything that changed.
    Deliver,
}

/// Who a payment is for.
#[derive(Debug, Clone, Copy, PartialEq)]
enum To {
    Person,
    Project,
    Platform,
}

/// Stories that chance seldom tells.
const STORIES: [&[Op]; 10] = {
    use Op::{
        AskRefund, CloseCase, Deliver, Dispute, GiveUp, HearLater, Lose, PayOut, Refund,
        RefundFails, RefundSettled, Reverse, Transfer, TransferUnmarked, Win,
    };
    [
        // A transfer turns up after a late win made a new intent.
        &[
            Deliver,
            TransferUnmarked,
            HearLater,
            Dispute(1000),
            Lose,
            Deliver,
            Win,
            Deliver,
        ],
        // The payee has the money when the late win comes.
        &[
            Deliver,
            Transfer,
            Deliver,
            PayOut,
            Dispute(1000),
            Lose,
            Deliver,
            Reverse,
            Deliver,
            Win,
        ],
        // Staff refund again, and the hub hears of the first failure last.
        &[Refund, Deliver, RefundFails, HearLater, Refund, Deliver],
        // Of several recipients one cannot give their part back, and others have
        // none of theirs yet.
        &[
            Deliver,
            Transfer,
            Deliver,
            PayOut,
            Dispute(400),
            Lose,
            Deliver,
            Reverse,
            Deliver,
        ],
        // A dispute comes and is won after staff paid a failed refund.
        &[
            Refund,
            RefundFails,
            Deliver,
            RefundSettled,
            Dispute(1000),
            Deliver,
            Win,
        ],
        // The rest of a late win cannot reach a payee who kept a part.
        &[
            Deliver,
            Transfer,
            Dispute(400),
            Lose,
            Deliver,
            Reverse,
            Deliver,
            Win,
            Deliver,
            GiveUp,
        ],
        // Staff refund again after they paid a failed refund, and that
        // refund fails too.
        &[
            Refund,
            RefundFails,
            Deliver,
            RefundSettled,
            Refund,
            Deliver,
            RefundFails,
        ],
        // Staff close a refused refund before a late win holds the money.
        &[
            Deliver,
            Transfer,
            Deliver,
            Dispute(1000),
            AskRefund,
            CloseCase,
            Lose,
            Deliver,
            Reverse,
            Deliver,
            Win,
        ],
        // Each of several recipients bears a part of a loss.
        &[
            Deliver,
            Transfer,
            Transfer,
            Transfer,
            Transfer,
            Dispute(400),
            Lose,
            Deliver,
            Reverse,
            Deliver,
        ],
        // One of them does not give their part back.
        &[
            Deliver,
            Transfer,
            Transfer,
            Deliver,
            PayOut,
            Dispute(1000),
            Lose,
            Deliver,
            Reverse,
            Deliver,
        ],
    ]
};

const OPS: [Op; 22] = [
    Op::AskRefund,
    Op::CloseCase,
    Op::Suspend,
    Op::Recall,
    Op::GiveUp,
    Op::Transfer,
    Op::TransferUnmarked,
    Op::Reverse,
    Op::PayOut,
    Op::PayOutReturns,
    Op::Refund,
    Op::RefundWaits,
    Op::RefundTaken,
    Op::RefundFails,
    Op::RefundSettled,
    Op::Inquiry,
    Op::InquiryCloses,
    Op::Dispute(1000),
    Op::Dispute(1200),
    Op::Dispute(400),
    Op::Lose,
    Op::Win,
];

/// A generator of repeatable choices.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        // The step of Knuth's MMIX generator; its high bits vary best.
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005);
        self.0 = self.0.wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap() % n
    }
}

/// The hub's database and the provider, with the platform's balance.
struct Site {
    pool: PgPool,
    provider: Arc<InMemoryProvider>,
    /// The first is the payee's, or the owner's for the fund of a project. The
    /// others are those of its members.
    accounts: Vec<ConnectedAccountId>,
    team: Arc<Team>,
    now: i64,
    /// Until when the balance transactions were applied.
    synced: i64,
    keys: u32,
}

impl Site {
    async fn start(pool: PgPool) -> Self {
        let mut modules = ModuleRegistry::new();
        modules.register(Payments::new()).unwrap();
        modules.migrate(&pool).await.unwrap();
        let provider = Arc::new(InMemoryProvider::new(b"secret"));
        let mut accounts = Vec::new();
        for key in ["a", "b", "c", "d"] {
            let account = provider.create_connected_account("DE", "", key);
            let account = account.await.unwrap();
            let enabled = AccountStatus::Enabled;
            provider.set_account_status(&account, enabled).unwrap();
            accounts.push(account);
        }
        let mut site = Self {
            pool,
            provider,
            accounts,
            team: Arc::default(),
            now: START,
            synced: START,
            keys: 0,
        };
        site.tick();
        site.top_up();
        site
    }

    fn service(&self) -> PaymentService {
        PaymentService {
            provider: self.provider.clone(),
            rates: Arc::new(RATE),
            projects: self.team.clone(),
            onboarding_page: String::new(),
            support_page: String::new(),
            giver_cap: 0,
            recipient_cap: 0,
            platform_reserve: 0,
            payout_from: 2500,
        }
    }

    fn tick(&mut self) {
        self.now += 1;
        self.provider.set_time(self.now);
    }

    fn time(&self) -> UnixTime {
        UnixTime::from_secs(self.now.unsigned_abs())
    }

    fn key(&mut self) -> String {
        self.keys += 1;
        format!("key-{}", self.keys)
    }

    fn move_balance(&self, kind: BalanceTransactionKind, amount: i64) {
        self.provider.move_balance(kind, amount, Currency::Eur);
    }

    fn top_up(&self) {
        self.move_balance(BalanceTransactionKind::TopUp, 100_000);
    }

    async fn balance(&self, owner: &BalanceOwner) -> i64 {
        let balance = self.provider.read_available_balance(owner, Currency::Eur);
        balance.await.unwrap()
    }

    async fn apply(&self, event: Option<&WebhookEventId>, seen: &Seen) -> Outcome {
        let applied = apply(&self.pool, &self.service(), event, seen, self.time()).await;
        applied.unwrap_or_else(|error| panic!("{seen:?}: {error}"))
    }

    /// Credits less debits of an account, of one payment or of all.
    async fn sum(&self, account: &str, payment: Option<Uuid>) -> i64 {
        sqlx::query_scalar(
            "SELECT coalesce(sum(CASE WHEN credit_account LIKE $1 THEN amount ELSE 0 END \
                 - CASE WHEN debit_account LIKE $1 THEN amount ELSE 0 END), 0)::bigint \
             FROM payments.entries WHERE $2::uuid IS NULL OR payment_id = $2",
        )
        .bind(account)
        .bind(payment)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }

    /// A payout of the platform fails, and the hub sees that first. The
    /// provider also gives something back.
    async fn platform_payout_fails(&mut self) {
        self.move_balance(BalanceTransactionKind::NegativeBalance, 1);
        self.move_balance(BalanceTransactionKind::Fee, 1);
        let (platform, key, amount) = (BalanceOwner::Platform, self.key(), eur(500));
        let payout = self.provider.create_payout(&platform, &amount, &key);
        let left = payout.await.unwrap();
        let failed = PayoutStatus::Failed;
        self.provider.move_payout(&left.id, failed).unwrap();
        let back = self.provider.read_payout(&platform, &left.id);
        let back = back.await.unwrap();
        for payout in [&back, &left, &back] {
            let applied = apply_platform_payout(&self.pool, None, payout, self.time());
            applied.await.unwrap();
        }
    }

    /// The first rule, once the hub has seen everything.
    async fn check_balance(&mut self, story: &str) {
        // An overlap, as the reconciliation will have.
        let moved = self.provider.list_balance_transactions(self.synced - 5);
        for moved in moved.await.unwrap() {
            let applied = apply_balance_transaction(&self.pool, &moved, self.time());
            applied.await.unwrap();
        }
        self.synced = self.now;
        let held = -self.sum("provider_balance", None).await;
        let real = self.balance(&BalanceOwner::Platform).await;
        assert_eq!(held, real, "the provider's balance after {story}");
    }
}

/// One payment of 10.00 euros and everything that happened to it.
struct Story<'a> {
    site: &'a mut Site,
    dice: Dice,
    id: Uuid,
    to: To,
    /// The members of a project, the share of each that counts, and the sum of
    /// all that were declared.
    payees: Vec<Uuid>,
    shares: [i64; 3],
    of: i64,
    /// Whether nobody owns the project, so its money goes back.
    orphan: bool,
    charge: ChargeId,
    /// What the provider answered and the hub has not applied yet, each with
    /// the event that told of it.
    unseen: Vec<(WebhookEventId, Seen)>,
    /// What it hears of when the story ends.
    later: Vec<(WebhookEventId, Seen)>,
    /// What the hub has applied.
    seen: Vec<Seen>,
    /// What the hub first wanted staff to see.
    staff: Option<&'static str>,
    refunds: Vec<RefundId>,
    disputes: Vec<DisputeId>,
    /// Whether a dispute is over a part of the charge.
    in_part: bool,
    payout: Option<PayoutId>,
    settled: i64,
    log: Vec<Op>,
}

impl<'a> Story<'a> {
    /// A paid payment, whose charge the hub has not seen.
    async fn begin(site: &'a mut Site, seed: u64, to: To) -> Self {
        Self::with_fee(site, seed, to, FEE).await
    }

    async fn with_fee(site: &'a mut Site, seed: u64, to: To, fee: u64) -> Self {
        let id = Uuid::now_v7();
        let recipient = match to {
            To::Person => Recipient::Account(AccountId::from_bytes([1; 16])),
            To::Project => Recipient::Project(*id.as_bytes()),
            To::Platform => Recipient::Platform,
        };
        let mut conn = site.pool.acquire().await.unwrap();
        let opened = open_payment(&mut conn, id, recipient, eur(1000), site.time());
        assert!(opened.await.unwrap());
        drop(conn);
        let params = CreateCheckout {
            amount: eur(1000),
            transfer_group: id.to_string(),
            expires_at: site.now + 3600,
            success_url: String::new(),
            cancel_url: String::new(),
            monthly: false,
        };
        let checkout = site.provider.create_checkout(&params).await.unwrap();
        let charge = site.provider.complete_checkout(&checkout.id).unwrap();
        let mut story = Self {
            site,
            dice: Dice(seed),
            id,
            to,
            payees: Vec::new(),
            shares: [0; 3],
            of: 1,
            orphan: false,
            charge,
            unseen: Vec::new(),
            later: Vec::new(),
            seen: Vec::new(),
            staff: None,
            refunds: Vec::new(),
            disputes: Vec::new(),
            in_part: false,
            payout: None,
            settled: 0,
            log: Vec::new(),
        };
        if to == To::Project {
            story.divide().await;
        }
        story.read_charge().await;
        let settled = story.site.provider.settle_charge(&story.charge, eur(fee));
        settled.unwrap();
        story.read_charge().await;
        story
    }

    /// A random split of a project whose members come and go. Now and then
    /// nobody owns it any more.
    async fn divide(&mut self) {
        let (mut team, mut declared) = (Vec::new(), serde_json::Map::new());
        let fund = self.dice.below(3) * 20;
        self.of = i64::try_from(fund).unwrap();
        for n in 1..=3u8 {
            let share = i64::try_from(1 + self.dice.below(50)).unwrap();
            let [stays, accepts, stayed] = [8, 4, 8].map(|n| self.dice.below(n) > 0);
            // Who came back after they accepted has to accept again.
            let since = if stayed { 0 } else { START };
            team.extend(stays.then_some(member(n, since)));
            let payee = "INSERT INTO payments.payees (account) VALUES ($1) ON CONFLICT (account) \
                         DO UPDATE SET account = EXCLUDED.account RETURNING payee";
            let payee = sqlx::query_scalar(payee).bind(vec![n; 16]);
            let payee: Uuid = payee.fetch_one(&self.site.pool).await.unwrap();
            let entry = json!({"share": share, "accepted_at": accepts.then_some(1)});
            declared.insert(payee.to_string(), entry);
            self.of += share;
            self.payees.push(payee);
            let counts = stays && accepts && stayed;
            self.shares[usize::from(n) - 1] = i64::from(counts) * share;
        }
        self.orphan = !team.iter().any(|member| member.owner);
        self.site.team.set(*self.id.as_bytes(), team);
        // The second one comes after the money, and gives all to the fund.
        for (since, shares) in [(0, json!(declared)), (self.site.now + 1, json!({}))] {
            let add = "INSERT INTO payments.splits (project, version, since, fund, shares) \
                       VALUES ($1, ($2 > 0)::int, $2::bigint, $3, $4)";
            let add = sqlx::query(add).bind(self.id).bind(since);
            let add = add.bind(i64::try_from(fund).unwrap()).bind(shares);
            add.execute(&self.site.pool).await.unwrap();
        }
    }

    /// What each connected account is to have of `rest`: each member their
    /// part, rounded down, and the first account what is left.
    fn division(&self, rest: i64) -> [i64; 4] {
        let [a, b, c] = self.shares.map(|share| rest * share / self.of);
        [rest - a - b - c, a, b, c]
    }

    /// The connected account of whom a transfer or an intent pays.
    fn account(&self, payee: Option<Uuid>) -> usize {
        let at = self.payees.iter().position(|p| Some(*p) == payee);
        at.map_or(0, |at| at + 1)
    }

    async fn read_charge(&mut self) {
        let charge = self.site.provider.read_charge(&self.charge).await.unwrap();
        self.tell(Seen::Charge(charge));
    }

    async fn transfers(&self) -> Vec<Transfer> {
        let group = self.id.to_string();
        self.site.provider.list_transfers(&group).await.unwrap()
    }

    async fn last_refund(&self) -> Option<ws_core::Refund> {
        let id = self.refunds.last()?;
        Some(self.site.provider.read_refund(id).await.unwrap())
    }

    async fn dispute_status(&self) -> Option<DisputeStatus> {
        let id = self.disputes.last()?;
        Some(self.site.provider.read_dispute(id).await.unwrap().status)
    }

    fn tell(&mut self, seen: Seen) {
        let event = WebhookEventId::new(self.site.key());
        self.unseen.push((event, seen));
    }

    /// Applies what the hub has not seen, in any order and some of it twice.
    /// An event that waits for the charge comes again and counts then.
    async fn deliver(&mut self) {
        while !self.unseen.is_empty() {
            let at = self.dice.below(self.unseen.len());
            let (event, seen) = self.unseen.swap_remove(at);
            match self.site.apply(Some(&event), &seen).await {
                Outcome::Waits => self.unseen.push((event, seen)),
                Outcome::Repeated => panic!("{seen:?} never counted after {:?}", self.log),
                Outcome::Applied { staff } => {
                    self.staff = self.staff.or(staff);
                    let again = self.site.apply(Some(&event), &seen).await;
                    assert_eq!(again, Outcome::Repeated);
                    self.seen.push(seen);
                }
            }
        }
        let story = format!("{:?}", self.log);
        if self.later.is_empty() {
            self.site.check_balance(&story).await;
        }
        // While a claim is open no transfer leaves, and while a dispute or a
        // refund has the money nobody owes it to the supporter as well.
        let refund = self.last_refund().await.map(|refund| refund.status);
        let waits = refund == Some(RefundStatus::Pending);
        let dispute = self.dispute_status().await;
        if waits || matches!(dispute, Some(DisputeStatus::Inquiry | DisputeStatus::Open)) {
            assert_eq!(self.intent("scheduled").await, None, "{story}");
        }
        if refund == Some(RefundStatus::Succeeded)
            || matches!(dispute, Some(DisputeStatus::Open | DisputeStatus::Lost))
        {
            let owed = self.site.sum("refunds_owed", Some(self.id)).await;
            assert!(owed <= 0, "{owed} owed after {story}");
        }
    }

    /// Applies what the hub has not seen, and compares no balance: the hub
    /// lacks the object that a case left to staff.
    async fn catch_up(&mut self) {
        while let Some((event, seen)) = self.unseen.pop() {
            self.site.apply(Some(&event), &seen).await;
        }
    }

    /// Everything the hub stores about the payment, but for the entry times.
    async fn stored(&self) -> String {
        sqlx::query_scalar(
            "SELECT concat( \
                 (SELECT jsonb_agg(e ORDER BY e.id) FROM payments.entries e WHERE payment_id = $1), \
                 (SELECT jsonb_agg(c ORDER BY c.id) FROM payments.claims c WHERE payment_id = $1), \
                 (SELECT jsonb_agg(i ORDER BY i.id) FROM payments.transfer_intents i \
                      WHERE payment_id = $1))",
        )
        .bind(self.id)
        .fetch_one(&self.site.pool)
        .await
        .unwrap()
    }

    /// Reads that are older than the newest the hub applied change nothing.
    async fn replay(&mut self) {
        let before = self.stored().await;
        for _ in 0..3 {
            let old = &self.seen[self.dice.below(self.seen.len())];
            // A refusal is the answer to a call, not a state of an object.
            if !matches!(old, Seen::ReversalRefused(_)) {
                self.site.apply(None, old).await;
                assert_eq!(self.stored().await, before, "{old:?} after {:?}", self.log);
            }
        }
    }

    /// The intent in `state`: its id, its amount and when it is due.
    async fn intent(&self, state: &str) -> Option<(Uuid, i64, i64)> {
        let query = "SELECT id, amount, due_at FROM payments.transfer_intents \
                     WHERE payment_id = $1 AND state = $2";
        let intent = sqlx::query_as(query).bind(self.id).bind(state);
        intent.fetch_optional(&self.site.pool).await.unwrap()
    }

    async fn run(&mut self, op: Op) {
        self.site.tick();
        self.log.push(op);
        match op {
            Op::Transfer => self.transfer(true).await,
            Op::TransferUnmarked => self.transfer(false).await,
            Op::Reverse => self.reverse().await,
            Op::PayOut => {
                let made = self.transfers().await;
                let to = match made.len() {
                    0 => self.site.accounts[0].clone(),
                    n => made[self.dice.below(n)].destination.clone(),
                };
                let connected = BalanceOwner::Connected(to);
                let held = self.site.balance(&connected).await;
                if held > 0 {
                    let key = self.site.key();
                    let amount = eur(held.unsigned_abs());
                    let payout = self.site.provider.create_payout(&connected, &amount, &key);
                    self.payout = Some(payout.await.unwrap().id);
                }
            }
            Op::PayOutReturns => {
                if let Some(id) = self.payout.take() {
                    let failed = PayoutStatus::Failed;
                    self.site.provider.move_payout(&id, failed).unwrap();
                }
            }
            Op::Refund => drop(self.refund().await),
            Op::RefundWaits => {
                let held = self.site.balance(&BalanceOwner::Platform).await;
                let kinds = [
                    BalanceTransactionKind::Fee,
                    BalanceTransactionKind::NegativeBalance,
                ];
                let kind = kinds[self.dice.below(2)].clone();
                self.site.move_balance(kind, -held);
                if !self.refund().await {
                    self.site.top_up();
                }
            }
            Op::RefundTaken => self.move_refund(RefundStatus::Succeeded).await,
            Op::RefundFails => self.move_refund(RefundStatus::Failed).await,
            Op::RefundSettled => {
                let before = self.site.sum("refunds_owed", Some(self.id)).await;
                common::act(&self.site.pool, self.id, "settle_refund").await;
                let after = self.site.sum("refunds_owed", Some(self.id)).await;
                self.settled += before - after;
            }
            Op::Inquiry | Op::Dispute(_) => self.dispute(op).await,
            Op::InquiryCloses => self.end_dispute(DisputeStatus::InquiryClosed).await,
            Op::Lose => self.end_dispute(DisputeStatus::Lost).await,
            Op::Win => self.end_dispute(DisputeStatus::Won).await,
            Op::DisputeUnknown => {
                self.dispute(Op::Dispute(1000)).await;
                self.end_dispute(DisputeStatus::Unknown("prevented".into()))
                    .await;
            }
            Op::GiveUp => self.give_up().await,
            Op::AskRefund => {
                self.act("refund").await;
                self.ask_for_refunds().await;
            }
            // The worker asks for a reversal each day before the hub gives
            // up, which no story does.
            Op::CloseCase if self.reasons().await.contains(&"reversal_refused".into()) => {}
            Op::CloseCase => self.act("close_case").await,
            Op::Suspend => {
                let action = ["suspend_transfers", "resume_transfers"][self.dice.below(2)];
                self.act(action).await;
            }
            Op::Recall => {
                // The payout step marks what one payee got, and any later read of
                // the payment applies the rules.
                let recall = "UPDATE payments.transfer_intents SET recalled = true WHERE id = ( \
                                  SELECT id FROM payments.transfer_intents WHERE payment_id = $1 \
                                      AND transfer_id IS NOT NULL ORDER BY id OFFSET $2 LIMIT 1)";
                let nth = i64::try_from(self.dice.below(3)).unwrap();
                let recall = sqlx::query(recall).bind(self.id).bind(nth);
                recall.execute(&self.site.pool).await.unwrap();
                if let Some(seen) = self.seen.last() {
                    self.site.apply(None, seen).await;
                }
            }
            Op::HearLater => self.later.append(&mut self.unseen),
            Op::Deliver => self.deliver().await,
        }
    }

    async fn act(&self, action: &str) {
        common::act(&self.site.pool, self.id, action).await;
    }

    /// Why the payment is on the list of staff.
    async fn reasons(&self) -> Vec<String> {
        let mut conn = self.site.pool.acquire().await.unwrap();
        let told = needs_staff(&mut conn, Some(self.id), self.site.time()).await;
        told.unwrap().into_iter().map(|(_, why)| why).collect()
    }

    /// The worker finds no account to send to, as if the payee were disabled
    /// or staff held back their transfers. Staff let the money go to them
    /// when the provider refuses the refund.
    async fn give_up(&mut self) {
        let has = "SELECT coalesce(sum(CASE kind WHEN 'transfer' THEN e.amount \
                       WHEN 'transfer_reversal' THEN -e.amount END), 0)::bigint \
                   FROM payments.entries e JOIN payments.payments p ON p.id = payment_id \
                   WHERE p.id = $1 AND NOT give_back";
        let has = sqlx::query_scalar(has).bind(self.id);
        let has: i64 = has.fetch_one(&self.site.pool).await.unwrap();
        self.site.now += 61 * 24 * 60 * 60;
        self.site.tick();
        let (service, now) = (self.site.service(), self.site.time());
        while transfer_step(&self.site.pool, &service, now).await.unwrap() {}
        // The part of a member who could not receive it is the fund's.
        let shares = "SELECT split->'accepted' FROM payments.payments WHERE id = $1";
        let shares = sqlx::query_scalar(shares).bind(self.id);
        let shares: Option<Value> = shares.fetch_one(&self.site.pool).await.unwrap();
        if let Some(shares) = shares {
            for (share, payee) in self.shares.iter_mut().zip(&self.payees) {
                *share = shares[payee.to_string()].as_i64().unwrap_or(0);
            }
        }
        let refunded = self.ask_for_refunds().await;
        assert!(
            !refunded || has == 0,
            "taken from the payee: {:?}",
            self.log
        );
        self.act("send_transfer").await;
    }

    /// The worker makes the refunds that are due. Answers whether it made one.
    async fn ask_for_refunds(&mut self) -> bool {
        let (service, now) = (self.site.service(), self.site.time());
        while refund_step(&self.site.pool, &service, now).await.unwrap() {}
        let before = self.refunds.len();
        for refund in self.site.provider.list_refunds(0).await.unwrap() {
            if refund.charge_id == self.charge && !self.refunds.contains(&refund.id) {
                self.refunds.push(refund.id.clone());
                self.tell(Seen::Refund(refund));
            }
        }
        self.refunds.len() > before
    }

    async fn transfer(&mut self, marked: bool) {
        let suspended = "SELECT coalesce(bool_or(suspended), false) FROM payments.payees";
        let suspended = sqlx::query_scalar(suspended).fetch_one(&self.site.pool);
        if suspended.await.unwrap() {
            return;
        }
        let intents = "SELECT id, amount, CASE WHEN NOT fund THEN payee END \
                       FROM payments.transfer_intents \
                       WHERE payment_id = $1 AND state = 'scheduled' AND amount <= $2 ORDER BY id";
        // The worker looks for a transfer before it makes one, and for what
        // the charge has left.
        let made = self.transfers().await;
        let left = 1000 - self.lost().await - made.iter().map(kept).sum::<i64>();
        let intents = sqlx::query_as(intents).bind(self.id).bind(left);
        let mut intents: Vec<(Uuid, i64, Option<Uuid>)> =
            intents.fetch_all(&self.site.pool).await.unwrap();
        let is_made = |id: &Uuid| made.iter().any(|t| t.metadata[0].1 == id.to_string());
        intents.retain(|(id, ..)| !is_made(id));
        let (intent, amount, payee) = match intents[..] {
            [] => return,
            [only] => only,
            _ => intents[self.dice.below(intents.len())],
        };
        let params = CreateTransfer {
            amount: eur(amount.unsigned_abs()),
            destination: self.site.accounts[self.account(payee)].clone(),
            source_transaction: self.charge.clone(),
            transfer_group: self.id.to_string(),
            idempotency_key: self.site.key(),
            metadata: vec![(INTENT_METADATA.into(), intent.to_string())],
        };
        match self.site.provider.create_transfer(&params).await {
            Ok(transfer) => {
                if marked {
                    let query = "UPDATE payments.transfer_intents SET state = 'sent' WHERE id = $1";
                    let sent = sqlx::query(query).bind(intent);
                    sent.execute(&self.site.pool).await.unwrap();
                }
                self.tell(Seen::Transfer(transfer));
            }
            Err(error) => {
                let log = &self.log;
                assert!(!self.unseen.is_empty(), "scheduled, but {error}: {log:?}");
            }
        }
    }

    async fn reverse(&mut self) {
        let query = "SELECT transfer_id FROM payments.transfer_intents \
                     WHERE payment_id = $1 AND reverse_from IS NOT NULL";
        let due = sqlx::query_scalar(query).bind(self.id);
        let due: Vec<String> = due.fetch_all(&self.site.pool).await.unwrap();
        for transfer in self.transfers().await {
            if due.iter().any(|id| id == transfer.id.as_str()) {
                // A dispute below the charge takes its part, any other all.
                let has = kept(&transfer);
                let to = self
                    .site
                    .accounts
                    .iter()
                    .position(|a| *a == transfer.destination);
                let part = match self.lost().await {
                    part @ 1..1000 if self.to == To::Project => {
                        has - self.division((845 - part).max(0))[to.unwrap()]
                    }
                    part @ 1..1000 => part.min(has),
                    _ => has,
                };
                let (id, key) = (&transfer.id, self.site.key());
                let part = eur(part.unsigned_abs());
                let reversal = self.site.provider.reverse_transfer(id, part, &key);
                let refused = reversal.await.is_err();
                let mut transfers = self.transfers().await.into_iter();
                let transfer = transfers.find(|t| t.id == transfer.id).unwrap();
                self.tell(if refused {
                    Seen::ReversalRefused(transfer)
                } else {
                    Seen::Transfer(transfer)
                });
            }
        }
    }

    /// Refunds the charge. Answers whether the provider took it.
    async fn refund(&mut self) -> bool {
        let key = self.site.key();
        let refund = self.site.provider.create_refund(&self.charge, &key).await;
        let Ok(refund) = refund else {
            return false;
        };
        self.refunds.push(refund.id.clone());
        self.tell(Seen::Refund(refund));
        true
    }

    async fn move_refund(&mut self, status: RefundStatus) {
        let Some(refund) = self.last_refund().await else {
            return;
        };
        // Two disputes beside a failed refund are for staff.
        let waits = refund.status == RefundStatus::Pending;
        if status == RefundStatus::Failed && !waits && self.disputes.len() > 1 {
            return;
        }
        if waits {
            self.site.top_up();
        }
        if self.site.provider.move_refund(&refund.id, status).is_ok() {
            let refund = self.last_refund().await.unwrap();
            self.tell(Seen::Refund(refund));
        }
    }

    /// Whether `op` leads to what the hub leaves to staff: a dispute below
    /// the charge beside a refund or another dispute.
    fn is_for_staff(&self, op: Op) -> bool {
        if let Op::Refund | Op::RefundWaits | Op::AskRefund | Op::GiveUp = op {
            // The hub may hear of the refund before the end of the dispute.
            return self.in_part && !self.unseen.is_empty();
        }
        let Op::Dispute(amount) = op else {
            return self.in_part && op == Op::Inquiry;
        };
        let alone = self.refunds.is_empty() && self.disputes.is_empty();
        self.in_part || amount < 1000 && !alone
    }

    async fn dispute(&mut self, op: Op) {
        use DisputeStatus::{Inquiry, InquiryClosed, Lost, Open, Unknown, Won};
        if self.orphan && op == Op::Dispute(400) {
            // Lost, it leaves a rest that has nobody and that the provider
            // does not refund: it stays with staff.
            return;
        }
        let provider = &self.site.provider;
        let status = self.dispute_status().await;
        let id = match (status, op) {
            (Some(Open | Lost | Unknown(_)), _) | (Some(Inquiry), Op::Inquiry) => return,
            (Some(Inquiry), _) => {
                let id = self.disputes.last().unwrap().clone();
                provider.escalate_inquiry(&id, DISPUTE_FEE).unwrap();
                id
            }
            // Two disputes beside a failed refund are for staff.
            (Some(InquiryClosed | Won), _) if !self.refunds.is_empty() => return,
            (Some(InquiryClosed | Won) | None, Op::Dispute(amount)) => {
                let dispute = provider.open_dispute(&self.charge, amount, DISPUTE_FEE);
                dispute.unwrap()
            }
            (Some(InquiryClosed | Won) | None, _) => {
                provider.open_inquiry(&self.charge, 1000).unwrap()
            }
        };
        let read = provider.read_dispute(&id).await.unwrap();
        self.in_part |= read.amount.amount() < 1000;
        if self.disputes.last() != Some(&id) {
            self.disputes.push(id);
        }
        self.tell(Seen::Dispute(read));
    }

    async fn end_dispute(&mut self, end: DisputeStatus) {
        if let Some(id) = self.disputes.last()
            && self.site.provider.end_dispute(id, end).is_ok()
        {
            let read = self.site.provider.read_dispute(id).await.unwrap();
            self.tell(Seen::Dispute(read));
        }
    }

    /// Lets everything that is open come to an end.
    async fn finish(&mut self) {
        self.unseen.append(&mut self.later);
        self.run(Op::Deliver).await;
        let end = [Op::Win, Op::Lose][self.dice.below(2)];
        for op in [Op::InquiryCloses, end, Op::RefundTaken] {
            self.run(op).await;
            self.run(Op::Deliver).await;
        }
        let refund = self.last_refund().await;
        if refund.is_some_and(|refund| refund.balance_transaction_id.is_none()) {
            // It failed before it took money: staff refund again.
            self.run(Op::Refund).await;
            self.run(Op::Deliver).await;
        }
        // The provider takes a refund it refused a day later. Staff decide
        // only about what they are told of.
        self.site.now += 2 * 24 * 60 * 60;
        self.site.tick();
        self.ask_for_refunds().await;
        self.run(Op::Deliver).await;
        self.act("resume_transfers").await;
        if !self.reasons().await.is_empty() {
            self.act("send_transfer").await;
            if self.orphan {
                self.run(Op::AskRefund).await;
                self.run(Op::Deliver).await;
            }
        }
        let returns = [Op::PayOutReturns, Op::Deliver][self.dice.below(2)];
        for op in [Op::RefundSettled, Op::Reverse, returns, Op::Reverse] {
            self.run(op).await;
            self.run(Op::Deliver).await;
        }
        self.send_the_rest().await;
    }

    /// The worker sends what is left. The owner of a project is its first
    /// member, so their account gets the fund and their share.
    async fn send_the_rest(&mut self) {
        let connect = "UPDATE payments.payees SET connected_account = $2 WHERE account = $1";
        let accounts = [0, 2, 3].map(|n: usize| self.site.accounts[n].clone());
        for (n, account) in (1..=3u8).zip(&accounts) {
            let connect = sqlx::query(connect).bind(vec![n; 16]);
            let connect = connect.bind(account.as_str()).execute(&self.site.pool);
            connect.await.unwrap();
        }
        self.site.now += SEVEN_DAYS;
        self.site.tick();
        let (service, now) = (self.site.service(), self.site.time());
        while transfer_step(&self.site.pool, &service, now).await.unwrap() {}
        let disconnect = "UPDATE payments.payees SET connected_account = NULL";
        let disconnect = sqlx::query(disconnect).execute(&self.site.pool);
        disconnect.await.unwrap();
    }

    /// The second rule, and that the losses are what the platform lost: what
    /// the payee kept of a charge given back, and what the supporter got
    /// back above the charge.
    async fn check_end(&self) {
        assert!(
            self.settled <= 1000,
            "staff paid twice after {:?}",
            self.log
        );
        let mut supporter = self.settled - 1000;
        for id in &self.refunds {
            let refund = self.site.provider.read_refund(id).await.unwrap();
            if refund.status == RefundStatus::Succeeded {
                supporter += 1000;
            }
        }
        supporter += self.lost().await;
        let mut has = [0; 4];
        for transfer in self.transfers().await {
            let mut accounts = self.site.accounts.iter();
            let to = accounts.position(|a| *a == transfer.destination);
            has[to.unwrap()] += kept(&transfer);
        }
        let payee: i64 = has.iter().sum();
        let paid = supporter < 0;
        // What a dispute below the charge took, and the payee has to bear.
        let part = if paid { supporter + 1000 } else { 0 };
        // Each cent has one owner: nobody is owed what another has. Only a part
        // for which the charge has too little left waits for who keeps more
        // than theirs.
        let owed = "SELECT account, sum(change)::bigint FROM payments.entries, LATERAL (VALUES \
                        (credit_account, amount), (debit_account, -amount)) AS side (account, change) \
                    WHERE payment_id = $1 AND account ~ '^(payable|fund|split):' \
                    GROUP BY account HAVING sum(change) <> 0";
        let owed = sqlx::query_as(owed).bind(self.id);
        let owed: Vec<(String, i64)> = owed.fetch_all(&self.site.pool).await.unwrap();
        let left = 1000 - part - payee;
        let waits = owed.iter().all(|(_, amount)| part > 0 && *amount > left);
        assert!(waits, "{owed:?} of {left} after {:?}", self.log);
        let waits: i64 = owed.iter().map(|(_, amount)| amount).sum();
        let of_payee = if self.to != To::Platform {
            845 - payee - waits
        } else {
            part
        };
        let expected = [
            ("refunds_owed", 0),
            (
                "commission_earned",
                i64::from(paid && self.to != To::Platform) * 100,
            ),
            (
                "support_platform",
                i64::from(paid && self.to == To::Platform) * (1000 - part),
            ),
            (
                "losses",
                if paid {
                    of_payee - part
                } else {
                    -supporter - payee
                },
            ),
        ];
        let log = &self.log;
        for (account, amount) in expected {
            let sum = self.site.sum(account, Some(self.id)).await;
            assert_eq!(sum, amount, "{account} after {log:?}");
        }
        if part == 0 && paid && self.to != To::Platform {
            // The first two are of the owner, see `send_the_rest`.
            let ([own, fund, ..], [a, b, ..]) = (has, self.division(845));
            assert_eq!(own + fund, a + b, "what the owner got after {log:?}");
            assert_eq!(has[2..], self.division(845)[2..], "after {log:?}");
        }
    }

    /// What lost disputes took.
    async fn lost(&self) -> i64 {
        let mut lost = 0;
        for id in &self.disputes {
            let dispute = self.site.provider.read_dispute(id).await.unwrap();
            if matches!(dispute.status, DisputeStatus::Lost) {
                lost += i64::try_from(dispute.amount.amount()).unwrap();
            }
        }
        lost
    }
}

/// What the payee has of a transfer.
fn kept(transfer: &Transfer) -> i64 {
    let back = transfer.reversals.iter().map(|r| r.amount.amount());
    i64::try_from(transfer.amount.amount() - back.sum::<u64>()).unwrap()
}

#[sqlx::test(migrations = false)]
async fn every_order_of_events_leads_to_a_ledger_that_agrees_with_the_provider(pool: PgPool) {
    let mut site = Site::start(pool).await;
    site.platform_payout_fails().await;
    for seed in 0..150 {
        let to = [
            To::Platform,
            To::Project,
            To::Person,
            To::Project,
            To::Person,
        ];
        let to = to[usize::try_from(seed % 5).unwrap()];
        let mut story = Story::begin(&mut site, seed, to).await;
        let told = STORIES.get(usize::try_from(seed % 23).unwrap());
        for op in told.copied().unwrap_or_default() {
            story.run(*op).await;
        }
        for _ in 0..if told.is_some() { 0 } else { 14 } {
            let op = OPS[story.dice.below(OPS.len())];
            if !story.is_for_staff(op) {
                story.run(op).await;
            }
            if story.dice.below(2) == 0 {
                story.run(Op::Deliver).await;
                story.replay().await;
            }
        }
        story.finish().await;
        story.replay().await;
        story.check_end().await;
    }
    // The walks only show something while they reach every entry.
    let kinds: i64 = sqlx::query_scalar("SELECT count(DISTINCT kind) FROM payments.entries")
        .fetch_one(&site.pool)
        .await
        .unwrap();
    assert_eq!(kinds, 23);
    let apart: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT concat_ws(' ', kind, debit_account, credit_account) AS moved \
         FROM payments.entries WHERE payment_id IS NULL ORDER BY moved",
    )
    .fetch_all(&site.pool)
    .await
    .unwrap();
    let expected = [
        "negative_balance losses provider_balance",
        // One the provider gives back, and further down a fee.
        "negative_balance provider_balance losses",
        "platform_payout platform_bank provider_balance",
        "platform_payout_failed provider_balance platform_bank",
        "provider_fee fees_platform provider_balance",
        "provider_fee provider_balance fees_platform",
        "top_up provider_balance platform_bank",
    ];
    assert_eq!(apart, expected);
}

/// The decision's example: the platform's balance after each story, and what
/// the platform bore of it as fees and as losses.
#[sqlx::test(migrations = false)]
async fn the_worked_example_adds_up(pool: PgPool) {
    use Op::{Deliver, Dispute, Lose, PayOut, Refund, Reverse, Transfer, Win};
    let mut site = Site::start(pool).await;
    let lost = [Dispute(1000), Deliver, Lose, Deliver, Reverse];
    let below = [Dispute(400), Deliver, Lose, Deliver, Reverse];
    let above = [Dispute(900), Deliver, Lose, Deliver, Reverse];
    let sent = [Dispute(400), Deliver, Lose, Deliver, Transfer];
    let stories: [(&[Op], &[Op], [i64; 3]); 12] = [
        (&[Transfer], &[], [100, 0, 0]),
        (&[Refund], &[], [-55, 55, 0]),
        (
            &[Transfer, Deliver, Refund, Deliver, Reverse],
            &[],
            [-55, 55, 0],
        ),
        (
            &[Transfer, Deliver, PayOut, Refund, Deliver, Reverse],
            &[],
            [-900, 55, 845],
        ),
        (
            &[Transfer, Deliver, Dispute(1000), Win],
            &[],
            [-1900, 2000, 0],
        ),
        (&[Transfer, Deliver], &lost, [-2055, 2055, 0]),
        (&[Transfer, Deliver, PayOut], &lost, [-2900, 2055, 845]),
        (&[], &lost, [-2055, 2055, 0]),
        // Below the charge: the payee bears it, up to what they got.
        (&[Transfer, Deliver], &below, [-1900, 2000, 0]),
        (&[], &sent, [-1900, 2000, 0]),
        (&[Transfer, Deliver, PayOut], &below, [-2300, 2000, 400]),
        (&[Transfer, Deliver], &above, [-1955, 2000, 55]),
    ];
    for (first, then, expected) in stories {
        let mut story = Story::begin(&mut site, 1, To::Person).await;
        story.run(Deliver).await;
        let (_, amount, due_at) = story.intent("scheduled").await.unwrap();
        assert_eq!((amount, due_at), (845, story.site.now + SEVEN_DAYS));
        for op in first.iter().chain(then).chain([&Deliver]) {
            story.run(*op).await;
        }
        let of = |account| story.site.sum(account, Some(story.id));
        let sums = [
            -of("provider_balance").await,
            -of("fees_platform").await,
            -of("losses").await,
        ];
        assert_eq!(sums, expected, "{:?}", story.log);
        assert_eq!(of("payable:%").await, 0, "{:?}", story.log);
    }
    let rates = "SELECT DISTINCT commission_rate FROM payments.entries WHERE kind = 'commission'";
    let rates: Vec<i16> = sqlx::query_scalar(rates)
        .fetch_all(&site.pool)
        .await
        .unwrap();
    assert_eq!(rates, [1000]);
}

#[sqlx::test(migrations = false)]
async fn what_only_staff_can_decide_holds_the_money(pool: PgPool) {
    let mut site = Site::start(pool).await;
    let stories: [&[Op]; 3] = [
        // The hub cannot say which of the two the payee bears.
        &[Op::Dispute(600), Op::Win, Op::Dispute(1000), Op::Lose],
        &[Op::RefundWaits, Op::RefundFails],
        &[Op::DisputeUnknown],
    ];
    for ops in stories {
        let mut story = Story::begin(&mut site, 1, To::Person).await;
        for op in ops.iter().chain([&Op::Deliver]) {
            story.run(*op).await;
        }
        assert!(story.staff.is_some(), "{ops:?}");
        assert!(story.intent("held").await.is_some(), "{ops:?}");
    }
}

#[sqlx::test(migrations = false)]
async fn a_payee_keeps_one_of_two_transfers(pool: PgPool) {
    let mut site = Site::start(pool).await;
    // The fee leaves 400, so the provider takes two transfers.
    let mut story = Story::with_fee(&mut site, 1, To::Person, 500).await;
    story.run(Op::Deliver).await;
    for op in STORIES[0].iter().chain([&Op::Transfer]) {
        story.run(*op).await;
    }
    story.unseen.append(&mut story.later);
    story.run(Op::Deliver).await;
    assert_eq!(story.transfers().await.len(), 2);
    story.run(Op::Reverse).await;
    story.run(Op::Deliver).await;
    let transfers = story.transfers().await;
    assert_eq!(transfers.iter().filter(|t| kept(t) > 0).count(), 1);
    for account in ["payable:%", "losses"] {
        assert_eq!(story.site.sum(account, Some(story.id)).await, 0);
    }
}

/// What the provider would only say of an object the hub did not ask for, or
/// one somebody changed by hand. The hub enters nothing of it.
#[sqlx::test(migrations = false)]
async fn an_object_that_does_not_fit_is_left_to_staff(pool: PgPool) {
    let mut site = Site::start(pool).await;
    let mut story = Story::begin(&mut site, 1, To::Person).await;
    let mut conn = story.site.pool.acquire().await.unwrap();
    for (amount, same) in [(1000, true), (999, false)] {
        let recipient = Recipient::Account(AccountId::from_bytes([1; 16]));
        let now = story.site.time();
        let opened = open_payment(&mut conn, story.id, recipient, eur(amount), now);
        assert_eq!(opened.await.unwrap(), same);
    }
    drop(conn);
    let (id, charge) = (story.charge.clone(), Seen::Charge);
    let good = story.site.provider.read_charge(&id).await.unwrap();
    let mut large = good.clone();
    large.amount = eur(1001);
    let mut costly = good.clone();
    costly.settled.as_mut().unwrap().fee = eur(1001);
    refused(&story, [charge(large), charge(costly)], None).await;
    story.run(Op::Deliver).await;
    let (mut second, mut unknown) = (good.clone(), good);
    second.id = ChargeId::new("another".into());
    unknown.transfer_group = Some(Uuid::now_v7().to_string());
    refused(&story, [charge(second), charge(unknown)], Some("scheduled")).await;

    story.run(Op::Transfer).await;
    let (_, Seen::Transfer(sent)) = story.unseen.pop().unwrap() else {
        panic!("a transfer");
    };
    let (mut unnamed, mut less) = (sent.clone(), sent.clone());
    unnamed.metadata.clear();
    less.amount = eur(844);
    let wrong = [Seen::Transfer(unnamed), Seen::Transfer(less)];
    refused(&story, wrong, Some("sent")).await;
    story.tell(Seen::Transfer(sent.clone()));
    story.run(Op::Deliver).await;
    let part = |transfer_id, amount| {
        let mut sent = sent.clone();
        let id = TransferReversalId::new("part".into());
        sent.reversals = vec![TransferReversal {
            id,
            transfer_id,
            amount,
        }];
        Seen::Transfer(sent)
    };
    let other = TransferId::new("another".into());
    let wrong = [part(sent.id.clone(), eur(400)), part(other, eur(845))];
    refused(&story, wrong, Some("confirmed")).await;

    // A refund and a dispute may have the money, so no transfer leaves.
    for case in 0..5 {
        let mut story = Story::begin(&mut site, 1, To::Person).await;
        story.catch_up().await;
        let wrong = if case == 0 {
            assert!(story.refund().await);
            let Some((_, Seen::Refund(mut refund))) = story.unseen.pop() else {
                panic!("a refund");
            };
            refund.amount = eur(500);
            Seen::Refund(refund)
        } else {
            story.run(Op::Dispute(1000)).await;
            // The hub never saw the money leave in case 3.
            if case == 4 {
                story.catch_up().await;
            }
            if case > 2 {
                story.run(Op::Win).await;
            }
            let Some((_, Seen::Dispute(mut dispute))) = story.unseen.pop() else {
                panic!("a dispute");
            };
            let moved = &mut dispute.balance_transactions;
            match case {
                1 => dispute.amount = Money::new(1000, Currency::Usd),
                2 => moved[0].currency = Currency::Usd,
                3 => moved.clear(),
                _ => (moved[0].amount, moved[1].amount) = (-600, 600),
            }
            Seen::Dispute(dispute)
        };
        refused(&story, [wrong], Some("held")).await;
    }
}

/// Applies each of `wrong` and asserts that staff are told, that no entry
/// follows and that the payment's intent is then in `state`.
async fn refused<const N: usize>(story: &Story<'_>, wrong: [Seen; N], state: Option<&str>) {
    let count = "SELECT count(*) FROM payments.entries";
    for seen in wrong {
        let entries = || sqlx::query_scalar::<_, i64>(count).fetch_one(&story.site.pool);
        let before = entries().await.unwrap();
        let outcome = story.site.apply(None, &seen).await;
        let told = matches!(outcome, Outcome::Applied { staff: Some(_), .. });
        assert!(told, "{outcome:?} for {seen:?}");
        assert_eq!(entries().await.unwrap(), before, "{seen:?}");
        for possible in ["scheduled", "held", "sent", "confirmed"] {
            let found = story.intent(possible).await.is_some();
            assert_eq!(found, state == Some(possible), "{possible} after {seen:?}");
        }
    }
}

#[sqlx::test(migrations = false)]
async fn calls_at_once_for_one_payment_run_one_after_the_other(pool: PgPool) {
    let mut site = Site::start(pool).await;
    for round in 0..10 {
        let mut story = Story::begin(&mut site, round, To::Person).await;
        let (event, charge) = story.unseen.pop().unwrap();
        let site = &story.site;
        let apply = || site.apply(Some(&event), &charge);
        let twice = tokio::join!(apply(), apply());
        assert!(twice.0 == Outcome::Repeated || twice.1 == Outcome::Repeated);
        assert_ne!(twice.0, twice.1);

        // Of a dispute and a refund at once, the payee bears one.
        story.run(Op::RefundWaits).await;
        story.run(Op::Dispute(1000)).await;
        story.run(Op::RefundTaken).await;
        let [(_, dispute), (_, refund)] = &story.unseen[story.unseen.len() - 2..] else {
            panic!("two reads");
        };
        let site = &story.site;
        tokio::join!(site.apply(None, dispute), site.apply(None, refund));
        story.run(Op::Lose).await;
        story.run(Op::Deliver).await;
        assert_eq!(story.site.sum("payable:%", Some(story.id)).await, 0);
    }
}

#[sqlx::test(migrations = false)]
async fn the_database_refuses_to_change_or_remove_an_entry(pool: PgPool) {
    let mut site = Site::start(pool).await;
    Story::begin(&mut site, 1, To::Person)
        .await
        .run(Op::Deliver)
        .await;
    for statement in [
        "UPDATE payments.entries SET amount = amount + 1",
        "DELETE FROM payments.entries",
        "TRUNCATE payments.entries CASCADE",
    ] {
        let changed = sqlx::query(statement).execute(&site.pool).await;
        let error = changed.expect_err(statement).to_string();
        assert!(error.contains("append only"), "{statement}: {error}");
    }
}
