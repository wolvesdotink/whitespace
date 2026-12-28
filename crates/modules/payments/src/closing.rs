//! What a deletion leaves to do at the provider: the open sessions of the
//! account's payments end, and a charge that lands all the same is entered,
//! which marks it to go back.
//! Section 9 of `docs/decisions/0006-money.md`, "Deletion". When a moderator
//! closes an account or removes the page of an organisation or a project, the sessions in
//! which it would receive end too, and a charge that lands all the same stays.
//! What a closed account gives each month ends, because it cannot stop it itself.
//!
//! Both set `next_try` on each payment that is neither paid nor ended. A step
//! claims one of them for [`LEASE`] seconds and calls the provider without a
//! lock. It decides only from what is stored and what the provider says, so
//! one that died or failed is made again.

use serde::Deserialize;
use sqlx::types::Json;
use sqlx::{AssertSqlSafe, PgConnection};
use uuid::Uuid;
use ws_core::{
    AppState, ChargeId, Checkout, CheckoutId, CheckoutState, Delivery, Event, PageStanding,
    PaymentProvider, ProjectRemoved, ProviderError, Subscription, begin_write,
};
use ws_protocol::UnixTime;

use crate::PaymentService;
use crate::error::Failure;
use crate::monthly;
use crate::recipients::owners_if_open;
use crate::store::{Error, Seen, clock, enter, seconds};
use crate::transfers::{LEASE, ask};

/// The tables that hold a session, with the same columns for it.
const TABLES: [&str; 2] = ["payments.support", "payments.parts"];

/// The handler `name` of a decision `E` about one account: hands the open
/// payments to it to the worker if it takes no new money any more, and ends what
/// it gives each month.
pub(crate) fn end_on<E: Event>(name: &'static str) -> Subscription {
    let handler = |state: AppState, delivery: Delivery<E>| async move {
        let end = end_open(&state, &delivery.event).await;
        end.map_err(Failure::into_handler_error)
    };
    Subscription::new(name, handler)
}

