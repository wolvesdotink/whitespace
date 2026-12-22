//! The HTTP routes of the costs module, mounted under `/costs`.
//!
//! A signed route, the caller's own usage per finished UTC day, which takes
//! no account from the path or the query, so no caller can name another
//! account; an unsigned one, the platform's costs per finished month, the
//! same for everyone; and a staff route that enters cost entries.

use axum::Json;
use std::sync::Arc;

use axum::Extension;
use axum::extract::{DefaultBodyLimit, RawQuery, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::map_response;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use time::Date;
use tracing::error;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AccountStanding, AppState, LimitClass, Problem, SignedRequest, StaffAction, StaffLogEntry,
    StaffRequest, StaffResource, limited, require,
};
use ws_protocol::identity::CanonicalQuery;

use crate::clock::Clock;
use crate::error::{Code, Failure};
use crate::ledger::totals::{EntryKind, cost_per_account, month_totals};
use crate::ledger::{
    Category, Currency, Entry, EntryId, Month, Note, Refusal, RefusalKind, Source, Sourced,
    parse_amount,
};
use crate::{ledger, store};

/// The largest body the usage route reads: none. A body of one byte or
/// more gets 413 before the signature is checked. The cost months route
/// reads no body, so it ignores one, as the hub's other unsigned reads do.
pub const BODY_LIMIT_BYTES: usize = 0;

/// `Cache-Control` of every answer of the usage route. Every answer is
/// about the caller's own usage, so no cache may keep it.
pub const NO_STORE: &str = "no-store";

/// `Cache-Control` of an answer of the cost months: the same for everyone,
/// and it changes only when the operator takes entries in or a month ends,
/// so a cache may keep it for an hour.
pub(crate) const MONTHS_CACHE: &str = "public, max-age=3600";

/// How many months a page of the cost months holds when the request names
/// no `limit`: a year.
pub(crate) const DEFAULT_MONTHS: u32 = 12;

/// How many months a page of the cost months holds at most: ten years.
pub(crate) const MAX_MONTHS: u32 = 120;

/// How many days a page holds when the request names no `limit`.
pub const DEFAULT_DAYS: u32 = 31;

/// How many days a page holds at most.
pub const MAX_DAYS: u32 = 366;

/// The clock the handlers read, as a request extension.
#[derive(Clone)]
struct RouteClock(Arc<dyn Clock>);

/// The most entries one request may hold. A person enters a month, not a
/// year: 10 entries per category, 6 categories, with corrections.
pub(crate) const MAX_ENTRIES_PER_REQUEST: usize = 120;

/// The routes, with the clock the handlers read.
pub(crate) fn router(clock: Arc<dyn Clock>) -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(LimitClass::AccountRead, routes!(get_usage)))
        .layer(map_response(no_store))
        .routes(limited(LimitClass::CostRead, routes!(get_months)))
        .layer(DefaultBodyLimit::max(BODY_LIMIT_BYTES))
        .layer(Extension(RouteClock(clock)))
        .routes(limited(LimitClass::Staff, routes!(post_entries)))
}

async fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(NO_STORE));
    response
}

/// The account standing of the app. A missing one is a wiring mistake,
/// and the route fails closed.
fn standing(state: &AppState) -> Result<&dyn AccountStanding, Failure> {
    state
        .account_standing()
        .ok_or(Failure::Internal("the app has no account standing"))
}

/// The caller's usage on one UTC day. Amounts are whole numbers in
/// decimal digits, as strings, so that large totals keep every digit in
/// JavaScript.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UsageDay {
    /// The UTC day, `YYYY-MM-DD`.
    #[schema(example = "2026-12-16")]
    pub day: String,
    /// Bytes kept on the hub's storage, integrated over the day, in
    /// byte-seconds: 1 GB kept all day is 86,400,000,000,000. Divide by
    /// 86,400 for the average bytes kept that day.
    #[schema(example = "86400000000000")]
    pub stored_byte_seconds: String,
    /// Bytes the hub's storage handed to readers of the objects the
    /// caller uploaded and keeps, to anyone.
    #[schema(example = "52428800")]
    pub served_bytes: String,
    /// Milliseconds of transcoding of the caller's media. Always "0" until
    /// the video pipeline exists.
    #[schema(example = "0")]
    pub transcode_milliseconds: String,
}

