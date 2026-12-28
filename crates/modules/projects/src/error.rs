//! The refusal codes of the module and their HTTP statuses.

use axum::http::StatusCode;
use ws_core::RefusalCode;

/// Everything a route can fail with.
pub(crate) type Failure = ws_core::Failure<Code>;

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
    /// `name_check_mark`: the name holds a check mark or a symbol that looks
    /// like a seal.
    NameCheckMark,
    /// `description_too_long`: the description has more than 300 grapheme
    /// clusters.
    DescriptionTooLong,
    /// `description_bad_characters`: the description holds a refused
    /// character.
    DescriptionBadCharacters,
    /// `too_many_line_breaks`: the description has more than 5 line breaks.
    TooManyLineBreaks,
    /// `invalid_links`: there are more than 5 links, or one breaks a rule.
    InvalidLinks,
    /// `project_limit_reached`: the account owns as many projects as it may.
    ProjectLimitReached,
    /// `not_found`: the project does not exist for this caller.
    NotFound,
    /// `account_deleted`: the hub deleted this account.
    AccountDeleted,
    /// `forbidden`: the caller's role does not allow this action.
    Forbidden,
    /// `cannot_invite_account`: the account cannot be invited, for a
    /// reason the answer does not distinguish.
    CannotInviteAccount,
    /// `already_a_member`: the account is already a member of the project.
    AlreadyAMember,
    /// `invitation_limit_reached`: the project has 100 open invitations.
    InvitationLimitReached,
    /// `invitation_not_found`: no open invitation with this id for the
    /// caller.
    InvitationNotFound,
    /// `invalid_role`: the role in the body is not one the caller may give.
    InvalidRole,
    /// `last_owner`: the owner cannot step down, be removed or leave.
    LastOwner,
    /// `project_archived`: the project is archived and takes no such change.
    ProjectArchived,
    /// `part_open`: a part of the project's collaboration is open.
    PartOpen,
    /// `words_changed`: neither the replaced words nor the new ones stand.
    WordsChanged,
    /// `project_public`: the project is public already, and stays so.
    ProjectPublic,
    /// `page_not_public`: the page of the organisation is not public, so it
    /// neither owns nor joins a project, and invites nobody.
    PageNotPublic,
    /// `not_a_member`: the person is no member of the organisation.
    NotAMember,
    /// `named_limit_reached`: the organisation named 20 members for the project.
    NamedLimitReached,
    /// `entry_limit_reached`: the project has as many entries of its fund as it
    /// may, in all or within a day.
    EntryLimitReached,
    /// `projects_closed`: no project of this hub goes public yet.
    ProjectsClosed,
}

impl RefusalCode for Code {
    const MODULE: &'static str = "projects";
    const MALFORMED: Self = Self::Malformed;
    const INVALID_CURSOR: Self = Self::InvalidCursor;
    const INVALID_LIMIT: Self = Self::InvalidLimit;
    const ACCOUNT_DELETED: Self = Self::AccountDeleted;

    fn as_str(self) -> &'static str {
        match self {
            Self::Malformed => "malformed",
            Self::InvalidCursor => "invalid_cursor",
            Self::InvalidLimit => "invalid_limit",
            Self::NameTooShort => "name_too_short",
            Self::NameTooLong => "name_too_long",
            Self::NameBadCharacters => "name_bad_characters",
            Self::NameCheckMark => "name_check_mark",
            Self::DescriptionTooLong => "description_too_long",
            Self::DescriptionBadCharacters => "description_bad_characters",
            Self::TooManyLineBreaks => "too_many_line_breaks",
            Self::InvalidLinks => "invalid_links",
            Self::ProjectLimitReached => "project_limit_reached",
            Self::NotFound => "not_found",
            Self::AccountDeleted => "account_deleted",
            Self::Forbidden => "forbidden",
            Self::CannotInviteAccount => "cannot_invite_account",
            Self::AlreadyAMember => "already_a_member",
            Self::InvitationLimitReached => "invitation_limit_reached",
            Self::InvitationNotFound => "invitation_not_found",
            Self::InvalidRole => "invalid_role",
            Self::LastOwner => "last_owner",
            Self::ProjectArchived => "project_archived",
            Self::PartOpen => "part_open",
            Self::WordsChanged => "words_changed",
            Self::ProjectPublic => "project_public",
            Self::PageNotPublic => "page_not_public",
            Self::NotAMember => "not_a_member",
            Self::NamedLimitReached => "named_limit_reached",
            Self::EntryLimitReached => "entry_limit_reached",
            Self::ProjectsClosed => "projects_closed",
        }
    }

    fn status(self) -> StatusCode {
        match self {
            Self::Malformed
            | Self::InvalidCursor
            | Self::InvalidLimit
            | Self::NameTooShort
            | Self::NameTooLong
            | Self::NameBadCharacters
            | Self::NameCheckMark
            | Self::DescriptionTooLong
            | Self::DescriptionBadCharacters
            | Self::TooManyLineBreaks
            | Self::InvalidLinks => StatusCode::BAD_REQUEST,
            Self::ProjectLimitReached
            | Self::AlreadyAMember
            | Self::InvitationLimitReached
            | Self::LastOwner
            | Self::ProjectArchived
            | Self::PartOpen
            | Self::WordsChanged
            | Self::ProjectPublic
            | Self::PageNotPublic
            | Self::NamedLimitReached
            | Self::EntryLimitReached => StatusCode::CONFLICT,
            Self::NotFound | Self::InvitationNotFound => StatusCode::NOT_FOUND,
            Self::AccountDeleted => StatusCode::GONE,
            Self::Forbidden | Self::ProjectsClosed => StatusCode::FORBIDDEN,
            Self::CannotInviteAccount | Self::InvalidRole | Self::NotAMember => {
                StatusCode::UNPROCESSABLE_ENTITY
            }
        }
    }
}
