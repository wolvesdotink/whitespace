//! The payment provider of a test hub that takes payments: the double of
//! `ws-core`, the pages a person sees at a provider, and the controls of a
//! test, all under `/test-provider`.
//!
//! The double names its pages `https://checkout.example.com/{session}` and
//! `https://connect.example.com/{account}`. A test leads the browser from
//! there to `/test-provider/checkout/{session}` and
//! `/test-provider/connect/{account}` here.
//!
//! Nothing happens by itself, so a test sees each state for as long as it
//! looks: what a page or a control changed at the provider waits until
//! `POST /test-provider/events` delivers it to the hub's webhook, and the
//! worker's steps run only in `POST /test-provider/later/{seconds}`.

use std::fmt::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{Request, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use sqlx::{Connection, PgConnection, PgPool};
use tower::ServiceExt;
use uuid::Uuid;
use ws_core::payment_double::InMemoryProvider;
use ws_core::{
    AccountStatus, AppState, BalanceOwner, BalanceTransactionKind, ChargeId, CheckoutId,
    CheckoutState, ConnectedAccountId, Currency, DisputeStatus, LookupFuture, Money, MonthMoney,
    NextMonth, PaidMonths, PaidPart, PartMoney, PartStage, PaymentProvider, SubscriptionId,
    WebhookEvent,
};
use ws_identity::{Clock, SystemClock};
use ws_payments::{
    PartPayments, PaymentService, SupportKind, closing_step, monthly_step, part_step, payout_step,
    reconcile_step, refund_step, share_step, transfer_step,
};
use ws_protocol::UnixTime;

use crate::Error;

/// What the operator put on the balance, in euro cents: the platform bears
/// the provider's fees of refunds and disputes.
const FLOAT: u32 = 100_000;

/// The provider's fee for a dispute, in euro cents.
const DISPUTE_FEE: i64 = 2_000;

/// How many times the worker's steps run at most until nothing is due.
const ROUNDS: usize = 100;

/// Gives the database a clock that [`Provider`] can move: its own `now()`
/// before Postgres's in the search path of every later connection.
///
/// The payments module takes its time from the database, and signatures and
/// certificates are checked against the system clock, so the days pass for
/// money and nobody has to sign in the future.
pub async fn movable_clock(url: &str, database: &str) -> Result<(), Error> {
    let mut conn = PgConnection::connect(url).await?;
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "CREATE SCHEMA test_clock;
         CREATE TABLE test_clock.ahead (seconds bigint NOT NULL);
         INSERT INTO test_clock.ahead VALUES (0);
         CREATE FUNCTION test_clock.now() RETURNS timestamptz LANGUAGE sql STABLE RETURN
             pg_catalog.now() + make_interval(secs => (SELECT seconds FROM test_clock.ahead));
         ALTER DATABASE {database} SET search_path = test_clock, pg_catalog, public;"
    )))
    .execute(&mut conn)
    .await?;
    conn.close().await?;
    Ok(())
}

/// The months of a partnership with their times by the hub's own clock, which
/// stays: the payments module has them by the clock that [`Provider`] moves.
pub struct Months;

impl MonthMoney for Months {
    fn months<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        request: &'a [u8; 16],
    ) -> LookupFuture<'a, PaidMonths> {
        Box::pin(async move {
            let mut paid = PartPayments.months(&mut *conn, request).await?;
            let ahead = sqlx::query_scalar("SELECT seconds FROM test_clock.ahead");
            let ahead: i64 = ahead.fetch_one(conn).await?;
            for month in &mut paid.months {
                month.begins_at -= ahead;
                month.ends_at = month.ends_at.map(|at| at - ahead);
                month.confirm_by = month.confirm_by.map(|at| at - ahead);
            }
            if let Some(NextMonth::Ended(at)) = &mut paid.next {
                *at -= ahead;
            }
            Ok(paid)
        })
    }

    fn end<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        request: &'a [u8; 16],
    ) -> LookupFuture<'a, ()> {
        MonthMoney::end(&PartPayments, conn, request)
    }
}

/// The money of parts, for which a part goes live by the clock that
/// [`Provider`] moves. The hub's own clock is behind it once days passed, also
/// in another spec on the same hub, and the seven days would be over at once.
pub struct Parts;

