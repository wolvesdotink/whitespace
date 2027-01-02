//! The HTTP routes of the media module: those of the app, mounted under
//! `/media`, and the delist list of a storage provider, at the path of
//! section 7.1 of `docs/protocol/storage-http.md`.
//!
//! Every route under `/media` but the read of a page's picture and one of the
//! relay is signed and acts for the account that signed, or with the query
//! `organisation` for an organisation's. The hub
//! authorizes reading a manifest only for the creating account. The request
//! signature does not provide transport confidentiality.

use axum::extract::rejection::PathRejection;
use axum::extract::{DefaultBodyLimit, Path, RawQuery, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::map_response;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AccountStanding, ActingRole, AppState, DerivationView, KeyDirectory, LimitClass, LocationView,
    Problem, SignedRequest, limited,
};
use ws_protocol::limits::MAX_ENVELOPE_LEN;
use ws_protocol::{AccountId, ContentId, MediaType, ProviderId, SignedManifest};

use crate::acting::Acting;
use crate::derivation::hub;
use crate::env::Env;
use crate::error::{Code, Failure};
use crate::hosted::HostedMedia;
use crate::nodes::{Work, holder};
use crate::store::{self, GrantRequest, KeptScan, Outcome, Receipt};
use crate::text;
use crate::video::{ScanState, VIDEO_TYPES};

mod attachments;
mod backups;
mod nodes;
mod pictures;
mod previews;
mod relay;

pub use attachments::AttachmentBody;
pub use backups::{
    BACKUP_BODY_LIMIT, BackupBody, BackupIndexView, BackupList, BackupReceipt, BackupView,
};
pub use nodes::{ConnectBody, NodeView, OwnNodeView};
pub use pictures::PictureView;

/// The largest body the module reads: the JSON of a registration with the
/// largest envelope the protocol allows, in base64url, and room for the
/// member name. A grant request is far smaller, and the other routes take
/// no body.
pub const BODY_LIMIT_BYTES: usize = MAX_ENVELOPE_LEN.div_ceil(3) * 4 + 64;

/// `Cache-Control` of every answer of the module but the picture of a page. A
/// deleted manifest must stop being served at once, so no cache may keep one.
pub const NO_STORE: &str = "no-store";

/// What every handler needs besides the app state.
#[derive(Clone)]
struct Shared {
    env: Env,
}

/// The routes.
pub(crate) fn router(env: Env) -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        // Rate limit classes, see the README.
        .routes(limited(LimitClass::MediaGrant, routes!(post_grant)))
        .routes(limited(
            LimitClass::MediaManifest,
            routes!(put_manifest, delete_manifest),
        ))
        .routes(limited(LimitClass::AccountRead, routes!(get_manifest)))
        .merge(nodes::router())
        .merge(pictures::router())
        .merge(previews::router())
        .merge(relay::router())
        .merge(attachments::router())
        .routes(limited(
            LimitClass::MediaManifest,
            routes!(put_scan, delete_scan),
        ))
        .routes(limited(LimitClass::AccountRead, routes!(get_scan)))
        .layer(DefaultBodyLimit::max(BODY_LIMIT_BYTES))
        .merge(backups::router())
        .layer(map_response(no_store))
        .layer(Extension(Shared { env }))
}

/// The route a storage provider polls, at the path its protocol fixes.
pub(crate) fn delist_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(LimitClass::KeyDirectory, routes!(get_delistings)))
        .layer(map_response(no_store))
}

/// Sets `no-store` on an answer that says nothing of caches itself.
async fn no_store(mut response: Response) -> Response {
    let headers = response.headers_mut();
    let unset = headers.entry(header::CACHE_CONTROL);
    unset.or_insert(HeaderValue::from_static(NO_STORE));
    response
}

// Bodies.

/// What an upload grant is for.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct GrantBody {
    /// The content id of the bytes to upload, 66 lowercase hex digits.
    pub content_id: String,
    /// The exact size of the bytes, from 1 to the largest size the role
    /// allows (section 14 of docs/protocol/storage.md).
    #[schema(minimum = 1)]
    pub size: u64,
    /// The media type code of section 7.1, one the hub knows.
    #[schema(minimum = 1, maximum = 65535)]
    pub media_type: u16,
    /// The role code of section 7.2 the object will have in its manifest.
    /// It decides the largest size.
    #[schema(minimum = 1, maximum = 255)]
    pub role: u8,
}

/// An upload grant and where to use it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct GrantView {
    /// The grant envelope the hub grant key signed, structure type 3, in
    /// base64url without padding.
    pub grant: String,
    /// The grant id, 32 lowercase hex digits.
    pub grant_id: String,
    /// The provider to upload to, the account's own storage node or the
    /// hosted one, and the only one that accepts the grant, 64 lowercase hex
    /// digits.
    pub provider_id: String,
    /// The provider that the manifest names for the object, 64 lowercase hex
    /// digits. Another one than `provider_id` only for a video or a file of
    /// sound of an account with a storage node: the hub sends it there from
    /// the hosted provider once it checked it, and keeps the upload for at
    /// most six hours.
    pub location_id: String,
    /// The base URL of `provider_id` (section 3 of
    /// docs/protocol/storage-http.md). The app uploads to it.
    pub base_url: String,
    /// Whether `provider_id` is the account's own storage node.
    pub own_node: bool,
    /// Whether that provider takes the object in parts (section 5.8 of
    /// docs/protocol/storage-http.md).
    pub parts: bool,
    /// When the grant stops being valid, by the hub clock, in seconds since
    /// the Unix epoch.
    pub expires_at: u64,
}

