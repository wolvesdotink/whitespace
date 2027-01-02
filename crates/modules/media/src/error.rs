//! Error codes, HTTP statuses and the problem responses built from them.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use tracing::error;
use ws_core::{LookupError, Problem, sign_in_required};
use ws_protocol::ContentId;

/// The `Retry-After` of a refusal that sending again later can fix:
/// `rate_limited`, `unavailable` and `scan_pending`.
pub const RETRY_AFTER_SECS: u64 = 5;

/// A machine-readable error code, the `code` member of a problem.
///
/// The codes of section 18 of `docs/protocol/storage.md` and of section 9
/// of `docs/protocol/storage-http.md` that a refusal of this module can
/// carry, `wrong_account` of `docs/protocol/posts.md`, and the module's
/// own codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Code {
    /// `malformed`: a path, query or body that does not parse, or an
    /// envelope or manifest that breaks the format.
    Malformed,
    /// `over_limit`: a count, length or size above its limit, such as an
    /// object larger than its role allows.
    OverLimit,
    /// `unknown_version`: an envelope or payload version the hub does not
    /// know.
    UnknownVersion,
    /// `unknown_critical_extension`: a critical extension of unknown type.
    UnknownCriticalExtension,
    /// `unsupported_algorithm`: a key or signature that is not ML-DSA-65,
    /// or a content id with an unknown hash algorithm.
    UnsupportedAlgorithm,
    /// `wrong_structure_type`: the envelope is not a media manifest.
    WrongStructureType,
    /// `unknown_media_type`: a grant asked for a media type that section
    /// 7.1 does not list.
    UnknownMediaType,
    /// `wrong_signer`: the hub has no record of the manifest's signing
    /// key, the key acts for another account than the manifest names, or
    /// its revocation is recorded at or before the receipt time.
    WrongSigner,
    /// `bad_signature`: the manifest's signature does not verify.
    BadSignature,
    /// `wrong_audience`: a connect code names another hub.
    WrongAudience,
    /// `wrong_account`: the manifest names another account than the one
    /// the request acts for.
    WrongAccount,
    /// `not_yet_valid`: the manifest's created at lies more than 300
    /// seconds after the hub clock.
    NotYetValid,
    /// `expired`: a story whose expiry time has passed by the hub clock,
    /// or whose created at lies 300 seconds or more before it (section 8).
    Expired,
    /// `size_mismatch`: the provider holds the content id with
    /// another size than the manifest names. With `objects`.
    SizeMismatch,
    /// `hash_mismatch`: the bytes the provider serves for the
    /// content id do not hash to it. With `objects`.
    HashMismatch,
    /// `rate_limited`: the account has as many uploads running at the
    /// hosted provider as it may have at once.
    RateLimited,
    /// `manifest_id_mismatch`: the manifest id in the path is not the
    /// content id of the envelope in the body.
    ManifestIdMismatch,
    /// `unsupported_location`: an object entry does not name the provider the
    /// account uploads to now. With `objects`.
    UnsupportedLocation,
    /// `objects_missing`: the provider does not hold these objects,
    /// so the app uploads them again under new grants (section 8). With
    /// `objects`.
    ObjectsMissing,
    /// `storage_full`: the object would take the account above the bytes
    /// it may store at the hosted provider, or its own node is full.
    StorageFull,
    /// `manifest_deleted`: the manifest id was deleted and is never
    /// accepted again.
    ManifestDeleted,
    /// `manifest_not_found`: the hub serves no manifest with this id, or,
    /// for a deletion, has none of the caller with this id.
    ManifestNotFound,
    /// `not_found`: the hub keeps no delist list for this provider, or the
    /// list has no entry with this sequence number. Or the page does not show
    /// this picture, or the caller does not edit the page. Or the hub relays no
    /// such photo to this viewer.
    NotFound,
    /// `manifest_in_use`: a post the hub published and the account has not
    /// deleted names the manifest, so the hub keeps it. The caller deletes
    /// the post first.
    ManifestInUse,
    /// `hosted_storage_off`: this hub runs without hosted storage.
    HostedStorageOff,
    /// `unavailable`: the hosted provider is not ready yet, such as before
    /// its restart recovery. Or the hub cannot bring a photo from a node now.
    Unavailable,
    /// `relay_off`: this hub brings no photos from storage nodes to viewers.
    RelayOff,
    /// `account_deleted`: the hub deleted the caller's account while the
    /// request ran.
    AccountDeleted,
    /// `delisted`: the hub delisted the content id (section 16 of the
    /// storage protocol), so it issues no grant for it and accepts no
    /// manifest that names it as a video or a file of sound. The provider's
    /// code for an upload of a delisted content id.
    Delisted,
    /// `media_type_not_supported`: an entry has a media type the hub does
    /// not scan, which is every type but JPEG, PNG, WebP, MP4, audio MP4 and,
    /// with a decoder, AVIF. With
    /// `objects`.
    MediaTypeNotSupported,
    /// `image_type_mismatch`: the bytes are not an image of the type the
    /// entry declares. With `objects`.
    ImageTypeMismatch,
    /// `image_over_limit`: the image is above a limit of the scanner, such
    /// as its size in bytes or pixels, or it is animated. With `objects`.
    ImageOverLimit,
    /// `image_truncated`: the image ends before its data does. With
    /// `objects`.
    ImageTruncated,
    /// `image_trailing_data`: bytes follow the end of the image. With
    /// `objects`.
    ImageTrailingData,
    /// `image_malformed`: the image does not decode, or is of a kind the
    /// hub refuses, such as a progressive JPEG. With `objects`.
    ImageMalformed,
    /// `image_unsupported_orientation`: a PNG or WebP with an EXIF
    /// orientation other than 1. With `objects`.
    ImageUnsupportedOrientation,
    /// `image_location_metadata`: the image carries GPS data. With
    /// `objects`.
    ImageLocationMetadata,
    /// `image_personal_metadata`: the image carries metadata that can
    /// identify a person or device, or a block the hub does not read. With
    /// `objects`.
    ImagePersonalMetadata,
    /// `address_not_allowed`: a connect code names an address that is not
    /// HTTPS with a public DNS name on port 443.
    AddressNotAllowed,
    /// `node_unreachable`: the hub reached nothing it can use at the node's
    /// address. The answer never says why, since that can tell about the
    /// hub's own network.
    NodeUnreachable,
    /// `node_mismatch`: what answers at the address is not the node that
    /// signed the connect code.
    NodeMismatch,
    /// `node_refused`: the node does not serve the account for this hub.
    NodeRefused,
    /// `node_full`: the node takes no more for the account now. Its bytes for
    /// the account may be used up, or it is over another limit.
    NodeFull,
    /// `node_check_failed`: the node did not take, keep or return a test
    /// object.
    NodeCheckFailed,
    /// `node_conflict`: another node is connected, or the account's node
    /// changed while the hub checked this one.
    NodeConflict,
    /// `nodes_closed`: this hub connects no nodes, or no more.
    NodesClosed,
    /// `node_photos_only`: the account uploads to its own node, and a hub
    /// without a service for smaller versions sends no video there.
    NodePhotosOnly,
    /// `scan_not_found`: the hub knows of no scan of this object for the
    /// caller, or the caller's account does not hold the object.
    ScanNotFound,
    /// `scan_pending`: the hub still scans a video or derives what a player
    /// streams. The app waits and asks again; it uploads nothing again. With
    /// `objects`.
    ScanPending,
    /// `scan_failed`: the hub gave up a scan of a video that failed again and
    /// again, or had no picture decoded of an AVIF. The app reports the video
    /// once more, and sends the photo as JPEG.
    ScanFailed,
    /// `video_too_long`: longer than a post or a story may hold or the hub reads. The
    /// `video_` codes stand for files of sound too.
    VideoTooLong,
    /// `video_too_large`: the file has too many bytes.
    VideoTooLarge,
    /// `video_quality_too_high`: the picture or the bitrate is above a limit.
    VideoQualityTooHigh,
    /// `video_unsupported_format`: a codec, profile, rotation, cut or
    /// container the hub does not take.
    VideoUnsupportedFormat,
    /// `video_type_mismatch`: a video without picture, or sound without sound.
    VideoTypeMismatch,
    /// `video_malformed`: the file does not parse, or ends before its data.
    VideoMalformed,
    /// `video_not_clean_copy`: the file is not laid out as a clean copy, or
    /// holds what one leaves out, such as a place or a name.
    VideoNotCleanCopy,
    /// `picture_dimensions`: the picture of a page is no square, or has too few
    /// or too many pixels.
    PictureDimensions,
    /// `picture_removed`: a moderation decision removed these bytes from this
    /// page.
    PictureRemoved,
    /// `not_a_member`: the device is in no conversation with this id, or left
    /// it. The code of the messaging module.
    NotAMember,
    /// `attachment_not_found`: the hub keeps no attachment of the caller with
    /// this id.
    AttachmentNotFound,
    /// `backup_not_found`: the account keeps no backup of this device.
    BackupNotFound,
}

