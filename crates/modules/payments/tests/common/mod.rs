//! A hub's database with a payment provider, and paid payments in it.

#![allow(dead_code, reason = "each test target uses part of these helpers")]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use tower::ServiceExt;
use uuid::Uuid;
use ws_core::payment_double::InMemoryProvider;
use ws_core::{
    AccountHolder, AccountStatus, AppState, BalanceTransactionKind, BasisPoints, ChargeId,
    CheckoutId, ConnectedAccountId, CreateCheckout, Currency, FixedRate, FundRecord,
    GoalWordRecords, GoalWords, GoalWordsRefused, LookupFuture, Module, ModuleRegistry, Money,
    PaymentProvider, Permission, Problem, ProjectMember, ProjectMembers, StaffAction, StaffCaller,
    StaffId, StaffLog, StaffLogEntry, StaffLogFuture, StaffRequestVerifier, StaffVerifyFuture,
    Transfer, UnverifiedRequest, hex,
};
use ws_payments::{
    GoalWordSources, PaymentService, Payments, Recipient, Seen, SupportKind, apply, open_payment,
    part_step, refund_step, transfer_step,
};
use ws_protocol::{AccountId, KeyId, UnixTime};

pub const START: u64 = 1_800_000_000;
pub const PAYEE: AccountId = AccountId::from_bytes([1; 16]);

pub const fn eur(amount: u64) -> Money {
    Money::new(amount, Currency::Eur)
}

/// Who belongs to each project. Each says what its fund is for.
#[derive(Default)]
pub struct Team(Mutex<BTreeMap<[u8; 16], Vec<ProjectMember>>>);

impl Team {
    pub fn set(&self, project: [u8; 16], members: Vec<ProjectMember>) {
        self.0.lock().unwrap().insert(project, members);
    }
}

impl ProjectMembers for Team {
    fn members<'a>(
        &'a self,
        _: &'a mut PgConnection,
        project: &'a [u8; 16],
    ) -> LookupFuture<'a, Vec<ProjectMember>> {
        let members = self.0.lock().unwrap().get(project).cloned();
        Box::pin(async { Ok(members.unwrap_or_default()) })
    }

    fn is_open<'a>(&'a self, _: &'a mut PgConnection, _: &'a [u8; 16]) -> LookupFuture<'a, bool> {
        Box::pin(async { Ok(true) })
    }

    fn fund<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [u8; 16],
    ) -> LookupFuture<'a, FundRecord> {
        let purpose = "Paint and brushes.".to_owned();
        let entries = Vec::new();
        Box::pin(async { Ok(FundRecord { purpose, entries }) })
    }

    fn has_fund_purpose<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [u8; 16],
    ) -> LookupFuture<'a, bool> {
        Box::pin(async { Ok(true) })
    }
}

/// The service of a hub that takes 10 percent, with caps that nobody reaches.
pub fn service(provider: Arc<InMemoryProvider>) -> PaymentService {
    PaymentService {
        provider,
        rates: Arc::new(FixedRate::new(BasisPoints::new(1000).unwrap())),
        projects: Arc::new(Team::default()),
        goal_words: GoalWordSources {
            people: Arc::new(Words::default()),
            organisations: Arc::new(Words::default()),
            projects: Arc::new(Words::default()),
        },
        onboarding_page: String::new(),
        support_page: String::new(),
        giver_cap: 1_000_000,
        recipient_cap: 1_000_000,
        platform_reserve: 0,
        payout_from: 2500,
        also: SupportKind::ALL.to_vec(),
    }
}

/// The words of people's goals, of which a moderator removed "Removed.". The
/// real ones are tested in `bins/ws-api/tests/profile_reports.rs`.
#[derive(Default)]
pub struct Words(Mutex<BTreeMap<AccountId, GoalWords>>);

impl GoalWordRecords for Words {
    fn read<'a>(
        &'a self,
        _: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Option<GoalWords>> {
        let words = self.0.lock().unwrap().get(account).cloned();
        Box::pin(async { Ok(words) })
    }

    fn save<'a>(
        &'a self,
        _: &'a mut PgConnection,
        account: &'a AccountId,
        goal: Option<(Option<&'a str>, bool)>,
    ) -> LookupFuture<'a, Result<(), GoalWordsRefused>> {
        if matches!(goal, Some((Some("Removed."), _))) {
            return Box::pin(async { Ok(Err(GoalWordsRefused::Removed)) });
        }
        let mut all = self.0.lock().unwrap();
        let before = all.remove(account).map(|goal| goal.words);
        if let Some((words, public)) = goal {
            let Some(words) = words.map(str::to_owned).or(before) else {
                return Box::pin(async { Ok(Err(GoalWordsRefused::Invalid("none"))) });
            };
            let (removed, shown) = (false, public);
            let goal = GoalWords {
                words,
                public,
                removed,
                shown,
            };
            all.insert(*account, goal);
        }
        Box::pin(async { Ok(Ok(())) })
    }
}

