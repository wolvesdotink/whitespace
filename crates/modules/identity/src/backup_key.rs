//! The routes for the key that an account's devices seal their backups to,
//! section 11.2 of `docs/protocol/messaging.md`.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use ws_core::{AppState, Problem, SignedRequest};
use ws_protocol::identity::{EarlierBackups, SignedBackupKey};

use crate::error::{Failure, Place};
use crate::hooks::hook;
use crate::routes::{Shared, envelope, malformed, refused, root_key_of};
use crate::{store, text};

const REFUSED: &str = "The request is not signed, or the signature was refused.";
const DELETED: &str = "`account_deleted`: the hub deleted the caller's account.";

/// The backup key of the caller's account.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BackupKeyView {
    /// The last statement the hub took, a signed envelope in base64url
    /// without padding. Null if the account has none. The device verifies it
    /// with the account's current root key: the hub also returns one that a
    /// replaced root key signed.
    pub statement: Option<String>,
}

/// A backup key, signed by the account's root key.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewBackupKey {
    /// The signed envelope, in base64url without padding.
    pub statement: String,
}

/// A statement as a body carries it.
pub(crate) fn read(statement: &str) -> Result<SignedBackupKey, Failure> {
    SignedBackupKey::from_bytes(&envelope(statement, "backup key")?)
        .map_err(|err| Failure::protocol(err, Place::Content, "backup key"))
}

/// The sealed backup keys of earlier root keys as a body carries them.
pub(crate) fn read_earlier(sealed: &str) -> Result<EarlierBackups, Failure> {
    let what = "earlier backup keys";
    EarlierBackups::from_bytes(&envelope(sealed, what)?)
        .map_err(|err| Failure::protocol(err, Place::Content, what))
}

/// Read the key that your devices seal backups to.
///
/// Only for the account's own devices.
#[utoipa::path(
    get,
    path = "/backup-key",
    tag = "identity",
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The statement, or none.", body = BackupKeyView),
        (status = 401, description = REFUSED, body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(crate) async fn get_backup_key(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<BackupKeyView>, Problem> {
    let mut conn = state.pool().acquire().await.map_err(Failure::from)?;
    let statement = store::backup_key(&mut conn, &signed.caller().account()).await?;
    Ok(Json(BackupKeyView {
        statement: statement.as_deref().map(text::base64),
    }))
}

/// Set the key that your devices seal backups to.
///
/// The body holds a statement that the account's root key signed, so only
/// somebody with the recovery phrase can set it. A repeat of the one the hub
/// has succeeds.
#[utoipa::path(
    put,
    path = "/backup-key",
    tag = "identity",
    request_body = NewBackupKey,
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The hub has the statement."),
        (
            status = 400,
            description = "The body, the statement or the signature header does not parse: \
                           `malformed`, `over_limit`, `unknown_version`, \
                           `unknown_critical_extension`, `unsupported_algorithm`, \
                           `wrong_structure_type`.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (status = 401, description = REFUSED, body = Problem, content_type = "application/problem+json"),
        (
            status = 403,
            description = "`wrong_signer`, `bad_signature`: the statement is not signed by the \
                           account's root key. `wrong_account`: it names another account.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 409,
            description = "`broken_chain`: the hub has another statement of the same root key \
                           with this number or a higher one. The device reads that one.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (status = 410, description = DELETED, body = Problem, content_type = "application/problem+json"),
        (
            status = 422,
            description = "`not_yet_valid`: the statement is dated more than 300 seconds ahead.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
pub(crate) async fn put_backup_key(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    signed: SignedRequest,
) -> Result<StatusCode, Problem> {
    let new: NewBackupKey = signed.json()?;
    let statement = read(&new.statement)?;
    let account = signed.caller().account();
    let root_key = root_key_of(&state, &account).await?;
    // The store compares it with the one the hub has, under its lock.
    let statement = statement
        .verify(&root_key, &account, None, shared.env.now())
        .map_err(|err| Failure::protocol(err, Place::Content, "backup key"))?;
    hook!(shared.env, BackupKeyVerified);
    store::record_backup_key(state.pool(), &account, root_key.as_bytes(), &statement).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Delete the backup keys of your earlier root keys.
///
/// For a device that found no backup of the account sealed to one of them any
/// more. The path names the root key for which they are sealed, so that a
/// device that comes late deletes none that a later change brought. Without
/// any the answer is the same.
#[utoipa::path(
    delete, path = "/earlier-backups/{root_key}", tag = "identity",
    params(("root_key" = String, Path, description = "The key id of the root key they are sealed for, 64 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The hub keeps none for this root key."),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = REFUSED, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`device_too_new`.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = DELETED, body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(crate) async fn drop_earlier_backups(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    Path(root_key): Path<String>,
    signed: SignedRequest,
) -> Result<StatusCode, Response> {
    let drops = async || {
        let root_key = text::parse_key_id(&root_key)
            .ok_or_else(|| malformed("A root key is named by 64 lowercase hex digits."))?;
        let caller = signed.caller();
        store::earlier_backups::delete(state.pool(), &caller, &root_key, &shared.env).await
    };
    drops().await.map_err(refused)?;
    Ok(StatusCode::NO_CONTENT)
}
