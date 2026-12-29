//! The routes of the backups of messages, `/media/backups`. An organisation
//! has no messages, so they act for the caller alone.

use ws_protocol::backup::SealedBackupIndex;
use ws_protocol::limits::MAX_SEALED_BACKUP_INDEX_LEN;
use ws_protocol::{KeyId, UnixTime};

use super::attachments::no_query;
use super::*;
use crate::store::backups::{self as records, BackupRow, NewBackup};

/// The largest body of a backup: the largest index in base64url, and the
/// content ids of the parts it can name, 69 bytes each in it and in JSON.
pub const BACKUP_BODY_LIMIT: usize =
    MAX_SEALED_BACKUP_INDEX_LEN.div_ceil(3) * 4 + MAX_SEALED_BACKUP_INDEX_LEN + 4096;

/// What a device backs up.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupBody {
    /// The sealed index of section 11.3 of docs/protocol/messaging.md, in
    /// base64url without padding.
    pub index: String,
    /// The content ids of the parts that the index names, 66 lowercase hex
    /// digits each. The hub keeps them as long as an index names them.
    pub parts: Vec<String>,
}

/// A backup that the hub has, sealed to another key.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ResealedBackup {
    /// The same index, sealed anew, in base64url without padding.
    pub index: String,
    /// The `written_at` with which the hub served the index.
    pub written_at: u64,
}

/// When the hub got a backup.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BackupReceipt {
    /// By the hub clock, in seconds since the Unix epoch.
    pub written_at: u64,
}

/// A backup of the account, without its index.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BackupView {
    /// The device that wrote it, by device key id, 64 lowercase hex digits. It
    /// can be signed out.
    pub device_key_id: String,
    /// When the hub got it, by the hub clock, in seconds since the Unix epoch.
    pub written_at: u64,
    /// The size of the sealed index in bytes.
    pub size: u64,
    /// The hash of the backup key that it is sealed to, 64 lowercase hex
    /// digits.
    pub recipient: String,
}

/// The backups of an account.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BackupList {
    /// The last one first.
    pub backups: Vec<BackupView>,
}

/// The sealed index of a backup.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BackupIndexView {
    /// As the device brought it, in base64url without padding.
    pub index: String,
    /// When the hub got it, by the hub clock, in seconds since the Unix epoch.
    pub written_at: u64,
    /// The provider that serves the parts, 64 lowercase hex digits. Null while
    /// the hub runs without storage of its own.
    pub provider_id: Option<String>,
}

pub(super) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(LimitClass::MediaManifest, routes!(put_backup)))
        .routes(limited(LimitClass::MediaManifest, routes!(reseal_backup)))
        .routes(limited(LimitClass::MediaManifest, routes!(delete_backup)))
        .routes(limited(LimitClass::AccountRead, routes!(list_backups)))
        .routes(limited(LimitClass::AccountRead, routes!(get_backup)))
        .layer(DefaultBodyLimit::max(BACKUP_BODY_LIMIT))
}

fn sealed_index(text: &str) -> Result<SealedBackupIndex, Failure> {
    let index =
        text::parse_base64(text).ok_or_else(|| malformed("index is base64url without padding."))?;
    SealedBackupIndex::from_bytes(&index).map_err(Failure::backup)
}

fn device_key(path: PathParam) -> Result<KeyId, Failure> {
    let bytes = path
        .ok()
        .and_then(|Path(id)| text::parse_hex(id.as_bytes()));
    let bytes = bytes.ok_or_else(|| malformed("A device key id is 64 lowercase hex digits."))?;
    Ok(KeyId::from_bytes(bytes))
}

/// Bring the backup of this device.
///
/// It takes the place of the last one of the device (section 11 of
/// docs/protocol/messaging.md). The app uploaded the parts before, each under
/// a grant of `POST /media/attachments` without a conversation. The hub
/// cannot open the index, so the app names the parts beside it. The hub renews
/// their leases while an index of the account names them. The bytes of a part
/// that none names any more go with its last lease, at most 30 days later.
#[utoipa::path(
    put,
    path = "/backups",
    tag = "media",
    request_body(content = BackupBody, description = "The sealed index and what it names."),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The hub keeps the backup.", body = BackupReceipt),
        (status = 400, description = "`malformed`: the body or the open part of the index does not parse. `unknown_version`, `unsupported_algorithm`: of the index. `over_limit`: the index is too large, or the account keeps the backups of 20 other devices. Or the signature header does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`wrong_signer`: the device was signed out while the request ran.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`objects_missing`: the hub keeps no part of the caller with these content ids, in `objects`. The last backup stays.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted the caller's account while the request ran.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is larger than any backup.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn put_backup(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<BackupReceipt>, Failure> {
    no_query(&signed)?;
    let body: BackupBody = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body is not a JSON object with index and parts."))?;
    let part = |id: &String| {
        text::parse_content_id(id)
            .ok_or_else(|| malformed("A content id is 66 lowercase hex digits."))
    };
    let backup = NewBackup {
        index: sealed_index(&body.index)?,
        parts: body.parts.iter().map(part).collect::<Result<_, _>>()?,
    };
    let caller = signed.caller();
    let caller = (caller.account(), caller.key_id());
    let written_at = records::record(&state, caller, backup).await?.as_secs();
    Ok(Json(BackupReceipt { written_at }))
}

