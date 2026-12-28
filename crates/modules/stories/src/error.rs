//! Error codes, HTTP statuses and the problem responses built from them.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use tracing::error;
use ws_core::{BUSY, HUB_KEY_UNUSABLE, LookupError, Problem, RateLimited};
use ws_protocol::UnixTime;
use ws_protocol::post::PublishCode;

/// A machine-readable error code, the `code` member of a problem: the
/// codes of section 12 of `docs/protocol/stories.md` that a refusal of
/// this module can carry, and the module's own codes. The README says
/// when each is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Code {
    Malformed,
    OverLimit,
    UnknownVersion,
    UnknownCriticalExtension,
    UnsupportedAlgorithm,
    WrongStructureType,
    UnsupportedBlock,
    WrongSigner,
    BadSignature,
    WrongAccount,
    NotYetValid,
    Expired,
    ManifestMismatch,
    UnknownSource,
    MediaMismatch,
    LastingManifest,
    ExpiringManifest,
    InvalidCharacters,
    NotNormalized,
    InvalidFormat,
    ClusterTooLong,
    TooLong,
    AspectMismatch,
    UnusedMedia,
    MediaNotScanned,
    MediaRefused,
    PosterMissing,
    DurationMismatch,
    VideoTooLong,
    StoryIdMismatch,
    StoryDeleted,
    PageNotPublic,
    ProjectPublic,
    MentionRefused,
    DraftNotApproved,
    ProjectOpensLater,
    PartnershipNotRunning,
    MissingPartnershipLabel,
    StoryNotFound,
    PageNotFound,
    AccountDeleted,
}