/// The member `n` of a project, since `since`. The first one owns it.
pub const fn member(n: u8, since: i64) -> ProjectMember {
    ProjectMember {
        account: AccountId::from_bytes([n; 16]),
        is_organisation: false,
        owner: n == 1,
        since,
    }
}

pub struct Site {
    pub pool: PgPool,
    pub provider: Arc<InMemoryProvider>,
    pub service: PaymentService,
    pub team: Arc<Team>,
    /// The connected account of [`PAYEE`].
    pub connected: ConnectedAccountId,
}

/// A payment of 10.00 euros with its checkout.
pub struct Paid {
    pub id: Uuid,
    pub checkout: CheckoutId,
    pub charge: ChargeId,
}

impl Site {
    pub async fn start(pool: PgPool) -> Self {
        let mut modules = ModuleRegistry::new();
        modules.register(Payments::new()).unwrap();
        modules.migrate(&pool).await.unwrap();
        let provider = Arc::new(InMemoryProvider::new(b"secret"));
        provider.set_time(i64::try_from(START).unwrap());
        provider.move_balance(BalanceTransactionKind::TopUp, 100_000, Currency::Eur);
        let connected = provider
            .create_connected_account(AccountHolder::Person, "DE", "", "a")
            .await
            .unwrap();
        let enabled = AccountStatus::Enabled;
        provider.set_account_status(&connected, enabled).unwrap();
        let team = Arc::new(Team::default());
        let service = PaymentService {
            projects: team.clone(),
            ..service(provider.clone())
        };
        Self {
            pool,
            provider,
            service,
            team,
            connected,
        }
    }

    /// Moves the provider's clock to `after` seconds after the start.
    pub fn at(&self, after: u64) -> UnixTime {
        let now = START + after;
        self.provider.set_time(i64::try_from(now).unwrap());
        UnixTime::from_secs(now)
    }

    /// A payment to [`PAYEE`] that the supporter paid. The hub has heard of
    /// nothing and the fee is not settled.
    pub async fn pay(&self) -> Paid {
        self.pay_to(Recipient::Account(PAYEE), eur(1000)).await
    }

    /// A payment of `amount`, as [`Self::pay`] makes one.
    pub async fn pay_to(&self, recipient: Recipient, amount: Money) -> Paid {
        self.pay_at(recipient, amount, 0).await
    }

    /// The same, `after` seconds after the start.
    pub async fn pay_at(&self, recipient: Recipient, amount: Money, after: u64) -> Paid {
        let id = Uuid::now_v7();
        let mut conn = self.pool.acquire().await.unwrap();
        let opened = open_payment(&mut conn, id, recipient, amount, self.at(after));
        assert!(opened.await.unwrap());
        let until = i64::try_from(START + after).unwrap() + 3600;
        let checkout = self.checkout_until(&id.to_string(), amount, until).await;
        let charge = self.provider.complete_checkout(&checkout).unwrap();
        Paid {
            id,
            checkout,
            charge,
        }
    }

    /// An open checkout.
    pub async fn checkout(&self, transfer_group: &str, amount: Money) -> CheckoutId {
        let until = i64::try_from(START).unwrap() + 3600;
        self.checkout_until(transfer_group, amount, until).await
    }

    async fn checkout_until(&self, group: &str, amount: Money, expires_at: i64) -> CheckoutId {
        let checkout = CreateCheckout {
            amount,
            transfer_group: group.to_owned(),
            expires_at,
            success_url: String::new(),
            cancel_url: String::new(),
            monthly: false,
        };
        let checkout = self.provider.create_checkout(&checkout).await;
        checkout.unwrap().id
    }

    pub async fn transfers(&self, payment: Uuid) -> Vec<Transfer> {
        let group = payment.to_string();
        self.provider.list_transfers(&group).await.unwrap()
    }

    /// The states of a payment's intents, in the order they were made.
    pub async fn intents(&self, payment: Uuid) -> Vec<String> {
        let query = "SELECT state FROM payments.transfer_intents WHERE payment_id = $1 ORDER BY id";
        let states = sqlx::query_scalar(query).bind(payment);
        states.fetch_all(&self.pool).await.unwrap()
    }

    /// The kinds of a payment's entries, sorted.
    pub async fn kinds(&self, payment: Uuid) -> Vec<String> {
        let query = "SELECT kind FROM payments.entries WHERE payment_id = $1 ORDER BY kind";
        let kinds = sqlx::query_scalar(query).bind(payment);
        kinds.fetch_all(&self.pool).await.unwrap()
    }

