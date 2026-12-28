//! Error codes, HTTP statuses and the problem responses built from them.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use tracing::error;
use ws_core::{LookupError, Problem};

/// A machine-readable error code, the `code` member of a problem. The
/// README says when each is sent. The staff routes also answer the codes
/// of the staff verifier, which are not listed here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Code {
    Malformed,
    InvalidReport,
    InvalidCursor,
    PostNotFound,
    CaseNotFound,
    AccountDeleted,
    InvalidDecision,
    CaseClosed,
    InvalidComplaint,
    DecisionNotFound,
    ComplaintNotFound,
    ComplaintDecided,
    OwnDecision,
    ReversalNotBuilt,
    CommentNotFound,
    CannotPublish,
    NoPriorWarning,
    NoRepeatedBreaches,
    NoPriorSuspension,
    SuspensionNotRunning,
    StoryNotFound,
    ProfileNotFound,
    OrganisationNotFound,
    ProjectNotFound,
    RequestNotFound,
    ReportNotFound,
    ImageNotFound,
    YearNotCounted,
    YearNotOver,
    ReportsSetAside,
    InvalidOrder,
    OrderEntered,
    OrderNotFound,
    OrderUndecided,
    OrderSilent,
    NobodyToTell,
    CaseChanged,
    KnownImage,
    ConversationNotFound,
    MessagesNotFound,
    NothingToTakeBack,
    ComplaintOpen,
    OrderHolds,
    OwnerOnly,
    DecisionTakenBack,
}

impl Code {
    /// The code as it appears in the `code` member of a problem.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Malformed => "malformed",
            Self::InvalidReport => "invalid_report",
            Self::InvalidCursor => "invalid_cursor",
            Self::PostNotFound => "post_not_found",
            Self::CaseNotFound => "case_not_found",
            Self::AccountDeleted => "account_deleted",
            Self::InvalidDecision => "invalid_decision",
            Self::CaseClosed => "case_closed",
            Self::InvalidComplaint => "invalid_complaint",
            Self::DecisionNotFound => "decision_not_found",
            Self::ComplaintNotFound => "complaint_not_found",
            Self::ComplaintDecided => "complaint_decided",
            Self::OwnDecision => "own_decision",
            Self::ReversalNotBuilt => "reversal_not_built",
            Self::CommentNotFound => "comment_not_found",
            Self::CannotPublish => "cannot_publish",
            Self::NoPriorWarning => "no_prior_warning",
            Self::NoRepeatedBreaches => "no_repeated_breaches",
            Self::NoPriorSuspension => "no_prior_suspension",
            Self::SuspensionNotRunning => "suspension_not_running",
            Self::StoryNotFound => "story_not_found",
            Self::ImageNotFound => "image_not_found",
            Self::ProfileNotFound => "profile_not_found",
            Self::OrganisationNotFound => "organisation_not_found",
            Self::ProjectNotFound => "project_not_found",
            Self::RequestNotFound => "request_not_found",
            Self::ReportNotFound => "report_not_found",
            Self::YearNotCounted => "year_not_counted",
            Self::YearNotOver => "year_not_over",
            Self::ReportsSetAside => "reports_set_aside",
            Self::InvalidOrder => "invalid_order",
            Self::OrderEntered => "order_entered",
            Self::OrderNotFound => "order_not_found",
            Self::OrderUndecided => "order_undecided",
            Self::OrderSilent => "order_silent",
            Self::NobodyToTell => "nobody_to_tell",
            Self::CaseChanged => "case_changed",
            Self::KnownImage => "known_image",
            Self::ConversationNotFound => "conversation_not_found",
            Self::MessagesNotFound => "messages_not_found",
            Self::NothingToTakeBack => "nothing_to_take_back",
            Self::ComplaintOpen => "complaint_open",
            Self::OrderHolds => "order_holds",
            Self::OwnerOnly => "owner_only",
            Self::DecisionTakenBack => "decision_taken_back",
        }
    }

    /// The HTTP status of a refusal with this code: what does not parse is
    /// 400, a report, a decision or a complaint that parses but breaks a
    /// rule 422, as does a reversal this version cannot make,
    /// what does not exist 404, a case or a complaint decided before and a
    /// decision the records do not allow 409, as is a known picture that the
    /// caller did not say it expects, a deleted account 410,
    /// and a report of an account whose reports are set aside and what only an
    /// owner may do 403.
    pub(crate) const fn status(self) -> StatusCode {
        match self {
            Self::Malformed | Self::InvalidCursor => StatusCode::BAD_REQUEST,
            Self::InvalidReport
            | Self::InvalidDecision
            | Self::InvalidComplaint
            | Self::InvalidOrder
            | Self::ReversalNotBuilt => StatusCode::UNPROCESSABLE_ENTITY,
            Self::PostNotFound
            | Self::CommentNotFound
            | Self::StoryNotFound
            | Self::ImageNotFound
            | Self::ProfileNotFound
            | Self::OrganisationNotFound
            | Self::ProjectNotFound
            | Self::RequestNotFound
            | Self::ReportNotFound
            | Self::ConversationNotFound
            | Self::MessagesNotFound
            | Self::CaseNotFound
            | Self::DecisionNotFound
            | Self::ComplaintNotFound
            | Self::OrderNotFound
            | Self::YearNotCounted => StatusCode::NOT_FOUND,
            Self::CaseClosed
            | Self::ComplaintDecided
            | Self::OwnDecision
            | Self::OrderEntered
            | Self::CannotPublish
            | Self::NoPriorWarning
            | Self::NoRepeatedBreaches
            | Self::NoPriorSuspension
            | Self::SuspensionNotRunning
            | Self::OrderUndecided
            | Self::OrderSilent
            | Self::NobodyToTell
            | Self::CaseChanged
            | Self::KnownImage
            | Self::NothingToTakeBack
            | Self::ComplaintOpen
            | Self::OrderHolds
            | Self::DecisionTakenBack
            | Self::YearNotOver => StatusCode::CONFLICT,
            Self::AccountDeleted => StatusCode::GONE,
            Self::ReportsSetAside | Self::OwnerOnly => StatusCode::FORBIDDEN,
        }
    }
}

