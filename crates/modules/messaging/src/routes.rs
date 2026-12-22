//! Key package routes, mounted under `/messaging`.

use axum::Json;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::extract::rejection::PathRejection;
use axum::http::StatusCode;
use axum::http::{HeaderValue, header};
use axum::middleware::map_response;
use axum::response::Response;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AccountStanding, AppState, BlockCheck, KeyDirectory, LimitClass, Problem, SignedRequest,
    Standing, limited,
};
use ws_protocol::AccountId;

use crate::error::{Code, Failure};
use crate::store;

/// The largest body the publish route reads: 20 packages of up to 25 KiB.
pub const PUBLISH_BODY_LIMIT: usize = 600_000;

/// The largest body the read routes accept: none.
pub const READ_BODY_LIMIT: usize = 0;

/// `Cache-Control` of every answer.
pub const NO_STORE: &str = "no-store";

/// The routes.
pub(crate) fn router() -> OpenApiRouter<AppState> {
    let writes = OpenApiRouter::default()
        .routes(limited(
            LimitClass::KeyPackagePublish,
            routes!(publish_key_packages),
        ))
        .routes(limited(
            LimitClass::KeyPackagePublish,
            routes!(delete_key_packages),
        ))
        .layer(DefaultBodyLimit::max(PUBLISH_BODY_LIMIT));
    let reads = OpenApiRouter::default()
        .routes(limited(
            LimitClass::KeyPackageFetch,
            routes!(fetch_key_packages),
        ))
        .routes(limited(LimitClass::AccountRead, routes!(count_key_packages)))
        .layer(DefaultBodyLimit::max(READ_BODY_LIMIT));
    writes
        .merge(reads)
        .layer(map_response(no_store))
}

fn standing(state: &AppState) -> Result<&dyn AccountStanding, Failure> {
    state
        .account_standing()
        .ok_or(Failure::Internal("the app has no account standing"))
}

fn block_check(state: &AppState) -> Result<&dyn BlockCheck, Failure> {
    state
        .block_check()
        .ok_or(Failure::Internal("the app has no block check"))
}

fn key_directory(state: &AppState) -> Result<&dyn KeyDirectory, Failure> {
    state
        .key_directory()
        .ok_or(Failure::Internal("the app has no key directory"))
}

async fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(NO_STORE));
    response
}

fn malformed(detail: &'static str) -> Failure {
    Failure::refuse(Code::Malformed, detail)
}

fn no_query(signed: &SignedRequest) -> Result<(), Failure> {
    if !signed.query_pairs().is_empty() {
        return Err(malformed(
            "This endpoint does not take query parameters.",
        ));
    }
    Ok(())
}

fn parse_hex<const N: usize>(input: &[u8]) -> Option<[u8; N]> {
    if input.len() != N.checked_mul(2)? {
        return None;
    }
    let mut out = [0u8; N];
    for (i, byte) in out.iter_mut().enumerate() {
        let hi = hex_digit(input.get(i.checked_mul(2)?).copied()?)?;
        let lo = hex_digit(input.get(i.checked_mul(2)?.checked_add(1)?).copied()?)?;
        *byte = hi.checked_mul(16)?.checked_add(lo)?;
    }
    Some(out)
}

fn hex_digit(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b.checked_sub(b'0')?),
        b'a'..=b'f' => Some(b.checked_sub(b'a')?.checked_add(10)?),
        _ => None,
    }
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len().saturating_mul(2));
    for &b in bytes {
        use std::fmt::Write;
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn lookup_failure(error: ws_core::LookupError) -> Failure {
    match error {
        ws_core::LookupError::Database(err) => Failure::Database(err),
        ws_core::LookupError::Internal(what) => Failure::Internal(what),
        ws_core::LookupError::HubKeyUnusable(_) => {
            Failure::Internal("a lookup of another module found a hub key unusable")
        }
        ws_core::LookupError::Busy => Failure::Internal("a lookup of another module was busy"),
    }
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
    /// Whether this is the last-resort package.
    pub last_resort: bool,
}

/// The response of `POST /messaging/key-packages`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PublishResponse {
    /// The packages that were stored.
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
    /// How many unconsumed regular packages remain.
    pub regular: i64,
    /// Whether the device has an unconsumed last-resort package.
    pub last_resort: bool,
}

