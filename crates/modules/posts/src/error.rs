//! Error codes, HTTP statuses and the problem responses built from them.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use tracing::error;
use ws_core::{HUB_KEY_UNUSABLE, LookupError, Problem, RateLimited, Suspended};
use ws_protocol::UnixTime;
use ws_protocol::post::{PostError, PublishCode, PublishError};

/// A machine-readable error code, the `code` member of a problem.
///
/// The codes of sections 18.1 and 18.2 of `docs/protocol/posts.md` that a
/// refusal of this module can carry, and the module's own API codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Code {
    /// `malformed`: a path, query or body that does not parse, or an
    /// envelope or post that breaks the format.
    Malformed,
    /// `over_limit`: a count or length above its limit.
    OverLimit,
    /// `unknown_version`: an envelope or payload version this hub does not
    /// know.
    UnknownVersion,
    /// `unknown_critical_extension`: a critical extension of unknown type
    /// on the post.
    UnknownCriticalExtension,
    /// `unsupported_algorithm`: a key or signature that is not ML-DSA-65,
    /// or a content id with an unknown hash algorithm.
    UnsupportedAlgorithm,
    /// `wrong_structure_type`: the envelope is not a post.
    WrongStructureType,
    /// `wrong_signer`: the hub has no record of the post's signing key,
    /// the key is not a device key of the account the request acts for,
    /// or the hub recorded its revocation at or before the receipt time.
    WrongSigner,
    /// `bad_signature`: the post's signature does not verify.
    BadSignature,
    /// `not_yet_valid`: the post's created at lies more than 300 seconds
    /// after the hub clock.
    NotYetValid,
    /// `wrong_account`: the post names another account than the one the
    /// request acts for, or its manifest names another account than the
    /// post.
    WrongAccount,
    /// `manifest_mismatch`: the post names a media manifest the hub never
    /// accepted, or one its account deleted.
    ManifestMismatch,
    /// `expired`: the post's manifest has an expiry time that has passed.
    Expired,
    /// `expiring_manifest`: the post's manifest has an expiry time: it is
    /// a story's manifest.
    ExpiringManifest,
    /// `unknown_source`: a block names an object that is not an original of
    /// the manifest.
    UnknownSource,
    /// `media_mismatch`: a block names an original of a known media type that
    /// does not fit, such as a video as an image.
    MediaMismatch,
    /// `unsupported_block`: a block the hub cannot show.
    UnsupportedBlock,
    /// `invalid_characters`: a text with a character the publish rule
    /// refuses.
    InvalidCharacters,
    /// `not_normalized`: a text not in NFC.
    NotNormalized,
    /// `invalid_format`: a text with a space or line break at an end, or
    /// more than 2 line breaks in a row, or a title with one.
    InvalidFormat,
    /// `cluster_too_long`: a grapheme cluster of more than 16 code points.
    ClusterTooLong,
    /// `too_long`: the text blocks together above 5000 grapheme clusters, an
    /// alt text above 1500 or a title above 200.
    TooLong,
    /// `unused_media`: an original of the manifest that no block names.
    UnusedMedia,
    /// `aspect_mismatch`: an image whose pixel size does not match its
    /// block's aspect ratio (section 10.5), a video that is shown at another
    /// size than its block states, or a poster of another shape than its video.
    AspectMismatch,
    /// `media_not_scanned`: the hub has not finished with an original of the
    /// block: it holds no pixel size of an image, or no derivation of a video
    /// or a recording. Registering the manifest again does or says what is
    /// missing. A delisted image gets it too, and stays so.
    MediaNotScanned,
    /// `media_refused`: the hub will never publish the video or the recording
    /// of the block: its scan refused the file, or the hub delisted it.
    MediaRefused,
    /// `duration_mismatch`: a video or a recording that plays for another time
    /// than its block states.
    DurationMismatch,
    /// `unsupported_ratio`: a video narrower than 9:16 or wider than 16:9.
    UnsupportedRatio,
    /// `poster_missing`: a video block without a poster.
    PosterMissing,
    /// `post_id_mismatch`: the post id in the path is not the content id
    /// of the envelope in the body.
    PostIdMismatch,
    /// `post_deleted`: the post id was deleted and is never published
    /// again.
    PostDeleted,
    /// `page_not_public`: the post names an organisation whose page is not
    /// public: its website is not verified, a moderator removed it, or none of
    /// its owners has an open account.
    PageNotPublic,
    /// `project_public`: the author was told that only the members of the
    /// project read the post, and the project is public.
    ProjectPublic,
    /// `draft_not_approved`: the post is a draft of a collaboration that the
    /// other side did not approve, or whose approval counts no longer.
    DraftNotApproved,
    /// `project_opens_later`: the post is a part with a price, and its project
    /// has to stay private for some days yet.
    ProjectOpensLater,
    /// `partnership_not_running`: no paid month runs in the partnership that the
    /// request names, or its author does not deliver in it.
    PartnershipNotRunning,
    /// `shared_draft_changed`: the draft of the organisation has another version
    /// than the one that the member read.
    SharedDraftChanged,
    /// `shared_draft_gone`: the organisation has no such draft any more.
    SharedDraftGone,
    /// `missing_partnership_label`: a post for a partnership lacks the
    /// paid-partnership label.
    MissingPartnershipLabel,
    /// `too_many_highlights`: the author has as many highlights as a profile
    /// shows, [`MAX_HIGHLIGHTS`](crate::MAX_HIGHLIGHTS).
    TooManyHighlights,
    /// `page_not_found`: no organisation or project with this id takes from the
    /// caller what they ask, or this hub has none that takes posts.
    PageNotFound,
    /// `post_not_found`: no published post has this id, or it was deleted,
    /// or it belongs to another account than the one the request acts for.
    PostNotFound,
    /// `topic_removed`: a moderator took this topic off the post, and the
    /// decision stands.
    TopicRemoved,
    /// `area_removed`: a moderator took this place off the post, and the
    /// decision stands.
    AreaRemoved,
    /// `collection_not_found`: the hub keeps no collection with this id.
    CollectionNotFound,
    /// `collection_changed`: the version is not the newest of the collection.
    CollectionChanged,
    /// `collection_ended`: the collection ended, and nobody changes it.
    CollectionEnded,
    /// `too_many_collections`: as many run as can at once.
    TooManyCollections,
    /// `post_unfit`: no collection shows an advertisement, a highlight or what
    /// its author keeps out.
    PostUnfit,
    /// `same_account`: another post of the collection is by the same account.
    SameAccount,
    /// `invalid_end`: the end is past, or too long after the start.
    InvalidEnd,
    /// `invalid_words`: a title or sentence of a collection breaks its rule.
    InvalidWords,
    /// `invalid_cursor`: the `cursor` or `since` parameter is malformed,
    /// or belongs to another list.
    InvalidCursor,
    /// `invalid_limit`: the `limit` parameter is not a whole number from 1
    /// to 50.
    InvalidLimit,
    /// `account_deleted`: the hub deleted the account the request acts
    /// for.
    AccountDeleted,
}

