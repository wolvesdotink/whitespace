//! The refusal codes of the signed routes and their HTTP statuses.

use axum::http::StatusCode;
use ws_core::RefusalCode;

/// Everything a signed route can fail with.
pub(crate) type Failure = ws_core::Failure<Code>;

/// The `code` member of a problem. The routes say when each comes.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Code {
    Malformed,
    AccountDeleted,
    PaymentsOff,
    WordsOutdated,
    TermsNotCurrent,
    CountryNotSupported,
    CountryFixed,
    NotStarted,
    ProviderUnavailable,
    AmountTooSmall,
    CannotReceive,
    SupportLimitReached,
    PaymentIdTaken,
    SupportClosed,
    PaymentNotFound,
    ActionIdTaken,
    ActionNotPossible,
    ProjectNotFound,
    NotTheOwner,
    NotAMember,
    SplitChanged,
    GoalOpen,
    GoalEnded,
    GoalWordsInvalid,
    GoalWordsRemoved,
    NothingShown,
    PaidWorkClosed,
    PartNotFound,
    PartPaid,
    PartsLimitReached,
    MonthNotOver,
    PayerNotSetUp,
}

impl From<crate::Error> for Failure {
    fn from(error: crate::Error) -> Self {
        match error {
            crate::Error::Database(error) => Self::Database(error),
            crate::Error::Rate(error) => error.into(),
            crate::Error::Provider(_) => Self::Internal("a call was not answered"),
            crate::Error::Internal(what) => Self::Internal(what),
        }
    }
}

impl From<Failure> for crate::Error {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Database(error) => Self::Database(error),
            Failure::Internal(what) => Self::Internal(what),
            Failure::Refused { .. }
            | Failure::Suspended(_)
            | Failure::Answered(_)
            | Failure::Busy => Self::Internal("a read was refused"),
        }
    }
}

impl RefusalCode for Code {
    const MODULE: &'static str = "payments";
    const MALFORMED: Self = Self::Malformed;
    // A client takes a cursor from the page before, so it has no use for more.
    const INVALID_CURSOR: Self = Self::Malformed;
    const INVALID_LIMIT: Self = Self::Malformed;
    const ACCOUNT_DELETED: Self = Self::AccountDeleted;

    fn as_str(self) -> &'static str {
        match self {
            Self::Malformed => "malformed",
            Self::AccountDeleted => "account_deleted",
            Self::PaymentsOff => "payments_off",
            Self::WordsOutdated => "words_outdated",
            Self::TermsNotCurrent => "terms_not_current",
            Self::CountryNotSupported => "country_not_supported",
            Self::CountryFixed => "country_fixed",
            Self::NotStarted => "not_started",
            Self::ProviderUnavailable => "provider_unavailable",
            Self::AmountTooSmall => "amount_too_small",
            Self::CannotReceive => "cannot_receive",
            Self::SupportLimitReached => "support_limit_reached",
            Self::PaymentIdTaken => "payment_id_taken",
            Self::SupportClosed => "support_closed",
            Self::PaymentNotFound => "payment_not_found",
            Self::ActionIdTaken => "action_id_taken",
            Self::ActionNotPossible => "action_not_possible",
            Self::ProjectNotFound => "project_not_found",
            Self::NotTheOwner => "not_the_owner",
            Self::NotAMember => "not_a_member",
            Self::SplitChanged => "split_changed",
            Self::GoalOpen => "goal_open",
            Self::GoalEnded => "goal_ended",
            Self::GoalWordsInvalid => "goal_words_invalid",
            Self::GoalWordsRemoved => "goal_words_removed",
            Self::NothingShown => "nothing_shown",
            Self::PaidWorkClosed => "paid_work_closed",
            Self::PartNotFound => "part_not_found",
            Self::PartPaid => "part_paid",
            Self::PartsLimitReached => "parts_limit_reached",
            Self::MonthNotOver => "month_not_over",
            Self::PayerNotSetUp => "payer_not_set_up",
        }
    }

    fn status(self) -> StatusCode {
        match self {
            Self::Malformed => StatusCode::BAD_REQUEST,
            Self::AccountDeleted => StatusCode::GONE,
            Self::PaymentNotFound
            | Self::ProjectNotFound
            | Self::NothingShown
            | Self::PartNotFound => StatusCode::NOT_FOUND,
            Self::NotTheOwner | Self::PaidWorkClosed => StatusCode::FORBIDDEN,
            Self::CountryNotSupported | Self::AmountTooSmall | Self::GoalWordsInvalid => {
                StatusCode::UNPROCESSABLE_ENTITY
            }
            Self::WordsOutdated
            | Self::TermsNotCurrent
            | Self::CountryFixed
            | Self::NotStarted
            | Self::CannotReceive
            | Self::SupportLimitReached
            | Self::PaymentIdTaken
            | Self::ActionIdTaken
            | Self::ActionNotPossible
            | Self::NotAMember
            | Self::SplitChanged
            | Self::GoalOpen
            | Self::GoalEnded
            | Self::GoalWordsRemoved
            | Self::PartPaid
            | Self::PartsLimitReached
            | Self::MonthNotOver
            | Self::PayerNotSetUp
            | Self::SupportClosed => StatusCode::CONFLICT,
            Self::PaymentsOff | Self::ProviderUnavailable => StatusCode::SERVICE_UNAVAILABLE,
        }
    }
}