/// The response of `GET /messaging/key-packages`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CountResponse {
    /// The stock of each device of the caller.
    pub devices: Vec<DeviceStockEntry>,
}

/// The body of `DELETE /messaging/key-packages`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct DeleteInput {
    /// The ids to delete, 32 hex digits each. If empty, deletes all
    /// packages of the calling device.
    #[serde(default)]
    pub ids: Vec<String>,
}

// --- Handlers ---

/// Publish key packages.
///
/// A device publishes a batch of key packages. The hub verifies each
/// against the seven checks of messaging section 6.1. One bad package
/// refuses the whole batch.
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
        (status = 422, description = "`invalid_key_package` naming which and why.",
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
    if input.key_packages.len() > store::MAX_PACKAGES_PER_REQUEST {
        return Err(Failure::refuse(
            Code::BatchTooLarge,
            "A batch holds at most 20 key packages.",
        ));
    }

    let caller = signed.caller();
    let account = caller.account();
    let device_key_id = caller.key_id();

    // Look up the device key for verification.
    let dir = key_directory(&state)?;
    let mut conn = state.pool().acquire().await.map_err(Failure::Database)?;
    let record = dir
        .lock_device_key(&mut conn, &device_key_id)
        .await
        .map_err(lookup_failure)?;
    drop(conn);

    let record = record.ok_or_else(|| {
        Failure::refuse(Code::InvalidKeyPackage, "The device key is not known.")
    })?;
    if record.revoked_at.is_some() {
        return Err(Failure::refuse(
            Code::InvalidKeyPackage,
            "The device key is revoked.",
        ));
    }
    let verifying_key = ws_crypto::VerifyingKey::from_bytes(&record.key).map_err(|_| {
        Failure::Internal("the device key record holds an invalid verifying key")
    })?;

    let now = ws_protocol::UnixTime::from_secs(
        u64::try_from(time::OffsetDateTime::now_utc().unix_timestamp()).unwrap_or(0),
    );
    let now_secs = i64::try_from(now.as_secs()).unwrap_or(0);
    let provider = ws_mls::provider()
        .map_err(|_| Failure::Internal("the OpenMLS provider could not start"))?;

    // Build a lookup that answers only for the calling device's key.
    let lookup = |kid: &ws_protocol::KeyId| -> Option<ws_mls::DeviceKeyAnswer<'_>> {
        if *kid == device_key_id {
            Some(ws_mls::DeviceKeyAnswer {
                key: &verifying_key,
                account,
                status: ws_protocol::post::KeyStatus::Active,
            })
        } else {
            None
        }
    };

    let mut entries = Vec::with_capacity(input.key_packages.len());

    for (index, entry) in input.key_packages.iter().enumerate() {
        let bytes = URL_SAFE_NO_PAD
            .decode(&entry.data)
            .map_err(|_| invalid_package(index, "the data is not valid base64url"))?;

        if bytes.len() > store::MAX_KEY_PACKAGE_SIZE {
            return Err(invalid_package(index, "the key package is too large"));
        }

        ws_mls::verify_key_package(&provider, &bytes, account, &lookup, now)
            .map_err(|e| invalid_package(index, check_reason(&e)))?;

        let hash = ws_crypto::ContentHash::of(&bytes);
        let hash_bytes = hash.as_bytes();
        let pkg_id = match hash_bytes.get(..16) {
            Some(s) => <[u8; 16]>::try_from(s).unwrap_or([0; 16]),
            None => [0; 16],
        };

        let expires_at = if entry.last_resort {
            now_secs.saturating_add(store::LAST_RESORT_LIFETIME_SECS)
        } else {
            now_secs.saturating_add(store::REGULAR_LIFETIME_SECS)
        };

        entries.push(store::PublishEntry {
            pkg_id,
            key_package: bytes,
            last_resort: entry.last_resort,
            expires_at,
        });
    }

    store::publish(
        state.pool(),
        standing(&state)?,
        &account,
        &device_key_id,
        &entries,
        now_secs,
    )
    .await?;

    let published = entries
        .iter()
        .map(|e| PublishedKeyPackage {
            id: hex(&e.pkg_id),
            last_resort: e.last_resort,
        })
        .collect();

    Ok(Json(PublishResponse { published }))
}

