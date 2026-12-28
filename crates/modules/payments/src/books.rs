//! What an accountant needs of a month, for staff who hold `enter_costs`:
//! the accounts of the ledger and the commission by country.

use axum::Json;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use sqlx::types::Json as Jsonb;
use time::{Date, Duration, Month};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AppState, LimitClass, PathId, Problem, StaffAction, StaffLogEntry, StaffRequest, StaffResource,
    limited, parse_hex, require,
};

use crate::cases::StaffRefusals;
use crate::error::{Code, Failure};
use crate::store::{begin, clock, seconds};
use crate::words::{AccountKind, Kind};

/// How long a month waits after its end. An entry carries the time at which
/// its step began, and a step can end after midnight. The wait also keeps
/// [`store_month_end`] from missing an entry that is not committed yet: the
/// trigger on the entries does not see an end that is stored meanwhile.
const WAITS: i64 = 24 * 60 * 60;

pub(crate) fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::default().routes(limited(LimitClass::Staff, routes!(read_month_books)))
}

/// A month of the ledger, in euro cents. It never changes.
#[derive(Serialize, ToSchema)]
struct MonthBooks {
    /// Every account with an entry before the end of the month.
    accounts: Vec<AccountMonth>,
    /// Together what moved on `commission_earned`.
    commission: Vec<CountryCommission>,
}

/// An account of the ledger in a month. What the hub owes recipients is one
/// account here, and so are the funds of all projects.
#[derive(Serialize, Deserialize, ToSchema)]
struct AccountMonth {
    account: AccountKind,
    /// The debits before the month less the credits.
    opening: i64,
    moved: Vec<KindMoved>,
    /// `opening` and the debits of the month less its credits.
    closing: i64,
}

/// What the entries of a kind moved on an account.
#[derive(Serialize, Deserialize, ToSchema)]
struct KindMoved {
    kind: Kind,
    debit: i64,
    credit: i64,
}

/// The commission on payments to recipients in a country.
#[derive(Serialize, Deserialize, ToSchema)]
struct CountryCommission {
    /// The ISO 3166-1 code that the recipient stated. `null` stands for all
    /// payments to projects, whose members can be in several countries.
    country: Option<String>,
    /// What the platform kept.
    kept: i64,
    /// What it gave back when a payment went back, also one of an earlier month.
    given_back: i64,
}

/// The accounts of a month, for an accountant. Requires `enter_costs`.
///
/// An entry counts in the month in which the hub entered it, in UTC. Each read
/// writes `books_read` with the month to the staff log, since a country with
/// one recipient shows what they got.
#[utoipa::path(
    get, path = "/books/{month}", tag = "payments",
    params(("month" = String, Path, description = "The month, `YYYY-MM`.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The month.", body = MonthBooks),
        (status = 400, description = "`malformed`: the month is not written as `YYYY-MM`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`month_not_over`: a month can be read from the second day \
            after it, in UTC.",
            body = Problem, content_type = "application/problem+json"),
        StaffRefusals,
    ),
)]
async fn read_month_books(
    State(state): State<AppState>,
    path: PathId,
    staff: StaffRequest<require::EnterCosts>,
) -> Result<Response, Failure> {
    let month = path.ok().and_then(|path| month_of(&path));
    let malformed = Failure::refuse(Code::Malformed, "A month is written as YYYY-MM.");
    let (digits, from, until) = month.ok_or(malformed)?;
    if seconds(clock(state.pool()).await?) < until.saturating_add(WAITS) {
        let detail = "A month can be read from the second day after it.";
        return Err(Failure::refuse(Code::MonthNotOver, detail));
    }
    let log = state.staff_log();
    let log = log.ok_or(Failure::Internal("the app has no staff log"))?;

    let mut tx = begin(state.pool()).await?;
    store_month_end(&mut tx, from).await?;
    store_month_end(&mut tx, until).await?;
    let accounts = sqlx::query_scalar(
        "WITH moved AS ( \
             SELECT split_part(side.account, ':', 1) AS account, kind, \
                 sum(debit) AS debit, sum(credit) AS credit \
             FROM payments.entries, LATERAL (VALUES \
                 (debit_account, amount, 0), (credit_account, 0, amount) \
             ) AS side (account, debit, credit) \
             WHERE entered_at >= $1 AND entered_at < $2 GROUP BY 1, kind) \
         SELECT jsonb_build_object('account', c.account, 'opening', coalesce(o.balance, 0), \
             'moved', (SELECT coalesce(jsonb_agg(to_jsonb(m) ORDER BY kind), '[]') \
                 FROM moved m WHERE m.account = c.account), \
             'closing', c.balance) \
         FROM payments.month_ends c \
             LEFT JOIN payments.month_ends o ON o.ends = $1 AND o.account = c.account \
         WHERE c.ends = $2 ORDER BY c.account",
    );
    let accounts = accounts.bind(from).bind(until);
    let accounts: Vec<Jsonb<AccountMonth>> = accounts.fetch_all(&mut *tx).await?;
    let commission = sqlx::query_scalar(
        "SELECT jsonb_build_object('country', country, \
             'kept', coalesce(sum(e.amount) \
                 FILTER (WHERE credit_account = 'commission_earned'), 0), \
             'given_back', coalesce(sum(e.amount) \
                 FILTER (WHERE debit_account = 'commission_earned'), 0)) \
         FROM payments.entries e LEFT JOIN payments.payments p ON p.id = payment_id \
             LEFT JOIN payments.payees USING (payee) \
         WHERE 'commission_earned' IN (debit_account, credit_account) \
             AND entered_at >= $1 AND entered_at < $2 \
         GROUP BY country ORDER BY country",
    );
    let commission = commission.bind(from).bind(until);
    let commission: Vec<Jsonb<CountryCommission>> = commission.fetch_all(&mut *tx).await?;
    let entry = StaffLogEntry {
        action: StaffAction::BooksRead,
        resource: StaffResource::Month(digits),
    };
    if let Err(problem) = log.append(&mut tx, staff.caller(), entry).await {
        return Ok(problem.into_response());
    }
    tx.commit().await?;
    let books = MonthBooks {
        accounts: accounts.into_iter().map(|Jsonb(account)| account).collect(),
        commission: commission
            .into_iter()
            .map(|Jsonb(country)| country)
            .collect(),
    };
    Ok(Json(books).into_response())
}

