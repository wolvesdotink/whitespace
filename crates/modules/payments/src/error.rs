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
    CountryNotSupported,
    CountryFixed,
    NotStarted,
    ProviderUnavailable,
}

impl RefusalCode for Code {
    const MODULE: &'static str = "payments";
    const MALFORMED: Self = Self::Malformed;
    // The module has no lists.
    const INVALID_CURSOR: Self = Self::Malformed;
    const INVALID_LIMIT: Self = Self::Malformed;
    const ACCOUNT_DELETED: Self = Self::AccountDeleted;

    fn as_str(self) -> &'static str {
        match self {
            Self::Malformed => "malformed",
            Self::AccountDeleted => "account_deleted",
            Self::PaymentsOff => "payments_off",
            Self::WordsOutdated => "words_outdated",
            Self::CountryNotSupported => "country_not_supported",
            Self::CountryFixed => "country_fixed",
            Self::NotStarted => "not_started",
            Self::ProviderUnavailable => "provider_unavailable",
        }
    }

    fn status(self) -> StatusCode {
        match self {
            Self::Malformed => StatusCode::BAD_REQUEST,
            Self::AccountDeleted => StatusCode::GONE,
            Self::CountryNotSupported => StatusCode::UNPROCESSABLE_ENTITY,
            Self::WordsOutdated | Self::CountryFixed | Self::NotStarted => StatusCode::CONFLICT,
            Self::PaymentsOff | Self::ProviderUnavailable => StatusCode::SERVICE_UNAVAILABLE,
        }
    }
}
