//! Error codes, HTTP statuses and the problem responses built from them.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use tracing::error;
use ws_core::{HUB_KEY_UNUSABLE, LookupError, Problem};
use ws_protocol::post::PublishCode;

/// A machine-readable error code, the `code` member of a problem.
///
/// The codes of section 14 of `docs/protocol/comments.md` that a refusal
/// of this module can carry, and the module's own API codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Code {
    /// `malformed`: a path, query or body that does not parse, or an
    /// envelope or comment that breaks the format.
    Malformed,
    /// `over_limit`: a count or length above its limit.
    OverLimit,
    /// `unknown_version`: an envelope or payload version this hub does not
    /// know.
    UnknownVersion,
    /// `unknown_critical_extension`: a critical extension of unknown type
    /// on the comment, such as a reply to a comment.
    UnknownCriticalExtension,
    /// `unsupported_algorithm`: a key or signature that is not ML-DSA-65,
    /// or a content id with an unknown hash algorithm.
    UnsupportedAlgorithm,
    /// `wrong_structure_type`: the envelope is not a comment.
    WrongStructureType,
    /// `wrong_signer`: the hub has no record of the comment's signing key,
    /// the key is not a device key of the request's account, or the hub
    /// recorded its revocation at or before the receipt time.
    WrongSigner,
    /// `bad_signature`: the comment's signature does not verify.
    BadSignature,
    /// `not_yet_valid`: the comment's created at lies more than 300
    /// seconds after the hub clock.
    NotYetValid,
    /// `wrong_account`: the comment names another account than the
    /// request.
    WrongAccount,
    /// `invalid_characters`: a text with a character the publish rule
    /// refuses.
    InvalidCharacters,
    /// `not_normalized`: a text not in NFC.
    NotNormalized,
    /// `invalid_format`: a text with a space or line break at an end, or
    /// more than 2 line breaks in a row.
    InvalidFormat,
    /// `cluster_too_long`: a grapheme cluster of more than 16 code points.
    ClusterTooLong,
    /// `too_long`: a text above 2000 grapheme clusters or 10000 bytes.
    TooLong,
    /// `unreviewed_extension`: the comment carries an extension, which the
    /// hub would publish without handing it to the reviewer.
    UnreviewedExtension,
    /// `comment_id_mismatch`: the comment id in the path is not the content
    /// id of the envelope in the body.
    CommentIdMismatch,
    /// `comment_deleted`: the writer deleted or replaced this comment, and
    /// the hub never accepts it again.
    CommentDeleted,
    /// `not_replaceable`: the comment named in `replaces` is neither sent
    /// back nor unreviewable, or answers another post.
    NotReplaceable,
    /// `too_many_waiting`: the writer has as many comments waiting for
    /// review as the hub allows.
    TooManyWaiting,
    /// `comment_not_found`: the caller has no comment of this id.
    CommentNotFound,
    /// `post_not_found`: the hub serves no post of this id, deleted it, or
    /// deleted its account.
    PostNotFound,
    /// `invalid_cursor`: the `cursor` parameter is malformed, or belongs to
    /// another list.
    InvalidCursor,
    /// `invalid_limit`: the `limit` parameter is not a whole number from 1
    /// to 50.
    InvalidLimit,
    /// `comments_closed`: the post's author turned comments off for the
    /// post. No new comment is accepted.
    CommentsClosed,
    /// `followers_only`: the post takes new comments only from followers of
    /// its account, and the writer is none.
    FollowersOnly,
    /// `comment_not_allowed`: a block between the writer and the post's
    /// author prevents the comment. The answer names no reason.
    CommentNotAllowed,
    /// `account_deleted`: the hub deleted the account the request acts
    /// for.
    AccountDeleted,
}

impl Code {
    /// Every code, for tests and documentation.
    pub const ALL: [Self; 28] = [
        Self::Malformed,
        Self::OverLimit,
        Self::UnknownVersion,
        Self::UnknownCriticalExtension,
        Self::UnsupportedAlgorithm,
        Self::WrongStructureType,
        Self::WrongSigner,
        Self::BadSignature,
        Self::NotYetValid,
        Self::WrongAccount,
        Self::InvalidCharacters,
        Self::NotNormalized,
        Self::InvalidFormat,
        Self::ClusterTooLong,
        Self::TooLong,
        Self::UnreviewedExtension,
        Self::CommentIdMismatch,
        Self::CommentDeleted,
        Self::NotReplaceable,
        Self::TooManyWaiting,
        Self::CommentsClosed,
        Self::FollowersOnly,
        Self::CommentNotAllowed,
        Self::CommentNotFound,
        Self::PostNotFound,
        Self::InvalidCursor,
        Self::InvalidLimit,
        Self::AccountDeleted,
    ];

