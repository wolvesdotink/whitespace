//! The route that serves the account export.

use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::Extension;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::Response;
use tracing::{debug, warn};
use ws_core::{
    AccountExport, AppState, ExportError, ExportHeader, ExportSink, Problem, SignedRequest,
};

use crate::directory::IdentityDirectory;
use crate::error::{Code, Failure, Place};
use crate::hooks::hook;
use crate::routes::{Shared, account_id, missing_account};
use crate::store::{self, ExportLock};
use crate::text;
use crate::verifier::IdentityVerifier;

/// How many exports the hub runs at once. Another one gets `export_busy`.
pub(crate) const MAX_EXPORTS: usize = 4;

/// How long one export may run. The bundle of an export that runs longer
/// ends without its end line, and the holder asks again.
pub(crate) const EXPORT_DEADLINE: Duration = Duration::from_secs(15 * 60);

/// How many lines wait for the reader at most. A slow reader holds the
/// export back instead of filling memory.
const CHANNEL_LINES: usize = 64;

/// The media type of the bundle.
pub(crate) const NDJSON: &str = "application/x-ndjson";

/// Export everything the hub holds about an account.
///
/// Returns one bundle in JSON Lines: a header line, one line per record,
/// sections in module order, and an end line with the number of records.
/// A bundle without its end line is incomplete; ask again. The format is
/// described in the README of the identity crate.
///
/// The bundle is one snapshot of the hub's records, as of the moment the
/// export started. Changes after that moment are not in it. A deletion of
/// the account waits while an export runs, and gives `account_busy` if the
/// export takes longer than its lock timeout.
///
/// Signed by any device key of the account, for this account. One export
/// per account runs at a time, and the hub runs a few at once.
#[utoipa::path(
    get,
    path = "/accounts/{account}/export",
    tag = "identity",
    params(("account" = String, Path, description = "The account id, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (
            status = 200,
            description = "The bundle, streamed as JSON Lines.",
            body = String,
            content_type = "application/x-ndjson",
        ),
        (
            status = 400,
            description = "`malformed`: the account id or the signature header does not parse. \
                           Also `over_limit`, `unknown_version` and `unsupported_algorithm` for \
                           the signature header.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request signature was refused: `missing_signature`, \
                           `wrong_signer`, `wrong_account`, `bad_signature`, `not_yet_valid`, \
                           `expired` or `replayed`.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 403,
            description = "`wrong_account`: the request is signed for another account. An \
                           account exports only itself.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 409,
            description = "`export_in_progress`: an export of this account is running.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 410,
            description = "`account_deleted`: the hub deleted the account.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 429,
            description = "`export_busy`: the hub runs as many exports as it allows. Retry \
                           later.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
pub(crate) async fn export(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    Path(account): Path<String>,
    signed: SignedRequest,
) -> Result<Response, Problem> {
    let account = account_id(&account)?;
    if signed.caller().account() != account {
        return Err(Failure::refuse(
            Code::WrongAccount,
            Place::Content,
            "An account exports only itself.",
        )
        .into());
    }
    let verifier = IdentityVerifier::of(&state)?;
    let permit = Arc::clone(&shared.exports)
        .try_acquire_owned()
        .map_err(|_| {
            Failure::refuse(
                Code::ExportBusy,
                Place::Content,
                "The hub runs as many exports as it allows. Retry later.",
            )
        })?;
    let mut tx = state.pool().begin().await.map_err(Failure::from)?;
    match store::lock_for_export(&mut tx, &account).await? {
        ExportLock::Held => {}
        ExportLock::Gone => return Err(missing_account(&state, &account).await.into()),
        ExportLock::InProgress => {
            return Err(Failure::refuse(
                Code::ExportInProgress,
                Place::Content,
                "An export of this account is running.",
            )
            .into());
        }
    }
    let exported_at = store::peek_hub_clock(&mut tx, &shared.env).await?;
    hook!(shared.env, ExportLocked);
    let header = ExportHeader {
        account: text::hex(account.as_bytes()),
        hub: text::hex(verifier.audience().as_bytes()),
        exported_at: exported_at.as_secs(),
    };
    let exports: Vec<Arc<dyn AccountExport>> = state.account_exports().to_vec();
    let (mut sink, lines) = ExportSink::channel(CHANNEL_LINES);
    tokio::spawn(async move {
        let _permit = permit;
        let standing = IdentityDirectory::new();
        let run = ws_core::write_bundle(&mut tx, &standing, &exports, &account, &header, &mut sink);
        match tokio::time::timeout(EXPORT_DEADLINE, run).await {
            Ok(Ok(())) => {}
            Ok(Err(ExportError::Closed)) => debug!("the reader closed an export"),
            Ok(Err(err)) => warn!(error = %err, "an export failed"),
            Err(_) => warn!("an export ran past its deadline"),
        }
        // Read-only: nothing to keep. Ending it releases the locks.
        if let Err(err) = tx.rollback().await {
            debug!(error = %err, "ending an export transaction failed");
        }
    });
    let body = Body::from_stream(futures_util::stream::unfold(
        lines,
        |mut lines| async move {
            lines
                .recv()
                .await
                .map(|line| (Ok::<_, Infallible>(line), lines))
        },
    ));
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, NDJSON)
        .header(header::CACHE_CONTROL, "no-store")
        .header(
            header::CONTENT_DISPOSITION,
            "attachment; filename=\"whitespace-account-export.jsonl\"",
        )
        .body(body)
        .map_err(|_| Failure::Internal("the export response could not be built").into())
}