/// A page of the caller's usage on finished UTC days, newest day first.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UsagePage {
    /// The finished days with usage, newest first. A day without usage,
    /// and the current UTC day, are left out.
    pub days: Vec<UsageDay>,
    /// The `before` of the next page, or null on the last page.
    pub next_before: Option<String>,
}

fn malformed() -> Failure {
    Failure::refuse(
        Code::Malformed,
        "The query has a parameter this endpoint does not take, or one twice.",
    )
}

/// The raw values of a route's query parameters.
struct Query<'a> {
    before: Option<&'a [u8]>,
    limit: Option<&'a [u8]>,
}

/// The values of `before` and `limit`. Any other parameter, or one of
/// them twice, is refused.
fn query(pairs: &[(Vec<u8>, Vec<u8>)]) -> Result<Query<'_>, Failure> {
    if pairs.len() > 2 {
        return Err(malformed());
    }
    let (mut before, mut limit) = (None, None);
    for (name, value) in pairs {
        let slot = match name.as_slice() {
            b"before" => &mut before,
            b"limit" => &mut limit,
            _ => return Err(malformed()),
        };
        if slot.replace(value.as_slice()).is_some() {
            return Err(malformed());
        }
    }
    Ok(Query { before, limit })
}

fn parse_before(value: Option<&[u8]>) -> Result<Option<Date>, Failure> {
    let Some(value) = value else {
        return Ok(None);
    };
    std::str::from_utf8(value)
        .ok()
        .and_then(ws_core::parse_day)
        .map(Some)
        .ok_or(Failure::refuse(
            Code::InvalidDay,
            "before is a day written as YYYY-MM-DD.",
        ))
}

fn parse_limit(value: Option<&[u8]>) -> Result<u32, Failure> {
    page_limit(
        value,
        DEFAULT_DAYS,
        MAX_DAYS,
        "limit is a whole number from 1 to 366.",
    )
}

/// A page limit: a whole number from 1 to `max` in decimal digits, or
/// `default` without one.
fn page_limit(
    value: Option<&[u8]>,
    default: u32,
    max: u32,
    detail: &'static str,
) -> Result<u32, Failure> {
    let Some(value) = value else {
        return Ok(default);
    };
    let refused = || Failure::refuse(Code::InvalidLimit, detail);
    if value.is_empty() || value.len() > 3 || !value.iter().all(u8::is_ascii_digit) {
        return Err(refused());
    }
    let limit = value
        .iter()
        .fold(0u32, |limit, digit| limit * 10 + u32::from(digit - b'0'));
    if (1..=max).contains(&limit) {
        Ok(limit)
    } else {
        Err(refused())
    }
}