/// A manifest to register.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewManifest {
    /// The manifest envelope the creator's device key signed, structure
    /// type 1 of docs/protocol/storage.md, in base64url without padding.
    pub manifest: String,
}

/// What the hub recorded when it accepted a manifest.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReceiptView {
    /// The manifest id, 66 lowercase hex digits.
    pub manifest_id: String,
    /// When the hub received the manifest, by the hub clock, in seconds
    /// since the Unix epoch. A retry gets the first receipt time.
    pub received_at: u64,
    /// The story's expiry time by the creator's clock, or null for a
    /// manifest that does not expire.
    pub expires_at: Option<u64>,
}

/// One object of a manifest, from the manifest the hub verified.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ObjectView {
    /// The content id, 66 lowercase hex digits.
    pub content_id: String,
    /// The size in bytes.
    pub size: u64,
    /// The media type code.
    pub media_type: u16,
    /// The role code.
    pub role: u8,
    /// Where to fetch the object. A viewer verifies the bytes against the
    /// content id and size, wherever they come from. Empty for an object
    /// that is lost, unconfirmed or delisted, and while the hub suspends the
    /// storage node that holds it.
    pub locations: Vec<LocationView>,
    /// `lost` means the latest recorded acknowledgement reported the
    /// object absent. A lost object has no location.
    pub lost: bool,
    /// When the latest acknowledgement reports the object present, the hub
    /// uses the greatest acknowledged retention deadline recorded for the
    /// manifest. The object is `unconfirmed` and has no location once the
    /// hub clock reaches that deadline.
    pub unconfirmed: bool,
    /// The hub delisted the object (section 16 of docs/protocol/storage.md):
    /// no provider the hub runs serves it, and the hub issues no grant for
    /// it. A delisted object has no location. A viewer does not show it
    /// and deletes its cached copies.
    pub delisted: bool,
}

/// A manifest of the caller, with its receipt. The JSON receipt is for
/// creator workflow. A viewer must obtain a hub-signed or directory-signed
/// receipt before checking the signer's standing.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ManifestView {
    /// The manifest id, 66 lowercase hex digits.
    pub manifest_id: String,
    /// The account the manifest names, 32 lowercase hex digits.
    pub account: String,
    /// The manifest envelope exactly as the hub accepted it, in base64url
    /// without padding.
    pub manifest: String,
    /// When the hub received the manifest, by the hub clock. No signature
    /// binds it, so it is for the creator's workflow only.
    pub received_at: u64,
    /// The story's expiry time by the creator's clock, or null.
    pub expires_at: Option<u64>,
    /// The objects, in the manifest's order.
    pub objects: Vec<ObjectView>,
    /// What the hub derived from the originals of the manifest, in the
    /// order of the originals. The member is absent if it derived nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub derivations: Vec<DerivationView>,
}

/// Where the scan of a video or a file of sound stands.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ScanView {
    /// The content id of the original, 66 lowercase hex digits.
    pub content_id: String,
    /// The media type code it is scanned as.
    pub media_type: u16,
    /// Where the scan stands.
    pub state: ScanState,
    /// Why the hub refused the file or stopped: a problem code of this
    /// module. Null for the other states.
    pub code: Option<String>,
}

// Parsing.

fn malformed(detail: &'static str) -> Failure {
    Failure::refuse(Code::Malformed, detail)
}

/// A path parameter as axum extracted it or failed to. A handler takes it
/// as a `Result`, so that a parameter axum cannot extract gets the module's
/// own `malformed`, and on a signed route only after the signature check.
type PathParam = Result<Path<String>, PathRejection>;

fn path_manifest_id(path: PathParam) -> Result<ContentId, Failure> {
    let refused = || malformed("A manifest id is 66 lowercase hex digits.");
    let Ok(Path(text)) = path else {
        return Err(refused());
    };
    text::parse_content_id(&text).ok_or_else(refused)
}

fn no_body(body: &[u8]) -> Result<(), Failure> {
    if body.is_empty() {
        Ok(())
    } else {
        Err(malformed("This route takes no body."))
    }
}

pub(crate) fn directory(state: &AppState) -> Result<&dyn KeyDirectory, Failure> {
    state
        .key_directory()
        .ok_or(Failure::Internal("the app has no key directory"))
}

pub(crate) fn standing(state: &AppState) -> Result<&dyn AccountStanding, Failure> {
    state
        .account_standing()
        .ok_or(Failure::Internal("the app has no account standing"))
}

fn hosted(state: &AppState) -> Result<&HostedMedia, Failure> {
    state.extension::<HostedMedia>().ok_or_else(|| {
        Failure::refuse(
            Code::HostedStorageOff,
            "This hub runs without hosted storage.",
        )
    })
}