async fn end_open(state: &AppState, event: &impl Event) -> Result<(), Failure> {
    let [account] = event.accounts()[..] else {
        return Err(Failure::Internal("the event names nobody"));
    };
    let mut tx = begin_write(state.pool()).await?;
    // Who stores a payment locks this row before asking whether the account
    // takes new money. So they learn it, or the next statement sees the payment.
    let payee = "SELECT payee FROM payments.payees WHERE account = $1 FOR UPDATE";
    let payee = sqlx::query_scalar::<_, Uuid>(payee).bind(&account.as_bytes()[..]);
    let payee = payee.fetch_optional(&mut *tx).await?;
    // The decision suspended the account for a time, or was reversed since.
    // One about an organisation without an account names its owner.
    if owners_if_open(state, &mut tx, &account).await?.is_some() {
        return Ok(());
    }
    end_open_of(&mut tx, payee).await?;
    if let Some(giver) = payee {
        let now = seconds(clock(&mut *tx).await?);
        monthly::end_given(&mut tx, giver, &account, now).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// The handler of `moderation.project_removed`. The event names the owner and
/// not the project, so it looks at every project that somebody can still pay.
/// Who stores a payment holds the page, so the decision came before or after.
pub(crate) fn end_of_projects() -> Subscription {
    let handler = |state: AppState, _: Delivery<ProjectRemoved>| async move {
        end_removed(&state)
            .await
            .map_err(Failure::into_handler_error)
    };
    Subscription::new("end_support_of_projects", handler)
}

async fn end_removed(state: &AppState) -> Result<(), Failure> {
    let missing = Failure::Internal("the handler state has no projects");
    let pages = state.published_projects().ok_or(missing)?;
    let open = "SELECT DISTINCT project FROM payments.payments \
                JOIN payments.support ON payment = id \
                WHERE project IS NOT NULL AND charge_id IS NULL AND NOT ended ORDER BY project";
    let open: Vec<Uuid> = sqlx::query_scalar(open).fetch_all(state.pool()).await?;
    for project in open {
        // One for each project: what a deletion locks is in the order of the
        // payments, over all projects.
        let mut tx = begin_write(state.pool()).await?;
        let page = pages.held_page(&mut tx, project.as_bytes()).await?;
        if page.is_none_or(|page| page.standing != PageStanding::Shown) {
            end_open_of(&mut tx, Some(project)).await?;
        }
        tx.commit().await?;
    }
    Ok(())
}

/// Hands the open payments to a payee or a project to the worker.
async fn end_open_of(conn: &mut PgConnection, of: Option<Uuid>) -> Result<(), sqlx::Error> {
    // Locked in the same order as by a deletion, so the two cannot deadlock.
    for table in TABLES {
        // The first month of a support that the account gives is locked with the
        // rest, and not after it: the same payments can wait in a deletion.
        let given = match table {
            "payments.support" => "OR giver = $1 AND monthly = payment",
            _ => "",
        };
        let end = AssertSqlSafe(format!(
            "WITH open AS (SELECT payment FROM {table} s \
                 JOIN payments.payments p ON p.id = payment \
                 WHERE ($1 IN (payee, project) {given}) AND charge_id IS NULL AND NOT ended \
                 ORDER BY payment FOR UPDATE OF s) \
             UPDATE {table} s SET next_try = 0 FROM open WHERE s.payment = open.payment"
        ));
        sqlx::query(end).bind(of).execute(&mut *conn).await?;
    }
    Ok(())
}

/// A payment the worker has claimed.
#[derive(Deserialize)]
struct Due {
    id: Uuid,
    expires_at: i64,
    checkout_id: Option<String>,
    charge_id: Option<String>,
    /// Whether the charge is in the ledger.
    entered: bool,
}

/// Does what one payment of a deleted or closed account needs now. Answers
/// `false` if none needs anything. `now` is the database's time when the step
/// begins.
pub async fn closing_step(
    state: &AppState,
    service: &PaymentService,
    now: UnixTime,
) -> Result<bool, Error> {
    for table in TABLES {
        if close_one_of(table, state, service, now).await? {
            return Ok(true);
        }
    }
    Ok(false)
}

async fn close_one_of(
    table: &str,
    state: &AppState,
    service: &PaymentService,
    now: UnixTime,
) -> Result<bool, Error> {
    let pool = state.pool();
    let due: Option<Json<Due>> = sqlx::query_scalar(AssertSqlSafe(format!(
        "UPDATE {table} s SET next_try = $1 + $2 FROM payments.payments p \
         WHERE p.id = s.payment AND s.payment = ( \
             SELECT payment FROM {table} WHERE next_try <= $1 \
             ORDER BY next_try LIMIT 1 FOR UPDATE SKIP LOCKED) \
         RETURNING to_jsonb(s) || to_jsonb(p) || jsonb_build_object( \
             'entered', EXISTS (SELECT 1 FROM payments.entries \
                 WHERE payment_id = p.id AND kind = 'charge'))"
    )))
    .bind(seconds(now))
    .bind(LEASE)
    .fetch_optional(pool)
    .await?;
    let Some(Json(due)) = due else {
        return Ok(false);
    };
    let wait = close(state, service, &due, now).await?;
    // A request may have started the payment anew since the claim, or stored
    // its session. Then what this step found is not about that session.
    let store = sqlx::query(AssertSqlSafe(format!(
        "UPDATE {table} SET ended = ended OR $2, next_try = $3 \
         WHERE payment = $1 AND next_try = $4 AND checkout_id IS NOT DISTINCT FROM $5"
    )));
    let store = store.bind(due.id);
    let store = store.bind(wait.is_none() && due.charge_id.is_none());
    let next = wait.map(|wait| seconds(now).saturating_add(wait));
    let store = store.bind(next).bind(seconds(now).saturating_add(LEASE));
    store.bind(due.checkout_id).execute(pool).await?;
    Ok(true)
}

/// Ends a session, or finds what became of it.
pub(crate) async fn expire(
    provider: &dyn PaymentProvider,
    id: &CheckoutId,
) -> Result<Checkout, ProviderError> {
    match ask(provider.expire_checkout(id)).await {
        Err(ProviderError::Refused(_)) => ask(provider.read_checkout(id)).await,
        expired => expired,
    }
}

/// Answers in how many seconds the payment needs the next step, or `None` if
/// it is done: nobody can pay it any more, or its charge is entered.
async fn close(
    state: &AppState,
    service: &PaymentService,
    due: &Due,
    now: UnixTime,
) -> Result<Option<i64>, Error> {
    let provider = &*service.provider;
    let charge = match (&due.charge_id, &due.checkout_id) {
        (Some(charge), _) => ChargeId::new(charge.clone()),
        (None, Some(checkout)) => {
            let id = CheckoutId::new(checkout.clone());
            match expire(provider, &id).await?.state {
                CheckoutState::Expired => return Ok(None),
                CheckoutState::Paid { charge_id, .. } => charge_id,
                CheckoutState::Open { .. } | CheckoutState::Unpaid => return Ok(Some(LEASE)),
            }
        }
        // A request may still wait for the provider and store its session.
        (None, None) => {
            let left = due.expires_at.saturating_sub(seconds(now));
            return Ok(Some(left.min(LEASE)).filter(|left| *left > 0));
        }
    };
    if due.entered {
        // `refund_step` gives it back, if it has to go back.
        return Ok(None);
    }
    // The ledger takes it once its fee is known.
    let seen = Seen::Charge(ask(provider.read_charge(&charge)).await?);
    enter(state.pool(), Some(state), service, None, &seen, now, false).await?;
    Ok(Some(LEASE))
}
