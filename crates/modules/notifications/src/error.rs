//! Error codes, HTTP statuses and the problem responses built from them.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use tracing::error;
use ws_core::{LookupError, Problem};

/// A machine-readable error code, the `code` member of a problem. The
/// README says when each is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Code {
    Malformed,
    InvalidCursor,
    PushKindUnavailable,
    PushAddressRefused,
    Revoked,
}

impl Code {
    /// The code as it appears in the `code` member of a problem.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Malformed => "malformed",
            Self::InvalidCursor => "invalid_cursor",
            Self::PushKindUnavailable => "push_kind_unavailable",
            Self::PushAddressRefused => "push_address_refused",
            Self::Revoked => "revoked",
        }
    }

    const fn status(self) -> StatusCode {
        match self {
            Self::Malformed | Self::InvalidCursor => StatusCode::BAD_REQUEST,
            Self::PushKindUnavailable | Self::PushAddressRefused => {
                StatusCode::UNPROCESSABLE_ENTITY
            }
            Self::Revoked => StatusCode::CONFLICT,
        }
    }
}

/// Why a request or a delivery failed.
#[derive(Debug)]
pub(crate) enum Failure {
    /// The request is refused with `code` and its status.
    Refused { code: Code, detail: &'static str },
    /// A problem made elsewhere, for a caller who does not act for the
    /// organisation they name.
    Problem(Problem),
    /// The database failed.
    Database(sqlx::Error),
    /// The records are inconsistent, or the app is wired wrong.
    Internal(&'static str),
}

impl From<sqlx::Error> for Failure {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

impl From<Problem> for Failure {
    fn from(problem: Problem) -> Self {
        Self::Problem(problem)
    }
}

impl From<LookupError> for Failure {
    fn from(error: LookupError) -> Self {
        match error {
            LookupError::Database(err) => Self::Database(err),
            LookupError::Internal(what) => Self::Internal(what),
            LookupError::HubKeyUnusable(_) | LookupError::Busy => {
                Self::Internal("a lookup of another module failed otherwise")
            }
        }
    }
}

/// What a log line may say about a failure: its kind, and for a database
/// error only its SQLSTATE, since a message can quote an account id.
pub(crate) fn loggable(failure: &Failure) -> String {
    match failure {
        Failure::Refused { code, .. } => code.as_str().to_owned(),
        Failure::Problem(problem) => problem.code().unwrap_or("a problem").to_owned(),
        Failure::Database(err) => ws_core::loggable_database_error(err).to_string(),
        Failure::Internal(what) => (*what).to_owned(),
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        match self {
            Self::Refused { code, detail } => Problem::new(code.status())
                .with_code(code.as_str())
                .with_detail(detail)
                .into_response(),
            Self::Problem(problem) => problem.into_response(),
            Self::Database(err) => {
                error!(error = %ws_core::loggable_database_error(&err), "notifications: database error");
                Problem::new(StatusCode::SERVICE_UNAVAILABLE)
                    .with_detail("The database did not answer.")
                    .into_response()
            }
            Self::Internal(what) => {
                error!(what, "notifications: internal error");
                Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response()
            }
        }
    }
}