/// Where to fetch from the provider that a lease names, the hosted one or a
/// storage node.
pub(crate) async fn location(
    state: &AppState,
    provider: Option<ProviderId>,
) -> Result<Option<LocationView>, Failure> {
    let (Some(provider), hosted) = (provider, hosted(state)?) else {
        return Ok(None);
    };
    let base_url = if provider == hosted.provider_id() {
        Some(hosted.base_url().to_owned())
    } else {
        let mut conn = state.pool().acquire().await?;
        let node = store::nodes::address(&mut conn, &provider).await?;
        node.map(|node| node.base_url)
    };
    Ok(base_url.map(|base_url| LocationView {
        provider_id: text::hex(provider.as_bytes()),
        base_url,
    }))
}

/// The derivations of one manifest, whose lease is at `location`.
pub(crate) fn derivation_views(
    derivations: &[store::ServedDerivation],
    location: Option<&LocationView>,
) -> Vec<DerivationView> {
    let ids = |ids: &[ContentId]| ids.iter().map(ContentId::to_text).collect();
    derivations
        .iter()
        .map(|derivation| DerivationView {
            source: derivation.source.to_text(),
            derivation: text::base64(&derivation.envelope),
            locations: derivation
                .provider_id
                .and_then(|_| location.cloned())
                .into_iter()
                .collect(),
            lost: ids(&derivation.lost),
            delisted: ids(&derivation.delisted),
            peaks: derivation.peaks.as_deref().map(text::base64),
        })
        .collect()
}

fn receipt_view(manifest_id: &ContentId, receipt: &Receipt) -> ReceiptView {
    ReceiptView {
        manifest_id: manifest_id.to_text(),
        received_at: receipt.received_at.as_secs(),
        expires_at: receipt.expires_at.map(|at| at.as_secs()),
    }
}

// Handlers.