/// List the backups of the account.
#[utoipa::path(
    get,
    path = "/backups",
    tag = "media",
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The backups, of signed-out devices too.", body = BackupList),
        (status = 400, description = "`malformed`: the request has a query or a body. Or the signature header does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is larger than any body this module reads.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn list_backups(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<BackupList>, Failure> {
    no_query(&signed)?;
    no_body(signed.body())?;
    let rows = records::list(state.pool(), &signed.caller().account()).await?;
    let view = |(device, written_at, size, recipient): BackupRow| {
        Ok(BackupView {
            device_key_id: text::hex(&device),
            written_at: text::u64_from_db(written_at)?,
            size: text::u64_from_db(size.into())?,
            recipient: text::hex(&recipient),
        })
    };
    let backups = rows.into_iter().map(view).collect::<Result<_, Failure>>()?;
    Ok(Json(BackupList { backups }))
}

/// Read the sealed index of a backup of the account.
///
/// Any device of the account can. Only the recovery phrase opens it.
#[utoipa::path(
    get,
    path = "/backups/{device_key_id}",
    tag = "media",
    params(("device_key_id" = String, Path, description = "The device that wrote it, 64 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The index.", body = BackupIndexView),
        (status = 400, description = "`malformed`: the device key id does not parse, or the request has a query or a body. Or the signature header does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`backup_not_found`: the account keeps no backup of this device.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is larger than any body this module reads.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn get_backup(
    State(state): State<AppState>,
    device_key_id: PathParam,
    signed: SignedRequest,
) -> Result<Json<BackupIndexView>, Failure> {
    no_query(&signed)?;
    no_body(signed.body())?;
    let device = device_key(device_key_id)?;
    let read = records::read(state.pool(), &signed.caller().account(), &device).await?;
    let (written_at, index) = read.ok_or_else(|| {
        Failure::refuse(
            Code::BackupNotFound,
            "The account keeps no backup of this device.",
        )
    })?;
    Ok(Json(BackupIndexView {
        index: text::base64(&index),
        written_at: text::u64_from_db(written_at)?,
        provider_id: state
            .extension::<HostedMedia>()
            .map(|hosted| text::hex(hosted.provider_id().as_bytes())),
    }))
}

/// Seal the backup of a device of the account to another key.
///
/// The app does so when a person replaces the recovery phrase: with both
/// phrases it opens each index and seals it to the new one, signed as it was,
/// also that of a device that is gone. The hub cannot tell whether the index
/// says the same. Its parts and its time stay. A device that signed in less
/// than 14 days ago seals its own backup alone. Idempotent.
#[utoipa::path(
    put,
    path = "/backups/{device_key_id}",
    tag = "media",
    params(("device_key_id" = String, Path, description = "The device that wrote it, 64 lowercase hex digits.")),
    request_body(content = ResealedBackup, description = "The index, and which one it is."),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The hub keeps the index as it is sealed now."),
        (status = 400, description = "`malformed`: the device key id, the body or the open part of the index does not parse. `unknown_version`, `unsupported_algorithm`: of the index. `over_limit`: the index is too large. Or the signature header does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`device_too_new`: the backup is of another device, and this one signed in less than 14 days ago.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`backup_not_found`: the account keeps no backup of this device, or one that the device wrote since.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted the caller's account while the request ran.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is larger than any backup.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn reseal_backup(
    State(state): State<AppState>,
    device_key_id: PathParam,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    no_query(&signed)?;
    let device = device_key(device_key_id)?;
    let body: ResealedBackup = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body is not a JSON object with index and written_at."))?;
    let index = sealed_index(&body.index)?;
    let caller = signed.caller();
    let caller = (caller.account(), caller.key_id());
    let at = UnixTime::from_secs(body.written_at);
    records::reseal(&state, caller, &device, &index, at).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Delete the backup of a device of the account.
///
/// The index is gone at once, and with it the keys of the parts that no other
/// index names. Their bytes go with their last leases, at most 30 days later.
/// A device that signed in less than 14 days ago deletes its own backup alone.
/// Idempotent.
#[utoipa::path(
    delete,
    path = "/backups/{device_key_id}",
    tag = "media",
    params(("device_key_id" = String, Path, description = "The device that wrote it, 64 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The account keeps no backup of this device."),
        (status = 400, description = "`malformed`: the device key id does not parse, or the request has a query or a body. Or the signature header does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`device_too_new`: the backup is of another device, and this one signed in less than 14 days ago.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted the caller's account while the request ran.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is larger than any body this module reads.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn delete_backup(
    State(state): State<AppState>,
    device_key_id: PathParam,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    no_query(&signed)?;
    no_body(signed.body())?;
    let device = device_key(device_key_id)?;
    let caller = signed.caller();
    records::delete(&state, (caller.account(), caller.key_id()), &device).await?;
    Ok(StatusCode::NO_CONTENT)
}