/// Stores the balance of each account at `ends`, a month's end, if it is not
/// there yet. It adds the entries since the last end before it that is stored.
async fn store_month_end(conn: &mut PgConnection, ends: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "WITH known AS (SELECT coalesce(max(ends), 0) AS ends FROM payments.month_ends \
             WHERE ends <= $1) \
         INSERT INTO payments.month_ends (ends, account, balance) \
         SELECT $1, account, sum(balance) FROM ( \
             SELECT account, balance FROM payments.month_ends \
             WHERE ends = (SELECT ends FROM known) \
             UNION ALL \
             SELECT split_part(side.account, ':', 1), change \
             FROM payments.entries, LATERAL (VALUES \
                 (debit_account, amount), (credit_account, -amount)) AS side (account, change) \
             WHERE entered_at >= (SELECT ends FROM known) AND entered_at < $1) moved \
         GROUP BY account ORDER BY account ON CONFLICT DO NOTHING",
    )
    .bind(ends)
    .execute(conn)
    .await
    .map(|_| ())
}

/// The digits of a month two to a byte, when it begins and when it ends.
fn month_of(text: &str) -> Option<([u8; 3], i64, i64)> {
    let (year, month) = text.split_once('-').filter(|(year, _)| year.len() == 4)?;
    let digits = parse_hex(format!("{year}{month}").as_bytes())?;
    let month = Month::try_from(month.parse::<u8>().ok()?).ok()?;
    let from = Date::from_calendar_date(year.parse().ok()?, month, 1).ok()?;
    let until = from.checked_add(Duration::days(31))?.replace_day(1).ok()?;
    let start = |day: Date| day.midnight().assume_utc().unix_timestamp();
    Some((digits, start(from), start(until)))
}

#[cfg(test)]
mod tests {
    use super::month_of;

    #[test]
    fn a_month_is_a_year_of_four_digits_and_one_of_twelve() {
        let december = ([0x20, 0x25, 0x12], 1_764_547_200, 1_767_225_600);
        assert_eq!(month_of("2025-12"), Some(december));
        let leap = ([0x20, 0x28, 0x02], 1_832_976_000, 1_835_481_600);
        assert_eq!(month_of("2028-02"), Some(leap));
        for other in [
            "",
            "2025",
            "2025-13",
            "2025-1",
            "202-012",
            "2025-0a",
            "2025-12-01",
        ] {
            assert_eq!(month_of(other), None, "{other}");
        }
    }
}