/// Ask for an upload grant.
///
/// The hub checks the request against section 7 of
/// docs/protocol/storage.md and against the account's limits at the hosted
/// provider, then signs an upload grant (section 10.2) with the hub grant
/// key for the device key that signed the request. The grant is valid
/// from the hub clock's reading for the time an upload of the size takes
/// at 1 Mbit/s plus a minute, at least 15 minutes and at most an hour.
///
/// The limits are checked against the usage the provider reports now. An
/// object whose bytes a live hold of the account already charges, such as
/// one uploaded again after the provider lost it, adds no bytes. The
/// provider checks the limits again when the upload starts and refuses one
/// that would pass a limit.
#[utoipa::path(
    post,
    path = "/grants",
    tag = "media",
    request_body(content = GrantBody, description = "What the grant is for."),
    params(
        ("organisation" = Option<String>, Query, description = "Acts for this organisation, 32 lowercase hex digits, and not for the caller."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The grant.", body = GrantView),
        (
            status = 400,
            description = "`malformed`: the body does not parse, or names media type 0, role 0 \
                           or size 0, or the request has another query. `unknown_media_type`: a media \
                           type section 7.1 does not list. `over_limit`: a size above what the \
                           role allows. Or the signature header does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 403,
            description = "`delisted`: the hub delisted this content id and issues no grant for \
                           it.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (status = 404, description = "`organisation_not_found`: the caller is no owner, admin or editor of an organisation with this id that has a voice key.", body = Problem, content_type = "application/problem+json"),
        (
            status = 409,
            description = "`storage_full`: the object would take the account above the bytes it \
                           may store at the hosted provider.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 410,
            description = "`account_deleted`: the hub deleted the caller's account while the \
                           request ran.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 422,
            description = "`node_unreachable`: the hub names no address for the account's \
                           storage node now. `node_photos_only`: the account has a storage \
                           node, and the hub, without a service for smaller versions, \
                           sends no video to one.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 429,
            description = "`rate_limited`: the account is at its concurrent-upload limit or its unexpired-grant limit. The response includes `Retry-After`.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = String, description = "Seconds to wait before asking again.")),
        ),
        (
            status = 503,
            description = "`hosted_storage_off`: the hub runs without hosted storage. \
                           `unavailable`: the hosted provider is not ready, with `Retry-After`.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = String, description = "With `unavailable`: seconds to wait before asking again.")),
        ),
    ),
)]
async fn post_grant(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<GrantView>, Failure> {
    let acting = Acting::of(&state, &signed, ActingRole::Editor).await?;
    let body: GrantBody = serde_json::from_slice(signed.body()).map_err(|_| {
        malformed("The body is not a JSON object with content_id, size, media_type and role.")
    })?;
    let object = text::parse_content_id(&body.content_id)
        .ok_or_else(|| malformed("content_id is 66 lowercase hex digits."))?;
    let hosted = hosted(&state)?;
    let node = crate::nodes::target(&state, &acting.account).await?;
    let issued = store::grant(
        &acting,
        hosted,
        node.as_ref(),
        GrantRequest {
            object,
            size: body.size,
            media_type: body.media_type,
            role: body.role,
        },
    )
    .await?;
    Ok(Json(GrantView {
        grant: text::base64(&issued.envelope),
        grant_id: text::hex(issued.id.as_bytes()),
        provider_id: text::hex(issued.provider.as_bytes()),
        location_id: text::hex(
            node.as_ref()
                .map_or(issued.provider, |node| node.provider)
                .as_bytes(),
        ),
        own_node: issued.provider != hosted.provider_id(),
        // A node may be older than the parts.
        parts: issued.provider == hosted.provider_id(),
        base_url: node
            .filter(|node| node.provider == issued.provider)
            .map_or_else(|| hosted.base_url().to_owned(), |node| node.base_url),
        expires_at: issued.expires_at.as_secs(),
    }))
}

/// Register a media manifest.
///
/// The body carries the manifest envelope the creator's device key signed.
/// The request must be signed by a device key of the manifest's account
/// and binds the manifest id in its path. The hub runs, in this order, and
/// the first check that fails decides the answer:
///
/// 1. The path, the query (none) and the body.
/// 2. The manifest id in the path against the content id of the envelope:
///    `manifest_id_mismatch`.
/// 3. The envelope layout.
/// 4. For a known manifest id, the hub verifies the signature and account
///    against the recorded acceptance and returns the original receipt or
///    `manifest_deleted`.
/// 5. For a new manifest id, it verifies the signature, account and time
///    bounds before continuing.
/// 6. Every entry lists only the provider the account uploads to now. An
///    entry may list none if that is the hosted provider:
///    `unsupported_location`.
/// 7. The publish gate, gate steps 1 to 3. An entry of a type other than
///    JPEG, PNG, WebP and, for an original, MP4 and audio MP4 is refused
///    with `media_type_not_supported` before anything is fetched. The hub then asks the provider, without
///    reading the bytes, whether it serves every object at its entry's
///    size. It refuses objects it does not serve with `objects_missing`,
///    then objects it serves with another size with `size_mismatch`. Only
///    then does it use each object's kept verdict, or fetch the object,
///    verify it (`hash_mismatch`), scan it and keep the verdict, one
///    object after the other. A scan's refusal has a code that starts
///    with `image_` and names the objects refused for that reason. The
///    request stays open while the hub scans: a 12-megapixel photo takes
///    about 0.3 seconds, and other accounts' scans can make it wait for a
///    slot. A scan that has started goes on when the request ends, such
///    as at the request timeout, and keeps its verdict, so a retry goes
///    on from there. An original that is a video or a file of sound is not
///    scanned here: the account must hold it at the provider, else
///    `objects_missing`, and its scan must have accepted it, see
///    `PUT /media/scans/{media_type}/{content_id}`. While there is no
///    verdict the hub scans it in the background and answers
///    `scan_pending`; its refusals have a code that starts with `video_`.
///    A video or a file of sound for a storage node waits at the hosted
///    provider, and the hub sends it to the node in step 8, with the pieces
///    it made of it. A node that needs more than a few seconds is asked in
///    the background too, with `scan_pending`.
/// 8. Gate step 4. The hub sends one lease for the intended retention.
///    The in-process provider applies the lease only when every listed
///    object is present at the atomic lease decision. An
///    `objects_missing` refusal from this decision leaves existing holds
///    unchanged and creates no holds. A subsequent loss can make an object
///    unavailable after that decision. `storage_full` means the provider
///    refused the lease for the account's byte limit and changed nothing.
///    If the provider applies a lease and the hub later refuses or fails
///    to record the registration, the resulting holds can remain
///    chargeable through the applied lease's deadline plus provider clock
///    skew. Refusals about objects list the affected content ids in
///    `objects`.
/// 9. The hub reads its clock for the receipt time and checks step 5 again
///    at it.
/// 10. The hub signs and leases what it derived from each video. Only then
///    it answers 201. If the provider no longer holds the segments, or if
///    this step fails, the manifest stays accepted and the answer is the
///    refusal, `scan_pending` for lost segments, which the hub makes again.
///    Sending the same manifest again finishes the step and answers 200.
///
/// See the module README for the scan, its bounds and its refusals.
#[utoipa::path(
    put,
    path = "/manifests/{manifest_id}",
    tag = "media",
    params(
        ("manifest_id" = String, Path, description = "The manifest id, 66 lowercase hex digits: the content id of the envelope in the body."),
        ("organisation" = Option<String>, Query, description = "Acts for this organisation, 32 lowercase hex digits, and not for the caller."),
    ),
    request_body(content = NewManifest, description = "The signed manifest envelope."),
    security(("whitespace_signature" = [])),
    responses(
        (
            status = 201,
            description = "The hub accepted the manifest now.",
            body = ReceiptView,
            headers(("Location" = String, description = "The path of the manifest.")),
        ),
        (status = 200, description = "The hub had accepted the manifest before. The answer has the first receipt.", body = ReceiptView),
        (
            status = 400,
            description = "`malformed`: the path, the query or the body does not parse, or the \
                           manifest breaks the format. `manifest_id_mismatch`: the path names \
                           another manifest id than the envelope's. `over_limit`, \
                           `unknown_version`, `unknown_critical_extension`, \
                           `unsupported_algorithm`, `wrong_structure_type`: the envelope or \
                           manifest. Or the signature header does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 403,
            description = "`wrong_signer`: the hub has no record of the manifest's signing key, \
                           the key acts for another account than the manifest names, or its \
                           revocation is recorded at or before the receipt time. \
                           `bad_signature`: the signature does not verify. `wrong_account`: the \
                           manifest names another account than the request. `delisted`: the hub \
                           delisted a video or a file of sound in it.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (status = 404, description = "`organisation_not_found`: the caller is no owner, admin or editor of an organisation with this id that has a voice key.", body = Problem, content_type = "application/problem+json"),
        (
            status = 409,
            description = "`objects_missing`: the provider does not hold the objects in \
                           `objects`; upload them again under new grants. `storage_full`: the \
                           provider refused a lease because the account's holds would \
                           pass its byte limit; delete media to free space. \
                           `manifest_deleted`: the manifest id was deleted and is never \
                           accepted again. `scan_pending`: the hub has not finished the videos \
                           in `objects`, or the photos on the account's storage node; wait, upload nothing again and send the manifest \
                           again.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = String, description = "With `scan_pending`: seconds to wait before asking again.")),
        ),
        (
            status = 410,
            description = "`account_deleted`: the hub deleted the caller's account while the \
                           request ran.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The body is larger than the largest envelope in base64url.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 422,
            description = "`not_yet_valid`: created at is more than 300 seconds after the hub \
                           clock. `expired`: a story whose expiry time has passed, or whose \
                           created at lies 300 seconds or more before the hub clock. \
                           `unsupported_location`: the entries in `objects` do not name the \
                           provider the account uploads to now; upload them again and sign a \
                           new manifest. `size_mismatch`, `hash_mismatch`: the provider \
                           serves other bytes for the objects in `objects`. \
                           `node_unreachable`: no usable answer came from the account's \
                           storage node. `node_refused`: the node does not serve the account \
                           or the hub. `node_full`: the node takes no more for the account \
                           now, for its bytes or another limit of its own. `node_photos_only`: this hub sends no video to a \
                           storage node. \
                           `media_type_not_supported`: the entries in `objects` have a type \
                           the hub does not scan; it scans JPEG, PNG and WebP, AVIF if its \
                           operator set that up, and MP4 and audio MP4 originals. `video_too_long`, `video_too_large`, \
                           `video_quality_too_high`, `video_unsupported_format`, \
                           `video_type_mismatch`, `video_malformed`, \
                           `video_not_clean_copy`: the scan of a video or a file of sound. The scan \
                           refused the objects in `objects`: `image_type_mismatch`, they are \
                           not images of their declared type; `image_over_limit`, above a \
                           limit of the scanner or animated; `image_truncated`; \
                           `image_trailing_data`; `image_malformed`, such as a progressive \
                           JPEG; `image_unsupported_orientation`, a PNG or WebP with an EXIF \
                           orientation; `image_location_metadata`; `image_personal_metadata`.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "`hosted_storage_off`: the hub runs without hosted storage. \
                           `unavailable`: the hosted provider is not ready, with `Retry-After`. \
                           `scan_failed`: the hub gave up the scan of the videos in `objects`, or \
                           could not decode the AVIF images there; send the manifest again \
                           for a new scan, or the photos as JPEG.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = String, description = "With `unavailable`: seconds to wait before asking again.")),
        ),
    ),
)]
async fn put_manifest(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    manifest_id: PathParam,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    let manifest_id = path_manifest_id(manifest_id)?;
    let acting = Acting::of(&state, &signed, ActingRole::Editor).await?;
    let body: NewManifest = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body is not a JSON object with only a manifest member."))?;
    let envelope = text::parse_base64(&body.manifest)
        .ok_or_else(|| malformed("manifest is not base64url without padding."))?;
    if ContentId::of(&envelope) != manifest_id {
        return Err(Failure::refuse(
            Code::ManifestIdMismatch,
            "The manifest id in the path is not the content id of the envelope.",
        ));
    }
    let manifest = SignedManifest::from_bytes(&envelope).map_err(Failure::protocol)?;
    let outcome = store::register(&acting, &manifest, &shared.env).await?;
    let (Outcome::Registered(receipt) | Outcome::Existing(receipt)) = outcome.clone();
    let node = holder(state.extension(), state.pool(), &manifest_id, true).await?;
    let (all, account) = (state.clone(), acting.account);
    let attach = async move {
        let signer = all.derivation_signer();
        let hub = hub(&all)?;
        hub.attach_videos(signer, account, &manifest_id, &receipt)
            .await
    };
    match node {
        // Every piece goes over the person's own line.
        Some(node) => {
            let job = (account, Work::Pieces);
            node.nodes.once(job, manifest_id, attach).await?;
        }
        None => attach.await?,
    }
    Ok(match outcome {
        Outcome::Registered(receipt) => {
            let location =
                HeaderValue::from_str(&format!("/media/manifests/{}", manifest_id.to_text()))
                    .map_err(|_| Failure::Internal("a manifest id is not a header value"))?;
            (
                StatusCode::CREATED,
                [(header::LOCATION, location)],
                Json(receipt_view(&manifest_id, &receipt)),
            )
                .into_response()
        }
        Outcome::Existing(receipt) => {
            (StatusCode::OK, Json(receipt_view(&manifest_id, &receipt))).into_response()
        }
    })
}

