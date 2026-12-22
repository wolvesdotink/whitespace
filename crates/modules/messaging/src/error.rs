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
    /// A key package failed a check of messaging section 6.1.
    InvalidKeyPackage,
    /// The batch exceeds the per-request limit.
    BatchTooLarge,
    /// The batch would take the device above the most regular key packages
    /// the hub stores for it.
    DevicePackageLimitReached,
    /// An 11th device tried to publish key packages.
    TooManyDevices,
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
        }
    }

    /// The HTTP status of this code.
    pub const fn status(self) -> StatusCode {
        match self {
            Self::Malformed | Self::BatchTooLarge => StatusCode::BAD_REQUEST,
            Self::AccountDeleted => StatusCode::GONE,
            Self::InvalidKeyPackage => StatusCode::UNPROCESSABLE_ENTITY,
            Self::DevicePackageLimitReached | Self::TooManyDevices => StatusCode::CONFLICT,
        }
    }
}

/// An error of the messaging module.
#[derive(Debug)]
pub enum Failure {
    /// A refusal with a code and a human sentence.
    Refuse(Code, String),
    /// The key package at this index of the batch was refused, and why.
    Entry(usize, String),
    /// A database error.
    Database(sqlx::Error),
    /// An internal error that should not happen.
    Internal(&'static str),
}

impl Failure {
    /// A refusal.
    pub fn refuse(code: Code, detail: impl Into<String>) -> Self {
        Self::Refuse(code, detail.into())
    }
}

impl From<sqlx::Error> for Failure {
    fn from(err: sqlx::Error) -> Self {
        Self::Database(err)
    }
}

impl From<ws_core::LookupError> for Failure {
    fn from(error: ws_core::LookupError) -> Self {
        match error {
            ws_core::LookupError::Database(err) => Self::Database(err),
            ws_core::LookupError::Internal(what) => Self::Internal(what),
            ws_core::LookupError::HubKeyUnusable(_) => {
                Self::Internal("a lookup of another module found a hub key unusable")
            }
            ws_core::LookupError::Busy => Self::Internal("a lookup of another module was busy"),
        }
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        match self {
            Self::Refuse(code, detail) => Problem::new(code.status())
                .with_code(code.as_str())
                .with_detail(detail)
                .into_response(),
            Self::Entry(index, why) => Problem::new(Code::InvalidKeyPackage.status())
                .with_code(Code::InvalidKeyPackage.as_str())
                .with_detail(format!("Key package {index} was refused: {why}."))
                .with_pointer(format!("/key_packages/{index}"))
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
