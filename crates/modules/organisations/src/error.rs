//! The refusal codes of the module and their HTTP statuses.

use axum::http::StatusCode;
use ws_core::RefusalCode;

/// Everything a route can fail with.
pub(crate) type Failure = ws_core::Failure<Code>;

/// Why an event of a change could not be written with it.
pub(crate) fn unpublished(error: ws_core::Error) -> Failure {
    match error {
        ws_core::Error::Database(err) => Failure::Database(err),
        _ => Failure::Internal("an event could not be published"),
    }
}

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
    /// `query_too_short`: the text of a search has fewer than 2 characters.
    QueryTooShort,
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
    /// `invalid_legal_entity`: the name of the legal entity breaks a
    /// rule.
    InvalidLegalEntity,
    /// `invalid_legal_address`: the address of the legal notice breaks a
    /// rule.
    InvalidLegalAddress,
    /// `invalid_legal_contact`: the contact of the legal notice breaks a
    /// rule.
    InvalidLegalContact,
    /// `invalid_website`: the website is not an https origin with a
    /// public host name.
    InvalidWebsite,
    /// `legal_notice_missing`: the organisation has no legal notice.
    LegalNoticeMissing,
    /// `words_changed`: neither the replaced words nor the new ones stand.
    WordsChanged,
    /// `website_missing`: the organisation names no website.
    WebsiteMissing,
    /// `website_changed`: the website changed while the hub checked it.
    WebsiteChanged,
    /// `website_held`: the hub verifies no organisation with this website now,
    /// because a moderator removed the page of one. The answer does not say so.
    WebsiteHeld,
    /// `website_unproven`: the website does not verify the organisation now.
    WebsiteUnproven,
    /// `website_too_new`: the hub has not known the website for long enough.
    WebsiteTooNew,
    /// `website_unreachable`: the hub got no answer from the website.
    WebsiteUnreachable,
    /// `website_redirects`: the website answers with a redirect.
    WebsiteRedirects,
    /// `website_file_missing`: the website has no file with the code.
    WebsiteFileMissing,
    /// `website_file_too_large`: the file is larger than one with a code.
    WebsiteFileTooLarge,
    /// `website_file_wrong`: the file holds something else than the code.
    WebsiteFileWrong,
    /// `website_check_busy`: the hub checks too many websites right now.
    WebsiteCheckBusy,
    /// `invalid_draft`: a post could not show what the draft holds.
    InvalidDraft,
    /// `draft_not_found`: the organisation has no such draft.
    DraftNotFound,
    /// `draft_changed`: the draft has another version than the caller read.
    DraftChanged,
    /// `draft_limit_reached`: the organisation has 50 drafts.
    DraftLimitReached,
    /// `draft_photos_missing`: the hub holds no such upload list of the
    /// organisation.
    DraftPhotosMissing,
    /// `voices_closed`: no organisation of this hub has a voice yet.
    VoicesClosed,
}

impl RefusalCode for Code {
    const MODULE: &'static str = "organisations";
    const MALFORMED: Self = Self::Malformed;
    const INVALID_CURSOR: Self = Self::InvalidCursor;
    const INVALID_LIMIT: Self = Self::InvalidLimit;
    const ACCOUNT_DELETED: Self = Self::AccountDeleted;

    fn as_str(self) -> &'static str {
        match self {
            Self::Malformed => "malformed",
            Self::InvalidCursor => "invalid_cursor",
            Self::InvalidLimit => "invalid_limit",
            Self::QueryTooShort => "query_too_short",
            Self::NameTooShort => "name_too_short",
            Self::NameTooLong => "name_too_long",
            Self::NameBadCharacters => "name_bad_characters",
            Self::NameCheckMark => "name_check_mark",
            Self::DescriptionTooLong => "description_too_long",
            Self::DescriptionBadCharacters => "description_bad_characters",
            Self::TooManyLineBreaks => "too_many_line_breaks",
            Self::InvalidLinks => "invalid_links",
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
            Self::InvalidLegalEntity => "invalid_legal_entity",
            Self::InvalidLegalAddress => "invalid_legal_address",
            Self::InvalidLegalContact => "invalid_legal_contact",
            Self::InvalidWebsite => "invalid_website",
            Self::LegalNoticeMissing => "legal_notice_missing",
            Self::WordsChanged => "words_changed",
            Self::WebsiteMissing => "website_missing",
            Self::WebsiteChanged => "website_changed",
            Self::WebsiteHeld => "website_held",
            Self::WebsiteUnproven => "website_unproven",
            Self::WebsiteTooNew => "website_too_new",
            Self::WebsiteUnreachable => "website_unreachable",
            Self::WebsiteRedirects => "website_redirects",
            Self::WebsiteFileMissing => "website_file_missing",
            Self::WebsiteFileTooLarge => "website_file_too_large",
            Self::WebsiteFileWrong => "website_file_wrong",
            Self::WebsiteCheckBusy => "website_check_busy",
            Self::InvalidDraft => "invalid_draft",
            Self::DraftNotFound => "draft_not_found",
            Self::DraftChanged => "draft_changed",
            Self::DraftLimitReached => "draft_limit_reached",
            Self::DraftPhotosMissing => "draft_photos_missing",
            Self::VoicesClosed => "voices_closed",
        }
    }

    fn status(self) -> StatusCode {
        match self {
            Self::Malformed
            | Self::InvalidCursor
            | Self::InvalidLimit
            | Self::QueryTooShort
            | Self::NameTooShort
            | Self::NameTooLong
            | Self::NameBadCharacters
            | Self::NameCheckMark
            | Self::DescriptionTooLong
            | Self::DescriptionBadCharacters
            | Self::TooManyLineBreaks
            | Self::InvalidLinks
            | Self::InvalidLegalEntity
            | Self::InvalidLegalAddress
            | Self::InvalidLegalContact
            | Self::InvalidWebsite
            | Self::InvalidDraft => StatusCode::BAD_REQUEST,
            Self::NotFound | Self::InvitationNotFound | Self::DraftNotFound => {
                StatusCode::NOT_FOUND
            }
            Self::AccountDeleted => StatusCode::GONE,
            Self::Forbidden | Self::VoicesClosed => StatusCode::FORBIDDEN,
            Self::CannotInviteAccount
            | Self::InvalidRole
            | Self::WebsiteUnreachable
            | Self::WebsiteRedirects
            | Self::WebsiteFileMissing
            | Self::WebsiteFileTooLarge
            | Self::WebsiteFileWrong => StatusCode::UNPROCESSABLE_ENTITY,
            Self::OrganisationLimitReached
            | Self::AlreadyAMember
            | Self::InvitationLimitReached
            | Self::LastOwner
            | Self::LegalNoticeMissing
            | Self::WordsChanged
            | Self::WebsiteMissing
            | Self::WebsiteChanged
            | Self::WebsiteHeld
            | Self::WebsiteUnproven
            | Self::WebsiteTooNew
            | Self::DraftChanged
            | Self::DraftLimitReached
            | Self::DraftPhotosMissing => StatusCode::CONFLICT,
            Self::WebsiteCheckBusy => StatusCode::SERVICE_UNAVAILABLE,
        }
    }
}