impl PartMoney for Parts {
    fn paid<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        request: &'a [u8; 16],
    ) -> LookupFuture<'a, Vec<PaidPart>> {
        PartPayments.paid(conn, request)
    }

    fn move_to<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        request: &'a [u8; 16],
        key: &'a [u8; 32],
        to: PartStage,
        at: Option<UnixTime>,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            let ahead = sqlx::query_scalar("SELECT seconds FROM test_clock.ahead");
            let ahead: i64 = ahead.fetch_one(&mut *conn).await?;
            let at = at.map(|at| at.saturating_add(ahead.unsigned_abs()));
            PartPayments.move_to(conn, request, key, to, at).await
        })
    }
}

/// The time by which the hub checks signed requests: that of the system, moved on
/// by [`hub_later`].
#[derive(Default)]
pub struct Ahead(AtomicU64);

impl Clock for Ahead {
    fn now(&self) -> UnixTime {
        let ahead = self.0.load(Ordering::SeqCst);
        SystemClock.now().saturating_add(ahead)
    }
}

/// The provider of one hub.
pub struct Provider {
    /// The clock of the hub's request verifier.
    pub clock: Arc<Ahead>,
    double: Arc<InMemoryProvider>,
    pool: PgPool,
    /// What the hub has not heard yet.
    events: Mutex<Vec<WebhookEvent>>,
    /// What the hub was given.
    pub service: PaymentService,
}

impl Provider {
    /// A provider that sends the browser back to the app at `app`.
    pub async fn new(pool: PgPool, app: &str) -> Result<Self, Error> {
        let double = Arc::new(InMemoryProvider::new(&ws_crypto::random_bytes::<32>()?));
        let float = BalanceTransactionKind::TopUp;
        let provider = Self {
            service: PaymentService {
                provider: double.clone(),
                rates: Arc::new(ws_costs::StoredRate),
                projects: Arc::new(ws_projects::MemberRecords),
                goal_words: ws_app::payments::goal_words(),
                onboarding_page: format!("{app}/from-provider/receiving"),
                support_page: format!("{app}/from-provider/support"),
                giver_cap: 25_000,
                recipient_cap: 100_000,
                platform_reserve: FLOAT,
                payout_from: 2_500,
                also: SupportKind::ALL.to_vec(),
            },
            clock: Arc::default(),
            double,
            pool,
            events: Mutex::default(),
        };
        provider.pass(0).await?;
        provider
            .double
            .move_balance(float, FLOAT.into(), Currency::Eur);
        Ok(provider)
    }

    /// The pages and the controls. The worker's steps read `state`, and the
    /// events go to `hub`.
    pub fn routes(self, state: AppState, hub: Router) -> Router {
        Router::new()
            .route("/test-provider/{page}/{id}", get(show))
            .route("/test-provider/checkout/{id}/{press}", post(press))
            .route("/test-provider/connect/{id}/answer", post(answer))
            .route("/test-provider/events", post(deliver))
            .route("/test-provider/later/{seconds}", post(later))
            .route("/test-provider/hub-later/{seconds}", post(hub_later))
            .route("/test-provider/months/{support}/{end}", post(month))
            .route("/test-provider/new-terms", post(new_terms))
            .route("/test-provider/disputes/{payment}/{end}", post(dispute))
            .with_state((Arc::new(self), state, hub))
    }

    fn happened(&self, event: WebhookEvent) {
        let mut events = self.events.lock().unwrap_or_else(PoisonError::into_inner);
        events.push(event);
    }

    /// Lets `seconds` pass for the hub's money and at the provider. By the hub's
    /// own clock, which stays, the likes and views of a part come nearer instead,
    /// and what was published for a month is longer ago, as the month is by
    /// [`Months`].
    async fn pass(&self, seconds: i64) -> Result<UnixTime, Error> {
        let ahead = "UPDATE test_clock.ahead SET seconds = seconds + $1";
        sqlx::query(ahead).bind(seconds).execute(&self.pool).await?;
        let due = "UPDATE collaborations.drafts SET figures_due = figures_due - $1";
        sqlx::query(due).bind(seconds).execute(&self.pool).await?;
        let posts = "UPDATE collaborations.partnership_posts SET published_at = published_at - $1";
        sqlx::query(posts).bind(seconds).execute(&self.pool).await?;
        let now = "SELECT floor(extract(epoch FROM now()))::bigint";
        let now: i64 = sqlx::query_scalar(now).fetch_one(&self.pool).await?;
        self.double.set_time(now);
        Ok(UnixTime::from_secs(now.try_into()?))
    }

