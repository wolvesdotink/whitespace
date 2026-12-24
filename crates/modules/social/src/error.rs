//! Error codes, HTTP statuses and the problem responses built from them.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use tracing::error;
use ws_core::Problem;

/// A machine-readable error code, the `code` member of a problem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Code {
    /// `malformed`: an account id in the path is not 32 lowercase hex
    /// digits, or the query has a parameter the route does not take, or
    /// one parameter twice.
    Malformed,
    /// `invalid_cursor`: the `cursor` parameter is malformed, or it is a
    /// cursor of the route's other list.
    InvalidCursor,
    /// `invalid_limit`: the `limit` parameter is not a whole number from 1
    /// to 100.
    InvalidLimit,
    /// `cannot_follow_self`: an account tried to follow itself.
    CannotFollowSelf,
    /// `following_limit_reached`: the account already follows as many
    /// accounts as it may.
    FollowingLimitReached,
    /// `follow_not_allowed`: a block between the two accounts prevents the
    /// follow. The detail does not say so, nor who blocked whom.
    FollowNotAllowed,
    /// `account_deleted`: the hub deleted the caller's account or the
    /// account the caller wants to follow.
    AccountDeleted,
    /// `page_not_found`: the id is of no person and of no public page, or, for
    /// the followers of a page, the caller does not belong to it.
    PageNotFound,
    /// `cannot_block_self`: an account tried to block itself.
    CannotBlockSelf,
    /// `block_limit_reached`: the account already has as many blocks as it
    /// may.
    BlockLimitReached,
    /// `post_not_found`: no post the hub publishes has the id, or, for the
    /// likes of a post, the caller is not its author. The same code as the
    /// posts module's for a post it does not serve.
    PostNotFound,
    /// `story_not_found`: no live story has the id, or, for the likes of a
    /// story, the caller is not its author. The stories module's code for a
    /// story it does not serve.
    StoryNotFound,
    /// `like_not_allowed`: a block between the caller and the account of the
    /// post or story prevents the like. The answer names no reason.
    LikeNotAllowed,
}

impl Code {
    /// Every code, for tests and documentation.
    pub const ALL: [Self; 13] = [
        Self::Malformed,
        Self::InvalidCursor,
        Self::InvalidLimit,
        Self::CannotFollowSelf,
        Self::FollowingLimitReached,
        Self::FollowNotAllowed,
        Self::AccountDeleted,
        Self::PageNotFound,
        Self::CannotBlockSelf,
        Self::BlockLimitReached,
        Self::PostNotFound,
        Self::StoryNotFound,
        Self::LikeNotAllowed,
    ];

    /// The code as it appears in the `code` member of a problem.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Malformed => "malformed",
            Self::InvalidCursor => "invalid_cursor",
            Self::InvalidLimit => "invalid_limit",
            Self::CannotFollowSelf => "cannot_follow_self",
            Self::FollowingLimitReached => "following_limit_reached",
            Self::FollowNotAllowed => "follow_not_allowed",
            Self::AccountDeleted => "account_deleted",
            Self::PageNotFound => "page_not_found",
            Self::CannotBlockSelf => "cannot_block_self",
            Self::BlockLimitReached => "block_limit_reached",
            Self::PostNotFound => "post_not_found",
            Self::StoryNotFound => "story_not_found",
            Self::LikeNotAllowed => "like_not_allowed",
        }
    }

    /// The HTTP status of a refusal with this code.
    ///
    /// A path or query that does not parse is 400. A follow that breaks a
    /// rule of its own, whatever the state, is 422. A follow or a like that
    /// the state of the caller's graph rules out is 409. A request about an
    /// account the hub deleted is 410. A post, a story or a page that is not there,
    /// for the caller, is 404.
    pub const fn status(self) -> StatusCode {
        match self {
            Self::Malformed | Self::InvalidCursor | Self::InvalidLimit => StatusCode::BAD_REQUEST,
            Self::CannotFollowSelf | Self::CannotBlockSelf => StatusCode::UNPROCESSABLE_ENTITY,
            Self::FollowingLimitReached
            | Self::FollowNotAllowed
            | Self::BlockLimitReached
            | Self::LikeNotAllowed => StatusCode::CONFLICT,
            Self::AccountDeleted => StatusCode::GONE,
            Self::PageNotFound | Self::PostNotFound | Self::StoryNotFound => StatusCode::NOT_FOUND,
        }
    }
}

/// Everything a route can fail with.
#[derive(Debug)]
pub(crate) enum Failure {
    /// The request breaks a rule. The client gets the code and the detail.
    Refused { code: Code, detail: &'static str },
    /// The refusal of [`ws_core::acting_account`], as it is.
    Problem(ws_core::Problem),
    /// The database failed.
    Database(sqlx::Error),
    /// The module's own records are inconsistent.
    Internal(&'static str),
}

impl Failure {
    /// A refusal with `code`, explained by `detail`.
    pub(crate) const fn refuse(code: Code, detail: &'static str) -> Self {
        Self::Refused { code, detail }
    }
}

impl From<ws_core::Problem> for Failure {
    fn from(problem: ws_core::Problem) -> Self {
        Self::Problem(problem)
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
            Self::Refused { code, detail } => Problem::new(code.status())
                .with_code(code.as_str())
                .with_detail(detail)
                .into_response(),
            Self::Problem(problem) => problem.into_response(),
            Self::Database(err) => {
                error!(error = %ws_core::loggable_database_error(&err), "social: database error");
                Problem::new(StatusCode::SERVICE_UNAVAILABLE)
                    .with_detail("The database did not answer.")
                    .into_response()
            }
            Self::Internal(what) => {
                error!(what, "social: internal error");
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