fn invalid_package(_index: usize, _reason: &str) -> Failure {
    Failure::Refuse(
        Code::InvalidKeyPackage,
        "A key package in the batch failed verification.",
    )
}

fn check_reason(e: &ws_mls::KeyPackageCheckError) -> &'static str {
    match e {
        ws_mls::KeyPackageCheckError::Malformed => "malformed",
        ws_mls::KeyPackageCheckError::WrongSuite => "wrong suite",
        ws_mls::KeyPackageCheckError::WrongCapabilities => "wrong capabilities",
        ws_mls::KeyPackageCheckError::Leaf(_) => "certificate or credential check failed",
        _ => "verification failed",
    }
}

/// Fetch key packages.
///
/// Returns one key package per device of the target account, each
/// consumed atomically. A block in either direction, a missing or
/// deleted account, and an account with no packages all answer the
/// same empty list with 200.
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
    let Ok(Path(target_hex)) = path else {
        return Err(malformed("An account id is 32 lowercase hex digits."));
    };
    no_query(&signed)?;

    let target_bytes: [u8; 16] = parse_hex(target_hex.as_bytes())
        .ok_or_else(|| malformed("An account id is 32 lowercase hex digits."))?;
    let target = AccountId::from_bytes(target_bytes);

    let caller = signed.caller().account();

    // A block in either direction answers as nothing there.
    let blocked = block_check(&state)?
        .blocked_between(
            &mut *state.pool().acquire().await.map_err(Failure::Database)?,
            &caller,
            &target,
        )
        .await
        .map_err(lookup_failure)?;

    if blocked {
        return Ok(Json(FetchResponse {
            key_packages: vec![],
        }));
    }

    // Check the target's standing: a deleted account answers empty.
    let standings = standing(&state)?
        .lock_standing(
            &mut *state.pool().acquire().await.map_err(Failure::Database)?,
            std::slice::from_ref(&target),
        )
        .await
        .map_err(lookup_failure)?;

    if standings.first().copied() != Some(Standing::Active) {
        return Ok(Json(FetchResponse {
            key_packages: vec![],
        }));
    }

    let now_secs = time::OffsetDateTime::now_utc().unix_timestamp();

    let packages = store::fetch(
        state.pool(),
        standing(&state)?,
        &caller,
        &target,
        now_secs,
    )
    .await?;

    let key_packages = packages
        .into_iter()
        .map(|p| FetchedKeyPackageEntry {
            data: URL_SAFE_NO_PAD.encode(&p.key_package),
            device_key_id: hex(&p.device_key_id),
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
    let caller = signed.caller().account();
    let counts = store::count(state.pool(), &caller).await?;
    let devices = counts
        .into_iter()
        .map(|d| DeviceStockEntry {
            device_key_id: hex(&d.device_key_id),
            regular: d.regular,
            last_resort: d.last_resort,
        })
        .collect();
    Ok(Json(CountResponse { devices }))
}

/// Delete key packages.
///
/// A device deletes its own packages: by id, or all when `ids` is
/// empty.
#[utoipa::path(
    delete, path = "/key-packages", tag = "messaging",
    request_body = DeleteInput,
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
    let device_key_id = signed.caller().key_id();

    if signed.body().is_empty() {
        store::delete_all_for_device(state.pool(), &device_key_id).await?;
        return Ok(StatusCode::NO_CONTENT);
    }

    let input: DeleteInput = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body is not a valid JSON object."))?;

    if input.ids.is_empty() {
        store::delete_all_for_device(state.pool(), &device_key_id).await?;
    } else {
        let mut ids = Vec::with_capacity(input.ids.len());
        for id_hex in &input.ids {
            let id: [u8; 16] = parse_hex(id_hex.as_bytes())
                .ok_or_else(|| malformed("Each id is 32 lowercase hex digits."))?;
            ids.push(id);
        }
        store::delete_by_ids(state.pool(), &device_key_id, &ids).await?;
    }

    Ok(StatusCode::NO_CONTENT)
}
