//! `POST /costs/entries` and `GET /costs/entries`: a staff member with
//! `enter_costs` takes in cost entries, and lists those of a month.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use ws_core::{
    AppState, Problem, StaffAction, StaffLogEntry, StaffRequest, StaffResource, require,
};

use crate::error::{Code, Failure};
use crate::ledger::store::{self, ENTRIES_PER_PAGE, TakeInError, begin_take_in, take_in_on};
use crate::ledger::totals::EntryKind;
use crate::ledger::{
    Category, EntryId, Month, NewEntry, Refusal, RefusalKind, Source, Sourced, format_amount,
};

/// The most entries one request may hold. A person enters a month, not a
/// year: 10 entries per category, 6 categories, with corrections.
const MAX_ENTRIES_PER_REQUEST: usize = 120;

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

/// An entry of the ledger, as it was entered.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub(crate) struct CostEntry {
    /// The id, which a correction of this cost names.
    pub id: String,
    /// The category, for a correction that of the cost it corrects.
    pub category: Category,
    /// Whether it is a cost or a correction of one.
    pub kind: EntryKind,
    /// A decimal with the currency's digits after the point.
    pub amount: String,
    /// The ledger's currency.
    pub currency: String,
    /// For a correction: the id of the cost it corrects.
    pub corrects: Option<String>,
    /// The private note, empty without one.
    pub note: String,
    /// The UTC day of the take-in, `YYYY-MM-DD`.
    pub entered_on: String,
}

/// A page of a month's entries.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub(crate) struct CostEntryPage {
    /// The entries, the latest day of a take-in first, then by id downwards.
    pub entries: Vec<CostEntry>,
    /// The `after` of the next page, or null on a page of less than 100.
    pub next_after: Option<String>,
}

