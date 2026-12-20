//! Error codes of staff requests and the problem responses built from them.

use axum::http::StatusCode;
use tracing::error;
use ws_core::{Problem, loggable_database_error};

/// A machine-readable error code, the `code` member of a problem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Code {
    /// `not_staff`: the request is not signed by a current staff key. One
    /// answer for every reason before the signature verifies, so it tells
    /// nobody which keys are staff keys.
    NotStaff,
    /// `not_yet_valid`: the signature's time is more than the clock skew
    /// ahead of the hub's.
    NotYetValid,
    /// `expired`: the signature's time is more than the clock skew behind
    /// the hub's.
    Expired,
    /// `replayed`: the hub accepted a request with this key and nonce
    /// already.
    Replayed,
    /// `missing_permission`: the staff member holds no role with the
    /// permission the route requires.
    MissingPermission,
}

impl Code {
    /// The code as it appears in the `code` member of a problem.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotStaff => "not_staff",
            Self::NotYetValid => "not_yet_valid",
            Self::Expired => "expired",
            Self::Replayed => "replayed",
            Self::MissingPermission => "missing_permission",
        }
    }

    const fn detail(self) -> &'static str {
        match self {
            Self::NotStaff => "The request is not signed by a current staff key.",
            Self::NotYetValid => "The signature's time is ahead of the hub's clock.",
            Self::Expired => "The signature's time is too far behind the hub's clock.",
            Self::Replayed => "The hub accepted this request already. Sign it again.",
            Self::MissingPermission => "No role of the signer holds the permission.",
        }
    }
}

/// Everything verifying a staff request can fail with.
#[derive(Debug)]
pub(crate) enum Failure {
    /// The request is refused with this code.
    Refused(Code),
    /// The database failed.
    Database(sqlx::Error),
    /// The module's records are inconsistent.
    Internal(&'static str),
}

impl From<sqlx::Error> for Failure {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

impl From<Failure> for Problem {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Refused(code) => {
                let status = match code {
                    Code::MissingPermission => StatusCode::FORBIDDEN,
                    Code::NotStaff | Code::NotYetValid | Code::Expired | Code::Replayed => {
                        StatusCode::UNAUTHORIZED
                    }
                };
                Problem::new(status)
                    .with_code(code.as_str())
                    .with_detail(code.detail())
            }
            Failure::Database(err) => {
                error!(
                    error = loggable_database_error(&err),
                    "staff request failed"
                );
                Problem::new(StatusCode::INTERNAL_SERVER_ERROR)
            }
            Failure::Internal(what) => {
                error!(what, "staff records are inconsistent");
                Problem::new(StatusCode::INTERNAL_SERVER_ERROR)
            }
        }
    }
}