/// Read a media manifest of the caller.
///
/// The exact manifest envelope, when the hub received it, and where its
/// objects are. The request is signed by a device key of the manifest's
/// account. The hub authorizes this endpoint only for the creating
/// account. A manifest of another account, a manifest id the hub never
/// accepted, and one it no longer serves get the same 404. The hub serves
/// a manifest while it is not deleted, the signing key's revocation, if any, is recorded after the
/// receipt time, and, for a story, the hub clock is before its expiry time.
///
/// The JSON receipt is for creator workflow. A viewer must obtain a
/// hub-signed or directory-signed receipt before checking the signer's
/// standing.
///
/// `lost` means the latest recorded acknowledgement reported the object
/// absent. When the latest acknowledgement reports it present, the hub
/// uses the greatest acknowledged retention deadline recorded for the
/// manifest. The object is `unconfirmed` and has no location once the hub
/// clock reaches that deadline. A lost object has no location either, and
/// keeps `lost` set after that deadline passes.
#[utoipa::path(
    get,
    path = "/manifests/{manifest_id}",
    tag = "media",
    params(
        ("manifest_id" = String, Path, description = "The manifest id, 66 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "Acts for this organisation, 32 lowercase hex digits, and not for the caller."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The manifest, its receipt and its objects. The JSON receipt is for creator workflow. A viewer must obtain a hub-signed or directory-signed receipt before checking the signer's standing.", body = ManifestView),
        (
            status = 400,
            description = "`malformed`: the manifest id is not 66 lowercase hex digits with a \
                           known hash algorithm, or the request has another query or a body. Or the \
                           signature header does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`organisation_not_found`: the caller is no owner, admin or editor of an organisation with this id that has a voice key. `manifest_not_found`: the hub serves no manifest of the caller with \
                           this id.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "`hosted_storage_off`: the hub runs without hosted storage.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn get_manifest(
    State(state): State<AppState>,
    manifest_id: PathParam,
    signed: SignedRequest,
) -> Result<Json<ManifestView>, Failure> {
    let manifest_id = path_manifest_id(manifest_id)?;
    let acting = Acting::of(&state, &signed, ActingRole::Editor).await?;
    no_body(signed.body())?;
    hosted(&state)?;
    let not_found = || {
        Failure::refuse(
            Code::ManifestNotFound,
            "The hub serves no manifest of this account with this id.",
        )
    };
    // The first lookup is scoped to the caller's account, so foreign and unknown ids take the same lookup path.
    let served = store::read(
        state.pool(),
        directory(&state)?,
        &manifest_id,
        &acting.account,
    )
    .await?
    .ok_or_else(not_found)?;
    // A manifest has one lease, so its objects have one provider.
    let provider = served.objects.first().map(|object| object.provider_id);
    let location = location(&state, provider).await?;
    let derivations = derivation_views(&served.derivations, location.as_ref());
    let objects = served
        .objects
        .iter()
        .map(|object| ObjectView {
            content_id: object.content_id.to_text(),
            size: object.size,
            media_type: object.media_type,
            role: object.role,
            lost: object.lost,
            unconfirmed: object.unconfirmed,
            delisted: object.delisted,
            // A lost, unconfirmed or delisted object has no location. An
            // object reported absent has `lost` set, even after the
            // greatest acknowledged retention deadline passes.
            locations: object
                .available()
                .then(|| location.clone())
                .flatten()
                .into_iter()
                .collect(),
        })
        .collect();
    Ok(Json(ManifestView {
        manifest_id: manifest_id.to_text(),
        account: text::hex(served.account.as_bytes()),
        manifest: text::base64(&served.envelope),
        received_at: served.received_at.as_secs(),
        expires_at: served.expires_at.map(|at| at.as_secs()),
        objects,
        derivations,
    }))
}

/// Delete a media manifest.
///
/// The caller deletes one of its own manifests. The request is signed by a
/// device key of the account and binds the manifest id in its path.
/// Idempotent: 204 also when the manifest was deleted before. The hub
/// stops serving the manifest at once and never accepts its id again.
/// Deletion stops renewal for this manifest. A healthy, running provider
/// stops serving the bytes when every applied lease and upload hold that
/// keeps them has ended, plus clock skew, and must remove them within
/// one hour of that point. The hub records the greatest lease deadline
/// whose acknowledgement it successfully stored. The provider continues
/// to honor every applied lease and upload hold through its deadline
/// plus clock skew, including a lease whose acknowledgement the hub
/// failed to record (section 10.4 of docs/protocol/storage.md). A
/// manifest id the hub never accepted and a manifest of another account
/// get the same 404. The hub keeps a manifest that a post it serves
/// names: the caller deletes the post first.
#[utoipa::path(
    delete,
    path = "/manifests/{manifest_id}",
    tag = "media",
    params(
        ("manifest_id" = String, Path, description = "The manifest id, 66 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "Acts for this organisation, 32 lowercase hex digits, and not for the caller."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The manifest is deleted."),
        (
            status = 400,
            description = "`malformed`: the manifest id is not 66 lowercase hex digits with a \
                           known hash algorithm, or the request has another query or a body. Or the \
                           signature header does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`organisation_not_found`: the caller is no owner, admin or editor of an organisation with this id that has a voice key. `manifest_not_found`: no manifest of the caller has this id.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 409,
            description = "`manifest_in_use`: a post the hub published and the account has not \
                           deleted names this manifest. Delete the post first.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 410,
            description = "`account_deleted`: the hub deleted the caller's account while the \
                           request ran.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "`hosted_storage_off`: the hub runs without hosted storage.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn delete_manifest(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    manifest_id: PathParam,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let manifest_id = path_manifest_id(manifest_id)?;
    let acting = Acting::of(&state, &signed, ActingRole::Editor).await?;
    no_body(signed.body())?;
    hosted(&state)?;
    let by = Some(&acting);
    store::delete(&state, by, &acting.account, &manifest_id, &shared.env).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The path parameters of a scan, as [`PathParam`].
type ScanPath = Result<Path<(String, String)>, PathRejection>;

/// The account a scan request acts for and the object it is about, with its
/// media type if that account holds it.
async fn scan_target(
    state: &AppState,
    path: ScanPath,
    signed: &SignedRequest,
) -> Result<(AccountId, ContentId, Option<MediaType>), Failure> {
    let parsed = path.ok().and_then(|Path((media_type, id))| {
        Some((media_type.parse().ok()?, text::parse_content_id(&id)?))
    });
    let (code, id): (u16, ContentId) = parsed.ok_or_else(|| {
        malformed("The path takes a media type code and a content id of 66 lowercase hex digits.")
    })?;
    let Acting { account, .. } = Acting::of(state, signed, ActingRole::Editor).await?;
    no_body(signed.body())?;
    let hosted = hosted(state)?;
    let known = VIDEO_TYPES.into_iter().find(|known| known.code() == code);
    let media_type = known.ok_or(Failure::refuse(
        Code::MediaTypeNotSupported,
        "The hub scans the media types 16 and 20 on request.",
    ))?;
    let held = hosted.storage.held_size(account, id);
    let held = held.await.map_err(store::storage)?;
    Ok((account, id, held.map(|_| media_type)))
}

async fn scan_view(
    state: &AppState,
    (account, id, held): (AccountId, ContentId, Option<MediaType>),
) -> Result<Json<ScanView>, Failure> {
    let not_found = Failure::refuse(
        Code::ScanNotFound,
        "The hub knows of no scan of this object for your account. Report it once it is uploaded.",
    );
    let Some(media_type) = held else {
        return Err(not_found);
    };
    let kept = hub(state)?.kept_scan(&account, id, media_type).await?;
    Ok(Json(view_of(id, media_type, kept.ok_or(not_found)?)))
}

fn view_of(id: ContentId, media_type: MediaType, (state, code, _): KeptScan) -> ScanView {
    ScanView {
        content_id: id.to_text(),
        media_type: media_type.code(),
        state,
        code: code.map(|code| code.as_str().to_owned()),
    }
}

/// Report an uploaded video or file of sound.
///
/// The app calls this once the original is at the hosted provider, and then
/// reads the scan until it ends. Only then it signs the manifest, so that a
/// story's 300 seconds hold no slow work. The hub checks the file in the background as
/// a clean copy, and stores what a player streams, which counts to the account
/// for the six hours of an upload and then with the manifest.
///
/// Reporting again changes nothing while a scan waits or has a verdict, and
/// starts a stopped one again. Any account but one that holds the object at
/// the provider gets the answer for an object nobody uploaded.
#[utoipa::path(
    put,
    path = "/scans/{media_type}/{content_id}",
    tag = "media",
    params(
        ("media_type" = u16, Path, description = "The media type code the manifest will give: 16 for a video, 20 for a file of sound."),
        ("content_id" = String, Path, description = "The content id of the original, 66 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "Acts for this organisation, 32 lowercase hex digits, and not for the caller."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "Where the scan stands.", body = ScanView),
        (status = 400, description = "`malformed`: the path does not parse, or the request has another query or a body. Or the signature header does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`: the caller is no owner, admin or editor of an organisation with this id that has a voice key.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`objects_missing`: the account holds no such object at the hosted provider. Upload it first.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted the caller's account while the request ran.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is larger than any body this module reads.", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`media_type_not_supported`: another media type than 16 and 20.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`hosted_storage_off`: the hub runs without hosted storage. `unavailable`: the hosted provider is not ready, with `Retry-After`.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn put_scan(
    State(state): State<AppState>,
    path: ScanPath,
    signed: SignedRequest,
) -> Result<Json<ScanView>, Failure> {
    let (account, id, held) = scan_target(&state, path, &signed).await?;
    let media_type = held.ok_or_else(|| {
        let detail = "Your account holds no such object at the hosted provider. Upload it first.";
        Failure::about(Code::ObjectsMissing, detail, vec![id])
    })?;
    let kept = hub(&state)?
        .queue_scan(account, id, media_type, false)
        .await?;
    Ok(Json(view_of(id, media_type, kept)))
}

/// Give up an uploaded video or file of sound.
///
/// Ends the hold of the account's upload at the hosted provider at once, with
/// what the hub made of the file, and forgets a scan that waits. What a
/// published manifest of the account at the hosted provider names stays, and
/// so does what is at the account's storage node. The same answer when there
/// is nothing to give up.
#[utoipa::path(
    delete,
    path = "/scans/{media_type}/{content_id}",
    tag = "media",
    params(
        ("media_type" = u16, Path, description = "The media type code of the upload."),
        ("content_id" = String, Path, description = "The content id of the original, 66 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "Acts for this organisation, 32 lowercase hex digits, and not for the caller."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The account holds nothing of it any more, except by what it published."),
        (status = 400, description = "`malformed`: the path does not parse, or the request has another query or a body. Or the signature header does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`: the caller is no owner, admin or editor of an organisation with this id that has a voice key.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is larger than any body this module reads.", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`media_type_not_supported`: another media type than 16 and 20.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`hosted_storage_off`: the hub runs without hosted storage. `unavailable`: the hosted provider is not ready, with `Retry-After`.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn delete_scan(
    State(state): State<AppState>,
    path: ScanPath,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let (account, id, _) = scan_target(&state, path, &signed).await?;
    store::end_uploads(state.pool(), &account, Some(&id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Read where the scan of a video or a file of sound stands.
///
/// `waiting`: ask again in a few seconds. `accepted`: the hub takes the file.
/// `refused`: never these bytes; `code` starts with `video_`. `stopped`: no
/// verdict; `code` says why, such as `storage_full` or `scan_failed`, and a new
/// report starts the scan again.
#[utoipa::path(
    get,
    path = "/scans/{media_type}/{content_id}",
    tag = "media",
    params(
        ("media_type" = u16, Path, description = "The media type code of the report."),
        ("content_id" = String, Path, description = "The content id of the original, 66 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "Acts for this organisation, 32 lowercase hex digits, and not for the caller."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "Where the scan stands.", body = ScanView),
        (status = 400, description = "`malformed`: the path does not parse, or the request has another query or a body. Or the signature header does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`: the caller is no owner, admin or editor of an organisation with this id that has a voice key. `scan_not_found`: the account holds no such object, or nobody reported it, or what stopped the scan was another account's. Report it.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is larger than any body this module reads.", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`media_type_not_supported`: another media type than 16 and 20.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`hosted_storage_off`: the hub runs without hosted storage. `unavailable`: the hosted provider is not ready, with `Retry-After`.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn get_scan(
    State(state): State<AppState>,
    path: ScanPath,
    signed: SignedRequest,
) -> Result<Json<ScanView>, Failure> {
    let target = scan_target(&state, path, &signed).await?;
    scan_view(&state, target).await
}

/// The media type of a delist page.
const DELIST_PAGE: &str = "application/vnd.whitespace.delist-page";

/// The body of a delist page in the API description: bytes, not text.
#[derive(ToSchema)]
#[schema(value_type = String, format = Binary)]
pub struct DelistPageBytes(
    #[expect(dead_code, reason = "never built: the type only describes the body")] Vec<u8>,
);

/// The cursor of `after={cursor}`, in the one form section 7.1 of the
/// binding allows.
fn cursor(query: Option<&str>) -> Option<u64> {
    let text = query?.strip_prefix("after=")?;
    let after: u64 = text.parse().ok()?;
    (after.to_string() == text).then_some(after)
}

/// Read a page of a storage provider's delist list.
///
/// A storage provider the hub does not run polls this route to learn which
/// of its objects the hub delisted (section 7.1 of
/// docs/protocol/storage-http.md). The answer is one signed envelope, which
/// the provider verifies by section 16.2 of docs/protocol/storage.md: at
/// most 1024 content ids, in the order the hub numbered them. The list
/// starts at cursor 0, and only grows.
///
/// The request is not signed: anyone who knows a provider id can read
/// which objects granted to that provider or leased there the hub delisted.
#[utoipa::path(
    get,
    path = "/storage/v1/providers/{provider_id}/delistings",
    tag = "media",
    params(
        ("provider_id" = String, Path, description = "The provider id, 64 lowercase hex digits."),
        ("after" = u64, Query, description = "The cursor: 0, or the next of the page read last. Decimal, without leading zeros."),
    ),
    responses(
        (
            status = 200,
            description = "The delist page envelope the hub grant key signed, structure type 5.",
            body = DelistPageBytes,
            content_type = "application/vnd.whitespace.delist-page",
        ),
        (
            status = 400,
            description = "`malformed`: the provider id is not 64 lowercase hex digits, or the \
                           query is not one `after` with a decimal number.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`not_found`: the hub keeps no list for this provider, or `after` is \
                           neither 0 nor the sequence number of an entry.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "`hosted_storage_off`: the hub runs without hosted storage, and so \
                           without its grant key.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn get_delistings(
    State(state): State<AppState>,
    provider: PathParam,
    RawQuery(query): RawQuery,
) -> Result<Response, Failure> {
    let provider = provider
        .ok()
        .and_then(|Path(text)| text::parse_hex(text.as_bytes()))
        .map(ProviderId::from_bytes)
        .ok_or_else(|| malformed("A provider id is 64 lowercase hex digits."))?;
    let after = cursor(query.as_deref())
        .ok_or_else(|| malformed("The query is after and a decimal number."))?;
    let key = &hosted(&state)?.grant_key;
    let page = store::delist_page(state.pool(), directory(&state)?, key, provider, after).await?;
    Ok(([(header::CONTENT_TYPE, DELIST_PAGE)], page).into_response())
}