impl Code {
    /// The code as it appears in the `code` member of a problem.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Malformed => "malformed",
            Self::OverLimit => "over_limit",
            Self::UnknownVersion => "unknown_version",
            Self::UnknownCriticalExtension => "unknown_critical_extension",
            Self::UnsupportedAlgorithm => "unsupported_algorithm",
            Self::WrongStructureType => "wrong_structure_type",
            Self::UnsupportedBlock => "unsupported_block",
            Self::WrongSigner => "wrong_signer",
            Self::BadSignature => "bad_signature",
            Self::WrongAccount => "wrong_account",
            Self::NotYetValid => "not_yet_valid",
            Self::Expired => "expired",
            Self::ManifestMismatch => "manifest_mismatch",
            Self::UnknownSource => "unknown_source",
            Self::MediaMismatch => "media_mismatch",
            Self::LastingManifest => "lasting_manifest",
            Self::ExpiringManifest => "expiring_manifest",
            Self::InvalidCharacters => "invalid_characters",
            Self::NotNormalized => "not_normalized",
            Self::InvalidFormat => "invalid_format",
            Self::ClusterTooLong => "cluster_too_long",
            Self::TooLong => "too_long",
            Self::AspectMismatch => "aspect_mismatch",
            Self::UnusedMedia => "unused_media",
            Self::MediaNotScanned => "media_not_scanned",
            Self::MediaRefused => "media_refused",
            Self::PosterMissing => "poster_missing",
            Self::DurationMismatch => "duration_mismatch",
            Self::VideoTooLong => "video_too_long",
            Self::StoryIdMismatch => "story_id_mismatch",
            Self::StoryDeleted => "story_deleted",
            Self::PageNotPublic => "page_not_public",
            Self::ProjectPublic => "project_public",
            Self::MentionRefused => "mention_refused",
            Self::DraftNotApproved => "draft_not_approved",
            Self::ProjectOpensLater => "project_opens_later",
            Self::PartnershipNotRunning => "partnership_not_running",
            Self::MissingPartnershipLabel => "missing_partnership_label",
            Self::StoryNotFound => "story_not_found",
            Self::PageNotFound => "page_not_found",
            Self::AccountDeleted => "account_deleted",
        }
    }

    /// The HTTP status of a refusal with this code, as for posts: bytes
    /// that do not parse are 400, a signer, signature or account that does
    /// not hold up 403, a story that verifies but breaks a rule of
    /// publishing or of time 422, a deleted story id and a mention the hub does
    /// not take or a draft that nobody approved 409, an unknown story
    /// or project 404 and a deleted account 410.
    pub(crate) const fn status(self) -> StatusCode {
        match self {
            Self::Malformed
            | Self::OverLimit
            | Self::UnknownVersion
            | Self::UnknownCriticalExtension
            | Self::UnsupportedAlgorithm
            | Self::WrongStructureType
            | Self::StoryIdMismatch => StatusCode::BAD_REQUEST,
            Self::WrongSigner | Self::BadSignature | Self::WrongAccount => StatusCode::FORBIDDEN,
            Self::UnsupportedBlock
            | Self::NotYetValid
            | Self::Expired
            | Self::UnknownSource
            | Self::MediaMismatch
            | Self::LastingManifest
            | Self::InvalidCharacters
            | Self::NotNormalized
            | Self::InvalidFormat
            | Self::ClusterTooLong
            | Self::TooLong
            | Self::AspectMismatch
            | Self::UnusedMedia
            | Self::MediaRefused
            | Self::ExpiringManifest
            | Self::PosterMissing
            | Self::DurationMismatch
            | Self::VideoTooLong
            | Self::MissingPartnershipLabel => StatusCode::UNPROCESSABLE_ENTITY,
            Self::ManifestMismatch
            | Self::MediaNotScanned
            | Self::StoryDeleted
            | Self::PageNotPublic
            | Self::ProjectPublic
            | Self::MentionRefused
            | Self::DraftNotApproved
            | Self::ProjectOpensLater
            | Self::PartnershipNotRunning => StatusCode::CONFLICT,
            Self::StoryNotFound | Self::PageNotFound => StatusCode::NOT_FOUND,
            Self::AccountDeleted => StatusCode::GONE,
        }
    }

    /// The code of a protocol error the hub can meet when it parses and
    /// verifies a story, or `None` for one it cannot meet.
    const fn from_protocol(error: ws_protocol::Error) -> Option<Self> {
        use ws_protocol::Error as E;
        Some(match error {
            E::Malformed => Self::Malformed,
            E::OverLimit => Self::OverLimit,
            E::UnknownVersion => Self::UnknownVersion,
            E::UnknownCriticalExtension => Self::UnknownCriticalExtension,
            E::UnsupportedAlgorithm => Self::UnsupportedAlgorithm,
            E::WrongStructureType => Self::WrongStructureType,
            E::UnsupportedBlock => Self::UnsupportedBlock,
            E::WrongSigner => Self::WrongSigner,
            E::BadSignature => Self::BadSignature,
            E::WrongAccount => Self::WrongAccount,
            E::NotYetValid => Self::NotYetValid,
            E::Expired => Self::Expired,
            E::ManifestMismatch | E::PublicationMismatch => Self::ManifestMismatch,
            E::UnknownSource => Self::UnknownSource,
            E::MediaMismatch => Self::MediaMismatch,
            E::LastingManifest => Self::LastingManifest,
            E::ExpiringManifest => Self::ExpiringManifest,
            _ => return None,
        })
    }

    /// The code of a refusal of the publish rule, or `None` for one a
    /// story cannot meet.
    const fn from_publish(code: PublishCode) -> Option<Self> {
        Some(match code {
            PublishCode::InvalidCharacters => Self::InvalidCharacters,
            PublishCode::NotNormalized => Self::NotNormalized,
            PublishCode::InvalidFormat => Self::InvalidFormat,
            PublishCode::ClusterTooLong => Self::ClusterTooLong,
            PublishCode::TooLong => Self::TooLong,
            PublishCode::UnusedMedia => Self::UnusedMedia,
            PublishCode::AspectMismatch => Self::AspectMismatch,
            _ => return None,
        })
    }
}