/// The entry `new` at `index` of the body. Its place is its JSON pointer.
fn sourced(index: usize, new: &NewEntry) -> Result<Sourced, Failure> {
    let place = format!("/entries/{index}");
    match new.check() {
        Ok(entry) => Ok(Sourced { place, entry }),
        Err(broken) => Err(Failure::RefusedEntry {
            code: Code::InvalidEntry,
            detail: broken.reason,
            pointer: format!("{place}/{}", broken.member),
        }),
    }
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
pub(super) async fn post_entries(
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
    let entries = body
        .entries
        .iter()
        .enumerate()
        .map(|(index, entry)| sourced(index, entry))
        .collect::<Result<Vec<_>, _>>()?;

    let mut tx = begin_take_in(state.pool()).await?;
    let result = take_in_on(&mut tx, Source::Manual, &entries)
        .await
        .map_err(|err| match err {
            TakeInError::Refused(refusals) => refused(&refusals),
            TakeInError::Database(err) => Failure::Database(err),
            TakeInError::Internal(what) => Failure::Internal(what),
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
    let status = if result.added > 0 {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(body)).into_response())
}

/// The entries of a month. Requires `enter_costs`.
///
/// Every cost and correction of the month, the running month too, up to
/// 100 on a page. The ledger does not hold who entered an entry.
#[utoipa::path(
    get,
    path = "/entries",
    tag = "costs",
    security(("whitespace_signature" = [])),
    params(
        ("month" = String, Query, description = "The month, `YYYY-MM`."),
        ("after" = Option<String>, Query, description = "Only the entries after the one with this id: the `next_after` of the page before. An id the ledger does not hold gives an empty page."),
    ),
    responses(
        (status = 200, description = "A page of the month's entries, empty for a month without any.", body = CostEntryPage),
        (status = 400, description = "`invalid_month`: `month` is missing, twice or not a month written as `YYYY-MM`. `malformed`: `after` is twice or no entry id.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`missing_permission`: the signer does not hold `enter_costs`.", body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn get_entries(
    State(state): State<AppState>,
    staff: StaffRequest<require::EnterCosts>,
) -> Result<Json<CostEntryPage>, Failure> {
    let value = |name: &[u8]| match staff.query_values(name).collect::<Vec<_>>()[..] {
        [] => Some(String::new()),
        [value] => String::from_utf8(value.to_vec()).ok(),
        _ => None,
    };
    let month = value(b"month")
        .and_then(|month| Month::parse(&month))
        .ok_or(Failure::refuse(
            Code::InvalidMonth,
            "month is a month written as YYYY-MM.",
        ))?;
    let after = value(b"after")
        .filter(|after| after.is_empty() || EntryId::parse(after).is_some())
        .ok_or(Failure::refuse(Code::Malformed, "after is one entry id."))?;
    let (currency, booked) = store::entries(state.pool(), month, &after).await?;
    let entries = booked
        .into_iter()
        .map(|entry| {
            let currency = currency.ok_or(Failure::Internal("an entry without a currency"))?;
            Ok(CostEntry {
                id: entry.id.as_str().to_owned(),
                category: entry.category,
                kind: match entry.corrects {
                    None => EntryKind::Cost,
                    Some(_) => EntryKind::Correction,
                },
                amount: format_amount(entry.amount.into(), currency.digits()),
                currency: currency.code().to_owned(),
                corrects: entry.corrects.map(|id| id.as_str().to_owned()),
                note: entry.note.as_str().to_owned(),
                entered_on: ws_core::format_day(entry.entered_on),
            })
        })
        .collect::<Result<Vec<_>, Failure>>()?;
    let next_after = entries
        .last()
        .filter(|_| entries.len() == ENTRIES_PER_PAGE)
        .map(|last| last.id.clone());
    Ok(Json(CostEntryPage {
        entries,
        next_after,
    }))
}

/// The answer for the first of the ledger's refusals: a fixed sentence per
/// kind, so it holds no entry id, no amount and no note.
fn refused(refusals: &[Refusal]) -> Failure {
    let Some(first) = refusals.first() else {
        return Failure::Internal("refused with no reason");
    };
    let (code, member, detail) = match first.kind {
        RefusalKind::Conflict => (
            Code::EntryConflict,
            "id",
            "The ledger holds an entry with this id and other values. An entry cannot change: \
             write a correction.",
        ),
        RefusalKind::WrongCurrency => (
            Code::InvalidEntry,
            "currency",
            "The entry is not in the ledger's currency.",
        ),
        RefusalKind::DuplicateId => (
            Code::InvalidEntry,
            "id",
            "The same id appears in this request with other values.",
        ),
        RefusalKind::FutureMonth => (Code::InvalidEntry, "month", "The month has not begun yet."),
        RefusalKind::UnknownCorrects => (
            Code::InvalidEntry,
            "corrects",
            "The entry it corrects is not in the ledger or in this request.",
        ),
        RefusalKind::CorrectsCorrection => (
            Code::InvalidEntry,
            "corrects",
            "It corrects a correction. Correct the cost that one corrects.",
        ),
        RefusalKind::SumBelowZero => (
            Code::InvalidEntry,
            "amount",
            "A cost and its corrections would sum to less than zero.",
        ),
        RefusalKind::Source => return Failure::Internal("the plan refused the source"),
    };
    Failure::RefusedEntry {
        code,
        detail: detail.to_owned(),
        pointer: format!("{}/{member}", first.place),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::Currency;
    use crate::ledger::plan::{Stored, plan};

    #[test]
    fn a_refusal_of_the_ledger_points_to_the_entry_and_its_member() {
        let cost = |id: &str, month: &str, currency: &str| {
            serde_json::json!({"id": id, "month": month, "category": "other",
                               "amount": "1.00", "currency": currency})
        };
        let correction = |id: &str, corrects: &str, amount: &str| {
            serde_json::json!({"id": id, "corrects": corrects,
                               "amount": amount, "currency": "EUR"})
        };
        for (entry, pointer) in [
            (cost("b", "2026-11", "USD"), "/entries/2/currency"),
            (cost("a", "2026-10", "EUR"), "/entries/2/id"),
            (cost("b", "2027-01", "EUR"), "/entries/2/month"),
            (correction("b", "nothing", "1.00"), "/entries/2/corrects"),
            (correction("b", "up", "1.00"), "/entries/2/corrects"),
            // Both corrections of the cost are refused; the first is named.
            (correction("b", "a", "-9.00"), "/entries/1/amount"),
        ] {
            let body = serde_json::json!({"entries": [
                cost("a", "2026-11", "EUR"), correction("up", "a", "1.00"), entry,
            ]});
            let body: NewEntries =
                serde_json::from_value(body).unwrap_or_else(|err| panic!("{err}"));
            let entries: Vec<Sourced> = body
                .entries
                .iter()
                .enumerate()
                .map(|(index, entry)| sourced(index, entry))
                .collect::<Result<_, _>>()
                .unwrap_or_else(|err| panic!("{err:?}"));
            let today = ws_core::parse_day("2026-12-17").unwrap_or_else(|| panic!("a day"));
            let refusals = plan(&Stored::default(), Some(Currency::Eur), &entries, today)
                .err()
                .unwrap_or_default();
            match refused(&refusals) {
                Failure::RefusedEntry {
                    code, pointer: got, ..
                } => assert_eq!((code, got.as_str()), (Code::InvalidEntry, pointer)),
                other => panic!("{pointer}: {other:?}"),
            }
        }
    }
}