/// Your usage.
///
/// What the caller's account used of the hub, per finished UTC day,
/// newest day first: bytes kept on the hub's storage in byte-seconds,
/// bytes served of the objects it uploaded, and milliseconds of
/// transcoding. Only the account itself can read its usage; the route
/// takes no account id.
///
/// An object that several accounts keep counts in full for each of them
/// as stored bytes, as the storage quota counts it. Bytes served count
/// for the account that uploaded the object while it keeps it, never for
/// an account that only keeps it and never for the reader. The current
/// UTC day is left out until it is over.
///
/// A page holds `limit` days that have usage, 31 by default and 366 at
/// most. Pass `next_before` as `before` for the next page.
#[utoipa::path(
    get,
    path = "/usage",
    tag = "costs",
    params(
        ("before" = Option<String>, Query, description = "Only days before this UTC day, `YYYY-MM-DD`. The current UTC day and later ones are never served."),
        ("limit" = Option<u32>, Query, description = "How many days a page holds, 1 to 366. 31 by default."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The caller's usage on finished UTC days, newest first.", body = UsagePage),
        (
            status = 400,
            description = "`malformed`: the query has another parameter or one twice. \
                           `invalid_day`: `before` is not a day. `invalid_limit`: `limit` is \
                           not a whole number from 1 to 366. Or the signature header does not \
                           parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 410,
            description = "`account_deleted`: the hub deleted the caller's account.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The request has a body. This route takes none.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn get_usage(
    State(state): State<AppState>,
    Extension(RouteClock(clock)): Extension<RouteClock>,
    signed: SignedRequest,
) -> Result<Json<UsagePage>, Failure> {
    let Query { before, limit } = query(signed.query_pairs())?;
    let before = parse_before(before)?;
    let limit = parse_limit(limit)?;
    // Only finished days: the current UTC day and any later one stay out.
    let today = ws_core::day_of(clock.now());
    let before = Some(before.map_or(today, |before| before.min(today)));
    let account = signed.caller().account();
    let page = store::days(state.pool(), standing(&state)?, &account, before, limit).await?;
    Ok(Json(UsagePage {
        days: page
            .days
            .iter()
            .map(|day| UsageDay {
                day: ws_core::format_day(day.day),
                stored_byte_seconds: day.stored_byte_seconds.to_string(),
                served_bytes: day.served_bytes.to_string(),
                transcode_milliseconds: day.transcode_milliseconds.to_string(),
            })
            .collect(),
        next_before: page.next.map(ws_core::format_day),
    }))
}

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
/// Revenue from commissions, support given to the platform, the difference
/// and the share of media served from self-hosted nodes are not served
/// yet: the costs module README says why.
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
async fn get_months(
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
        });
    }
    let body = CostMonths {
        currency: page.currency.map(|c| c.code().to_owned()),
        currency_digits: page.currency.map(ledger::Currency::digits),
        months,
        next_before: page.next.map(|month| month.to_string()),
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

/// One entry of the body of `POST /costs/entries`, with the same members
/// as a line of the operator's file.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewEntry {
    /// 1 to 64 letters, digits, `.`, `_`, `:` or `-`.
    pub id: String,
    /// A cost's month, `YYYY-MM`. A correction leaves it out.
    #[serde(default)]
    pub month: Option<String>,
    /// A cost's category. A correction leaves it out.
    #[serde(default)]
    pub category: Option<String>,
    /// A decimal with exactly the currency's digits after the point.
    pub amount: String,
    /// `EUR`, `USD`, `GBP` or `CHF`, and the ledger's currency once it has
    /// one.
    pub currency: String,
    /// For a correction: the id of the cost it corrects.
    #[serde(default)]
    pub corrects: Option<String>,
    /// Optional, at most 500 characters on one line. Private.
    #[serde(default)]
    pub note: Option<String>,
}

/// The body of `POST /costs/entries`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewEntries {
    /// The entries to take in, 1 to 120.
    pub entries: Vec<NewEntry>,
}

/// What the take-in did.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub(crate) struct EntriesResult {
    /// How many entries the ledger did not hold before.
    pub added: u64,
    /// How many entries the ledger held already with the same values.
    pub already: u64,
}

