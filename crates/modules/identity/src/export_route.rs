//! The route that serves the sealed account export.

use std::sync::Arc;
use std::time::Duration;

use axum::Extension;
use axum::body::{Body, Bytes};
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::Response;
use serde::{Deserialize, Serialize};
use sqlx::pool::PoolConnection;
use sqlx::postgres::PgConnectOptions;
use sqlx::{Connection, PgConnection, Postgres};
use tokio::time::Instant;
use tracing::{debug, warn};
use utoipa::ToSchema;
use ws_core::{
    AccountExport, AppState, BundleHeader, ExportChunk, ExportError, ExportSink, Problem,
    SignedRequest,
};
use ws_crypto::EncapsulationKey;
use ws_protocol::identity::{
    EXPORT_KEM_ALGORITHM, ExportHeader, ExportSealer, RequestSignature, request_id,
};
use ws_protocol::{AccountId, UnixTime};

use crate::directory::IdentityDirectory;
use crate::env::Env;
use crate::error::{Code, Failure, Place};
use crate::hooks::hook;
use crate::routes::{Shared, account_id};
use crate::store::{self, ExportLock};
use crate::text;
use crate::verifier::IdentityVerifier;

/// How often the route looks again when a row it locks changed after its
/// snapshot and the account was not deleted.
const LOCK_ATTEMPTS: usize = 3;

/// The media type of a sealed export.
pub(crate) const SEALED_EXPORT: &str = "application/vnd.whitespace.sealed-export";

/// The body of a sealed export in the API description: bytes, not text.
/// Only the device that holds the decapsulation key can read them.
#[derive(ToSchema)]
#[schema(value_type = String, format = Binary)]
pub struct SealedExportBytes(#[allow(dead_code)] Vec<u8>);

/// The body of an export request.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct NewExport {
    /// A fresh ML-KEM-1024 encapsulation key of the requesting device, in
    /// base64url without padding: the tag byte `0x21` and the 1568-byte
    /// FIPS 203 key. The hub encrypts the export to it. Make a new key pair
    /// for every export and delete the decapsulation key once the export is
    /// open.
    pub recipient_key: String,
}

fn malformed(detail: &'static str) -> Failure {
    Failure::refuse(Code::Malformed, Place::Content, detail)
}