    /// A payment whose charge the hub has entered, to a payee who can receive.
    pub async fn charged(&self) -> Paid {
        let payment = self.pay().await;
        let connect = "UPDATE payments.payees SET connected_account = $1";
        let connect = sqlx::query(connect).bind(self.connected.as_str());
        connect.execute(&self.pool).await.unwrap();
        self.settle(&payment).await;
        payment
    }

    /// The hub enters the charge of a payment, whose fee is known now.
    pub async fn settle(&self, payment: &Paid) {
        let settled = self.provider.settle_charge(&payment.charge, eur(600));
        settled.unwrap();
        let charge = self.provider.read_charge(&payment.charge).await.unwrap();
        self.see(Seen::Charge(charge), 0).await;
    }

    pub async fn see(&self, seen: Seen, after: u64) {
        let applied = apply(&self.pool, &self.service, None, &seen, self.at(after));
        applied.await.unwrap();
    }

    /// What a worker does at `after`, until nothing is due.
    pub async fn work(&self, after: u64) {
        let now = self.at(after);
        while part_step(&self.pool, now).await.unwrap() {}
        while transfer_step(&self.pool, &self.service, now).await.unwrap() {}
        while refund_step(&self.pool, &self.service, now).await.unwrap() {}
    }
}

/// The first byte of a staff id stands for the member: 1 and 2 hold
/// `enter_costs`, 8 lost it after the request was verified, any other never
/// had it.
struct Staff;

impl StaffRequestVerifier for Staff {
    fn verify<'a>(
        &'a self,
        _: &'a PgPool,
        request: UnverifiedRequest<'a>,
        permission: Option<Permission>,
    ) -> StaffVerifyFuture<'a> {
        let member = request.headers["staff"].as_bytes()[0] - b'0';
        Box::pin(async move {
            if permission != Some(Permission::EnterCosts) || ![1, 2, 8].contains(&member) {
                return Err(Problem::new(StatusCode::FORBIDDEN));
            }
            let (staff, key) = ([member; 16], [member; 32]);
            Ok((StaffId::from_bytes(staff), KeyId::from_bytes(key)))
        })
    }
}

/// Keeps the entries in the table `log`, in the caller's transaction.
struct Log;

impl StaffLog for Log {
    fn append<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        caller: StaffCaller,
        entry: StaffLogEntry,
    ) -> StaffLogFuture<'a> {
        Box::pin(async move {
            let member = caller.staff().as_bytes()[0];
            if member == 8 {
                return Err(Problem::new(StatusCode::UNAUTHORIZED));
            }
            let add = "INSERT INTO log (entry) VALUES (concat_ws(' ', $1, $2, $3))";
            let add = sqlx::query(add).bind(i32::from(member));
            let add = add.bind(entry.action.as_str());
            let add = add.bind(hex(entry.resource.as_bytes())).execute(conn);
            add.await.unwrap();
            Ok(())
        })
    }

    fn last_by_other<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: StaffId,
        _: StaffLogEntry,
        _: StaffAction,
        _: i64,
    ) -> LookupFuture<'a, Option<(StaffId, i64)>> {
        Box::pin(async { Ok(None) })
    }

    fn others_with<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: StaffId,
        _: Permission,
    ) -> LookupFuture<'a, Vec<StaffId>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// Sends a request of a staff member to `/cases` and what is below it.
pub async fn ask(pool: &PgPool, member: u8, path: &str, body: Option<Value>) -> (u16, Value) {
    ask_staff(pool, member, &format!("/cases{path}"), body).await
}

/// Sends a request of a staff member.
pub async fn ask_staff(pool: &PgPool, member: u8, path: &str, body: Option<Value>) -> (u16, Value) {
    let table = "CREATE TABLE IF NOT EXISTS log (at bigserial, entry text)";
    // Of two requests at once one can fail here. The other made the table.
    let _ = sqlx::query(table).execute(pool).await;
    let state = AppState::new(pool.clone());
    let state = state.with_staff_verifier(Staff).with_staff_log(Log);
    let method = if body.is_some() { "POST" } else { "GET" };
    let request = Request::builder().method(method).uri(path);
    let body = body.map_or_else(Body::empty, |body| Body::from(body.to_string()));
    let request = request.header("staff", member.to_string()).body(body);
    let router = Payments::new().routes().split_for_parts().0;
    let router = router.with_state(state);
    let response = router.oneshot(request.unwrap()).await.unwrap();
    let status = response.status().as_u16();
    let body = axum::body::to_bytes(response.into_body(), 100_000).await;
    (status, serde_json::from_slice(&body.unwrap()).unwrap())
}

/// Does `action` as the staff member 1, under a new id.
pub async fn act(pool: &PgPool, payment: Uuid, action: &str) -> (u16, Value) {
    let id = hex(Uuid::now_v7().as_bytes());
    let input = json!({"id": id, "action": action, "reason": "They asked for it."});
    let path = format!("/{}/actions", hex(payment.as_bytes()));
    ask(pool, 1, &path, Some(input)).await
}