/// Why a request failed.
#[derive(Debug)]
pub(crate) enum Failure {
    /// The request is refused with `code`. `pointer` names the member of
    /// the body the refusal is about, if one.
    Refused {
        code: Code,
        detail: &'static str,
        pointer: Option<&'static str>,
    },
    /// A problem made elsewhere, such as the staff log's.
    Problem(Problem),
    /// What the request reads changed on every attempt: 503 `busy` with
    /// `Retry-After: 1`, ask again.
    Busy,
    /// The database failed.
    Database(sqlx::Error),
    /// The records are inconsistent, or the app is wired wrong.
    Internal(&'static str),
}

impl Failure {
    /// A refusal with `code`, explained by `detail`.
    pub(crate) const fn refuse(code: Code, detail: &'static str) -> Self {
        Self::Refused {
            code,
            detail,
            pointer: None,
        }
    }

    /// An `invalid_report` refusal about the body member `pointer`.
    pub(crate) const fn invalid(pointer: &'static str, detail: &'static str) -> Self {
        Self::Refused {
            code: Code::InvalidReport,
            detail,
            pointer: Some(pointer),
        }
    }

    /// An `invalid_order` refusal about the body member `pointer`.
    pub(crate) const fn invalid_order(pointer: &'static str, detail: &'static str) -> Self {
        Self::Refused {
            code: Code::InvalidOrder,
            detail,
            pointer: Some(pointer),
        }
    }

    /// An `invalid_report` refusal about the message at `place` of a report.
    pub(crate) fn invalid_message(place: usize, detail: &'static str) -> Self {
        let code = Code::InvalidReport;
        let problem = Problem::new(code.status()).with_code(code.as_str());
        let pointer = format!("/messages/{place}");
        Self::Problem(problem.with_detail(detail).with_pointer(pointer))
    }

    /// An `invalid_decision` refusal about the body member `pointer`.
    pub(crate) const fn invalid_decision(pointer: &'static str, detail: &'static str) -> Self {
        Self::Refused {
            code: Code::InvalidDecision,
            detail,
            pointer: Some(pointer),
        }
    }
}

impl From<sqlx::Error> for Failure {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

impl From<Problem> for Failure {
    fn from(problem: Problem) -> Self {
        Self::Problem(problem)
    }
}

impl From<LookupError> for Failure {
    fn from(error: LookupError) -> Self {
        match error {
            LookupError::Database(err) => Self::Database(err),
            LookupError::Internal(what) => Self::Internal(what),
            LookupError::HubKeyUnusable(_) | LookupError::Busy => {
                Self::Internal("a lookup of posts or standings failed otherwise")
            }
        }
    }
}

/// `failure` as the modules read it that ask through a trait of ws-core.
pub(crate) fn lookup(failure: Failure) -> LookupError {
    match failure {
        Failure::Database(err) => LookupError::Database(err),
        Failure::Busy => LookupError::Busy,
        Failure::Internal(what) => LookupError::Internal(what),
        Failure::Refused { .. } | Failure::Problem(_) => {
            LookupError::Internal("holding content was refused")
        }
    }
}

/// What a log line may say about a failure: its kind, and for a database
/// error only its SQLSTATE, since a message can quote an account id.
pub(crate) fn loggable(failure: &Failure) -> String {
    match failure {
        Failure::Refused { code, .. } => code.as_str().to_owned(),
        Failure::Problem(problem) => problem.code().unwrap_or("a problem").to_owned(),
        Failure::Busy => ws_core::BUSY.to_owned(),
        Failure::Database(err) => ws_core::loggable_database_error(err).to_string(),
        Failure::Internal(what) => (*what).to_owned(),
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        match self {
            Self::Refused {
                code,
                detail,
                pointer,
            } => {
                let problem = Problem::new(code.status())
                    .with_code(code.as_str())
                    .with_detail(detail);
                match pointer {
                    Some(pointer) => problem.with_pointer(pointer),
                    None => problem,
                }
                .into_response()
            }
            Self::Problem(problem) => problem.into_response(),
            Self::Busy => {
                let mut response = Problem::new(StatusCode::SERVICE_UNAVAILABLE)
                    .with_code(ws_core::BUSY)
                    .with_detail(
                        "What this request reads changed while the hub answered. Ask again.",
                    )
                    .into_response();
                response.headers_mut().insert(
                    axum::http::header::RETRY_AFTER,
                    axum::http::HeaderValue::from_static("1"),
                );
                response
            }
            Self::Database(err) => {
                error!(error = %ws_core::loggable_database_error(&err), "moderation: database error");
                Problem::new(StatusCode::SERVICE_UNAVAILABLE)
                    .with_detail("The database did not answer.")
                    .into_response()
            }
            Self::Internal(what) => {
                error!(what, "moderation: internal error");
                Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response()
            }
        }
    }
}