/// Everything a route can fail with.
#[derive(Debug)]
pub(crate) enum Failure {
    /// The request breaks a rule. The client gets the code and the detail.
    Refused { code: Code, detail: &'static str },
    /// The refusal of [`ws_core::acting_account`], as it is.
    Problem(Problem),
    /// The organisation the story names has no budget left.
    RateLimited(RateLimited),
    /// The account shows its content only to people who are signed in, and
    /// the request carries no reading pass.
    SignInRequired,
    /// The database failed.
    Database(sqlx::Error),
    /// A hub key cannot sign or be supplied for verification, or this
    /// process's hub key configuration is not the active one. The text is
    /// for the log.
    HubKeyUnusable(String),
    /// The directory reached its work limit, or a story's eligibility
    /// changed during every read attempt.
    Busy,
    /// The records are inconsistent, or the app is wired wrong.
    Internal(&'static str),
}

impl Failure {
    /// A refusal with `code`, explained by `detail`.
    pub(crate) const fn refuse(code: Code, detail: &'static str) -> Self {
        Self::Refused { code, detail }
    }

    /// A paid part cannot show in its project before `until`.
    pub(crate) fn opens_later(until: UnixTime) -> Self {
        let refused = refusal(
            Code::ProjectOpensLater,
            "The project of this paid part is public from the time in until on. Before that only its \
             members would see it there. Publish it elsewhere, or wait.",
        );
        Self::Problem(refused.with_until(until))
    }

    /// A refusal for a protocol error met while parsing or verifying a
    /// story.
    pub(crate) fn protocol(error: ws_protocol::Error) -> Self {
        match Code::from_protocol(error) {
            Some(code) => Self::refuse(code, "The story does not verify."),
            None => Self::Internal("a protocol error the hub cannot meet"),
        }
    }

    /// A refusal of the publish rule.
    pub(crate) fn publish(code: PublishCode) -> Self {
        match Code::from_publish(code) {
            Some(code) => Self::refuse(code, "The story breaks a rule of publishing."),
            None => Self::Internal("a publish refusal the hub cannot meet"),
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
            LookupError::HubKeyUnusable(why) => Self::HubKeyUnusable(why),
            LookupError::Busy => Self::Busy,
            LookupError::Internal(what) => Self::Internal(what),
        }
    }
}

/// For the caller of a trait of `ws-core`, whose reads and writes refuse
/// nothing.
impl From<Failure> for LookupError {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Database(err) => Self::Database(err),
            Failure::HubKeyUnusable(why) => Self::HubKeyUnusable(why),
            Failure::Busy => Self::Busy,
            Failure::Internal(what) => Self::Internal(what),
            Failure::Refused { .. }
            | Failure::Problem(_)
            | Failure::RateLimited(_)
            | Failure::SignInRequired => Self::Internal("a lookup of stories was refused"),
        }
    }
}

impl Failure {
    /// The refusal as another module passes it on, or what that module treats
    /// as a failed lookup.
    pub(crate) fn answered(self) -> Result<Box<Problem>, LookupError> {
        match self {
            Self::Refused { code, detail } => Ok(Box::new(refusal(code, detail))),
            Self::Problem(problem) => Ok(Box::new(problem)),
            Self::RateLimited(refused) => Ok(Box::new(refused.problem())),
            other => Err(other.into()),
        }
    }
}

fn refusal(code: Code, detail: &'static str) -> Problem {
    Problem::new(code.status())
        .with_code(code.as_str())
        .with_detail(detail)
}

/// What a log line may say about a failure: its kind, and for a database
/// error only its SQLSTATE, since a message can quote a key such as an
/// account or story id.
pub(crate) fn loggable(failure: &Failure) -> String {
    match failure {
        Failure::Refused { code, .. } => code.as_str().to_owned(),
        Failure::Database(err) => ws_core::loggable_database_error(err).to_string(),
        Failure::HubKeyUnusable(_) => "a hub key unusable".to_owned(),
        Failure::Problem(_) | Failure::RateLimited(_) => "a refusal".to_owned(),
        Failure::SignInRequired => "sign in required".to_owned(),
        Failure::Busy => "busy".to_owned(),
        Failure::Internal(what) => (*what).to_owned(),
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        match self {
            Self::Refused { code, detail } => refusal(code, detail).into_response(),
            Self::Problem(problem) => problem.into_response(),
            Self::RateLimited(refused) => refused.into_response(),
            Self::SignInRequired => ws_core::sign_in_required(),
            Self::Database(err) => {
                error!(error = %ws_core::loggable_database_error(&err), "stories: database error");
                Problem::new(StatusCode::SERVICE_UNAVAILABLE)
                    .with_detail("The database did not answer.")
                    .into_response()
            }
            Self::HubKeyUnusable(why) => {
                error!(why, "stories: a hub key is unusable");
                Problem::new(StatusCode::SERVICE_UNAVAILABLE)
                    .with_code(HUB_KEY_UNUSABLE)
                    .with_detail("The hub cannot use a hub key this answer needs.")
                    .into_response()
            }
            Self::Busy => {
                let mut response = Problem::new(StatusCode::SERVICE_UNAVAILABLE)
                    .with_code(BUSY)
                    .with_detail("The hub could not finish this answer. Ask again.")
                    .into_response();
                response
                    .headers_mut()
                    .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
                response
            }
            Self::Internal(what) => {
                error!(what, "stories: internal error");
                Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response()
            }
        }
    }
}