impl Code {
    /// Every code, for tests and documentation.
    pub const ALL: [Self; 62] = [
        Self::Malformed,
        Self::OverLimit,
        Self::UnknownVersion,
        Self::UnknownCriticalExtension,
        Self::UnsupportedAlgorithm,
        Self::WrongStructureType,
        Self::UnknownMediaType,
        Self::WrongSigner,
        Self::BadSignature,
        Self::WrongAudience,
        Self::WrongAccount,
        Self::NotYetValid,
        Self::Expired,
        Self::SizeMismatch,
        Self::HashMismatch,
        Self::RateLimited,
        Self::ManifestIdMismatch,
        Self::UnsupportedLocation,
        Self::ObjectsMissing,
        Self::StorageFull,
        Self::ManifestDeleted,
        Self::ManifestNotFound,
        Self::NotFound,
        Self::ManifestInUse,
        Self::HostedStorageOff,
        Self::Unavailable,
        Self::RelayOff,
        Self::AccountDeleted,
        Self::Delisted,
        Self::MediaTypeNotSupported,
        Self::ImageTypeMismatch,
        Self::ImageOverLimit,
        Self::ImageTruncated,
        Self::ImageTrailingData,
        Self::ImageMalformed,
        Self::ImageUnsupportedOrientation,
        Self::ImageLocationMetadata,
        Self::ImagePersonalMetadata,
        Self::AddressNotAllowed,
        Self::NodeUnreachable,
        Self::NodeMismatch,
        Self::NodeRefused,
        Self::NodeFull,
        Self::NodeCheckFailed,
        Self::NodeConflict,
        Self::NodesClosed,
        Self::NodePhotosOnly,
        Self::ScanNotFound,
        Self::ScanPending,
        Self::ScanFailed,
        Self::VideoTooLong,
        Self::VideoTooLarge,
        Self::VideoQualityTooHigh,
        Self::VideoUnsupportedFormat,
        Self::VideoTypeMismatch,
        Self::VideoMalformed,
        Self::VideoNotCleanCopy,
        Self::PictureDimensions,
        Self::PictureRemoved,
        Self::NotAMember,
        Self::AttachmentNotFound,
        Self::BackupNotFound,
    ];

