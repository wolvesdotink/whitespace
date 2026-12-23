//! The HTTP routes of the costs module, mounted under `/costs`.
//!
//! A signed route, the caller's own usage per finished UTC day, or that of an
//! organisation they lead; an unsigned one, the platform's costs per finished month, the
//! same for everyone; and two staff routes that enter cost entries and list
//! those of a month.

mod entries;
mod months;

use std::sync::Arc;

use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderValue, header};
use axum::middleware::map_response;
use axum::response::Response;
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use time::Date;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AccountStanding, ActingRole, AppState, LimitClass, Problem, SignedRequest, limited,
    reading_account,
};

use crate::clock::Clock;
use crate::error::{Code, Failure};
use crate::store;

/// The largest body the usage route reads: none. A body of one byte or
/// more gets 413 before the signature is checked. The cost months route
/// reads no body, so it ignores one, as the hub's other unsigned reads do.
pub const BODY_LIMIT_BYTES: usize = 0;

/// `Cache-Control` of every answer of the usage route. Every answer is
/// about the caller's own usage, so no cache may keep it.
pub const NO_STORE: &str = "no-store";

/// How many days a page holds when the request names no `limit`.
pub const DEFAULT_DAYS: u32 = 31;

/// How many days a page holds at most.
pub const MAX_DAYS: u32 = 366;

/// The clock the handlers read, as a request extension.
#[derive(Clone)]
struct RouteClock(Arc<dyn Clock>);

/// The routes, with the clock the handlers read.
pub(crate) fn router(clock: Arc<dyn Clock>) -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(LimitClass::AccountRead, routes!(get_usage)))
        .layer(map_response(no_store))
        .routes(limited(LimitClass::CostRead, routes!(months::get_months)))
        .layer(DefaultBodyLimit::max(BODY_LIMIT_BYTES))
        .layer(Extension(RouteClock(clock)))
        .routes(limited(
            LimitClass::Staff,
            routes!(entries::get_entries, entries::post_entries),
        ))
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
    /// Milliseconds a server worked on smaller versions of the caller's
    /// videos. Always "0" on a hub without such a server.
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

/// The values of `before` and `limit`. Any other parameter but the
/// `organisation` of [`reading_account`], or one of them twice, is refused.
fn query(pairs: &[(Vec<u8>, Vec<u8>)]) -> Result<Query<'_>, Failure> {
    if pairs.len() > 3 {
        return Err(malformed());
    }
    let (mut before, mut limit) = (None, None);
    for (name, value) in pairs {
        let slot = match name.as_slice() {
            b"before" => &mut before,
            b"limit" => &mut limit,
            b"organisation" => continue,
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
/// transcoding. Only the account itself can read its usage, and the owners
/// and admins of an organisation that has a voice key read the organisation's.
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
        ("organisation" = Option<String>, Query, description = "The usage of this organisation, 32 lowercase hex digits, instead of the caller's."),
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
        (status = 404, description = "`organisation_not_found`: the caller is no owner or admin of an organisation with this id that has a voice key.", body = Problem, content_type = "application/problem+json"),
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
    let account = reading_account(&state, &signed, ActingRole::Admin).await?;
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