    /// The code as it appears in the `code` member of a problem.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Malformed => "malformed",
            Self::OverLimit => "over_limit",
            Self::UnknownVersion => "unknown_version",
            Self::UnknownCriticalExtension => "unknown_critical_extension",
            Self::UnsupportedAlgorithm => "unsupported_algorithm",
            Self::WrongStructureType => "wrong_structure_type",
            Self::WrongSigner => "wrong_signer",
            Self::BadSignature => "bad_signature",
            Self::NotYetValid => "not_yet_valid",
            Self::WrongAccount => "wrong_account",
            Self::InvalidCharacters => "invalid_characters",
            Self::NotNormalized => "not_normalized",
            Self::InvalidFormat => "invalid_format",
            Self::ClusterTooLong => "cluster_too_long",
            Self::TooLong => "too_long",
            Self::UnreviewedExtension => "unreviewed_extension",
            Self::CommentIdMismatch => "comment_id_mismatch",
            Self::CommentDeleted => "comment_deleted",
            Self::NotReplaceable => "not_replaceable",
            Self::TooManyWaiting => "too_many_waiting",
            Self::CommentsClosed => "comments_closed",
            Self::FollowersOnly => "followers_only",
            Self::CommentNotAllowed => "comment_not_allowed",
            Self::CommentNotFound => "comment_not_found",
            Self::PostNotFound => "post_not_found",
            Self::InvalidCursor => "invalid_cursor",
            Self::InvalidLimit => "invalid_limit",
            Self::AccountDeleted => "account_deleted",
        }
    }

    /// The HTTP status of a refusal with this code.
    ///
    /// As in the posts module: bytes that do not parse are 400, a comment
    /// whose signer, signature or account does not hold up is 403, a
    /// comment that verifies but breaks the publish rule is 422, and so is
    /// a created at ahead of the hub clock, and a comment with an extension.
    /// A comment id the writer deleted, a replacement the hub's records
    /// rule out, a writer with too many waiting comments, a post whose
    /// comments are off or for followers only and a writer who may not
    /// comment there are 409. An
    /// unknown post or comment is 404. A request for a deleted account is 410.
    pub const fn status(self) -> StatusCode {
        match self {
            Self::Malformed
            | Self::OverLimit
            | Self::UnknownVersion
            | Self::UnknownCriticalExtension
            | Self::UnsupportedAlgorithm
            | Self::WrongStructureType
            | Self::CommentIdMismatch
            | Self::InvalidCursor
            | Self::InvalidLimit => StatusCode::BAD_REQUEST,
            Self::WrongSigner | Self::BadSignature | Self::WrongAccount => StatusCode::FORBIDDEN,
            Self::NotYetValid
            | Self::InvalidCharacters
            | Self::NotNormalized
            | Self::InvalidFormat
            | Self::ClusterTooLong
            | Self::TooLong
            | Self::UnreviewedExtension => StatusCode::UNPROCESSABLE_ENTITY,
            Self::CommentDeleted
            | Self::NotReplaceable
            | Self::TooManyWaiting
            | Self::CommentsClosed
            | Self::FollowersOnly
            | Self::CommentNotAllowed => StatusCode::CONFLICT,
            Self::CommentNotFound | Self::PostNotFound => StatusCode::NOT_FOUND,
            Self::AccountDeleted => StatusCode::GONE,
        }
    }

    /// The code of a protocol error the hub can meet when it parses and
    /// verifies a comment, or `None` for one it cannot meet.
    pub(crate) const fn from_protocol(error: ws_protocol::Error) -> Option<Self> {
        use ws_protocol::Error as E;
        Some(match error {
            E::Malformed => Self::Malformed,
            E::OverLimit => Self::OverLimit,
            E::UnknownVersion => Self::UnknownVersion,
            E::UnknownCriticalExtension => Self::UnknownCriticalExtension,
            E::UnsupportedAlgorithm => Self::UnsupportedAlgorithm,
            E::WrongStructureType => Self::WrongStructureType,
            E::WrongSigner => Self::WrongSigner,
            E::BadSignature => Self::BadSignature,
            E::NotYetValid => Self::NotYetValid,
            E::WrongAccount => Self::WrongAccount,
            _ => return None,
        })
    }

    /// The code of a refusal of the publish rule, or `None` for one a text
    /// cannot meet.
    pub(crate) const fn from_publish(code: PublishCode) -> Option<Self> {
        Some(match code {
            PublishCode::InvalidCharacters => Self::InvalidCharacters,
            PublishCode::NotNormalized => Self::NotNormalized,
            PublishCode::InvalidFormat => Self::InvalidFormat,
            PublishCode::ClusterTooLong => Self::ClusterTooLong,
            PublishCode::TooLong => Self::TooLong,
            _ => return None,
        })
    }
}