    /// Does what the worker does at `now`, until nothing is due.
    async fn work(&self, state: &AppState, now: UnixTime) -> Result<(), Error> {
        ws_collaborations::take_figures(state).await?;
        let (pool, service) = (&self.pool, &self.service);
        for _ in 0..ROUNDS {
            let did = part_step(pool, now).await?
                || transfer_step(pool, service, now).await?
                || refund_step(pool, service, now).await?
                || closing_step(state, service, now).await?
                || share_step(pool, service, now).await?
                || payout_step(pool, service, now).await?
                || reconcile_step(state, service, now).await?
                || monthly_step(state, service, now).await?;
            if !did {
                return Ok(());
            }
        }
        Err("the worker always finds something to do".into())
    }

    /// Pays the session with a European card, whose fee settles at once.
    async fn pay(&self, id: CheckoutId) -> Result<(), Error> {
        let charge = self.double.complete_checkout(&id)?;
        self.happened(WebhookEvent::CheckoutChanged(id));
        self.settle(&charge).await
    }

    async fn settle(&self, charge: &ChargeId) -> Result<(), Error> {
        let amount = self.double.read_charge(charge).await?.amount.amount();
        let fee = Money::new(amount * 15 / 1000 + 25, Currency::Eur);
        self.double.settle_charge(charge, fee)?;
        Ok(())
    }
}

type Test = State<(Arc<Provider>, AppState, Router)>;

/// A failure of this file, or a control used wrongly: the test sees why.
struct Wrong(Error);

impl<E: Into<Error>> From<E> for Wrong {
    fn from(error: E) -> Self {
        Self(error.into())
    }
}

impl IntoResponse for Wrong {
    fn into_response(self) -> Response {
        (StatusCode::INTERNAL_SERVER_ERROR, self.0.to_string()).into_response()
    }
}

/// A page with `text` and a button for each path under its own address.
fn page(text: &str, address: &str, buttons: &[(&str, &str)]) -> Html<String> {
    let mut forms = String::new();
    for (path, label) in buttons {
        let _ = write!(
            forms,
            "<form method=\"post\" action=\"{address}/{path}\"><button>{label}</button></form>"
        );
    }
    Html(format!(
        "<!doctype html><html lang=\"en\"><title>Test provider</title>\
         <h1>Test provider</h1><p>{text}</p>{forms}</html>"
    ))
}

fn checkout_page(text: &str, id: &str) -> Html<String> {
    let buttons = [("pay", "Pay"), ("decline", "Decline"), ("cancel", "Cancel")];
    page(text, &format!("/test-provider/checkout/{id}"), &buttons)
}

async fn show(
    State((provider, ..)): Test,
    Path((kind, id)): Path<(String, String)>,
) -> Result<Html<String>, Wrong> {
    if kind == "connect" {
        let account = ConnectedAccountId::new(id);
        provider.double.read_connected_account(&account).await?;
        let address = format!("/test-provider/connect/{account}");
        return Ok(page("Who are you?", &address, &[("answer", "Answer")]));
    }
    let session = provider
        .double
        .read_checkout(&CheckoutId::new(id.clone()))
        .await?;
    Ok(match session.state {
        CheckoutState::Open { .. } => checkout_page("Pay with a card", &id),
        _ => page("This session has ended.", "", &[]),
    })
}

async fn press(
    State((provider, ..)): Test,
    Path((id, press)): Path<(String, String)>,
) -> Result<Response, Wrong> {
    match press.as_str() {
        "pay" => provider.pay(CheckoutId::new(id)).await?,
        // The session stays open after both.
        "decline" => return Ok(checkout_page("The card was declined.", &id).into_response()),
        "cancel" => {}
        _ => return Err(Wrong("the page has no such button".into())),
    }
    Ok(Redirect::to(&provider.service.support_page).into_response())
}

async fn answer(State((provider, ..)): Test, Path(id): Path<String>) -> Result<Redirect, Wrong> {
    let account = ConnectedAccountId::new(id);
    let enabled = AccountStatus::Enabled;
    provider.double.set_account_status(&account, enabled)?;
    provider.happened(WebhookEvent::AccountChanged(account));
    Ok(Redirect::to(&provider.service.onboarding_page))
}

