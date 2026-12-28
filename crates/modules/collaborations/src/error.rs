//! The refusal codes of the module and their HTTP statuses.

use axum::http::StatusCode;
use ws_core::RefusalCode;
use ws_protocol::Error;

/// Everything a route can fail with.
pub(crate) type Failure = ws_core::Failure<Code>;

/// The refusal of a signature under the terms that does not verify.
pub(crate) const fn unverified(error: Error) -> Failure {
    Failure::refuse(Code::Unverified(error), "The signature does not verify.")
}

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
    /// `post_not_found`: a post whose figures the caller attaches is none of
    /// its posts that everyone reads, or the post of a part whose figures it
    /// shares is deleted or withheld.
    PostNotFound,
    /// `not_reachable`: the caller cannot send a request to this account, for
    /// a reason the answer does not distinguish.
    NotReachable,
    /// `asked_recently`: the account declined a request of the caller less
    /// than 30 days ago, the caller took one back less than 7 days ago, or a
    /// decision removed one that the caller sent less than 30 days ago.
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
    /// `request_removed`: a decision of a moderator withholds the request, so
    /// neither side writes or signs.
    RequestRemoved,
    /// `invalid_terms`: the terms break a rule of section 6 of
    /// `docs/protocol/collaborations.md`, or the hub finds them too long.
    InvalidTerms,
    /// `invalid_note`: the note breaks a rule, which the detail names.
    InvalidNote,
    /// `terms_changed`: another version of the terms is the newest.
    TermsChanged,
    /// `version_limit_reached`: the terms have 100 versions.
    VersionLimitReached,
    /// `last_day_passed`: the last day of a part has passed.
    LastDayPassed,
    /// `part_not_found`: the terms that hold have no such part that the caller
    /// delivers this way.
    PartNotFound,
    /// `draft_not_found`: the request has no such draft that the caller reads.
    DraftNotFound,
    /// `draft_waits`: a draft of the part waits for its answer.
    DraftWaits,
    /// `draft_changed`: the draft was answered otherwise, or its part is gone.
    DraftChanged,
    /// `no_rounds_left`: the sides agreed on no more rounds of changes.
    NoRoundsLeft,
    /// `part_live`: the part is live, so it takes no more drafts.
    PartLive,
    /// `missing_partnership_label`: a draft of a part with a price lacks the
    /// paid-partnership label.
    MissingPartnershipLabel,
    /// `draft_used`: the draft is public already, or another part has it.
    DraftUsed,
    /// `figures_agreed`: the terms that hold share the figures of the part, so the
    /// hub takes them at its time.
    FiguresAgreed,
    /// `page_not_public`: the organisation the caller acts for has no public
    /// page, so it sends no request, and owns and joins no project.
    PageNotPublic,
    /// `not_a_member`: the caller names somebody for the thread who is no
    /// member of the organisation it acts for, or acts for none.
    NotAMember,
    /// `thread_people_limit_reached`: the organisation named 20 members.
    ThreadPeopleLimitReached,
    /// `paid_work_closed`: the hub takes no terms with a price.
    PaidWorkClosed,
    /// `price_fixed`: a part that is paid or has a draft would get another
    /// price.
    PriceFixed,
    /// `part_not_paid`: a part with a price takes no draft without its money.
    PartNotPaid,
    /// `part_disputed`: a part takes no draft while the payer's bank asks for its
    /// money.
    PartDisputed,
    /// `part_open`: the part can still come, so its money stays.
    PartOpen,
    /// `part_objected`: the side that pays objected to the part, and staff
    /// decide.
    PartObjected,
    /// `cannot_object`: the caller did not pay for the part, or can object to it
    /// not yet or no more.
    CannotObject,
    /// `objection_not_found`: there is no such objection for the caller.
    ObjectionNotFound,
    /// `objection_closed`: the objection is answered or decided, or its time is
    /// over.
    ObjectionClosed,
    /// `objection_waits`: staff decide once the other side has written, or its
    /// days are over.
    ObjectionWaits,
    /// `partnership_not_found`: the terms that hold are no partnership.
    PartnershipNotFound,
    /// `month_not_found`: the caller paid for no such month of a partnership.
    MonthNotFound,
    /// `month_open`: a month of a partnership is not over, so nobody confirms it.
    MonthOpen,
    /// The code of section 8 of `docs/protocol/collaborations.md` for a
    /// signature that does not verify.
    Unverified(Error),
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
            Self::PostNotFound => "post_not_found",
            Self::NotReachable => "not_reachable",
            Self::AskedRecently => "asked_recently",
            Self::RequestOpen => "request_open",
            Self::OpenRequestLimitReached => "open_request_limit_reached",
            Self::DailyRequestLimitReached => "daily_request_limit_reached",
            Self::RequestNotFound => "request_not_found",
            Self::RequestAnswered => "request_answered",
            Self::RequestRemoved => "request_removed",
            Self::InvalidTerms => "invalid_terms",
            Self::InvalidNote => "invalid_note",
            Self::TermsChanged => "terms_changed",
            Self::VersionLimitReached => "version_limit_reached",
            Self::LastDayPassed => "last_day_passed",
            Self::PartNotFound => "part_not_found",
            Self::DraftNotFound => "draft_not_found",
            Self::DraftWaits => "draft_waits",
            Self::DraftChanged => "draft_changed",
            Self::NoRoundsLeft => "no_rounds_left",
            Self::PartLive => "part_live",
            Self::MissingPartnershipLabel => "missing_partnership_label",
            Self::DraftUsed => "draft_used",
            Self::FiguresAgreed => "figures_agreed",
            Self::PageNotPublic => "page_not_public",
            Self::NotAMember => "not_a_member",
            Self::ThreadPeopleLimitReached => "thread_people_limit_reached",
            Self::PaidWorkClosed => "paid_work_closed",
            Self::PriceFixed => "price_fixed",
            Self::PartNotPaid => "part_not_paid",
            Self::PartDisputed => "part_disputed",
            Self::PartOpen => "part_open",
            Self::PartObjected => "part_objected",
            Self::CannotObject => "cannot_object",
            Self::ObjectionNotFound => "objection_not_found",
            Self::ObjectionClosed => "objection_closed",
            Self::ObjectionWaits => "objection_waits",
            Self::PartnershipNotFound => "partnership_not_found",
            Self::MonthNotFound => "month_not_found",
            Self::MonthOpen => "month_open",
            Self::Unverified(error) => error.code(),
        }
    }

    fn status(self) -> StatusCode {
        match self {
            Self::Malformed
            | Self::InvalidCursor
            | Self::InvalidLimit
            | Self::InvalidTitle
            | Self::InvalidBrief
            | Self::InvalidTerms
            | Self::InvalidNote => StatusCode::BAD_REQUEST,
            Self::AskedRecently
            | Self::RequestOpen
            | Self::OpenRequestLimitReached
            | Self::DailyRequestLimitReached
            | Self::RequestAnswered
            | Self::RequestRemoved
            | Self::TermsChanged
            | Self::VersionLimitReached
            | Self::DraftWaits
            | Self::DraftChanged
            | Self::NoRoundsLeft
            | Self::PartLive
            | Self::DraftUsed
            | Self::ThreadPeopleLimitReached
            | Self::PriceFixed
            | Self::PartNotPaid
            | Self::PartDisputed
            | Self::PartOpen
            | Self::FiguresAgreed
            | Self::PartObjected
            | Self::CannotObject
            | Self::ObjectionClosed
            | Self::ObjectionWaits
            | Self::MonthOpen
            | Self::PageNotPublic => StatusCode::CONFLICT,
            Self::RequestNotFound
            | Self::PartNotFound
            | Self::DraftNotFound
            | Self::ObjectionNotFound
            | Self::PartnershipNotFound
            | Self::MonthNotFound
            | Self::PostNotFound => StatusCode::NOT_FOUND,
            Self::PaidWorkClosed => StatusCode::FORBIDDEN,
            Self::AccountDeleted => StatusCode::GONE,
            Self::NotReachable
            | Self::LastDayPassed
            | Self::MissingPartnershipLabel
            | Self::NotAMember => StatusCode::UNPROCESSABLE_ENTITY,
            // As in the comments module: bytes that do not parse are 400, a
            // signer or a signature that does not hold up is 403.
            Self::Unverified(error) => match error {
                Error::WrongSigner | Error::BadSignature | Error::WrongAccount => {
                    StatusCode::FORBIDDEN
                }
                Error::TermsMismatch | Error::NotYetValid => StatusCode::UNPROCESSABLE_ENTITY,
                _ => StatusCode::BAD_REQUEST,
            },
        }
    }
}