/// Export the records of an account, sealed for the requesting device.
///
/// After validating the signed request and obtaining an export slot, the
/// hub streams the records in the export inventory. The hub does not store
/// a completed export file. The request names a fresh ML-KEM-1024
/// encapsulation key. The requesting device retains the corresponding
/// decapsulation key. The request signature covers that key. The answer is
/// a sealed export as section 10.9 of the identity protocol defines it: an
/// export header signed by the hub directory key with the hub key
/// certificates of that key, then the bundle in sealed chunks. Only the
/// device that holds the decapsulation key can read it. The device
/// verifies the header against its hub keyring before it decrypts
/// anything, and accepts the export only if the stream ends exactly after
/// the chunk marked last.
///
/// Inside, the bundle is JSON Lines: a header line, one line per record,
/// sections in module order, and an end line with the number of records.
/// The format is described in the README of the identity crate. It is the
/// snapshot of its successful export transaction.
///
/// Signed by any device key of the account, for this account. The hub
/// allows four export transactions across all processes and one per
/// account. The 15-minute deadline covers export preparation and bundle
/// generation, including waits for room in the output channel. Bytes
/// already queued can reach the device later. If generation stops before
/// the final chunk is queued, the response is incomplete. A deletion of
/// the account waits for a running export. If the export still holds the
/// account lock after five seconds of waiting for that lock, the hub
/// returns 409 `account_busy` and records no deletion.
#[utoipa::path(
    post,
    path = "/accounts/{account}/export",
    tag = "identity",
    params(("account" = String, Path, description = "The account id, 32 lowercase hex digits.")),
    request_body = NewExport,
    security(("whitespace_signature" = [])),
    responses(
        (
            status = 200,
            description = "The sealed export, streamed. It is ciphertext: verify and decrypt \
                           it as section 10.9 of docs/protocol/identity.md says before using \
                           any of it.",
            body = SealedExportBytes,
            content_type = "application/vnd.whitespace.sealed-export",
        ),
        (
            status = 400,
            description = "`malformed`: the account id, the body or the signature header does \
                           not parse. `unsupported_algorithm`: the recipient key is not \
                           ML-KEM-1024. Also `over_limit` and `unknown_version` for the \
                           signature header.",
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
            description = "`export_busy`: the hub runs as many exports as it allows, or the \
                           export could not be prepared before its deadline. A lock timeout \
                           on the account row also gives 429 `export_busy`. Retry later, with \
                           a newly signed request.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "The hub returns 503 `export_unavailable` when it has no currently \
                           usable directory signing key and certificate.",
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
    // The deadline covers the whole export from here on.
    let deadline = Instant::now() + shared.env.export.deadline;
    hook!(shared.env, ExportAccepted);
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
    let request: NewExport = signed.json()?;
    let recipient = text::parse_base64(&request.recipient_key)
        .and_then(|bytes| EncapsulationKey::from_bytes(&bytes).ok())
        .ok_or_else(|| malformed("The recipient key is not an encoded ML-KEM key."))?;
    if recipient.algorithm() != EXPORT_KEM_ALGORITHM {
        return Err(Failure::refuse(
            Code::UnsupportedAlgorithm,
            Place::Content,
            "The recipient key must be ML-KEM-1024.",
        )
        .into());
    }
    let signature = RequestSignature::from_header_values([signed.signed_parts().signature])
        .map_err(|err| Failure::protocol(err, Place::Signature, "request signature"))?;
    let request = request_id(&signature);
    let Some(signer) = state.export_signer() else {
        return Err(unavailable().into());
    };

    // Pool acquisition, the locks and the clock reading count against the
    // deadline. A timeout drops the connection, which closes it. The
    // server's own timers can also end preparation first, and their
    // errors mean the same.
    let prepared =
        tokio::time::timeout_at(deadline, prepare(&state, &account, &shared.env, deadline))
            .await
            .unwrap_or_else(|_| Err(busy()))
            .map_err(|failure| match failure {
                Failure::Database(err) if store::is_export_timeout(&err) => busy(),
                other => other,
            })?;
    let Prepared {
        conn,
        pid,
        exported_at,
    } = prepared;
    // The directory key and its certificate must be usable at the time the
    // header carries, by the hub clock, however long the hub has run.
    // Dropping the connection ends the export transaction.
    if signer.check_usable(exported_at).is_err() {
        drop(conn);
        return Err(unavailable().into());
    }
    let (ciphertext, shared_secret) = ExportSealer::encapsulate(&recipient)
        .map_err(|_| Failure::Internal("the hub could not encapsulate"))?;
    let header = ExportHeader::new(
        verifier.audience(),
        account,
        request,
        &recipient,
        ciphertext,
        exported_at,
    )
    .and_then(|header| signer.sign(&header))
    .map_err(|_| Failure::Internal("the hub could not sign the export header"))?;
    let (sealer, opening) = ExportSealer::start(&header, &shared_secret, &signer.certificates())
        .map_err(|_| Failure::Internal("the export header could not be framed"))?;
    drop(shared_secret);

    let bundle_header = BundleHeader {
        account: text::hex(account.as_bytes()),
        hub: text::hex(verifier.audience().as_bytes()),
        exported_at: exported_at.as_secs(),
    };
    let exports: Vec<Arc<dyn AccountExport>> = state.account_exports().to_vec();
    let limits = shared.env.export;
    let (sink, chunks) = ExportSink::channel(limits.channel_chunks, limits.chunk_len);
    let writer = Writer {
        conn,
        pid,
        connect: state.pool().connect_options(),
        env: shared.env.clone(),
        account,
        header: bundle_header,
        exports,
        sink,
        deadline,
    };
    tokio::spawn(writer.run());

    let body = Body::from_stream(sealed_stream(opening, sealer, chunks));
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, SEALED_EXPORT)
        .header(header::CACHE_CONTROL, "no-store")
        .header(
            header::CONTENT_DISPOSITION,
            "attachment; filename=\"whitespace-account-export.wsxb\"",
        )
        .body(body)
        .map_err(|_| Failure::Internal("the export response could not be built").into())
}

fn unavailable() -> Failure {
    Failure::refuse(
        Code::ExportUnavailable,
        Place::Content,
        "The hub has no currently usable directory signing key and certificate.",
    )
}

fn busy() -> Failure {
    Failure::refuse(
        Code::ExportBusy,
        Place::Content,
        "The hub runs as many exports as it allows, could not lock the account in time, or \
         could not prepare the export before its deadline. Retry later.",
    )
}

