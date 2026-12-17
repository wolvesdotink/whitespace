//! Error codes, HTTP statuses and the problem responses built from them.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use tracing::error;
use ws_core::Problem;

/// A machine-readable error code, the `code` member of a problem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Code {
    /// `malformed`: the query has a parameter the route does not take, or
    /// one twice.
    Malformed,
    /// `invalid_day`: `before` is not a day written as `YYYY-MM-DD`.
    InvalidDay,
    /// `invalid_limit`: `limit` is not a whole number in the route's
    /// range: 1 to 366 days, or 1 to 120 months.
    InvalidLimit,
    /// `invalid_month`: `before` is not a month written as `YYYY-MM`.
    InvalidMonth,
    /// `account_deleted`: the hub deleted the caller's account.
    AccountDeleted,
}

impl Code {
    /// Every code, for tests and documentation.
    pub const ALL: [Self; 5] = [
        Self::Malformed,
        Self::InvalidDay,
        Self::InvalidLimit,
        Self::InvalidMonth,
        Self::AccountDeleted,
    ];

    /// The code as it appears in the `code` member of a problem.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Malformed => "malformed",
            Self::InvalidDay => "invalid_day",
            Self::InvalidLimit => "invalid_limit",
            Self::InvalidMonth => "invalid_month",
            Self::AccountDeleted => "account_deleted",
        }
    }

    /// The HTTP status of a refusal with this code: 400 for a query that
    /// does not parse, 410 for a deleted caller.
    pub const fn status(self) -> StatusCode {
        match self {
            Self::Malformed | Self::InvalidDay | Self::InvalidLimit | Self::InvalidMonth => {
                StatusCode::BAD_REQUEST
            }
            Self::AccountDeleted => StatusCode::GONE,
        }
    }
}

/// Everything a route or a handler can fail with.
#[derive(Debug)]
pub(crate) enum Failure {
    /// The request breaks a rule. The client gets the code and the detail.
    Refused { code: Code, detail: &'static str },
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
    fn codes_are_unique_and_every_status_is_a_client_error() {
        let mut names: Vec<&str> = Code::ALL.iter().map(|code| code.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), Code::ALL.len());
        for code in Code::ALL {
            assert!(code.status().is_client_error(), "{code:?}");
        }
    }
}
