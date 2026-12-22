//! `GET /costs/months`: the platform's costs per finished month, the same
//! for everyone and without a signature.

use axum::extract::{RawQuery, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use tracing::error;
use utoipa::ToSchema;
use ws_core::{AppState, Problem};
use ws_protocol::identity::CanonicalQuery;

use super::{Query, RouteClock, malformed, page_limit, query};
use crate::commission::{CEILING, InForce, MonthPayments, RESERVE_MONTHS};
use crate::error::{Code, Failure};
use crate::ledger::totals::{EntryKind, cost_per_account, month_totals};
use crate::ledger::{self, Category, Month};

/// `Cache-Control` of an answer of the cost months: the same for everyone,
/// and it changes only when the operator takes entries in or a month ends,
/// so a cache may keep it for an hour.
const MONTHS_CACHE: &str = "public, max-age=3600";

/// How many months a page of the cost months holds when the request names
/// no `limit`: a year.
const DEFAULT_MONTHS: u32 = 12;

/// How many months a page of the cost months holds at most: ten years.
const MAX_MONTHS: u32 = 120;

/// What a category cost in a month.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub(crate) struct CategoryCost {
    /// The category.
    pub category: Category,
    /// The sum of the category's entries in the month, corrections
    /// included, in minor units of `currency`, as decimal digits.
    #[schema(example = "18240")]
    pub amount_minor: String,
}

/// The entries of one category and kind in a month that take-ins entered on
/// one UTC day, summed.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub(crate) struct CostEntered {
    /// The category of the entries.
    pub category: Category,
    /// Whether they are costs or corrections of costs.
    pub kind: EntryKind,
    /// The UTC day of their take-in, `YYYY-MM-DD`, by the database's clock,
    /// and never a day before an earlier take-in.
    #[schema(example = "2026-12-03")]
    pub entered_on: String,
    /// Their sum in minor units of `currency`, as decimal digits with a
    /// `-` for a fall. It is part of the category's `amount_minor`.
    #[schema(example = "-2000")]
    pub amount_minor: String,
    /// How many entries the sum holds. With 1, `amount_minor` is that one
    /// entry's amount.
    #[schema(example = 1)]
    pub entries: u64,
}

/// The payments of a month that is over. All but the difference, which follows
/// a late cost, never change: a refund, a dispute or a win counts in the month
/// it happens in, so an amount can fall below zero. An amount is null while it
/// waits, because it could show what one person gave or got: then the first
/// later month that can show it holds it too.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub(crate) struct CostMonthPayments {
    /// The charges that carry the commission. Null exactly when
    /// `commission_minor` is.
    #[schema(example = "1200000")]
    pub volume_minor: Option<String>,
    /// The commission earned, less what was given back.
    #[schema(example = "120000")]
    pub commission_minor: Option<String>,
    /// Support given to the platform, before fees.
    #[schema(example = "30000")]
    pub support_minor: Option<String>,
    /// What the platform bore itself: fees, losses and disputes.
    #[schema(example = "2300")]
    pub borne_minor: Option<String>,
    /// `commission_minor` plus `support_minor`, less `borne_minor` and
    /// `total_cost_minor`, without the amounts that wait.
    #[schema(example = "-390540")]
    pub difference_minor: String,
}

/// The commission rate in force.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub(crate) struct CommissionInForce {
    /// The rate in hundredths of a percent.
    #[schema(example = 1000)]
    pub rate_basis_points: i16,
    /// The highest rate possible.
    pub ceiling_basis_points: i16,
    /// How many months of costs the reserve is to hold.
    #[schema(example = 6)]
    pub reserve_months: i16,
    /// The first of the three months the next rate comes from, `YYYY-MM`.
    pub next_quarter: String,
    /// The UTC day from which the next rate can be set, `YYYY-MM-DD`. It is
    /// set once each month of that quarter has a cost, and this rate stays
    /// until then.
    #[schema(example = "2027-04-15")]
    pub next_from: String,
    /// The numbers that produced the rate. Null until the first quarter was
    /// calculated: the rate starts at the ceiling.
    pub calculation: Option<RateCalculation>,
}

