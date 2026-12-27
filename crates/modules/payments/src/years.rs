//! What an account received in each calendar year, worked out from the ledger
//! as it is read: section 10 of docs/decisions/0006-money.md.

use axum::Json;
use axum::extract::State;
use serde::Serialize;
use sqlx::PgConnection;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{AppState, LimitClass, Problem, SignedRequest, begin_read_as, limited};
use ws_protocol::AccountId;

use crate::error::{Code, Failure};
use crate::onboarding::{NotItsOwner, Refusals, service, standing};
use crate::recipients::reading;

pub(crate) fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::default().routes(limited(
        LimitClass::AccountRead,
        routes!(list_received_years),
    ))
}

/// What moved for a recipient in a time, in euro cents. `received` and `work`
/// came in. Less the four others, they are what the hub still owes them of it.
/// Each can be below zero, for example the commission of a month in which more
/// came back than was kept.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[schema(as = ReceivedSums)]
pub(crate) struct Moved {
    /// What supporters paid to them. Of a payment to a project it is only their
    /// part, after the fee and the commission.
    received: i64,
    /// What organisations paid for parts of signed terms that they deliver.
    work: i64,
    /// The provider's fees for both.
    fees: i64,
    /// The commission that the platform kept.
    commission: i64,
    /// What went back to those who paid.
    given_back: i64,
    /// What the hub sent to their account at the provider, less what it took
    /// back from there.
    transferred: i64,
}

/// A month in which something moved.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = ReceivedMonth)]
pub(crate) struct Month {
    /// 1 to 12.
    month: i32,
    moved: Moved,
}

/// A calendar year in which something moved.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = ReceivedYear)]
pub(crate) struct Year {
    year: i32,
    total: Moved,
    /// The oldest first, without those in which nothing moved.
    months: Vec<Month>,
}

#[derive(Serialize, ToSchema)]
struct ReceivedYears {
    /// The newest first. Years and months begin at midnight in UTC.
    years: Vec<Year>,
}

/// What the caller, or an organisation of theirs, received in each year.
///
/// Each movement counts in the month in which the hub entered it, so money
/// that goes back in a later year changes that year and not the one in which
/// it came. It names no giver and no payment.
#[utoipa::path(
    get, path = "/received/years", tag = "payments",
    params(
        ("organisation" = Option<String>, Query, description = "An organisation the caller owns, whose years to read, 32 lowercase hex digits."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "Every year in which something moved.", body = ReceivedYears),
        (status = 503, description = "`payments_off`: the hub has no payment provider.",
            body = Problem, content_type = "application/problem+json"),
        Refusals,
        NotItsOwner,
    ),
)]
async fn list_received_years(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<ReceivedYears>, Failure> {
    service(&state)?;
    let account = reading(&state, &signed).await?;
    let mut tx = begin_read_as::<Code>(state.pool(), standing(&state)?, &account).await?;
    let years = years(&mut tx, &account).await?;
    Ok(Json(ReceivedYears { years }))
}

/// The years of `account`, the newest first.
///
/// What the hub owes a person stands in their `payable` account. The fund of a
/// project is its owner's from the transfer on, so the transfer is also what
/// came in. A fee or commission that was given back, or taken again after a late
/// win, is told by its account and not by its kind. What went back is the rest:
/// what came in and is neither kept, nor sent, nor owed.
pub(crate) async fn years(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Vec<Year>, sqlx::Error> {
    // The year, its month or `None` for the whole year, and the sums.
    type Row = (i32, Option<i32>, i64, i64, i64, i64, i64, i64);
    let rows: Vec<Row> = sqlx::query_as(
        "WITH mine AS (SELECT payee, 'payable:' || payee AS payable \
             FROM payments.payees WHERE account = $1), \
         sent AS (SELECT payment_id, transfer_id, fund \
             FROM payments.transfer_intents JOIN mine USING (payee)), \
         own AS (SELECT id FROM payments.payments JOIN mine USING (payee) \
             UNION SELECT payment_id FROM sent), \
         moved AS (SELECT to_timestamp(e.entered_at) AT TIME ZONE 'UTC' AS at, \
                 e.kind, fund, EXISTS (SELECT FROM payments.parts WHERE payment = own.id) AS part, \
                 ARRAY[e.debit_account, e.credit_account] AS accounts, \
                 e.amount * ((e.credit_account = payable)::int \
                     - (e.debit_account = payable)::int) AS owed, \
                 CASE WHEN fund IS NULL THEN 0 WHEN e.kind = 'transfer' THEN e.amount \
                     ELSE -e.amount END AS sent \
             FROM own JOIN payments.entries e ON e.payment_id = own.id CROSS JOIN mine \
             LEFT JOIN payments.entries origin ON origin.id = e.parent \
             LEFT JOIN sent ON transfer_id = CASE e.kind WHEN 'transfer' THEN e.object_id \
                 WHEN 'transfer_reversal' THEN origin.object_id END), \
         sums AS (SELECT extract(year FROM at)::int AS year, extract(month FROM at)::int AS month, \
                 coalesce(sum(owed) FILTER (WHERE part AND kind = 'charge'), 0) AS work, \
                 coalesce(sum(owed) FILTER (WHERE NOT part AND kind IN ('charge', 'split')), 0) \
                     + coalesce(sum(sent) FILTER (WHERE fund AND kind = 'transfer'), 0) AS received, \
                 coalesce(-sum(owed) FILTER \
                     (WHERE kind = 'fee' OR 'fees_platform' = ANY (accounts)), 0) AS fees, \
                 coalesce(-sum(owed) FILTER \
                     (WHERE 'commission_earned' = ANY (accounts)), 0) AS commission, \
                 sum(sent) AS transferred, sum(owed) AS owed \
             FROM moved WHERE owed <> 0 OR sent <> 0 GROUP BY 1, ROLLUP (2)) \
         SELECT year, month, received::bigint, work::bigint, fees::bigint, commission::bigint, \
             (received + work - fees - commission - transferred - owed)::bigint AS given_back, \
             transferred::bigint \
         FROM sums ORDER BY year DESC, month NULLS FIRST",
    )
    .bind(&account.as_bytes()[..])
    .fetch_all(conn)
    .await?;
    let mut years: Vec<Year> = Vec::new();
    for (year, month, received, work, fees, commission, given_back, transferred) in rows {
        let moved = Moved {
            received,
            work,
            fees,
            commission,
            given_back,
            transferred,
        };
        match (month, years.last_mut()) {
            (Some(month), Some(year)) => year.months.push(Month { month, moved }),
            _ => years.push(Year {
                year,
                total: moved,
                months: Vec::new(),
            }),
        }
    }
    Ok(years)
}