/// Parses one element of the body into a [`Sourced`] entry, or returns a
/// [`Failure`] that names the entry and the broken member.
fn parse_entry(index: usize, line: &NewEntry) -> Result<Sourced, Failure> {
    let place = format!("entry {index}");
    let pointer = |member: &str| format!("/entries/{index}/{member}");
    let refuse = |member: &str, detail: String| Failure::RefusedEntry {
        code: Code::InvalidEntry,
        detail,
        pointer: pointer(member),
    };
    let id = EntryId::parse(&line.id).ok_or_else(|| {
        refuse(
            "id",
            "id is 1 to 64 letters, digits, dots, underscores, colons or hyphens".to_owned(),
        )
    })?;
    let currency = Currency::parse(&line.currency).ok_or_else(|| {
        let known: Vec<&str> = Currency::ALL.iter().map(|c| c.code()).collect();
        refuse(
            "currency",
            format!("currency is one of {}", known.join(", ")),
        )
    })?;
    let amount = parse_amount(&line.amount, currency.digits())
        .map_err(|detail| refuse("amount", detail.to_owned()))?;
    let note = Note::parse(line.note.as_deref().unwrap_or_default()).ok_or_else(|| {
        refuse(
            "note",
            "note is at most 500 characters, without line breaks or other control characters"
                .to_owned(),
        )
    })?;
    let entry = match (&line.corrects, &line.month, &line.category) {
        (Some(corrects), None, None) => {
            let corrects = EntryId::parse(corrects).ok_or_else(|| {
                refuse("corrects", "corrects names an entry by its id".to_owned())
            })?;
            Entry::correction(id, currency, corrects, amount, note)
                .map_err(|detail| refuse("amount", detail.to_owned()))?
        }
        (Some(_), _, _) => {
            return Err(refuse(
                "corrects",
                "a correction takes the month and category of the entry it corrects: leave out \
                 month and category"
                    .to_owned(),
            ));
        }
        (None, Some(month), Some(category)) => {
            let month = Month::parse(month).ok_or_else(|| {
                refuse(
                    "month",
                    "month is written YYYY-MM, such as 2026-11".to_owned(),
                )
            })?;
            let category = Category::parse(category).ok_or_else(|| {
                let known: Vec<&str> = Category::ALL.iter().map(|c| c.as_str()).collect();
                refuse(
                    "category",
                    format!("category is one of {}", known.join(", ")),
                )
            })?;
            Entry::cost(id, currency, month, category, amount, note)
                .map_err(|detail| refuse("amount", detail.to_owned()))?
        }
        (None, Some(_), None) => {
            return Err(refuse(
                "category",
                "a cost names its month and category".to_owned(),
            ));
        }
        (None, None, _) => {
            return Err(refuse(
                "month",
                "a cost names its month and category".to_owned(),
            ));
        }
    };
    Ok(Sourced { place, entry })
}