/// Everything a route, a handler or the review can fail with.
#[derive(Debug)]
pub(crate) enum Failure {
    /// The request breaks a rule. The client gets the code and the detail.
    Refused { code: Code, detail: &'static str },
    /// The account shows its content only to people who are signed in, and
    /// the request carries no reading pass.
    SignInRequired,
    /// The refusal of [`ws_core::acting_account`], as it is.
    Problem(ws_core::Problem),
    /// The database failed.
    Database(sqlx::Error),
    /// The hub media key cannot sign at the receipt time, or this
    /// process's hub key configuration is not the active one. The text
    /// names the reason, for the log. The client gets 503 with the code
    /// [`HUB_KEY_UNUSABLE`].
    HubKeyUnusable(String),
    /// The directory reached its work limit, or comment eligibility
    /// changed during all three read attempts. The client gets 503 with
    /// `Retry-After: 1`.
    Busy,
    /// The module's own records, or another module's, are inconsistent, or
    /// the app is wired wrong.
    Internal(&'static str),
}

impl Failure {
    /// A refusal with `code`, explained by `detail`.
    pub(crate) const fn refuse(code: Code, detail: &'static str) -> Self {
        Self::Refused { code, detail }
    }

    /// A refusal for a protocol error met while parsing or verifying a
    /// comment.
    pub(crate) fn protocol(error: ws_protocol::Error) -> Self {
        match Code::from_protocol(error) {
            Some(code) => Self::refuse(code, "The comment does not verify."),
            None => Self::Internal("a protocol error the hub cannot meet"),
        }
    }

    /// A refusal of the publish rule.
    pub(crate) fn publish(code: PublishCode) -> Self {
        match Code::from_publish(code) {
            Some(code) => Self::refuse(code, "The comment breaks a rule of publishing."),
            None => Self::Internal("a publish refusal a text cannot meet"),
        }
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

/// From [`ws_core::publish`].
impl From<ws_core::Error> for Failure {
    fn from(error: ws_core::Error) -> Self {
        match error {
            ws_core::Error::Database(err) => Self::Database(err),
            _ => Self::Internal("an event could not be published"),
        }
    }
}

impl From<LookupError> for Failure {
    fn from(error: LookupError) -> Self {
        match error {
            LookupError::Database(err) => Self::Database(err),
            LookupError::HubKeyUnusable(why) => Self::HubKeyUnusable(why),
            LookupError::Busy => Self::Busy,
            LookupError::Internal(what) => Self::Internal(what),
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
            Self::SignInRequired => ws_core::sign_in_required(),
            Self::Problem(problem) => problem.into_response(),
            Self::Database(err) => {
                error!(error = %ws_core::loggable_database_error(&err), "comments: database error");
                Problem::new(StatusCode::SERVICE_UNAVAILABLE)
                    .with_detail("The database did not answer.")
                    .into_response()
            }
            Self::HubKeyUnusable(why) => {
                error!(why, "comments: a hub key is unusable");
                Problem::new(StatusCode::SERVICE_UNAVAILABLE)
                    .with_code(HUB_KEY_UNUSABLE)
                    .with_detail("The hub cannot use a hub key this answer needs with its current configuration.")
                    .into_response()
            }
            Self::Busy => {
                let mut response = Problem::new(StatusCode::SERVICE_UNAVAILABLE)
                    .with_code(ws_core::BUSY)
                    .with_detail(
                        "The hub could not finish this answer within its work limit. Ask again.",
                    )
                    .into_response();
                response.headers_mut().insert(
                    axum::http::header::RETRY_AFTER,
                    axum::http::HeaderValue::from_static("1"),
                );
                response
            }
            Self::Internal(what) => {
                error!(what, "comments: internal error");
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
    fn protocol_and_publish_codes_keep_their_names() {
        for error in [
            ws_protocol::Error::Malformed,
            ws_protocol::Error::OverLimit,
            ws_protocol::Error::UnknownCriticalExtension,
            ws_protocol::Error::WrongSigner,
            ws_protocol::Error::BadSignature,
            ws_protocol::Error::NotYetValid,
            ws_protocol::Error::WrongAccount,
        ] {
            assert_eq!(
                Code::from_protocol(error).map(Code::as_str),
                Some(error.code())
            );
        }
        assert_eq!(
            Code::from_protocol(ws_protocol::Error::PublicationMismatch),
            None
        );
        for code in [
            PublishCode::InvalidCharacters,
            PublishCode::NotNormalized,
            PublishCode::InvalidFormat,
            PublishCode::ClusterTooLong,
            PublishCode::TooLong,
        ] {
            assert_eq!(
                Code::from_publish(code).map(Code::as_str),
                Some(code.code())
            );
        }
        assert_eq!(Code::from_publish(PublishCode::UnusedMedia), None);
    }
}