/// The numbers that produced a rate, from one finished quarter. They never
/// change. An amount that waits in a month is not in them.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub(crate) struct RateCalculation {
    /// The first of the quarter's three months, `YYYY-MM`.
    #[schema(example = "2026-10")]
    pub quarter: String,
    /// The UTC day since when the rate applies, `YYYY-MM-DD`.
    #[schema(example = "2027-01-15")]
    pub since: String,
    /// The costs of the quarter, as entered by that day.
    pub costs_minor: String,
    /// What the platform bore itself in the quarter.
    pub borne_minor: String,
    /// What entries for earlier quarters changed after their rate was set.
    pub late_costs_minor: String,
    /// The commission of the quarter.
    pub commission_minor: String,
    /// Support given to the platform in the quarter.
    pub support_minor: String,
    /// The reserve at the start of the quarter.
    pub reserve_before_minor: String,
    /// What the founders paid, because the income and the reserve did not
    /// cover the costs.
    pub founders_minor: String,
    /// The reserve at the end: `reserve_before_minor`, `commission_minor`,
    /// `support_minor` and `founders_minor`, less `costs_minor`,
    /// `borne_minor` and `late_costs_minor`.
    pub reserve_minor: String,
    /// What the reserve is to hold: `reserve_months` months of the quarter's
    /// `costs_minor` and `borne_minor`, rounded down.
    pub reserve_target_minor: String,
    /// `reserve_target_minor` less `reserve_minor`. Below zero, the reserve
    /// holds more than it is to, which lowers the rate.
    pub reserve_top_up_minor: String,
    /// What the commission has to bring: `costs_minor`, `borne_minor` and
    /// `reserve_top_up_minor`, less `support_minor`.
    pub needed_minor: String,
    /// The charges of the quarter that carry the commission. The rate is
    /// `needed_minor` divided by it, rounded down to a hundredth of a
    /// percent, at least zero and at most the ceiling.
    pub volume_minor: String,
}

/// What the platform cost in one finished month. Its amounts are decimal
/// strings that can pass 2^53: parse them as big integers.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub(crate) struct CostMonth {
    /// The month, `YYYY-MM`.
    #[schema(example = "2026-11")]
    pub month: String,
    /// The sum of every entry of the month, corrections included, in minor
    /// units of `currency`, as decimal digits. It is the sum of
    /// `categories`.
    #[schema(example = "318240")]
    pub total_cost_minor: String,
    /// Each category with at least one entry in the month, in a fixed
    /// order. A category that is not listed has no entry; that does not
    /// say it cost nothing.
    pub categories: Vec<CategoryCost>,
    /// Every entry of the month, costs and corrections, summed per
    /// category, kind and the UTC day of the take-in, oldest day first,
    /// then costs before corrections, then in the order of `categories`.
    /// The day of a take-in is never before an earlier take-in, so the rows
    /// up to a day are the month as it stood at the end of that day. A cost
    /// entered late shows as a row of its day, and a second take-in on a
    /// day already listed shows as a changed sum and number of entries of
    /// that day's rows, or as a new row of that day.
    pub entered: Vec<CostEntered>,
    /// The UTC day of the take-in of the month's latest entry, `YYYY-MM-DD`:
    /// the `entered_on` of the last row of `entered`. It never goes back.
    #[schema(example = "2026-12-03")]
    pub last_entered_on: String,
    /// How many accounts the hub held, created and not deleted, when it
    /// closed the month: counted once on `accounts_counted_on`, and never
    /// changed. Null if the hub did not close the month while it ran in
    /// the month after.
    #[schema(example = 1200)]
    pub accounts_at_close: Option<u64>,
    /// The UTC day the hub counted `accounts_at_close`, `YYYY-MM-DD`, in
    /// the month after; null with it.
    #[schema(example = "2026-12-01")]
    pub accounts_counted_on: Option<String>,
    /// `total_cost_minor` divided by `accounts_at_close`, rounded to the
    /// nearest minor unit, a half up. Null without accounts.
    #[schema(example = "265")]
    pub cost_per_account_minor: Option<String>,
    /// The payments of the month. Null on a hub that took none by then, and
    /// until the second day after the month.
    pub payments: Option<CostMonthPayments>,
}

