//! Error codes, HTTP statuses and the problem responses built from them.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use tracing::error;
use ws_core::{LookupError, Problem};

/// A machine-readable error code, the `code` member of a problem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Code {
    /// `malformed`: a path or query that does not parse.
    Malformed,
    /// `unknown_key`: the hub has no record of the device key, or a root key
    /// change of its account left it out. A verifier treats it as no answer
    /// (sections 7.1 and 13 of the directory protocol).
    UnknownKey,
    /// `unknown_account`: the account does not exist.
    UnknownAccount,
    /// `unknown_provider`: the hub answers for no provider with this id.
    UnknownProvider,
    /// `hub_key_unusable`: this process cannot serve directory answers
    /// with its current configuration or key (503).
    HubKeyUnusable,
    /// `busy`: the hub could not finish this lookup within its work limit
    /// (503 with `Retry-After`).
    Busy,
}

impl Code {
    /// Every code, for tests and documentation.
    pub const ALL: [Self; 6] = [
        Self::Malformed,
        Self::UnknownKey,
        Self::UnknownAccount,
        Self::UnknownProvider,
        Self::HubKeyUnusable,
        Self::Busy,
    ];

    /// The code as it appears in the `code` member of a problem.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Malformed => "malformed",
            Self::UnknownKey => "unknown_key",
            Self::UnknownAccount => "unknown_account",
            Self::UnknownProvider => "unknown_provider",
            Self::HubKeyUnusable => ws_core::HUB_KEY_UNUSABLE,
            Self::Busy => ws_core::BUSY,
        }
    }

    /// The HTTP status of a refusal with this code.
    pub const fn status(self) -> StatusCode {
        match self {
            Self::Malformed => StatusCode::BAD_REQUEST,
            Self::UnknownKey | Self::UnknownAccount | Self::UnknownProvider => {
                StatusCode::NOT_FOUND
            }
            Self::HubKeyUnusable | Self::Busy => StatusCode::SERVICE_UNAVAILABLE,
        }
    }
}

/// Everything a route or a lookup can fail with.
#[derive(Debug)]
pub(crate) enum Failure {
    /// The request asks for something the hub cannot answer.
    Refused { code: Code, detail: &'static str },
    /// This process cannot serve with its current configuration or key.
    /// The text says why, for the log.
    HubKeyUnusable(String),
    /// The hub could not finish this lookup within its work limit. Ask
    /// again.
    Busy,
    /// The database failed.
    Database(sqlx::Error),
    /// The records are inconsistent, or the app is wired wrong.
    Internal(&'static str),
}

impl Failure {
    pub(crate) const fn refuse(code: Code, detail: &'static str) -> Self {
        Self::Refused { code, detail }
    }
}

impl From<sqlx::Error> for Failure {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

impl From<LookupError> for Failure {
    fn from(error: LookupError) -> Self {
        match error {
            LookupError::Database(err) => Self::Database(err),
            LookupError::Internal(what) => Self::Internal(what),
            LookupError::HubKeyUnusable(why) => Self::HubKeyUnusable(why),
            LookupError::Busy => Self::Busy,
        }
    }
}

impl From<Failure> for LookupError {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Database(err) => Self::Database(err),
            Failure::Internal(what) => Self::Internal(what),
            Failure::HubKeyUnusable(why) => Self::HubKeyUnusable(why),
            Failure::Busy => Self::Busy,
            Failure::Refused { .. } => Self::Internal("a directory lookup was refused"),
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
            Self::HubKeyUnusable(why) => {
                error!(
                    why,
                    "directory: this process cannot serve with its configuration or key"
                );
                let code = Code::HubKeyUnusable;
                Problem::new(code.status())
                    .with_code(code.as_str())
                    .with_detail(
                        "This process cannot serve directory answers with its current \
                         configuration or key.",
                    )
                    .into_response()
            }
            Self::Busy => {
                let code = Code::Busy;
                let mut response = Problem::new(code.status())
                    .with_code(code.as_str())
                    .with_detail(
                        "The hub could not finish this lookup within its work limit. Ask again.",
                    )
                    .into_response();
                response.headers_mut().insert(
                    axum::http::header::RETRY_AFTER,
                    axum::http::HeaderValue::from_static("1"),
                );
                response
            }
            Self::Database(err) => {
                error!(error = %err, "directory: database error");
                Problem::new(StatusCode::SERVICE_UNAVAILABLE)
                    .with_detail("The database did not answer.")
                    .into_response()
            }
            Self::Internal(what) => {
                error!(what, "directory: internal error");
                Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_unique() {
        let mut names: Vec<&str> = Code::ALL.iter().map(|code| code.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), Code::ALL.len());
    }
}
