//! The refusal codes of the module and their HTTP statuses.

use axum::http::StatusCode;
use ws_core::RefusalCode;

/// Everything a route can fail with.
pub(crate) type Failure = ws_core::Failure<Code>;

/// A machine-readable error code, the `code` member of a problem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Code {
    /// `malformed`: the body, a path parameter or the query does not parse.
    Malformed,
    /// `invalid_cursor`: the `cursor` parameter is malformed.
    InvalidCursor,
    /// `invalid_limit`: the `limit` parameter is not a whole number from 1
    /// to 100.
    InvalidLimit,
    /// `invalid_title`: the title breaks a rule, which the detail names.
    InvalidTitle,
    /// `invalid_brief`: the brief breaks a rule, which the detail names.
    InvalidBrief,
    /// `account_deleted`: the hub deleted this account.
    AccountDeleted,
    /// `not_reachable`: the caller cannot send a request to this account, for
    /// a reason the answer does not distinguish.
    NotReachable,
    /// `asked_recently`: the account declined a request of the caller less
    /// than 30 days ago, or the caller took one back less than 7 days ago.
    AskedRecently,
    /// `request_open`: a request between the two accounts is open already.
    RequestOpen,
    /// `open_request_limit_reached`: 20 requests of the caller are open.
    OpenRequestLimitReached,
    /// `daily_request_limit_reached`: the caller sent 10 requests in the last
    /// 24 hours.
    DailyRequestLimitReached,
    /// `request_not_found`: no request with this id waits for the caller.
    RequestNotFound,
    /// `request_answered`: the request was answered already, otherwise.
    RequestAnswered,
    /// `requests_closed`: this hub takes no requests from everyone or from
    /// followed accounts yet.
    RequestsClosed,
}

impl RefusalCode for Code {
    const MODULE: &'static str = "collaborations";
    const MALFORMED: Self = Self::Malformed;
    const INVALID_CURSOR: Self = Self::InvalidCursor;
    const INVALID_LIMIT: Self = Self::InvalidLimit;
    const ACCOUNT_DELETED: Self = Self::AccountDeleted;

    fn as_str(self) -> &'static str {
        match self {
            Self::Malformed => "malformed",
            Self::InvalidCursor => "invalid_cursor",
            Self::InvalidLimit => "invalid_limit",
            Self::InvalidTitle => "invalid_title",
            Self::InvalidBrief => "invalid_brief",
            Self::AccountDeleted => "account_deleted",
            Self::NotReachable => "not_reachable",
            Self::AskedRecently => "asked_recently",
            Self::RequestOpen => "request_open",
            Self::OpenRequestLimitReached => "open_request_limit_reached",
            Self::DailyRequestLimitReached => "daily_request_limit_reached",
            Self::RequestNotFound => "request_not_found",
            Self::RequestAnswered => "request_answered",
            Self::RequestsClosed => "requests_closed",
        }
    }

    fn status(self) -> StatusCode {
        match self {
            Self::Malformed
            | Self::InvalidCursor
            | Self::InvalidLimit
            | Self::InvalidTitle
            | Self::InvalidBrief => StatusCode::BAD_REQUEST,
            Self::AskedRecently
            | Self::RequestOpen
            | Self::OpenRequestLimitReached
            | Self::DailyRequestLimitReached
            | Self::RequestAnswered => StatusCode::CONFLICT,
            Self::RequestsClosed => StatusCode::FORBIDDEN,
            Self::RequestNotFound => StatusCode::NOT_FOUND,
            Self::AccountDeleted => StatusCode::GONE,
            Self::NotReachable => StatusCode::UNPROCESSABLE_ENTITY,
        }
    }
}