/// Delivers what happened to the hub's own webhook route, signed.
async fn deliver(State((provider, _, hub)): Test) -> Result<StatusCode, Wrong> {
    let events = provider
        .events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .split_off(0);
    for event in events {
        let (payload, signature) = provider.double.webhook_payload(&event);
        let request = Request::post("/payments/webhook")
            .header("stripe-signature", signature)
            .body(Body::from(payload))?;
        let status = hub.clone().oneshot(request).await?.status();
        if status != StatusCode::NO_CONTENT {
            return Err(Wrong(
                format!("{event:?}: the hub answered {status}").into(),
            ));
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Lets time pass, has the worker do what is due, and answers what time it is
/// for money, in Unix seconds, what each account has at the provider, by its id
/// on the hub, and what the last comparison of the ledger with the provider
/// found.
async fn later(
    State((provider, state, _)): Test,
    Path(seconds): Path<u32>,
) -> Result<Json<serde_json::Value>, Wrong> {
    let now = provider.pass(seconds.into()).await?;
    provider.work(&state, now).await?;
    let accounts = "SELECT encode(account, 'hex'), connected_account FROM payments.payees \
                    WHERE account IS NOT NULL AND connected_account IS NOT NULL";
    let accounts: Vec<(String, String)> =
        sqlx::query_as(accounts).fetch_all(&provider.pool).await?;
    let mut balances = serde_json::Map::new();
    for (account, connected) in accounts {
        let owner = BalanceOwner::Connected(ConnectedAccountId::new(connected));
        let balance = provider
            .double
            .read_available_balance(&owner, Currency::Eur);
        balances.insert(account, balance.await?.into());
    }
    let faults = "SELECT alerts FROM payments.reconciled";
    let faults: Vec<String> = sqlx::query_scalar(faults).fetch_one(&provider.pool).await?;
    let found = serde_json::json!({
        "now": now.as_secs(),
        "balances": balances,
        "faults": faults,
    });
    Ok(Json(found))
}

/// Puts the hub's own clock ahead, which never goes back, and looks after the live
/// parts twice, as the worker does: it tells of one that is gone when it finds it
/// so again. The money keeps its time. A device that signs needs the same clock.
async fn hub_later(
    State((provider, state, _)): Test,
    Path(seconds): Path<u32>,
) -> Result<StatusCode, Wrong> {
    provider.clock.0.fetch_add(seconds.into(), Ordering::SeqCst);
    sqlx::query("UPDATE identity.clock SET value = greatest(value, $1)")
        .bind(i64::try_from(provider.clock.now().as_secs())?)
        .execute(&provider.pool)
        .await?;
    for _ in 0..2 {
        ws_collaborations::watch_live_parts(&state).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Charges the month of a support that is due, or tries to and fails.
async fn month(
    State((provider, ..)): Test,
    Path((support, end)): Path<(Uuid, String)>,
) -> Result<StatusCode, Wrong> {
    let id = "SELECT subscription_id FROM payments.monthly WHERE id = $1";
    let id = sqlx::query_scalar(id).bind(support);
    let id = SubscriptionId::new(id.fetch_one(&provider.pool).await?);
    if let Some(charge) = provider.double.charge_month(&id, end == "paid")? {
        provider.settle(&charge).await?;
    }
    provider.happened(WebhookEvent::SubscriptionChanged(id));
    Ok(StatusCode::NO_CONTENT)
}

/// Has every monthly support run under a text that applied a year earlier, so
/// the one the hub serves is new to its giver.
async fn new_terms(State((provider, ..)): Test) -> Result<StatusCode, Wrong> {
    let earlier = "WITH earlier AS ( \
                       INSERT INTO payments.terms_texts \
                       SELECT encode(sha256(convert_to(body, 'UTF8')), 'hex'), body \
                       FROM (SELECT DISTINCT replace(t.body, '\"2027-', '\"2026-') AS body \
                             FROM payments.terms_texts t JOIN payments.monthly m \
                                 ON m.terms = t.version) AS texts \
                       RETURNING version) \
                   UPDATE payments.monthly SET terms = (SELECT version FROM earlier LIMIT 1)";
    sqlx::query(earlier).execute(&provider.pool).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The giver's bank opens a dispute over the whole of a payment, or the
/// platform loses it.
async fn dispute(
    State((provider, ..)): Test,
    Path((payment, end)): Path<(Uuid, String)>,
) -> Result<StatusCode, Wrong> {
    let charge = "SELECT charge_id FROM payments.payments WHERE id = $1";
    let charge = sqlx::query_scalar(charge).bind(payment);
    let charge = ChargeId::new(charge.fetch_one(&provider.pool).await?);
    let double = &provider.double;
    let dispute = if end == "open" {
        let amount = double.read_charge(&charge).await?.amount.amount();
        double.open_dispute(&charge, amount, DISPUTE_FEE)?
    } else {
        let open = double.list_disputes(i64::MIN).await?.into_iter();
        let open = open.map(|d| (d.charge_id, d.id)).find(|d| d.0 == charge);
        let dispute = open.ok_or("the payment has no dispute")?.1;
        double.end_dispute(&dispute, DisputeStatus::Lost)?;
        dispute
    };
    provider.happened(WebhookEvent::DisputeChanged(dispute));
    Ok(StatusCode::NO_CONTENT)
}