/// A page of the platform's costs per finished month, newest first.
///
/// Every amount is a string of decimal digits in minor units, with a `-`
/// for a fall. A sum can pass 2^53, which a JavaScript `Number` rounds, so a
/// client parses the strings as big integers.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub(crate) struct CostMonths {
    /// The ISO 4217 code of every amount of the ledger. Null while the
    /// ledger holds no entry.
    #[schema(example = "EUR")]
    pub currency: Option<String>,
    /// How many digits of an amount follow the point: a unit of
    /// `currency` is 10^`currency_digits` minor units. Null with
    /// `currency`.
    #[schema(example = 2)]
    pub currency_digits: Option<u32>,
    /// The finished months with at least one ledger entry, newest first.
    pub months: Vec<CostMonth>,
    /// The `before` of the next page, or null on the last page.
    pub next_before: Option<String>,
    /// The commission rate. Null on a hub that takes no payments.
    pub commission: Option<CommissionInForce>,
}

/// The payments of a month whose costs come to `total`.
fn payments(paid: &MonthPayments, total: i128) -> CostMonthPayments {
    let text = |amount: Option<i64>| amount.map(|amount| amount.to_string());
    let shown = |amount: Option<i64>| i128::from(amount.unwrap_or(0));
    let income = shown(paid.commission) + shown(paid.support);
    CostMonthPayments {
        volume_minor: text(paid.volume),
        commission_minor: text(paid.commission),
        support_minor: text(paid.support),
        borne_minor: text(paid.borne),
        difference_minor: (income - shown(paid.borne) - total).to_string(),
    }
}

/// The rate in force, which is the ceiling before the first calculation.
fn in_force(rate: InForce) -> CommissionInForce {
    let InForce { calculation, next } = rate;
    let (next_quarter, next_from) = next;
    let numbers = calculation.as_ref();
    CommissionInForce {
        rate_basis_points: numbers.map_or(CEILING, |c| c.rate),
        ceiling_basis_points: numbers.map_or(CEILING, |c| c.ceiling),
        reserve_months: numbers.map_or(RESERVE_MONTHS, |c| c.reserve_months),
        next_quarter: Month::of(next_quarter).to_string(),
        next_from: ws_core::format_day(next_from),
        calculation: calculation.map(|c| RateCalculation {
            quarter: c.quarter.chars().take("YYYY-MM".len()).collect(),
            since: c.set_on,
            costs_minor: c.costs.to_string(),
            borne_minor: c.borne.to_string(),
            late_costs_minor: c.late_costs.to_string(),
            commission_minor: c.commission.to_string(),
            support_minor: c.support.to_string(),
            reserve_before_minor: c.reserve_before.to_string(),
            founders_minor: c.founders.to_string(),
            reserve_minor: c.reserve.to_string(),
            reserve_target_minor: c.reserve_target.to_string(),
            reserve_top_up_minor: (c.reserve_target - c.reserve).to_string(),
            needed_minor: c.needed.to_string(),
            volume_minor: c.volume.to_string(),
        }),
    }
}

fn parse_month(value: Option<&[u8]>) -> Result<Option<Month>, Failure> {
    let Some(value) = value else {
        return Ok(None);
    };
    std::str::from_utf8(value)
        .ok()
        .and_then(Month::parse)
        .map(Some)
        .ok_or(Failure::refuse(
            Code::InvalidMonth,
            "before is a month written as YYYY-MM.",
        ))
}

