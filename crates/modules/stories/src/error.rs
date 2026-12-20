//! Error codes, HTTP statuses and the problem responses built from them.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use tracing::error;
use ws_core::{BUSY, HUB_KEY_UNUSABLE, LookupError, Problem};
use ws_protocol::post::PublishCode;

/// A machine-readable error code, the `code` member of a problem: the
/// codes of section 12 of `docs/protocol/stories.md` that a refusal of
/// this module can carry, and the module's own codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Code {
    /// `malformed`: a path, query or body that does not parse, or an
    /// envelope or story that breaks the format.
    Malformed,
    /// `over_limit`: a language tag or extension list above its limit.
    OverLimit,
    /// `unknown_version`: an envelope or payload version this hub does not
    /// know.
    UnknownVersion,
    /// `unknown_critical_extension`: a critical extension of unknown type.
    UnknownCriticalExtension,
    /// `unsupported_algorithm`: a key or signature that is not ML-DSA-65,
    /// or a content id with an unknown hash algorithm.
    UnsupportedAlgorithm,
    /// `wrong_structure_type`: the envelope is not a story.
    WrongStructureType,
    /// `unsupported_block`: the story's block is one this version cannot
    /// show.
    UnsupportedBlock,
    /// `wrong_signer`: the hub has no record of the story's signing key,
    /// the key is not a device key of the request's account, or the hub
    /// recorded its revocation at or before the receipt time.
    WrongSigner,
    /// `bad_signature`: the story's signature does not verify.
    BadSignature,
    /// `wrong_account`: the story names another account than the request.
    WrongAccount,
    /// `not_yet_valid`: created at lies more than 300 seconds after the
    /// hub clock.
    NotYetValid,
    /// `expired`: created at lies 300 seconds or more before the hub
    /// clock, or, for a retry, the story has ended.
    Expired,
    /// `invalid_characters`: a text with a character the publish rule
    /// refuses.
    InvalidCharacters,
    /// `not_normalized`: a text not in NFC.
    NotNormalized,
    /// `invalid_format`: a text with a space or line break at an end, or
    /// too many line breaks in a row.
    InvalidFormat,
    /// `cluster_too_long`: a grapheme cluster of too many code points.
    ClusterTooLong,
    /// `too_long`: a text above 5000 grapheme clusters.
    TooLong,
    /// `image_story_not_supported`: the story shows an image, and this hub
    /// publishes text stories only. The module's own code.
    ImageStoryNotSupported,
    /// `story_id_mismatch`: the story id in the path is not the content id
    /// of the envelope in the body.
    StoryIdMismatch,
    /// `story_deleted`: the story id was deleted and is never published
    /// again.
    StoryDeleted,
    /// `story_not_found`: no story of the caller has this id.
    StoryNotFound,
    /// `account_deleted`: the hub deleted the account the request acts
    /// for.
    AccountDeleted,
}

impl Code {
    /// Every code, for tests and documentation.
    pub const ALL: [Self; 22] = [
        Self::Malformed,
        Self::OverLimit,
        Self::UnknownVersion,
        Self::UnknownCriticalExtension,
        Self::UnsupportedAlgorithm,
        Self::WrongStructureType,
        Self::UnsupportedBlock,
        Self::WrongSigner,
        Self::BadSignature,
        Self::WrongAccount,
        Self::NotYetValid,
        Self::Expired,
        Self::InvalidCharacters,
        Self::NotNormalized,
        Self::InvalidFormat,
        Self::ClusterTooLong,
        Self::TooLong,
        Self::ImageStoryNotSupported,
        Self::StoryIdMismatch,
        Self::StoryDeleted,
        Self::StoryNotFound,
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
            Self::UnsupportedBlock => "unsupported_block",
            Self::WrongSigner => "wrong_signer",
            Self::BadSignature => "bad_signature",
            Self::WrongAccount => "wrong_account",
            Self::NotYetValid => "not_yet_valid",
            Self::Expired => "expired",
            Self::InvalidCharacters => "invalid_characters",
            Self::NotNormalized => "not_normalized",
            Self::InvalidFormat => "invalid_format",
            Self::ClusterTooLong => "cluster_too_long",
            Self::TooLong => "too_long",
            Self::ImageStoryNotSupported => "image_story_not_supported",
            Self::StoryIdMismatch => "story_id_mismatch",
            Self::StoryDeleted => "story_deleted",
            Self::StoryNotFound => "story_not_found",
            Self::AccountDeleted => "account_deleted",
        }
    }

    /// The HTTP status of a refusal with this code, as for posts: bytes
    /// that do not parse are 400, a signer, signature or account that does
    /// not hold up 403, a story that verifies but breaks a rule of
    /// publishing or of time 422, a deleted story id 409, an unknown story
    /// 404 and a deleted account 410.
    pub const fn status(self) -> StatusCode {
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
            | Self::InvalidCharacters
            | Self::NotNormalized
            | Self::InvalidFormat
            | Self::ClusterTooLong
            | Self::TooLong
            | Self::ImageStoryNotSupported => StatusCode::UNPROCESSABLE_ENTITY,
            Self::StoryDeleted => StatusCode::CONFLICT,
            Self::StoryNotFound => StatusCode::NOT_FOUND,
            Self::AccountDeleted => StatusCode::GONE,
        }
    }

    /// The code of a protocol error the hub can meet when it parses and
    /// verifies a text story, or `None` for one it cannot meet.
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
            _ => return None,
        })
    }

    /// The code of a refusal of the publish rule of a text story, or
    /// `None` for one a text story cannot meet.
    const fn from_publish(code: PublishCode) -> Option<Self> {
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

/// Everything a route can fail with.
#[derive(Debug)]
pub(crate) enum Failure {
    /// The request breaks a rule. The client gets the code and the detail.
    Refused { code: Code, detail: &'static str },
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

/// What a log line may say about a failure: its kind, and for a database
/// error only its SQLSTATE, since a message can quote a key such as an
/// account or story id.
pub(crate) fn loggable(failure: &Failure) -> String {
    match failure {
        Failure::Refused { code, .. } => code.as_str().to_owned(),
        Failure::Database(err) => ws_core::loggable_database_error(err).to_string(),
        Failure::HubKeyUnusable(_) => "a hub key unusable".to_owned(),
        Failure::Busy => "busy".to_owned(),
        Failure::Internal(what) => (*what).to_owned(),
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