    /// The codes of a scan's refusal, which the store keeps as verdicts:
    /// one for each refusal of `ws-imaging` apart from `unsupported_type`,
    /// which no input the hub scans reaches. `media_type_not_supported` is
    /// no verdict: the hub answers it before it asks the provider anything.
    pub const IMAGE: [Self; 8] = [
        Self::ImageTypeMismatch,
        Self::ImageOverLimit,
        Self::ImageTruncated,
        Self::ImageTrailingData,
        Self::ImageMalformed,
        Self::ImageUnsupportedOrientation,
        Self::ImageLocationMetadata,
        Self::ImagePersonalMetadata,
    ];

    /// Whether a refusal with this code is a finding about an object a
    /// manifest lists: the provider does not serve it, serves it with
    /// another size or other bytes, it is of a type the hub does not scan,
    /// or a scan refused it. Every other code, such as `unavailable`
    /// for a provider that is not ready, says nothing about the objects.
    pub(crate) fn is_about_an_object(self) -> bool {
        matches!(
            self,
            Self::MediaTypeNotSupported
                | Self::ObjectsMissing
                | Self::SizeMismatch
                | Self::HashMismatch
        ) || Self::IMAGE.contains(&self)
            || self.as_str().starts_with("video_")
    }

    /// The code as it appears in the `code` member of a problem.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Malformed => "malformed",
            Self::OverLimit => "over_limit",
            Self::UnknownVersion => "unknown_version",
            Self::UnknownCriticalExtension => "unknown_critical_extension",
            Self::UnsupportedAlgorithm => "unsupported_algorithm",
            Self::WrongStructureType => "wrong_structure_type",
            Self::UnknownMediaType => "unknown_media_type",
            Self::WrongSigner => "wrong_signer",
            Self::BadSignature => "bad_signature",
            Self::WrongAudience => "wrong_audience",
            Self::WrongAccount => "wrong_account",
            Self::NotYetValid => "not_yet_valid",
            Self::Expired => "expired",
            Self::SizeMismatch => "size_mismatch",
            Self::HashMismatch => "hash_mismatch",
            Self::RateLimited => "rate_limited",
            Self::ManifestIdMismatch => "manifest_id_mismatch",
            Self::UnsupportedLocation => "unsupported_location",
            Self::ObjectsMissing => "objects_missing",
            Self::StorageFull => "storage_full",
            Self::ManifestDeleted => "manifest_deleted",
            Self::ManifestNotFound => "manifest_not_found",
            Self::NotFound => "not_found",
            Self::ManifestInUse => "manifest_in_use",
            Self::HostedStorageOff => "hosted_storage_off",
            Self::Unavailable => "unavailable",
            Self::RelayOff => "relay_off",
            Self::AccountDeleted => "account_deleted",
            Self::Delisted => "delisted",
            Self::MediaTypeNotSupported => "media_type_not_supported",
            Self::ImageTypeMismatch => "image_type_mismatch",
            Self::ImageOverLimit => "image_over_limit",
            Self::ImageTruncated => "image_truncated",
            Self::ImageTrailingData => "image_trailing_data",
            Self::ImageMalformed => "image_malformed",
            Self::ImageUnsupportedOrientation => "image_unsupported_orientation",
            Self::ImageLocationMetadata => "image_location_metadata",
            Self::ImagePersonalMetadata => "image_personal_metadata",
            Self::AddressNotAllowed => "address_not_allowed",
            Self::NodeUnreachable => "node_unreachable",
            Self::NodeMismatch => "node_mismatch",
            Self::NodeRefused => "node_refused",
            Self::NodeFull => "node_full",
            Self::NodeCheckFailed => "node_check_failed",
            Self::NodeConflict => "node_conflict",
            Self::NodesClosed => "nodes_closed",
            Self::NodePhotosOnly => "node_photos_only",
            Self::ScanNotFound => "scan_not_found",
            Self::ScanPending => "scan_pending",
            Self::ScanFailed => "scan_failed",
            Self::VideoTooLong => "video_too_long",
            Self::VideoTooLarge => "video_too_large",
            Self::VideoQualityTooHigh => "video_quality_too_high",
            Self::VideoUnsupportedFormat => "video_unsupported_format",
            Self::VideoTypeMismatch => "video_type_mismatch",
            Self::VideoMalformed => "video_malformed",
            Self::VideoNotCleanCopy => "video_not_clean_copy",
            Self::PictureDimensions => "picture_dimensions",
            Self::PictureRemoved => "picture_removed",
            Self::NotAMember => "not_a_member",
            Self::AttachmentNotFound => "attachment_not_found",
            Self::BackupNotFound => "backup_not_found",
        }
    }

    /// The HTTP status of a refusal with this code.
    ///
    /// Bytes that do not parse are 400. A manifest whose signer, signature
    /// or account does not hold up is 403, and so is a grant for a
    /// delisted content id or for a conversation the device is not in. A manifest that verifies but
    /// that the hub may not accept, by its clock or by what the hosted
    /// provider holds, is 422, and so are objects that do not match their
    /// entries or that the scan refuses, and a node that does not pass its
    /// check. Objects the provider does not hold, a full account and a
    /// deleted manifest id are 409: the hub's records rule them out until
    /// something changes, and so does a scan that has not ended. Too many
    /// uploads at once is 429, an unknown manifest, scan, attachment, backup, delist
    /// list or relayed photo 404, and so is a hub without the relay, a
    /// hub without hosted storage or a provider that is not ready 503, as is a
    /// scan the hub gave up, and a deleted account 410.
    pub const fn status(self) -> StatusCode {
        match self {
            Self::Malformed
            | Self::OverLimit
            | Self::UnknownVersion
            | Self::UnknownCriticalExtension
            | Self::UnsupportedAlgorithm
            | Self::WrongStructureType
            | Self::UnknownMediaType
            | Self::ManifestIdMismatch => StatusCode::BAD_REQUEST,
            Self::WrongSigner
            | Self::BadSignature
            | Self::WrongAudience
            | Self::WrongAccount
            | Self::Delisted
            | Self::NodesClosed
            | Self::NotAMember => StatusCode::FORBIDDEN,
            Self::NotYetValid
            | Self::Expired
            | Self::SizeMismatch
            | Self::HashMismatch
            | Self::UnsupportedLocation
            | Self::MediaTypeNotSupported
            | Self::ImageTypeMismatch
            | Self::ImageOverLimit
            | Self::ImageTruncated
            | Self::ImageTrailingData
            | Self::ImageMalformed
            | Self::ImageUnsupportedOrientation
            | Self::ImageLocationMetadata
            | Self::ImagePersonalMetadata
            | Self::AddressNotAllowed
            | Self::NodeUnreachable
            | Self::NodeMismatch
            | Self::NodeRefused
            | Self::NodeFull
            | Self::NodeCheckFailed
            | Self::NodePhotosOnly
            | Self::VideoTooLong
            | Self::VideoTooLarge
            | Self::VideoQualityTooHigh
            | Self::VideoUnsupportedFormat
            | Self::VideoTypeMismatch
            | Self::VideoMalformed
            | Self::VideoNotCleanCopy
            | Self::PictureDimensions => StatusCode::UNPROCESSABLE_ENTITY,
            Self::ObjectsMissing
            | Self::StorageFull
            | Self::ManifestDeleted
            | Self::ManifestInUse
            | Self::NodeConflict
            | Self::PictureRemoved
            | Self::ScanPending => StatusCode::CONFLICT,
            Self::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            Self::ManifestNotFound
            | Self::ScanNotFound
            | Self::NotFound
            | Self::RelayOff
            | Self::AttachmentNotFound
            | Self::BackupNotFound => StatusCode::NOT_FOUND,
            Self::HostedStorageOff | Self::Unavailable | Self::ScanFailed => {
                StatusCode::SERVICE_UNAVAILABLE
            }
            Self::AccountDeleted => StatusCode::GONE,
        }
    }

    /// The code of a protocol error the hub can meet when it parses and
    /// verifies a manifest or a connect code or builds a grant, or `None`
    /// for one it cannot.
    pub(crate) const fn from_protocol(error: ws_protocol::Error) -> Option<Self> {
        use ws_protocol::Error as E;
        Some(match error {
            E::Malformed => Self::Malformed,
            E::OverLimit => Self::OverLimit,
            E::UnknownVersion => Self::UnknownVersion,
            E::UnknownCriticalExtension => Self::UnknownCriticalExtension,
            E::UnsupportedAlgorithm => Self::UnsupportedAlgorithm,
            E::WrongStructureType => Self::WrongStructureType,
            E::UnknownMediaType => Self::UnknownMediaType,
            E::WrongSigner => Self::WrongSigner,
            E::BadSignature => Self::BadSignature,
            E::WrongAccount => Self::WrongAccount,
            E::WrongAudience => Self::WrongAudience,
            E::NotYetValid => Self::NotYetValid,
            E::Expired => Self::Expired,
            E::SizeMismatch => Self::SizeMismatch,
            E::HashMismatch => Self::HashMismatch,
            _ => return None,
        })
    }
}