/// The platform's costs.
///
/// What the platform paid per finished month, from its cost ledger: the
/// total, each category, every entry summed per category, kind and the
/// day of its take-in, the number
/// of accounts when the month closed, and the cost per account. The same
/// for every caller, without a signature. Amounts are whole minor units of
/// `currency`, as decimal digits that can pass 2^53: parse them as big
/// integers. Single entries and their notes are not
/// served.
///
/// Only months that are over, by the hub's UTC clock, and that have at
/// least one entry are served, newest first. A page holds `limit` months,
/// 12 by default and 120 at most. Pass `next_before` as `before` for the
/// next page.
///
/// On a hub that takes payments each month also has its commission, the
/// support given to the platform, what the platform bore itself and the
/// difference, and the answer has the commission rate with the numbers that
/// produced it. An amount that could show what one person gave or got waits
/// for a later month.
///
/// The share of media served from self-hosted nodes is not served yet: the
/// costs module README says why.
#[utoipa::path(
    get,
    path = "/months",
    tag = "costs",
    params(
        ("before" = Option<String>, Query, description = "Only months before this one, `YYYY-MM`. The current month and later ones are never served."),
        ("limit" = Option<u32>, Query, description = "How many months a page holds, 1 to 120. 12 by default."),
    ),
    responses(
        (status = 200, description = "The platform's costs per finished month, newest first. `Cache-Control: public, max-age=3600`.", body = CostMonths),
        (
            status = 400,
            description = "`malformed`: the query does not parse, has another parameter or one \
                           twice. `invalid_month`: `before` is not a month. `invalid_limit`: \
                           `limit` is not a whole number from 1 to 120.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
pub(super) async fn get_months(
    State(state): State<AppState>,
    Extension(RouteClock(clock)): Extension<RouteClock>,
    raw: RawQuery,
) -> Result<Response, Failure> {
    let pairs =
        CanonicalQuery::parse(raw.0.as_deref().unwrap_or_default()).map_err(|_| malformed())?;
    let Query { before, limit } = query(pairs.pairs())?;
    let before = parse_month(before)?;
    let limit = page_limit(
        limit,
        DEFAULT_MONTHS,
        MAX_MONTHS,
        "limit is a whole number from 1 to 120.",
    )?;
    // Only finished months: the current one and any later one stay out.
    let current = Month::of(ws_core::day_of(clock.now()));
    let before = before.map_or(current, |before| before.min(current));
    let page = ledger::store::months(state.pool(), before, limit).await?;
    let mut months = Vec::with_capacity(page.months.len());
    for ledger::store::LedgerMonth {
        month,
        entered,
        accounts: count,
        payments: paid,
    } in &page.months
    {
        let totals = month_totals(entered)
            .remove(month)
            .ok_or(Failure::Internal("a ledger month without entries"))?;
        // The ledger's rules keep every cost and its corrections at zero or
        // more, so every category and the total too. Anything below zero is
        // a broken ledger, not a month to serve.
        let below_zero = || {
            error!(%month, "costs: a ledger month sums to less than zero");
            Failure::Internal("a ledger month that sums to less than zero")
        };
        if totals.categories.values().any(|amount| *amount < 0) {
            return Err(below_zero());
        }
        let total = u128::try_from(totals.total()).map_err(|_| below_zero())?;
        let last_entered_on = totals
            .last_entered_on()
            .ok_or(Failure::Internal("a ledger month without entries"))?;
        months.push(CostMonth {
            month: month.to_string(),
            total_cost_minor: total.to_string(),
            categories: totals
                .categories
                .iter()
                .map(|(category, amount)| CategoryCost {
                    category: *category,
                    amount_minor: amount.to_string(),
                })
                .collect(),
            entered: totals
                .entered
                .iter()
                .map(|((on, kind, category), (amount, entries))| CostEntered {
                    category: *category,
                    kind: *kind,
                    entered_on: ws_core::format_day(*on),
                    amount_minor: amount.to_string(),
                    entries: *entries,
                })
                .collect(),
            last_entered_on: ws_core::format_day(last_entered_on),
            accounts_at_close: count.map(|(accounts, _)| accounts),
            accounts_counted_on: count.map(|(_, on)| ws_core::format_day(on)),
            cost_per_account_minor: count
                .and_then(|(accounts, _)| cost_per_account(total, accounts))
                .map(|cost| cost.to_string()),
            payments: paid.as_ref().map(|paid| payments(paid, totals.total())),
        });
    }
    let body = CostMonths {
        currency: page.currency.map(|c| c.code().to_owned()),
        currency_digits: page.currency.map(ledger::Currency::digits),
        months,
        next_before: page.next.map(|month| month.to_string()),
        commission: page.commission.map(in_force),
    };
    Ok((
        [(
            header::CACHE_CONTROL,
            HeaderValue::from_static(MONTHS_CACHE),
        )],
        Json(body),
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn before_is_a_month() {
        assert!(matches!(parse_month(Some(b"2026-11")), Ok(Some(_))));
        for bad in ["2026-13", "2026-11-01", "", "202611"] {
            assert!(parse_month(Some(bad.as_bytes())).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_months_limit_is_a_number_from_1_to_120() {
        let limit = |value: Option<&[u8]>| page_limit(value, DEFAULT_MONTHS, MAX_MONTHS, "");
        assert_eq!(limit(None).ok(), Some(12));
        assert_eq!(limit(Some(b"120")).ok(), Some(120));
        assert_eq!(limit(Some(b"1")).ok(), Some(1));
        for bad in ["0", "121", "", "1.5"] {
            assert!(limit(Some(bad.as_bytes())).is_err(), "{bad}");
        }
    }
}
