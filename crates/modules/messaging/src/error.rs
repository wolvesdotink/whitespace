//! Error codes of the messaging module.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use ws_core::Problem;

/// Every code the messaging module uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    /// The request is syntactically wrong.
    Malformed,
    /// The caller's account was deleted.
    AccountDeleted,
    /// A key package failed one of the seven checks of section 6.1.
    InvalidKeyPackage,
    /// The batch exceeds the per-request limit.
    BatchTooLarge,
    /// The device already has the most key packages the hub stores.
    DevicePackageLimitReached,
    /// An 11th device tried to publish key packages.
    TooManyDevices,
    /// The target is unreachable: a block, a missing or deleted account,
    /// or no key packages.
    NotReachable,
    /// A referenced key package does not exist or is not the caller's.
    PackageNotFound,
}

impl Code {
    /// The string sent in the problem.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Malformed => "malformed",
            Self::AccountDeleted => "account_deleted",
            Self::InvalidKeyPackage => "invalid_key_package",
            Self::BatchTooLarge => "batch_too_large",
            Self::DevicePackageLimitReached => "device_package_limit_reached",
            Self::TooManyDevices => "too_many_devices",
            Self::NotReachable => "not_reachable",
            Self::PackageNotFound => "package_not_found",
        }
    }

    /// The HTTP status of this code.
    pub const fn status(self) -> StatusCode {
        match self {
            Self::Malformed | Self::BatchTooLarge => StatusCode::BAD_REQUEST,
            Self::AccountDeleted => StatusCode::GONE,
            Self::InvalidKeyPackage => StatusCode::UNPROCESSABLE_ENTITY,
            Self::DevicePackageLimitReached
            | Self::TooManyDevices => StatusCode::CONFLICT,
            Self::NotReachable => StatusCode::OK,
            Self::PackageNotFound => StatusCode::NOT_FOUND,
        }
    }
}

/// An error of the messaging module.
#[derive(Debug)]
pub enum Failure {
    /// A refusal with a code and a human sentence.
    Refuse(Code, &'static str),
    /// A database error.
    Database(sqlx::Error),
    /// An internal error that should not happen.
    Internal(&'static str),
}

impl Failure {
    /// A refusal.
    pub fn refuse(code: Code, detail: &'static str) -> Self {
        Self::Refuse(code, detail)
    }
}

impl From<sqlx::Error> for Failure {
    fn from(err: sqlx::Error) -> Self {
        Self::Database(err)
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        match self {
            Self::Refuse(code, detail) => Problem::new(code.status())
                .with_code(code.as_str())
                .with_detail(detail)
                .into_response(),
            Self::Database(err) => {
                tracing::error!(error = %err, "database error in messaging");
                Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response()
            }
            Self::Internal(what) => {
                tracing::error!(what, "internal error in messaging");
                Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response()
            }
        }
    }
}