/// Everything a route can fail with.
#[derive(Debug)]
pub(crate) enum Failure {
    /// The request breaks a rule. The client gets the code, the detail and
    /// the objects at fault, if any, and with a code that sending again
    /// later can fix, how many seconds to wait.
    Refused {
        code: Code,
        detail: &'static str,
        objects: Vec<ContentId>,
        retry_after: u64,
    },
    /// A refusal that another module worded.
    Problem(Problem),
    /// A reader without a reading pass asked for what an account shows only
    /// to people who are signed in.
    SignInRequired,
    /// The database failed.
    Database(sqlx::Error),
    /// The hosted provider failed, or refused what the hub sent it.
    Storage(String),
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
            objects: Vec::new(),
            retry_after: RETRY_AFTER_SECS,
        }
    }

    /// A refusal with `code` about `objects`.
    pub(crate) fn about(code: Code, detail: &'static str, objects: Vec<ContentId>) -> Self {
        Self::Refused {
            code,
            detail,
            objects,
            retry_after: RETRY_AFTER_SECS,
        }
    }

    /// `rate_limited` by a limit that ends in `secs` seconds.
    pub(crate) const fn wait(detail: &'static str, secs: u64) -> Self {
        Self::Refused {
            code: Code::RateLimited,
            detail,
            objects: Vec::new(),
            retry_after: secs,
        }
    }

    /// A refusal for a protocol error met while parsing or verifying a
    /// manifest.
    pub(crate) fn protocol(error: ws_protocol::Error) -> Self {
        match Code::from_protocol(error) {
            Some(code) => Self::refuse(code, "The manifest does not verify."),
            None => Self::Internal("a protocol error the hub cannot meet"),
        }
    }

    /// A refusal for a protocol error met while reading a sealed index.
    pub(crate) fn backup(error: ws_protocol::Error) -> Self {
        match Code::from_protocol(error) {
            Some(code) => Self::refuse(code, "The hub cannot read the open part of the index."),
            None => Self::Internal("a protocol error a sealed index cannot give"),
        }
    }

    /// A refusal for a protocol error met while reading a connect code.
    pub(crate) fn connect_code(error: ws_protocol::Error) -> Self {
        match Code::from_protocol(error) {
            Some(code) => Self::refuse(code, "The connect code does not verify."),
            None => Self::Internal("a protocol error a connect code cannot give"),
        }
    }
}

