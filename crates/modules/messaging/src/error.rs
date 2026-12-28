//! Error codes of the messaging module.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use ws_core::{Problem, RateLimited, Suspended, hex};
use ws_mls::HubError;
use ws_protocol::{AccountId, Error as Invalid};

/// The codes the messaging module gives itself. A refusal of `ws-mls` carries
/// its own, [`HubError::code`].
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
    /// The commit brings a third account into a direct chat.
    DirectChatFull,
    /// An account cannot be brought into the group.
    NotReachable,
    /// The device missed entries of the group.
    FellBehind,
    /// No welcome with this number waits in the queue of the device.
    WelcomeNotFound,
    /// Only the account that started the group may send the commit.
    NotFounder,
    /// The commit brings back an account that left the group.
    AccountLeft,
    /// Another group carries the thread of this request already.
    ThreadExists,
    /// Another group replaces the same one and leaves out the same account.
    AlreadyReplaced,
    /// Nobody writes in this thread now.
    ThreadClosed,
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
            Self::DirectChatFull => "direct_chat_full",
            Self::NotReachable => "not_reachable",
            Self::FellBehind => "fell_behind",
            Self::WelcomeNotFound => "welcome_not_found",
            Self::NotFounder => "not_founder",
            Self::AccountLeft => "account_left",
            Self::ThreadExists => "thread_exists",
            Self::AlreadyReplaced => "already_replaced",
            Self::ThreadClosed => "thread_closed",
        }
    }

    /// The HTTP status of this code.
    pub const fn status(self) -> StatusCode {
        match self {
            Self::Malformed | Self::BatchTooLarge => StatusCode::BAD_REQUEST,
            Self::AccountDeleted => StatusCode::GONE,
            Self::InvalidKeyPackage => StatusCode::UNPROCESSABLE_ENTITY,
            Self::NotReachable | Self::NotFounder | Self::ThreadClosed => StatusCode::FORBIDDEN,
            Self::WelcomeNotFound => StatusCode::NOT_FOUND,
            Self::DevicePackageLimitReached
            | Self::TooManyDevices
            | Self::DirectChatFull
            | Self::AccountLeft
            | Self::ThreadExists
            | Self::AlreadyReplaced
            | Self::FellBehind => StatusCode::CONFLICT,
        }
    }
}

/// An error of the messaging module.
#[derive(Debug)]
pub enum Failure {
    /// A refusal with a code and a human sentence.
    Refuse(Code, String),
    /// A refusal because of these accounts, of each of which the sentence holds.
    About(Code, Vec<AccountId>, &'static str),
    /// The caller's account is suspended.
    Suspended(Suspended),
    /// The caller fetched too many key packages of the account today.
    Limited(RateLimited),
    /// A refusal of `ws-mls`, or a stored group that it cannot use.
    Group(HubError),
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

    /// The failure of a task, without a value of the database.
    pub fn loggable(&self) -> String {
        match self {
            Self::Database(err) => ws_core::loggable_database_error(err).to_string(),
            Self::Internal(what) => (*what).to_owned(),
            Self::Refuse(..)
            | Self::About(..)
            | Self::Suspended(_)
            | Self::Limited(_)
            | Self::Entry(..)
            | Self::Group(_) => "a refusal".to_owned(),
        }
    }
}

/// The status and the sentence for a refusal of `ws-mls`.
fn refusal(error: HubError) -> (StatusCode, &'static str) {
    match error {
        HubError::Malformed | HubError::Protocol(Invalid::Malformed) => (
            StatusCode::BAD_REQUEST,
            "The bytes are not the MLS message this endpoint takes, or do not fit the group.",
        ),
        HubError::OverLimit | HubError::Protocol(Invalid::OverLimit) => {
            (StatusCode::BAD_REQUEST, "The message is over its limit.")
        }
        HubError::NotAMember => (
            StatusCode::FORBIDDEN,
            "The device is not a member of the group.",
        ),
        HubError::EpochConflict | HubError::StaleEpoch | HubError::FutureEpoch => (
            StatusCode::CONFLICT,
            "The group is at another epoch. Read the queue and decide again.",
        ),
        HubError::GroupFull => (StatusCode::CONFLICT, "A group has at most 100 devices."),
        _ => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "The hub does not take this change of the group.",
        ),
    }
}

impl From<sqlx::Error> for Failure {
    fn from(err: sqlx::Error) -> Self {
        Self::Database(err)
    }
}

impl From<Suspended> for Failure {
    fn from(suspended: Suspended) -> Self {
        Self::Suspended(suspended)
    }
}

impl From<HubError> for Failure {
    fn from(error: HubError) -> Self {
        Self::Group(error)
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
            Self::Group(error) => {
                let Some(code) = error.code() else {
                    return Self::Internal("a stored group is broken, or OpenMLS failed")
                        .into_response();
                };
                let (status, detail) = refusal(error);
                Problem::new(status)
                    .with_code(code)
                    .with_detail(detail)
                    .into_response()
            }
            Self::Refuse(code, detail) => Problem::new(code.status())
                .with_code(code.as_str())
                .with_detail(detail)
                .into_response(),
            Self::About(code, accounts, detail) => {
                let accounts = accounts.iter().map(|one| hex(one.as_bytes()));
                Problem::new(code.status())
                    .with_code(code.as_str())
                    .with_detail(detail)
                    .with_accounts(accounts.collect())
                    .into_response()
            }
            Self::Suspended(suspended) => Problem::from(suspended).into_response(),
            Self::Limited(limited) => limited.into_response(),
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
