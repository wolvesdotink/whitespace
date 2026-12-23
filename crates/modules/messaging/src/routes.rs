//! Key package routes, and the router of the module, mounted under `/messaging`.

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::map_response;
use axum::response::Response;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{AppState, LimitClass, Problem, SignedRequest, hex, limited, parse_hex};
use ws_protocol::AccountId;

use crate::error::{Code, Failure};
use crate::store::{self, Entry, MAX_KEY_PACKAGE_SIZE, MAX_PACKAGES_PER_REQUEST};

/// Room for the JSON around one key package of a publish body.
const ENTRY_FRAMING: usize = 128;

/// The largest body the publish and delete routes read: a full batch of
/// the largest key packages, base64url in JSON.
pub const PUBLISH_BODY_LIMIT: usize =
    MAX_PACKAGES_PER_REQUEST * (MAX_KEY_PACKAGE_SIZE.div_ceil(3) * 4 + ENTRY_FRAMING);

/// The largest body the read routes accept: none.
pub const READ_BODY_LIMIT: usize = 0;

/// The routes.
pub(crate) fn router() -> OpenApiRouter<AppState> {
    let writes = OpenApiRouter::default()
        .routes(limited(
            LimitClass::KeyPackagePublish,
            routes!(publish_key_packages, delete_key_packages),
        ))
        .layer(DefaultBodyLimit::max(PUBLISH_BODY_LIMIT));
    let reads = OpenApiRouter::default()
        .routes(limited(
            LimitClass::KeyPackageFetch,
            routes!(fetch_key_packages),
        ))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(count_key_packages),
        ))
        .layer(DefaultBodyLimit::max(READ_BODY_LIMIT));
    writes
        .merge(reads)
        .merge(crate::group_routes::router())
        .layer(map_response(no_store))
}

async fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

pub(crate) fn malformed(detail: &'static str) -> Failure {
    Failure::refuse(Code::Malformed, detail)
}

pub(crate) fn no_query(signed: &SignedRequest) -> Result<(), Failure> {
    if !signed.query_pairs().is_empty() {
        return Err(malformed("This endpoint does not take query parameters."));
    }
    Ok(())
}

pub(crate) fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

// --- Bodies ---

/// One key package in a publish request.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct PublishKeyPackageEntry {
    /// The MLS key package, base64url without padding.
    pub data: String,
    /// Whether this is the last-resort package.
    #[serde(default)]
    pub last_resort: bool,
}

/// The body of `POST /messaging/key-packages`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct PublishInput {
    /// The key packages to publish, 1 to 20.
    pub key_packages: Vec<PublishKeyPackageEntry>,
}

/// One published key package in the response.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PublishedKeyPackage {
    /// The hub's id for this package, 32 hex digits.
    pub id: String,
    /// Whether the hub holds it as the last-resort package.
    pub last_resort: bool,
}

/// The response of `POST /messaging/key-packages`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PublishResponse {
    /// The packages of the batch, in its order.
    pub published: Vec<PublishedKeyPackage>,
}

/// One key package from a fetch.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct FetchedKeyPackageEntry {
    /// The MLS key package, base64url without padding.
    pub data: String,
    /// The device key id of the device that published it, 64 hex digits.
    pub device_key_id: String,
}

/// The response of `GET /messaging/key-packages/{account}`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct FetchResponse {
    /// One key package per device of the target account.
    pub key_packages: Vec<FetchedKeyPackageEntry>,
}

/// One device's stock in the count response.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DeviceStockEntry {
    /// The device key id, 64 hex digits.
    pub device_key_id: String,
    /// How many regular packages the hub can still hand out.
    pub regular: i64,
    /// Whether the hub can hand out a last-resort package.
    pub last_resort: bool,
}

/// The response of `GET /messaging/key-packages`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CountResponse {
    /// The stock of each device of the caller.
    pub devices: Vec<DeviceStockEntry>,
}

/// The body of `DELETE /messaging/key-packages`.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
pub struct DeleteInput {
    /// The ids to delete, at most 100, 32 lowercase hex digits each. If
    /// empty, every package of the calling device.
    #[serde(default)]
    pub ids: Vec<String>,
}

// --- Handlers ---