/// Enter costs. Requires `enter_costs`.
///
/// A staff member who holds `enter_costs` takes in cost entries under the
/// ledger's rules: every entry of the request or none. An entry already in
/// the ledger with the same values counts as there already. The body holds
/// 1 to 120 entries, each with the members a line of the operator's file
/// has, checked by the same code. The staff log records who entered and
/// when; the entries' ids are in the ledger with the day they were entered.
#[utoipa::path(
    post,
    path = "/entries",
    tag = "costs",
    request_body = NewEntries,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The ledger took in entries now.", body = EntriesResult),
        (status = 200, description = "Every entry was in the ledger already. Nothing changed, and no log entry was written.", body = EntriesResult),
        (status = 400, description = "`malformed`: the body is not JSON of this shape, or holds no entry or more than 120.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `enter_costs` or was revoked before the log entry.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`missing_permission`: the signer does not hold `enter_costs`.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`entry_conflict`: the ledger holds an entry with this id and other values; `pointer` names the entry. An entry cannot change: write a correction.", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`invalid_entry`: a member of one entry breaks a rule; `pointer` names the entry and the member.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn post_entries(
    State(state): State<AppState>,
    staff: StaffRequest<require::EnterCosts>,
) -> Result<Response, Failure> {
    let body: NewEntries = staff.json().map_err(|_| {
        Failure::refuse(
            Code::Malformed,
            "The body is a JSON object with an entries array.",
        )
    })?;
    if body.entries.is_empty() || body.entries.len() > MAX_ENTRIES_PER_REQUEST {
        return Err(Failure::refuse(
            Code::Malformed,
            "entries holds 1 to 120 entries.",
        ));
    }
    let entries: Vec<Sourced> = body
        .entries
        .iter()
        .enumerate()
        .map(|(i, line)| parse_entry(i, line))
        .collect::<Result<Vec<_>, _>>()?;

    let mut tx = state.pool().begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    sqlx::query("LOCK TABLE costs.ledger_entries IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    let result = ledger::store::take_in_on(&mut tx, Source::Manual, &entries)
        .await
        .map_err(|err| match err {
            ledger::store::TakeInError::Refused(refusals) => refusal_to_failure(&refusals),
            ledger::store::TakeInError::Database(err) => Failure::Database(err),
            ledger::store::TakeInError::Internal(what) => Failure::Internal(what),
        })?;
    if result.added > 0 {
        let log = state
            .staff_log()
            .ok_or(Failure::Internal("the app has no staff log"))?;
        log.append(
            &mut tx,
            staff.caller(),
            StaffLogEntry {
                action: StaffAction::CostsEnter,
                resource: StaffResource::Ledger,
            },
        )
        .await?;
    }
    tx.commit().await?;
    let body = EntriesResult {
        added: u64::try_from(result.added).unwrap_or(u64::MAX),
        already: u64::try_from(result.already).unwrap_or(u64::MAX),
    };
    if result.added > 0 {
        Ok((StatusCode::CREATED, Json(body)).into_response())
    } else {
        Ok((StatusCode::OK, Json(body)).into_response())
    }
}

/// Turns the first refusal from the plan into a typed [`Failure`] with a
/// pointer. The plan's places are `entry N` from `parse_entry`, and the
/// plan's refusal kind says which rule was broken. The route gives each
/// kind a fixed sentence with no entry id, no amount and no note.
fn refusal_to_failure(refusals: &[Refusal]) -> Failure {
    let first = match refusals.first() {
        Some(refusal) => refusal,
        None => return Failure::Internal("refused with no reason"),
    };
    let index = first
        .place
        .strip_prefix("entry ")
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(0);
    match first.kind {
        RefusalKind::Conflict => Failure::RefusedEntry {
            code: Code::EntryConflict,
            detail: "The ledger holds an entry with this id and other values. An entry \
                     cannot change: write a correction."
                .to_owned(),
            pointer: format!("/entries/{index}/id"),
        },
        RefusalKind::WrongCurrency => Failure::RefusedEntry {
            code: Code::InvalidEntry,
            detail: "The entry is not in the ledger's currency.".to_owned(),
            pointer: format!("/entries/{index}/currency"),
        },
        RefusalKind::DuplicateId => Failure::RefusedEntry {
            code: Code::InvalidEntry,
            detail: "The same id appears in this request with other values.".to_owned(),
            pointer: format!("/entries/{index}/id"),
        },
        RefusalKind::FutureMonth => Failure::RefusedEntry {
            code: Code::InvalidEntry,
            detail: "The month has not begun yet.".to_owned(),
            pointer: format!("/entries/{index}/month"),
        },
        RefusalKind::UnknownCorrects => Failure::RefusedEntry {
            code: Code::InvalidEntry,
            detail: "The entry it corrects is not in the ledger or in this request.".to_owned(),
            pointer: format!("/entries/{index}/corrects"),
        },
        RefusalKind::CorrectsCorrection => Failure::RefusedEntry {
            code: Code::InvalidEntry,
            detail: "It corrects a correction. Correct the cost that one corrects.".to_owned(),
            pointer: format!("/entries/{index}/corrects"),
        },
        RefusalKind::SumBelowZero => Failure::RefusedEntry {
            code: Code::InvalidEntry,
            detail: "A cost and its corrections would sum to less than zero.".to_owned(),
            pointer: format!("/entries/{index}/amount"),
        },
        RefusalKind::Source => Failure::Internal("the plan refused the source"),
    }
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

    #[test]
    fn a_limit_is_a_number_from_1_to_366() {
        assert_eq!(parse_limit(None).ok(), Some(DEFAULT_DAYS));
        for (text, limit) in [("1", 1), ("366", 366), ("031", 31)] {
            assert_eq!(
                parse_limit(Some(text.as_bytes())).ok(),
                Some(limit),
                "{text}"
            );
        }
        for bad in ["", "0", "367", "999", "1000", "-1", "+1", " 1", "1.0"] {
            assert!(parse_limit(Some(bad.as_bytes())).is_err(), "{bad}");
        }
    }

    #[test]
    fn before_is_a_day() {
        assert!(matches!(parse_before(Some(b"2026-12-16")), Ok(Some(_))));
        for bad in ["2026-12-32", "20261216", "", "2026-12-16T00:00:00Z"] {
            assert!(parse_before(Some(bad.as_bytes())).is_err(), "{bad}");
        }
    }

    /// Each kind of plan refusal gets the right code, pointer and a detail
    /// that holds neither an entry id nor an amount.
    #[test]
    fn a_cost_without_its_month_or_category_points_to_the_missing_member() {
        let line = |month: Option<&str>, category: Option<&str>| NewEntry {
            id: "a".to_owned(),
            month: month.map(str::to_owned),
            category: category.map(str::to_owned),
            corrects: None,
            amount: "1.00".to_owned(),
            currency: "EUR".to_owned(),
            note: None,
        };
        let pointer_of = |line: &NewEntry| match parse_entry(0, line) {
            Err(Failure::RefusedEntry { pointer, .. }) => pointer,
            other => panic!("expected a refused entry, got {other:?}"),
        };
        assert_eq!(
            pointer_of(&line(Some("2024-11"), None)),
            "/entries/0/category"
        );
        assert_eq!(pointer_of(&line(None, Some("other"))), "/entries/0/month");
        assert_eq!(pointer_of(&line(None, None)), "/entries/0/month");
    }

    #[test]
    fn each_refusal_kind_gets_its_code_and_pointer() {
        use crate::ledger::RefusalKind;

        let cases: &[(RefusalKind, &str, &str, &str)] = &[
            (
                RefusalKind::WrongCurrency,
                "invalid_entry",
                "/entries/0/currency",
                "not in the ledger's currency",
            ),
            (
                RefusalKind::SumBelowZero,
                "invalid_entry",
                "/entries/0/amount",
                "less than zero",
            ),
            (
                RefusalKind::DuplicateId,
                "invalid_entry",
                "/entries/0/id",
                "same id",
            ),
            (
                RefusalKind::UnknownCorrects,
                "invalid_entry",
                "/entries/0/corrects",
                "not in the ledger",
            ),
            (
                RefusalKind::Conflict,
                "entry_conflict",
                "/entries/0/id",
                "other values",
            ),
            (
                RefusalKind::FutureMonth,
                "invalid_entry",
                "/entries/0/month",
                "not begun",
            ),
            (
                RefusalKind::CorrectsCorrection,
                "invalid_entry",
                "/entries/0/corrects",
                "correction",
            ),
        ];
        for (kind, expected_code, expected_pointer, detail_contains) in cases {
            let refusals = vec![Refusal::of(
                *kind,
                "entry 0",
                "2024-11-salaries would sum to -1000.00 EUR in this file",
            )];
            let failure = refusal_to_failure(&refusals);
            match &failure {
                Failure::RefusedEntry {
                    code,
                    detail,
                    pointer,
                } => {
                    assert_eq!(code.as_str(), *expected_code, "{kind:?}: wrong code");
                    assert_eq!(pointer, expected_pointer, "{kind:?}: wrong pointer");
                    assert!(
                        detail.contains(detail_contains),
                        "{kind:?}: detail {detail:?} should contain {detail_contains:?}"
                    );
                    assert!(
                        !detail.contains("2024-11-salaries"),
                        "{kind:?}: detail must not hold an entry id: {detail}"
                    );
                    assert!(
                        !detail.contains("1000"),
                        "{kind:?}: detail must not hold an amount: {detail}"
                    );
                }
                _ => panic!("{kind:?}: expected RefusedEntry, got {failure:?}"),
            }
        }
    }
}
