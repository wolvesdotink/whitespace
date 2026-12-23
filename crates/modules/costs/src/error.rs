//! Error codes, HTTP statuses and the problem responses built from them.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use tracing::error;
use ws_core::Problem;

/// A machine-readable error code, the `code` member of a problem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Code {
    /// `malformed`: the query has a parameter the route does not take, or
    /// one twice, or `after` is no entry id.
    Malformed,
    /// `invalid_day`: `before` is not a day written as `YYYY-MM-DD`.
    InvalidDay,
    /// `invalid_limit`: `limit` is not a whole number in the route's
    /// range: 1 to 366 days, or 1 to 120 months.
    InvalidLimit,
    /// `invalid_month`: `before` or `month` is not a month written as
    /// `YYYY-MM`.
    InvalidMonth,
    /// `account_deleted`: the hub deleted the caller's account.
    AccountDeleted,
    /// `invalid_entry`: a member of the entry body breaks a rule;
    /// `pointer` names the entry and the member.
    InvalidEntry,
    /// `entry_conflict`: the ledger holds an entry with this id and other
    /// values. An entry cannot change.
    EntryConflict,
}

impl Code {
    /// Every code, for tests and documentation.
    pub const ALL: [Self; 7] = [
        Self::Malformed,
        Self::InvalidDay,
        Self::InvalidLimit,
        Self::InvalidMonth,
        Self::AccountDeleted,
        Self::InvalidEntry,
        Self::EntryConflict,
    ];

    /// The code as it appears in the `code` member of a problem.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Malformed => "malformed",
            Self::InvalidDay => "invalid_day",
            Self::InvalidLimit => "invalid_limit",
            Self::InvalidMonth => "invalid_month",
            Self::AccountDeleted => "account_deleted",
            Self::InvalidEntry => "invalid_entry",
            Self::EntryConflict => "entry_conflict",
        }
    }

    /// The HTTP status of a refusal with this code: 400 for a query that
    /// does not parse, 410 for a deleted caller, 422 for an invalid entry,
    /// 409 for a conflicting entry.
    pub const fn status(self) -> StatusCode {
        match self {
            Self::Malformed | Self::InvalidDay | Self::InvalidLimit | Self::InvalidMonth => {
                StatusCode::BAD_REQUEST
            }
            Self::AccountDeleted => StatusCode::GONE,
            Self::InvalidEntry => StatusCode::UNPROCESSABLE_ENTITY,
            Self::EntryConflict => StatusCode::CONFLICT,
        }
    }
}

/// Everything a route or a handler can fail with.
#[derive(Debug)]
pub(crate) enum Failure {
    /// The request breaks a rule. The client gets the code and the detail.
    Refused { code: Code, detail: &'static str },
    /// An entry of the body breaks a rule. The detail is built at runtime
    /// and `pointer` names the entry and member.
    RefusedEntry {
        code: Code,
        detail: String,
        pointer: String,
    },
    /// A problem from the staff log or another trait.
    Problem(Problem),
    /// The database failed.
    Database(sqlx::Error),
    /// The module's records, or an event, are inconsistent.
    Internal(&'static str),
}

impl Failure {
    /// A refusal with `code`, explained by `detail`.
    pub(crate) const fn refuse(code: Code, detail: &'static str) -> Self {
        Self::Refused { code, detail }
    }
}

impl From<sqlx::Error> for Failure {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

/// For the callers outside a route, who refuse nothing: whatever did not
/// come from the database is a fault of the module.
impl From<Failure> for sqlx::Error {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Database(err) => err,
            Failure::Internal(what) | Failure::Refused { detail: what, .. } => {
                Self::Protocol(what.to_owned())
            }
            Failure::RefusedEntry { detail, .. } => Self::Protocol(detail),
            Failure::Problem(_) => Self::Protocol("a problem".to_owned()),
        }
    }
}

impl From<Problem> for Failure {
    fn from(problem: Problem) -> Self {
        Self::Problem(problem)
    }
}

impl From<ws_core::LookupError> for Failure {
    fn from(error: ws_core::LookupError) -> Self {
        match error {
            ws_core::LookupError::Database(err) => Self::Database(err),
            ws_core::LookupError::Internal(what) => Self::Internal(what),
            ws_core::LookupError::HubKeyUnusable(_) | ws_core::LookupError::Busy => {
                Self::Internal("an account standing lookup failed")
            }
        }
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        match self {
            Self::Refused { code, detail } => Problem::new(code.status())
                .with_code(code.as_str())
                .with_detail(detail)
                .into_response(),
            Self::RefusedEntry {
                code,
                detail,
                pointer,
            } => Problem::new(code.status())
                .with_code(code.as_str())
                .with_detail(&detail)
                .with_pointer(&pointer)
                .into_response(),
            Self::Problem(problem) => problem.into_response(),
            Self::Database(err) => {
                error!(error = %ws_core::loggable_database_error(&err), "costs: database error");
                Problem::new(StatusCode::SERVICE_UNAVAILABLE)
                    .with_detail("The database did not answer.")
                    .into_response()
            }
            Self::Internal(what) => {
                error!(what, "costs: internal error");
                Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_unique_and_every_status_is_a_client_error_or_conflict() {
        let mut names: Vec<&str> = Code::ALL.iter().map(|code| code.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), Code::ALL.len());
        for code in Code::ALL {
            assert!(
                code.status().is_client_error(),
                "{code:?} has status {}",
                code.status()
            );
        }
    }
}
