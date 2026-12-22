//! Error codes, HTTP statuses and the problem responses built from them.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use tracing::error;
use ws_core::Problem;

/// A machine-readable error code, the `code` member of a problem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Code {
    /// `malformed`: the body or a path parameter does not parse.
    Malformed,
    /// `invalid_cursor`: the `cursor` parameter is malformed.
    InvalidCursor,
    /// `invalid_limit`: the `limit` parameter is not a whole number from 1
    /// to 100.
    InvalidLimit,
    /// `name_too_short`: the name has no visible character.
    NameTooShort,
    /// `name_too_long`: the name has more than 60 grapheme clusters.
    NameTooLong,
    /// `name_bad_characters`: the name holds a refused character.
    NameBadCharacters,
    /// `description_too_long`: the description has more than 300 grapheme
    /// clusters.
    DescriptionTooLong,
    /// `description_bad_characters`: the description holds a refused
    /// character.
    DescriptionBadCharacters,
    /// `too_many_line_breaks`: the description has more than 5 line breaks.
    TooManyLineBreaks,
    /// `organisation_limit_reached`: the account owns as many organisations
    /// as it may.
    OrganisationLimitReached,
    /// `not_found`: the organisation does not exist for this caller.
    NotFound,
    /// `account_deleted`: the hub deleted this account.
    AccountDeleted,
    /// `forbidden`: the caller's role does not allow this action.
    Forbidden,
    /// `cannot_invite_account`: the account cannot be invited, for a
    /// reason the answer does not distinguish.
    CannotInviteAccount,
    /// `already_a_member`: the account is already a member of the
    /// organisation.
    AlreadyAMember,
    /// `invitation_limit_reached`: the organisation has 100 open
    /// invitations.
    InvitationLimitReached,
    /// `invitation_not_found`: no open invitation with this id for the
    /// caller.
    InvitationNotFound,
    /// `invalid_role`: the role in the body is not one the caller may
    /// give.
    InvalidRole,
    /// `last_owner`: the operation would leave the organisation without
    /// an owner.
    LastOwner,
}

impl Code {
    /// Every code, for tests and documentation.
    pub const ALL: [Self; 19] = [
        Self::Malformed,
        Self::InvalidCursor,
        Self::InvalidLimit,
        Self::NameTooShort,
        Self::NameTooLong,
        Self::NameBadCharacters,
        Self::DescriptionTooLong,
        Self::DescriptionBadCharacters,
        Self::TooManyLineBreaks,
        Self::OrganisationLimitReached,
        Self::NotFound,
        Self::AccountDeleted,
        Self::Forbidden,
        Self::CannotInviteAccount,
        Self::AlreadyAMember,
        Self::InvitationLimitReached,
        Self::InvitationNotFound,
        Self::InvalidRole,
        Self::LastOwner,
    ];

    /// The code as it appears in the `code` member of a problem.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Malformed => "malformed",
            Self::InvalidCursor => "invalid_cursor",
            Self::InvalidLimit => "invalid_limit",
            Self::NameTooShort => "name_too_short",
            Self::NameTooLong => "name_too_long",
            Self::NameBadCharacters => "name_bad_characters",
            Self::DescriptionTooLong => "description_too_long",
            Self::DescriptionBadCharacters => "description_bad_characters",
            Self::TooManyLineBreaks => "too_many_line_breaks",
            Self::OrganisationLimitReached => "organisation_limit_reached",
            Self::NotFound => "not_found",
            Self::AccountDeleted => "account_deleted",
            Self::Forbidden => "forbidden",
            Self::CannotInviteAccount => "cannot_invite_account",
            Self::AlreadyAMember => "already_a_member",
            Self::InvitationLimitReached => "invitation_limit_reached",
            Self::InvitationNotFound => "invitation_not_found",
            Self::InvalidRole => "invalid_role",
            Self::LastOwner => "last_owner",
        }
    }

    /// The HTTP status of a refusal with this code.
    pub const fn status(self) -> StatusCode {
        match self {
            Self::Malformed
            | Self::InvalidCursor
            | Self::InvalidLimit
            | Self::NameTooShort
            | Self::NameTooLong
            | Self::NameBadCharacters
            | Self::DescriptionTooLong
            | Self::DescriptionBadCharacters
            | Self::TooManyLineBreaks => StatusCode::BAD_REQUEST,
            Self::OrganisationLimitReached | Self::InvitationLimitReached => StatusCode::CONFLICT,
            Self::NotFound | Self::InvitationNotFound => StatusCode::NOT_FOUND,
            Self::AccountDeleted => StatusCode::GONE,
            Self::Forbidden => StatusCode::FORBIDDEN,
            Self::CannotInviteAccount | Self::InvalidRole => StatusCode::UNPROCESSABLE_ENTITY,
            Self::AlreadyAMember | Self::LastOwner => StatusCode::CONFLICT,
        }
    }
}

/// Everything a route can fail with.
#[derive(Debug)]
pub(crate) enum Failure {
    /// The request breaks a rule. The client gets the code and the detail.
    Refused { code: Code, detail: &'static str },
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
            Self::Database(err) => {
                error!(error = %ws_core::loggable_database_error(&err), "organisations: database error");
                Problem::new(StatusCode::SERVICE_UNAVAILABLE)
                    .with_detail("The database did not answer.")
                    .into_response()
            }
            Self::Internal(what) => {
                error!(what, "organisations: internal error");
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
