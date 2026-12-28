//! What a module's routes fail with, and the answer each failure gives.

use axum::http::header::RETRY_AFTER;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use tracing::error;

use crate::{
    BUSY, ExportError, HandlerError, LookupError, Problem, Suspended, loggable_database_error,
    signature_rejection,
};

/// The refusal codes of one module, as they appear in the `code` member of
/// a problem.
pub trait RefusalCode: Copy + Send + 'static {
    /// The name of the module, for the log.
    const MODULE: &'static str;
    /// The request does not parse: `malformed`.
    const MALFORMED: Self;
    /// The `cursor` of a list does not parse: `invalid_cursor`.
    const INVALID_CURSOR: Self;
    /// The `limit` of a list is out of range: `invalid_limit`.
    const INVALID_LIMIT: Self;
    /// The hub deleted the caller's account: `account_deleted`.
    const ACCOUNT_DELETED: Self;

    /// The code as it appears in the problem.
    fn as_str(self) -> &'static str;

    /// The HTTP status of a refusal with this code.
    fn status(self) -> StatusCode;
}

/// Everything a route can fail with.
#[derive(Debug)]
pub enum Failure<C> {
    /// The request breaks a rule. The client gets the code and the detail.
    Refused {
        /// Which rule.
        code: C,
        /// The sentence that explains it.
        detail: &'static str,
    },
    /// The caller's account is suspended.
    Suspended(Suspended),
    /// Another module, asked through a trait, gave the answer. It has logged
    /// what was its own failure. A 401, for a device that ended after the
    /// signature was accepted, names the scheme to sign with.
    Answered(Box<Problem>),
    /// The database failed. The client gets a 503.
    Database(sqlx::Error),
    /// Another module could not answer now ([`LookupError::Busy`]). The client
    /// gets a 503 with the code [`BUSY`] and `Retry-After: 1`.
    Busy,
    /// The module's own records are inconsistent. The client gets a 500.
    Internal(&'static str),
}

impl<C> Failure<C> {
    /// A refusal with `code`, explained by `detail`.
    pub const fn refuse(code: C, detail: &'static str) -> Self {
        Self::Refused { code, detail }
    }

    /// The failure of an event handler, as the dispatcher logs it.
    pub fn into_handler_error(self) -> HandlerError {
        match self {
            Self::Database(err) => loggable_database_error(&err).into(),
            Self::Internal(what) => what.into(),
            Self::Refused { .. } | Self::Suspended(_) | Self::Answered(_) | Self::Busy => {
                "a refusal".into()
            }
        }
    }
}

impl<C> From<sqlx::Error> for Failure<C> {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

impl<C> From<Suspended> for Failure<C> {
    fn from(suspended: Suspended) -> Self {
        Self::Suspended(suspended)
    }
}

impl<C> From<Problem> for Failure<C> {
    fn from(problem: Problem) -> Self {
        Self::Answered(Box::new(problem))
    }
}

impl<C> From<LookupError> for Failure<C> {
    fn from(error: LookupError) -> Self {
        match error {
            LookupError::Database(err) => Self::Database(err),
            LookupError::Internal(what) => Self::Internal(what),
            LookupError::HubKeyUnusable(_) => {
                Self::Internal("a lookup of another module found a hub key unusable")
            }
            LookupError::Busy => Self::Busy,
        }
    }
}

impl<C> From<Failure<C>> for ExportError {
    fn from(failure: Failure<C>) -> Self {
        match failure {
            Failure::Database(err) => Self::Database(err),
            Failure::Internal(what) => Self::Internal(what),
            Failure::Refused { .. }
            | Failure::Suspended(_)
            | Failure::Answered(_)
            | Failure::Busy => Self::Internal("a read was refused"),
        }
    }
}

impl<C: RefusalCode> IntoResponse for Failure<C> {
    fn into_response(self) -> Response {
        match self {
            Self::Refused { code, detail } => Problem::new(code.status())
                .with_code(code.as_str())
                .with_detail(detail)
                .into_response(),
            Self::Suspended(suspended) => Problem::from(suspended).into_response(),
            Self::Answered(problem) => signature_rejection(*problem),
            Self::Database(err) => {
                error!(error = %loggable_database_error(&err), "{}: database error", C::MODULE);
                Problem::new(StatusCode::SERVICE_UNAVAILABLE)
                    .with_detail("The database did not answer.")
                    .into_response()
            }
            Self::Busy => {
                let mut response = Problem::new(StatusCode::SERVICE_UNAVAILABLE)
                    .with_code(BUSY)
                    .with_detail("The hub could not answer this now. Ask again.")
                    .into_response();
                let headers = response.headers_mut();
                headers.insert(RETRY_AFTER, HeaderValue::from_static("1"));
                response
            }
            Self::Internal(what) => {
                error!(what, "{}: internal error", C::MODULE);
                Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response()
            }
        }
    }
}