/// Publish key packages.
///
/// A device publishes a batch of key packages. The hub verifies each
/// against the seven checks of messaging section 6.1. One bad package
/// refuses the whole batch: the detail says which and why, and the pointer
/// names the entry. Publishing a batch again changes nothing and answers
/// as the first time.
#[utoipa::path(
    post, path = "/key-packages", tag = "messaging",
    request_body = PublishInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "Published.", body = PublishResponse),
        (status = 400, description = "`malformed` or `batch_too_large`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`device_package_limit_reached` or `too_many_devices`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.",
            body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`invalid_key_package` naming which entry and why.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn publish_key_packages(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<PublishResponse>, Failure> {
    no_query(&signed)?;
    let input: PublishInput = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body is not a valid JSON object with key_packages."))?;

    if input.key_packages.is_empty() {
        return Err(malformed("key_packages must not be empty."));
    }
    if input.key_packages.len() > MAX_PACKAGES_PER_REQUEST {
        return Err(Failure::refuse(
            Code::BatchTooLarge,
            "A batch holds at most 20 key packages.",
        ));
    }

    let mut entries = Vec::with_capacity(input.key_packages.len());
    let mut last_resorts = 0u8;
    for (index, entry) in input.key_packages.into_iter().enumerate() {
        let refuse = |why: &str| Failure::Entry(index, why.to_owned());
        let bytes = URL_SAFE_NO_PAD
            .decode(&entry.data)
            .map_err(|_| refuse("it is not base64url without padding"))?;
        if bytes.len() > MAX_KEY_PACKAGE_SIZE {
            return Err(refuse("it is larger than 25 KiB"));
        }
        last_resorts = last_resorts.saturating_add(u8::from(entry.last_resort));
        if last_resorts > 1 {
            return Err(refuse("it is the second last-resort package in the batch"));
        }
        entries.push(Entry {
            bytes,
            last_resort: entry.last_resort,
        });
    }

    let caller = signed.caller();
    let published =
        store::publish(&state, caller.account(), caller.key_id(), &entries, now()).await?;
    let published = published
        .into_iter()
        .map(|(id, last_resort)| PublishedKeyPackage {
            id: hex(&id),
            last_resort,
        })
        .collect();
    Ok(Json(PublishResponse { published }))
}

/// Fetch key packages.
///
/// Returns one key package per device of the target account that is not
/// revoked. A regular package is handed out once; the last-resort package
/// only when no regular one is left. An account gets at most two packages of
/// each device of another account per day. A device above that is left out, and
/// if that leaves none, the answer is 429 `rate_limited`. A block in either
/// direction, a missing, deleted or closed account, and an account with no
/// packages all answer the same empty list with 200.
#[utoipa::path(
    get, path = "/key-packages/{account}", tag = "messaging",
    params(("account" = String, Path, description = "The target account, 32 hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "Key packages, possibly empty.", body = FetchResponse),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn fetch_key_packages(
    State(state): State<AppState>,
    path: Result<Path<String>, PathRejection>,
    signed: SignedRequest,
) -> Result<Json<FetchResponse>, Failure> {
    let target = path
        .ok()
        .and_then(|Path(text)| parse_hex(text.as_bytes()))
        .map(AccountId::from_bytes)
        .ok_or_else(|| malformed("An account id is 32 lowercase hex digits."))?;
    no_query(&signed)?;
    if target != signed.caller().account() {
        signed.caller().refuse_suspended()?;
    }
    let packages = store::fetch(&state, signed.caller().account(), target, now()).await?;
    let key_packages = packages
        .into_iter()
        .map(|(device, bytes)| FetchedKeyPackageEntry {
            data: URL_SAFE_NO_PAD.encode(bytes),
            device_key_id: hex(&device),
        })
        .collect();
    Ok(Json(FetchResponse { key_packages }))
}

/// Your key package stock.
///
/// Returns how many unused packages each of the caller's devices has.
#[utoipa::path(
    get, path = "/key-packages", tag = "messaging",
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "Counts per device.", body = CountResponse),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn count_key_packages(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<CountResponse>, Failure> {
    no_query(&signed)?;
    let devices = store::count(&state, signed.caller().account(), now())
        .await?
        .into_iter()
        .map(|(device, regular, last_resort)| DeviceStockEntry {
            device_key_id: hex(&device),
            regular,
            last_resort,
        })
        .collect();
    Ok(Json(CountResponse { devices }))
}

/// Delete key packages.
///
/// A device deletes its own packages: those in `ids`, or all of them when
/// `ids` or the body is empty. An id the device does not hold is ignored.
#[utoipa::path(
    delete, path = "/key-packages", tag = "messaging",
    request_body = Option<DeleteInput>,
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "Deleted."),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn delete_key_packages(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    no_query(&signed)?;
    let input = if signed.body().is_empty() {
        None
    } else {
        serde_json::from_slice::<Option<DeleteInput>>(signed.body())
            .map_err(|_| malformed("The body is not a valid JSON object."))?
    };
    let input = input.unwrap_or_default();
    if input.ids.len() > store::MAX_PACKAGES_PER_DEVICE {
        return Err(malformed("A request deletes at most 100 ids."));
    }
    let ids = input
        .ids
        .iter()
        .map(|id| parse_hex(id.as_bytes()))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| malformed("Each id is 32 lowercase hex digits."))?;
    let ids = (!ids.is_empty()).then_some(&ids[..]);
    let caller = signed.caller();
    store::delete(&state, caller.account(), caller.key_id(), ids).await?;
    Ok(StatusCode::NO_CONTENT)
}
