//! Error codes, HTTP statuses and the problem responses built from them.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use tracing::error;
use ws_core::Problem;

use crate::http_date::http_date;

/// A machine-readable error code, the `code` member of a problem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Code {
    /// `malformed`: the body is not JSON of the expected shape, or a path
    /// parameter does not parse.
    Malformed,
    /// `too_short`: a field is shorter than its minimum, or empty.
    TooShort,
    /// `too_long`: a field is longer than its maximum.
    TooLong,
    /// `invalid_characters`: a field holds a character it does not allow.
    InvalidCharacters,
    /// `check_mark`: a display name, a title or a legal notice holds a check
    /// mark or a symbol that looks like a seal.
    CheckMark,
    /// `invalid_format`: a handle starts or ends with `_` or `.`, or has
    /// two full stops in a row, or a link breaks a rule.
    InvalidFormat,
    /// `too_many_line_breaks`: a bio has more line breaks than allowed.
    TooManyLineBreaks,
    /// `cluster_too_long`: one grapheme cluster has more code points than
    /// allowed.
    ClusterTooLong,
    /// `handle_reserved`: the handle is on the reserved list.
    HandleReserved,
    /// `handle_taken`: another account's profile uses the handle.
    HandleTaken,
    /// `handle_held`: another account gave up the handle less than 30 days
    /// ago, and it is held for that account.
    HandleHeld,
    /// `handle_change_too_soon`: the account changed its handle less than
    /// 14 days ago.
    HandleChangeTooSoon,
    /// `handle_removed`: a moderation decision removed the caller's profile
    /// with this handle.
    HandleRemoved,
    /// `value_removed`: a moderation decision removed this display name,
    /// bio, title or legal notice, or these links, from the caller's profile.
    ValueRemoved,
    /// `profile_not_found`: no profile matches.
    ProfileNotFound,
    /// `account_deleted`: the hub deleted the caller's account.
    AccountDeleted,
    /// `query_too_short`: the search query has fewer than 2 characters.
    QueryTooShort,
    /// `invalid_cursor`: the cursor does not parse or belongs to another
    /// list.
    InvalidCursor,
    /// `invalid_sort`: the sort parameter is not one of the accepted
    /// values.
    InvalidSort,
    /// `invalid_limit`: the limit parameter is not a whole number in
    /// the accepted range.
    InvalidLimit,
}

impl Code {
    /// Every code, for tests and documentation.
    pub const ALL: [Self; 20] = [
        Self::Malformed,
        Self::TooShort,
        Self::TooLong,
        Self::InvalidCharacters,
        Self::CheckMark,
        Self::InvalidFormat,
        Self::TooManyLineBreaks,
        Self::ClusterTooLong,
        Self::HandleReserved,
        Self::HandleTaken,
        Self::HandleHeld,
        Self::HandleChangeTooSoon,
        Self::HandleRemoved,
        Self::ValueRemoved,
        Self::ProfileNotFound,
        Self::AccountDeleted,
        Self::QueryTooShort,
        Self::InvalidCursor,
        Self::InvalidSort,
        Self::InvalidLimit,
    ];

    /// The code as it appears in the `code` member of a problem.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Malformed => "malformed",
            Self::TooShort => "too_short",
            Self::TooLong => "too_long",
            Self::InvalidCharacters => "invalid_characters",
            Self::CheckMark => "check_mark",
            Self::InvalidFormat => "invalid_format",
            Self::TooManyLineBreaks => "too_many_line_breaks",
            Self::ClusterTooLong => "cluster_too_long",
            Self::HandleReserved => "handle_reserved",
            Self::HandleTaken => "handle_taken",
            Self::HandleHeld => "handle_held",
            Self::HandleChangeTooSoon => "handle_change_too_soon",
            Self::HandleRemoved => "handle_removed",
            Self::ValueRemoved => "value_removed",
            Self::ProfileNotFound => "profile_not_found",
            Self::AccountDeleted => "account_deleted",
            Self::QueryTooShort => "query_too_short",
            Self::InvalidCursor => "invalid_cursor",
            Self::InvalidSort => "invalid_sort",
            Self::InvalidLimit => "invalid_limit",
        }
    }

    /// The HTTP status of a refusal with this code.
    ///
    /// A body that does not parse is 400. A field that breaks a rule of
    /// its own, the reserved list included, is 422. A value that the
    /// state of other profiles or the account's own history rules out is
    /// 409. A missing profile is 404. A deleted account is 410.
    pub const fn status(self) -> StatusCode {
        match self {
            Self::Malformed => StatusCode::BAD_REQUEST,
            Self::TooShort
            | Self::TooLong
            | Self::InvalidCharacters
            | Self::CheckMark
            | Self::InvalidFormat
            | Self::TooManyLineBreaks
            | Self::ClusterTooLong
            | Self::HandleReserved => StatusCode::UNPROCESSABLE_ENTITY,
            Self::HandleTaken
            | Self::HandleHeld
            | Self::HandleChangeTooSoon
            | Self::HandleRemoved
            | Self::ValueRemoved => StatusCode::CONFLICT,
            Self::ProfileNotFound => StatusCode::NOT_FOUND,
            Self::AccountDeleted => StatusCode::GONE,
            Self::QueryTooShort | Self::InvalidCursor | Self::InvalidSort | Self::InvalidLimit => {
                StatusCode::BAD_REQUEST
            }
        }
    }
}