impl Code {
    /// Every code, for tests and documentation.
    pub const ALL: [Self; 54] = [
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
        Self::ManifestMismatch,
        Self::Expired,
        Self::ExpiringManifest,
        Self::UnknownSource,
        Self::MediaMismatch,
        Self::UnsupportedBlock,
        Self::InvalidCharacters,
        Self::NotNormalized,
        Self::InvalidFormat,
        Self::ClusterTooLong,
        Self::TooLong,
        Self::UnusedMedia,
        Self::AspectMismatch,
        Self::MediaNotScanned,
        Self::MediaRefused,
        Self::DurationMismatch,
        Self::UnsupportedRatio,
        Self::PosterMissing,
        Self::PostIdMismatch,
        Self::PostDeleted,
        Self::PageNotPublic,
        Self::ProjectPublic,
        Self::DraftNotApproved,
        Self::ProjectOpensLater,
        Self::PartnershipNotRunning,
        Self::SharedDraftChanged,
        Self::SharedDraftGone,
        Self::MissingPartnershipLabel,
        Self::TooManyHighlights,
        Self::PageNotFound,
        Self::PostNotFound,
        Self::TopicRemoved,
        Self::AreaRemoved,
        Self::CollectionNotFound,
        Self::CollectionChanged,
        Self::CollectionEnded,
        Self::TooManyCollections,
        Self::PostUnfit,
        Self::SameAccount,
        Self::InvalidEnd,
        Self::InvalidWords,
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
            Self::ManifestMismatch => "manifest_mismatch",
            Self::Expired => "expired",
            Self::ExpiringManifest => "expiring_manifest",
            Self::UnknownSource => "unknown_source",
            Self::MediaMismatch => "media_mismatch",
            Self::UnsupportedBlock => "unsupported_block",
            Self::InvalidCharacters => "invalid_characters",
            Self::NotNormalized => "not_normalized",
            Self::InvalidFormat => "invalid_format",
            Self::ClusterTooLong => "cluster_too_long",
            Self::TooLong => "too_long",
            Self::UnusedMedia => "unused_media",
            Self::AspectMismatch => "aspect_mismatch",
            Self::MediaNotScanned => "media_not_scanned",
            Self::MediaRefused => "media_refused",
            Self::DurationMismatch => "duration_mismatch",
            Self::UnsupportedRatio => "unsupported_ratio",
            Self::PosterMissing => "poster_missing",
            Self::PostIdMismatch => "post_id_mismatch",
            Self::PostDeleted => "post_deleted",
            Self::PageNotPublic => "page_not_public",
            Self::ProjectPublic => "project_public",
            Self::DraftNotApproved => "draft_not_approved",
            Self::ProjectOpensLater => "project_opens_later",
            Self::PartnershipNotRunning => "partnership_not_running",
            Self::SharedDraftChanged => "shared_draft_changed",
            Self::SharedDraftGone => "shared_draft_gone",
            Self::MissingPartnershipLabel => "missing_partnership_label",
            Self::TooManyHighlights => "too_many_highlights",
            Self::PageNotFound => "page_not_found",
            Self::PostNotFound => "post_not_found",
            Self::TopicRemoved => "topic_removed",
            Self::AreaRemoved => "area_removed",
            Self::CollectionNotFound => "collection_not_found",
            Self::CollectionChanged => "collection_changed",
            Self::CollectionEnded => "collection_ended",
            Self::TooManyCollections => "too_many_collections",
            Self::PostUnfit => "post_unfit",
            Self::SameAccount => "same_account",
            Self::InvalidEnd => "invalid_end",
            Self::InvalidWords => "invalid_words",
            Self::InvalidCursor => "invalid_cursor",
            Self::InvalidLimit => "invalid_limit",
            Self::AccountDeleted => "account_deleted",
        }
    }

    /// The HTTP status of a refusal with this code.
    ///
    /// Bytes that do not parse are 400, as in the identity module. A post
    /// whose signer, signature or account does not hold up is 403. A post
    /// that parses and verifies but breaks a rule of publishing is 422,
    /// and so is a creation time ahead of the hub clock, which the client
    /// fixes by its clock and not by its bytes. So is a post whose media
    /// break a rule: the manifest's expiry, a block that names no original of
    /// it or the wrong kind, an unused original, a file that is not what its
    /// block says. A deleted post id is 409: the hub's records rule it
    /// out. So is a topic that a moderator took off, a page that is not public,
    /// a draft that nobody approved, a highlight beyond the most there can be, a
    /// manifest the hub does not hold and an original it has not finished with:
    /// the client registers the manifest, and the same post then passes. So is a
    /// collection that somebody changed meanwhile, that ended, or that is one too
    /// many; its words, its end or its posts that break a rule are 422. An unknown
    /// post, page or collection is 404. A request for a deleted
    /// account is 410.
    pub const fn status(self) -> StatusCode {
        match self {
            Self::Malformed
            | Self::OverLimit
            | Self::UnknownVersion
            | Self::UnknownCriticalExtension
            | Self::UnsupportedAlgorithm
            | Self::WrongStructureType
            | Self::PostIdMismatch
            | Self::InvalidCursor
            | Self::InvalidLimit => StatusCode::BAD_REQUEST,
            Self::WrongSigner | Self::BadSignature | Self::WrongAccount => StatusCode::FORBIDDEN,
            Self::NotYetValid
            | Self::UnsupportedBlock
            | Self::InvalidCharacters
            | Self::NotNormalized
            | Self::InvalidFormat
            | Self::ClusterTooLong
            | Self::TooLong
            | Self::Expired
            | Self::ExpiringManifest
            | Self::UnknownSource
            | Self::MediaMismatch
            | Self::UnusedMedia
            | Self::AspectMismatch
            | Self::MediaRefused
            | Self::DurationMismatch
            | Self::UnsupportedRatio
            | Self::MissingPartnershipLabel
            | Self::PosterMissing
            | Self::PostUnfit
            | Self::SameAccount
            | Self::InvalidEnd
            | Self::InvalidWords => StatusCode::UNPROCESSABLE_ENTITY,
            Self::PostDeleted
            | Self::PageNotPublic
            | Self::ProjectPublic
            | Self::DraftNotApproved
            | Self::ProjectOpensLater
            | Self::PartnershipNotRunning
            | Self::SharedDraftChanged
            | Self::SharedDraftGone
            | Self::TooManyHighlights
            | Self::TopicRemoved
            | Self::AreaRemoved
            | Self::CollectionChanged
            | Self::CollectionEnded
            | Self::TooManyCollections
            | Self::ManifestMismatch
            | Self::MediaNotScanned => StatusCode::CONFLICT,
            Self::PostNotFound | Self::PageNotFound | Self::CollectionNotFound => {
                StatusCode::NOT_FOUND
            }
            Self::AccountDeleted => StatusCode::GONE,
        }
    }

    /// The code of a protocol error the hub can meet when it parses and
    /// verifies a post and its manifest, or `None` for one it cannot meet.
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
            E::ManifestMismatch => Self::ManifestMismatch,
            E::Expired => Self::Expired,
            E::ExpiringManifest => Self::ExpiringManifest,
            E::UnknownSource => Self::UnknownSource,
            E::MediaMismatch => Self::MediaMismatch,
            _ => return None,
        })
    }

    /// The code of a refusal of the publish rule, or `None` for one this
    /// hub cannot meet without collaborations.
    pub(crate) const fn from_publish(code: PublishCode) -> Option<Self> {
        Some(match code {
            PublishCode::UnsupportedBlock => Self::UnsupportedBlock,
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
    /// The request breaks a rule. The client gets the code, the detail and
    /// the index of the block at fault, if one is.
    Refused {
        code: Code,
        detail: &'static str,
        block: Option<u32>,
    },
    /// The refusal of [`ws_core::acting_account`], as it is.
    Problem(Problem),
    /// The organisation the post names has no budget left.
    RateLimited(RateLimited),
    /// The account shows its content only to people who are signed in, and
    /// the request carries no reading pass.
    SignInRequired,
    /// The database failed.
    Database(sqlx::Error),
    /// A hub key cannot sign or be supplied for verification, or this
    /// process's hub key configuration is not the active one. The text
    /// names the reason, for the log. The client gets 503 with the code
    /// [`HUB_KEY_UNUSABLE`], which is not a [`Code`]: those are refusals of
    /// the request, and this is the hub's own fault.
    HubKeyUnusable(String),
    /// The directory reached its work limit, or post eligibility changed
    /// during all three read attempts. The client gets 503 with
    /// `Retry-After: 1`.
    Busy,
    /// The module's own records, or another module's, are inconsistent, or
    /// the app is wired wrong.
    Internal(&'static str),
}

impl Failure {
    /// A refusal with `code`, explained by `detail`.
    pub(crate) const fn refuse(code: Code, detail: &'static str) -> Self {
        Self::Refused {
            code,
            detail,
            block: None,
        }
    }

    /// A paid part cannot show in its project before `until`.
    pub(crate) fn opens_later(until: UnixTime) -> Self {
        let refused = refusal(
            Code::ProjectOpensLater,
            "The project of this paid part is public from the time in until on. Before that only its \
             members would see it there. Publish it elsewhere, or wait.",
            None,
        );
        Self::Problem(refused.with_until(until))
    }

    /// A refusal for a protocol error met while parsing or verifying a
    /// post.
    pub(crate) fn protocol(error: ws_protocol::Error) -> Self {
        match Code::from_protocol(error) {
            Some(code) => Self::refuse(code, "The post does not verify."),
            None => Self::Internal("a protocol error the hub cannot meet"),
        }
    }

    /// A refusal for a protocol error met while verifying a post, with the
    /// index of the block at fault when the parser names one (section 12.1
    /// of `docs/protocol/posts.md`).
    pub(crate) fn post(error: PostError) -> Self {
        match Code::from_protocol(error.error()) {
            Some(code) => Self::Refused {
                code,
                detail: "The post does not verify.",
                block: error.block().and_then(|i| u32::try_from(i).ok()),
            },
            None => Self::Internal("a protocol error the hub cannot meet"),
        }
    }

    /// A refusal of the publish rule, with its block.
    pub(crate) fn publish(error: PublishError) -> Self {
        match Code::from_publish(error.code()) {
            Some(code) => Self::Refused {
                code,
                detail: "The post breaks a rule of publishing.",
                block: error.block().and_then(|i| u32::try_from(i).ok()),
            },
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

impl From<Suspended> for Failure {
    fn from(suspended: Suspended) -> Self {
        Self::Problem(suspended.into())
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

impl Failure {
    /// The refusal as another module passes it on, or what that module treats
    /// as a failed lookup.
    pub(crate) fn answered(self) -> Result<Box<Problem>, LookupError> {
        match self {
            Self::Refused {
                code,
                detail,
                block,
            } => Ok(Box::new(refusal(code, detail, block))),
            Self::Problem(problem) => Ok(Box::new(problem)),
            Self::RateLimited(refused) => Ok(Box::new(refused.problem())),
            Self::Database(err) => Err(LookupError::Database(err)),
            Self::HubKeyUnusable(why) => Err(LookupError::HubKeyUnusable(why)),
            Self::Busy => Err(LookupError::Busy),
            Self::Internal(what) => Err(LookupError::Internal(what)),
            Self::SignInRequired => Err(LookupError::Internal("a signed request has no caller")),
        }
    }
}

fn refusal(code: Code, detail: &'static str, block: Option<u32>) -> Problem {
    let problem = Problem::new(code.status())
        .with_code(code.as_str())
        .with_detail(detail);
    match block {
        Some(block) => problem.with_block(block),
        None => problem,
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        match self {
            Self::Refused {
                code,
                detail,
                block,
            } => refusal(code, detail, block).into_response(),
            Self::Problem(problem) => problem.into_response(),
            Self::RateLimited(refused) => refused.into_response(),
            Self::SignInRequired => ws_core::sign_in_required(),
            Self::Database(err) => {
                error!(error = %ws_core::loggable_database_error(&err), "posts: database error");
                Problem::new(StatusCode::SERVICE_UNAVAILABLE)
                    .with_detail("The database did not answer.")
                    .into_response()
            }
            Self::HubKeyUnusable(why) => {
                error!(why, "posts: a hub key is unusable");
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
                error!(what, "posts: internal error");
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
            ws_protocol::Error::WrongSigner,
            ws_protocol::Error::NotYetValid,
            ws_protocol::Error::WrongAccount,
            ws_protocol::Error::ManifestMismatch,
            ws_protocol::Error::Expired,
            ws_protocol::Error::ExpiringManifest,
            ws_protocol::Error::UnknownSource,
            ws_protocol::Error::MediaMismatch,
        ] {
            assert_eq!(
                Code::from_protocol(error).map(Code::as_str),
                Some(error.code())
            );
        }
        for code in [
            PublishCode::TooLong,
            PublishCode::InvalidFormat,
            PublishCode::UnusedMedia,
            PublishCode::AspectMismatch,
        ] {
            assert_eq!(
                Code::from_publish(code).map(Code::as_str),
                Some(code.code())
            );
        }
        assert_eq!(
            Code::from_publish(PublishCode::MissingPartnershipLabel),
            None
        );
    }
}