impl From<Problem> for Failure {
    fn from(problem: Problem) -> Self {
        Self::Problem(problem)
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
            LookupError::Internal(what) => Self::Internal(what),
            // Only the key directory's signed answers give these, and the
            // media module asks for none.
            LookupError::HubKeyUnusable(_) | LookupError::Busy => {
                Self::Internal("a key directory answer the media module does not ask for")
            }
        }
    }
}

fn with_retry_after(mut response: Response, secs: u64) -> Response {
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from(secs));
    response
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        match self {
            Self::Refused {
                code,
                detail,
                objects,
                retry_after,
            } => {
                let mut problem = Problem::new(code.status())
                    .with_code(code.as_str())
                    .with_detail(detail);
                if !objects.is_empty() {
                    problem =
                        problem.with_objects(objects.iter().map(ContentId::to_text).collect());
                }
                let response = problem.into_response();
                match code {
                    Code::RateLimited | Code::Unavailable | Code::ScanPending => {
                        with_retry_after(response, retry_after)
                    }
                    _ => response,
                }
            }
            Self::Problem(problem) => problem.into_response(),
            Self::SignInRequired => sign_in_required(),
            Self::Database(err) => {
                error!(error = %err, "media: database error");
                with_retry_after(
                    Problem::new(StatusCode::SERVICE_UNAVAILABLE)
                        .with_detail("The database did not answer.")
                        .into_response(),
                    RETRY_AFTER_SECS,
                )
            }
            Self::Storage(what) => {
                error!(what, "media: hosted storage failed");
                Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response()
            }
            Self::Internal(what) => {
                error!(what, "media: internal error");
                Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_unique_and_every_status_is_an_error() {
        let mut names: Vec<&str> = Code::ALL.iter().map(|code| code.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), Code::ALL.len());
        for code in Code::ALL {
            let status = code.status();
            assert!(
                status.is_client_error() || status == StatusCode::SERVICE_UNAVAILABLE,
                "{code:?}"
            );
        }
    }

    #[test]
    fn protocol_codes_keep_their_names() {
        for error in [
            ws_protocol::Error::Malformed,
            ws_protocol::Error::WrongSigner,
            ws_protocol::Error::NotYetValid,
            ws_protocol::Error::Expired,
            ws_protocol::Error::HashMismatch,
            ws_protocol::Error::UnknownMediaType,
        ] {
            assert_eq!(
                Code::from_protocol(error).map(Code::as_str),
                Some(error.code())
            );
        }
        assert_eq!(Code::from_protocol(ws_protocol::Error::WrongProvider), None);
    }
}