/// Why the module refused a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub(crate) code: Code,
    pub(crate) detail: String,
    /// The JSON Pointer to the body member at fault, if one is.
    pub(crate) pointer: Option<&'static str>,
    /// When the request can succeed, in seconds since the Unix epoch. Sent
    /// as `Retry-After`.
    pub(crate) retry_at: Option<u64>,
}

/// A response extension on every refusal the module builds. The cache
/// layer of the public routes reads it, so that only the module's own
/// answers are marked as public. It never reaches the client.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Refused;

/// Everything a route can fail with.
#[derive(Debug)]
pub(crate) enum Failure {
    /// The request breaks a rule. The client gets the code.
    Refused(Refusal),
    /// The account shows its content only to people who are signed in, and
    /// the request carries no reading pass.
    SignInRequired,
    /// The database failed.
    Database(sqlx::Error),
    /// The module's own records are inconsistent.
    Internal(&'static str),
}

impl Failure {
    /// A refusal with `code`, explained by `detail`.
    pub(crate) fn refuse(code: Code, detail: impl Into<String>) -> Self {
        Self::Refused(Refusal {
            code,
            detail: detail.into(),
            pointer: None,
            retry_at: None,
        })
    }

    /// The same failure, naming the body member at fault.
    pub(crate) fn at(mut self, pointer: &'static str) -> Self {
        if let Self::Refused(refusal) = &mut self {
            refusal.pointer = Some(pointer);
        }
        self
    }

    /// The `profile_not_found` refusal. Every lookup that finds nothing
    /// answers with exactly this, whatever the reason.
    pub(crate) fn not_found() -> Self {
        Self::refuse(Code::ProfileNotFound, "No profile matches.")
    }

    /// The `malformed` refusal for a body that is not JSON of the shape
    /// the route accepts.
    pub(crate) fn malformed_body() -> Self {
        Self::refuse(
            Code::Malformed,
            "The body is not JSON of the shape this endpoint accepts.",
        )
    }
}

impl From<sqlx::Error> for Failure {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        match self {
            Self::Refused(refusal) => {
                let mut problem = Problem::new(refusal.code.status())
                    .with_code(refusal.code.as_str())
                    .with_detail(refusal.detail);
                if let Some(pointer) = refusal.pointer {
                    problem = problem.with_pointer(pointer);
                }
                let mut response = problem.into_response();
                response.extensions_mut().insert(Refused);
                if let Some(value) = refusal
                    .retry_at
                    .and_then(|at| HeaderValue::from_str(&http_date(at)).ok())
                {
                    response.headers_mut().insert(header::RETRY_AFTER, value);
                }
                response
            }
            Self::SignInRequired => ws_core::sign_in_required(),
            Self::Database(err) => {
                error!(error = %ws_core::loggable_database_error(&err), "profiles: database error");
                Problem::new(StatusCode::SERVICE_UNAVAILABLE)
                    .with_detail("The database did not answer.")
                    .into_response()
            }
            Self::Internal(what) => {
                error!(what, "profiles: internal error");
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

    #[test]
    fn a_refusal_carries_its_pointer_and_retry_time() {
        let mut failure = Failure::refuse(Code::HandleChangeTooSoon, "Wait.").at("/handle");
        if let Failure::Refused(refusal) = &mut failure {
            refusal.retry_at = Some(784_111_777);
        }
        let response = failure.into_response();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        assert_eq!(
            response.headers()[header::RETRY_AFTER],
            "Sun, 06 Nov 1994 08:49:37 GMT"
        );
    }
}