/// What [`prepare`] hands to the writer.
struct Prepared {
    /// The connection that holds the export transaction. It never goes
    /// back to the pool.
    conn: PoolConnection<Postgres>,
    /// The backend process of `conn`, for a cancel request.
    pid: i32,
    /// The time of the export, by the hub clock.
    exported_at: UnixTime,
}

/// Takes one connection of the pool, the export's locks on it, and the
/// time of the export. The export uses no other connection of the pool.
async fn prepare(
    state: &AppState,
    account: &AccountId,
    env: &Env,
    deadline: Instant,
) -> Result<Prepared, Failure> {
    let mut conn = state.pool().acquire().await.map_err(Failure::from)?;
    // An export's connection never goes back to the pool: closing it ends
    // the session, its transaction and its locks, whatever state the
    // export stopped in.
    conn.close_on_drop();
    lock(&mut conn, account, env, deadline).await?;
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *conn)
        .await
        .map_err(Failure::from)?;
    let exported_at = store::peek_hub_clock(&mut conn, env).await?;
    hook!(env, ExportLocked);
    Ok(Prepared {
        conn,
        pid,
        exported_at,
    })
}

/// Takes the export's locks on `conn`, which then holds the open export
/// transaction. When the outcome is a refusal or an error, the caller
/// drops the connection, which ends the transaction, and nothing on the
/// connection can replace that outcome. When the account's row is missing
/// or changed, the transaction is rolled back first, and only then does
/// the route look at the account's standing, on a new snapshot of the same
/// connection.
async fn lock(
    conn: &mut PoolConnection<Postgres>,
    account: &AccountId,
    env: &Env,
    deadline: Instant,
) -> Result<(), Failure> {
    for _ in 0..LOCK_ATTEMPTS {
        match store::lock_for_export(conn, account, env, deadline).await? {
            ExportLock::Held => return Ok(()),
            ExportLock::InProgress => {
                return Err(Failure::refuse(
                    Code::ExportInProgress,
                    Place::Content,
                    "An export of this account is running.",
                ));
            }
            ExportLock::Busy => return Err(busy()),
            ExportLock::Missing => {
                store::end_export(conn).await?;
                return Err(match store::deleted_at(conn, account).await? {
                    Some(_) => store::account_deleted(),
                    None => Failure::refuse(
                        Code::UnknownAccount,
                        Place::Content,
                        "No account has this id.",
                    ),
                });
            }
            ExportLock::Conflict => {
                // A deletion that committed after the snapshot, or another
                // change of a locked row. Only a deletion is final.
                store::end_export(conn).await?;
                if store::deleted_at(conn, account).await?.is_some() {
                    return Err(store::account_deleted());
                }
            }
        }
    }
    Err(busy())
}

/// The bytes of the answer: the opening, then one sealed frame per chunk.
/// If the writer stops without the last chunk, the stream ends with an
/// error, so the response is cut short as well as missing its last frame.
fn sealed_stream(
    opening: Vec<u8>,
    sealer: ExportSealer,
    chunks: tokio::sync::mpsc::Receiver<ExportChunk>,
) -> impl futures_util::Stream<Item = Result<Bytes, std::io::Error>> + Send {
    enum Step {
        Opening(Vec<u8>),
        Chunks,
        Done,
    }
    futures_util::stream::unfold(
        (Step::Opening(opening), sealer, chunks),
        |(step, mut sealer, mut chunks)| async move {
            match step {
                Step::Opening(bytes) => {
                    Some((Ok(Bytes::from(bytes)), (Step::Chunks, sealer, chunks)))
                }
                Step::Chunks => match chunks.recv().await {
                    Some(chunk) => match sealer.seal(&chunk.bytes, chunk.last) {
                        Ok(frame) => {
                            let next = if chunk.last { Step::Done } else { Step::Chunks };
                            Some((Ok(Bytes::from(frame)), (next, sealer, chunks)))
                        }
                        Err(_) => Some((
                            Err(std::io::Error::other("a chunk could not be sealed")),
                            (Step::Done, sealer, chunks),
                        )),
                    },
                    None => Some((
                        Err(std::io::Error::other("the export stopped before its end")),
                        (Step::Done, sealer, chunks),
                    )),
                },
                Step::Done => None,
            }
        },
    )
}

/// What a log line may say about an export error.
fn describe(error: &ExportError) -> String {
    match error {
        ExportError::Database(err) => ws_core::loggable_database_error(err),
        ExportError::Internal(what) => (*what).to_owned(),
        ExportError::Closed => "the reader closed the export".to_owned(),
    }
}

/// How long the cancel request of a writer whose reader left may take to
/// connect, and then to run.
const CANCEL_LIMIT: Duration = Duration::from_secs(2);

/// Asks the server to cancel the statement that backend `pid` runs, on a
/// connection of its own opened with `connect`, never one of the pool. The
/// export must not wait for the pool it holds a connection of. Returns
/// whether the server sent the cancel signal.
async fn cancel_statement(connect: &PgConnectOptions, pid: i32) -> bool {
    let mut conn = match tokio::time::timeout(CANCEL_LIMIT, PgConnection::connect_with(connect))
        .await
    {
        Ok(Ok(conn)) => conn,
        Ok(Err(err)) => {
            debug!(error = %ws_core::loggable_database_error(&err), "no connection to cancel an export");
            return false;
        }
        Err(_) => {
            debug!("connecting to cancel an export timed out");
            return false;
        }
    };
    let sent = tokio::time::timeout(
        CANCEL_LIMIT,
        sqlx::query_scalar::<_, bool>("SELECT pg_cancel_backend($1)")
            .bind(pid)
            .fetch_one(&mut conn),
    )
    .await;
    let sent = match sent {
        Ok(Ok(sent)) => sent,
        Ok(Err(err)) => {
            debug!(error = %ws_core::loggable_database_error(&err), "cancelling an export failed");
            false
        }
        Err(_) => {
            debug!("cancelling an export timed out");
            false
        }
    };
    // Closing does not wait for the server: the cancel is sent or not.
    drop(conn);
    sent
}

/// The task that writes the bundle into the channel, on the connection
/// that holds the export transaction.
struct Writer {
    conn: PoolConnection<Postgres>,
    pid: i32,
    /// How to reach the database outside the pool, for a cancel request.
    connect: Arc<PgConnectOptions>,
    /// Only the test hooks read it.
    #[cfg_attr(not(test), allow(dead_code))]
    env: Env,
    account: AccountId,
    header: BundleHeader,
    exports: Vec<Arc<dyn AccountExport>>,
    sink: ExportSink,
    deadline: Instant,
}

/// How a writer ended.
enum Ending {
    Complete,
    Failed(ExportError),
    PastDeadline,
    ReaderGone,
}

impl Writer {
    async fn run(mut self) {
        let closed = self.sink.closed();
        let ending = {
            let write = async {
                hook!(self.env, ExportWriting);
                let standing = IdentityDirectory::new();
                ws_core::write_bundle(
                    &mut self.conn,
                    &standing,
                    &self.exports,
                    &self.account,
                    &self.header,
                    &mut self.sink,
                )
                .await
            };
            tokio::select! {
                written = tokio::time::timeout_at(self.deadline, write) => match written {
                    Ok(Ok(())) => Ending::Complete,
                    Ok(Err(ExportError::Closed)) => Ending::ReaderGone,
                    Ok(Err(err)) => Ending::Failed(err),
                    Err(_) => Ending::PastDeadline,
                },
                () = closed => Ending::ReaderGone,
            }
        };
        let Self {
            mut conn,
            pid,
            connect,
            sink,
            ..
        } = self;
        // The response ends as soon as the channel closes: without the
        // last chunk, unless the bundle was complete.
        drop(sink);
        match ending {
            Ending::Complete => {
                // Read-only: nothing to keep. Ending it releases the locks
                // before the connection closes.
                if store::end_export(&mut conn).await.is_err() {
                    debug!("ending an export transaction failed");
                }
            }
            Ending::Failed(err) => {
                // The statement returned, so nothing runs on the backend.
                warn!(error = %describe(&err), "an export failed");
            }
            Ending::PastDeadline => {
                // The server ends the statement and the transaction at the
                // deadline by itself, see `store::lock_for_export`.
                warn!("an export ran past its deadline");
            }
            Ending::ReaderGone => {
                debug!("the reader closed an export");
                // The writer may have stopped in the middle of a statement,
                // which can be waiting for a lock and would not notice the
                // closed connection. Cancel it from outside the pool. If the
                // cancel fails, closing the connection below still ends the
                // session once the statement returns, at the latest when the
                // server-side timeouts end it at the deadline.
                if !cancel_statement(&connect, pid).await {
                    warn!("an export's statement could not be cancelled");
                }
            }
        }
        // Closing the connection ends the session, its transaction, its
        // slot and its locks.
        drop(conn);
    }
}
