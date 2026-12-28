//! The route that serves the sealed account export.

use std::sync::{Arc, Once};

use axum::Extension;
use axum::body::{Body, Bytes};
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use sqlx::pool::PoolConnection;
use sqlx::{PgConnection, Postgres};
use tokio::sync::mpsc::Receiver;
use tokio::time::Instant;
use tracing::{debug, warn};
use utoipa::ToSchema;
use ws_core::{
    ActingRole, AppState, BundleHeader, ExportChunk, ExportError, ExportSink, Problem,
    UnspentSignedRequest, reading_account,
};
use ws_crypto::EncapsulationKey;
use ws_protocol::identity::{
    Audience, EXPORT_KEM_ALGORITHM, ExportHeader, ExportSealer, RequestSignature, request_id,
};
use ws_protocol::{AccountId, UnixTime};

use crate::clock::SystemClock;
use crate::directory::IdentityDirectory;
use crate::env::Env;
use crate::error::{Code, Failure, Place};
use crate::hooks::hook;
use crate::routes::{Shared, own_account};
use crate::store::{self, ExportFor, ExportLock};
use crate::text;
use crate::verifier::IdentityVerifier;

/// How often the route looks again when a row it locks changed after its
/// snapshot and the account was not deleted.
const LOCK_ATTEMPTS: usize = 3;

/// The media type of a sealed export.
pub(crate) const SEALED_EXPORT: &str = "application/vnd.whitespace.sealed-export";

/// The body of a sealed export in the API description: bytes, not text.
/// The requesting device decrypts the sealed records with its
/// decapsulation key.
#[derive(ToSchema)]
#[schema(value_type = String, format = Binary)]
pub struct SealedExportBytes(
    #[expect(dead_code, reason = "never built: the type only describes the body")] Vec<u8>,
);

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
/// certificates of that key, then the bundle in sealed chunks. The hub has
/// access to the plaintext it exports. The requesting device decrypts the
/// sealed records with its decapsulation key. It verifies each supplied
/// certificate individually against its trusted hub root and the header
/// against its hub keyring before it decrypts anything, and accepts the
/// export only if the stream ends exactly after the chunk marked last.
/// Section 10.9 authenticates the signed export header and the encrypted
/// chunk sequence, not the HTTP response metadata.
///
/// Inside, the bundle is JSON Lines: a header line, one line per record,
/// sections in module order, and an end line with the number of records.
/// The format is described in the README of the identity crate. It is the
/// snapshot of its successful export transaction.
///
/// Signed by any device key of the account, for this account. With the query
/// `organisation`, an owner of that organisation gets its export in place of
/// their own, sealed for the organisation's account: the README of each module
/// says what it leaves out about other people. It spends the owner's budget. The hub
/// allows four export transactions across all processes and one per
/// account. An export spends the account's rate limit budget only once it
/// holds its slot, so a 409, 429 `export_busy` or 503 costs nothing of
/// it. The 15-minute deadline covers export preparation and bundle
/// generation, including waits for room in the output channel. Bytes
/// already queued can reach the device later. If generation stops before
/// the final chunk is queued, the response is incomplete. The database
/// server also enforces the deadline, approximately, and, where the server
/// checks the client connection, ends the export's session within about
/// one second after the reader goes away. A shorter lock, statement, idle
/// or transaction timeout that the session inherits from the server, the
/// database or the role stays in force and can end an export earlier. A
/// timeout of the server during preparation answers 429 `export_busy`, or
/// 503 if the hub sees only a closed connection. A deletion of
/// the account waits for a running export. If the export still holds the
/// account lock after five seconds of waiting for that lock, the hub
/// returns 409 `account_busy` and records no deletion.
#[utoipa::path(
    post,
    path = "/accounts/{account}/export",
    tag = "identity",
    params(
        ("account" = String, Path, description = "The account id of the caller, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "The id of the organisation to export, 32 lowercase hex digits."),
    ),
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
            status = 404,
            description = "`organisation_not_found`: the caller owns no organisation with this \
                           id that has an account.",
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
                           export could not be prepared before its deadline or before a \
                           shorter timeout of the database server ended it. A lock timeout \
                           on the account row also gives 429 `export_busy`. Retry later, with \
                           a newly signed request.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "`export_unavailable`: the hub directory key is not active and \
                           certified at the hub clock reading of the export, or the app has no \
                           signer of export headers. `hub_key_unusable`: this process's hub key \
                           configuration is not the active one, so it signs nothing with its \
                           hub keys. Without a code: the database failed or did not answer, or \
                           the hub waited five seconds for a pool connection and got none.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
pub(crate) async fn export(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    Path(account): Path<String>,
    unspent: UnspentSignedRequest,
) -> Result<Response, Problem> {
    let signed = unspent.request();
    // The deadline covers the whole export from here on.
    let deadline = Instant::now() + shared.env.export.deadline;
    hook!(shared.env, ExportAccepted);
    own_account(&account, signed)?;
    // An account without budget is refused before the export takes its
    // own pool connection, a slot or a lock; the extractor has already read
    // the device key and recorded the nonce, as for every signed request.
    // Checking spends nothing; the spend comes once the export holds its
    // slot. Two requests of one account can both pass here. The account
    // lock lets only one of them run, and one that reaches the lock after
    // the other spent the last of the budget is refused once it holds its
    // slot and the locks.
    if let Err(limited) = unspent.check_account() {
        return Ok(limited.into_response());
    }
    // The role holds as of here. An export that began goes on when it ends,
    // as one does when its device is revoked.
    let account = reading_account(&state, signed, ActingRole::Owner).await?;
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
    // deadline. A timeout drops the connection, which closes it.
    let by = ExportFor::Person(Some(signer));
    let preparing = prepare(&state, by, &account, &shared.env, deadline);
    let Prepared {
        mut conn,
        exported_at,
    } = in_time(deadline, preparing).await?;
    // The directory key and its certificates must be usable at the time
    // the header carries, by the hub clock, however long the hub has run.
    // The export transaction holds the configuration row from before the
    // clock reading until the header is signed, so the certificates are the
    // ones the hub retains. Dropping the connection ends the export
    // transaction.
    if signer.check_usable(exported_at).is_err() {
        drop(conn);
        return Err(unavailable().into());
    }
    // The export holds its slot and will run, so only now does it spend
    // the account's rate limit budget: a refusal for a busy hub, an export
    // in progress or an unusable key costs the account nothing.
    if let Err(limited) = unspent.admit_account() {
        drop(conn);
        return Ok(limited.into_response());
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
    // The header is signed: the export lets go of the configuration row,
    // so a start that activates does not wait for the rest of the export.
    // A failure here drops the connection, which ends the transaction.
    in_time(deadline, store::release_export_fence(&mut conn)).await?;

    let prepared = Prepared { conn, exported_at };
    let audience = verifier.audience();
    let chunks = write(state, &shared.env, &audience, account, prepared, deadline);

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

/// Starts the task that writes the bundle of `account`, and returns its
/// chunks.
fn write(
    state: AppState,
    env: &Env,
    audience: &Audience,
    account: AccountId,
    prepared: Prepared,
    deadline: Instant,
) -> Receiver<ExportChunk> {
    let header = BundleHeader {
        account: text::hex(account.as_bytes()),
        hub: text::hex(audience.as_bytes()),
        exported_at: prepared.exported_at.as_secs(),
    };
    let (sink, chunks) = ExportSink::channel(env.export.channel_chunks, env.export.chunk_len);
    let sink = sink.with_cases(state.shared_content_cases());
    let writer = Writer {
        conn: prepared.conn,
        env: env.clone(),
        account,
        header,
        state,
        sink,
        deadline,
    };
    tokio::spawn(writer.run());
    chunks
}

/// The bundle of `account` in the clear, for the operator: by the code of
/// the account's own export, under the same slots, locks and deadline.
/// `state` needs the export sections, the block check and the pool. A
/// channel that closes without a chunk marked last holds an incomplete
/// bundle. With `for_authority` it locks nothing of the account: the person
/// would otherwise read that an export runs which they did not ask for.
///
/// # Errors
///
/// The problems of the export route that do not come from its request.
pub async fn export_unsealed(
    state: AppState,
    audience: &Audience,
    account: AccountId,
    for_authority: bool,
) -> Result<Receiver<ExportChunk>, Problem> {
    let env = Env::new(Arc::new(SystemClock));
    let deadline = Instant::now() + env.export.deadline;
    let by = if for_authority {
        ExportFor::Authority
    } else {
        ExportFor::Person(None)
    };
    let preparing = prepare(&state, by, &account, &env, deadline);
    let mut prepared = in_time(deadline, preparing).await?;
    in_time(deadline, store::release_export_fence(&mut prepared.conn)).await?;
    Ok(write(state, &env, audience, account, prepared, deadline))
}

fn unavailable() -> Failure {
    Failure::refuse(
        Code::ExportUnavailable,
        Place::Content,
        "The hub directory key is not active and certified at the time of this export.",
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

/// `work`, or `export_busy` once `deadline` passed. The server's own timers
/// can end `work` first, and their errors mean the same.
async fn in_time<T>(
    deadline: Instant,
    work: impl Future<Output = Result<T, Failure>>,
) -> Result<T, Failure> {
    let done = tokio::time::timeout_at(deadline, work).await;
    done.unwrap_or_else(|_| Err(busy()))
        .map_err(|failure| match failure {
            Failure::Database(err) if store::is_export_timeout(&err) => busy(),
            other => other,
        })
}

/// The export's connection, taken from the pool for the whole export.
///
/// It never goes back to the pool. Dropping it detaches it from the pool,
/// which gives the pool's permit back at once, and then drops the
/// connection, which closes its socket. Neither step sends anything to the
/// database or waits for it, so every ending of an export, and every
/// failure or timeout of its preparation, returns the permit as soon as
/// the export lets go of the connection, whatever state the database is
/// in. The server ends the session, its transaction, its slot and its
/// locks when it finds the socket closed: at once when the session is
/// idle, within `client_check_interval` during a statement, or at the
/// server-side deadline where the server cannot check.
struct Dedicated(Option<PoolConnection<Postgres>>);

impl Dedicated {
    fn new(conn: PoolConnection<Postgres>) -> Self {
        Self(Some(conn))
    }
}

impl std::ops::Deref for Dedicated {
    type Target = PgConnection;

    fn deref(&self) -> &PgConnection {
        match &self.0 {
            Some(conn) => conn,
            None => unreachable!("the connection is taken only on drop"),
        }
    }
}

impl std::ops::DerefMut for Dedicated {
    fn deref_mut(&mut self) -> &mut PgConnection {
        match &mut self.0 {
            Some(conn) => conn,
            None => unreachable!("the connection is taken only on drop"),
        }
    }
}

impl Drop for Dedicated {
    fn drop(&mut self) {
        if let Some(conn) = self.0.take() {
            drop(conn.detach());
        }
    }
}

/// What [`prepare`] hands to the writer.
struct Prepared {
    /// The connection that holds the export transaction.
    conn: Dedicated,
    /// The time of the export, by the hub clock.
    exported_at: UnixTime,
}

/// Takes one connection of the pool, the export's locks on it, and the
/// time of the export. The export uses no other connection of the pool.
async fn prepare(
    state: &AppState,
    by: ExportFor<'_>,
    account: &AccountId,
    env: &Env,
    deadline: Instant,
) -> Result<Prepared, Failure> {
    let mut conn = Dedicated::new(state.pool().acquire().await.map_err(Failure::from)?);
    // Before the transaction, so a server that refuses the setting fails
    // only that statement. The export then relies on the server-side
    // deadline alone.
    if let Some(interval) = env.export.client_check_interval
        && let Err(err) = store::watch_client(&mut conn, interval).await
    {
        // Once per process at a level an operator reads, and only when
        // the server answered with an error: from here on a reader that
        // leaves during a statement frees the export only when the
        // statement returns or the server-side deadline passes. A lost
        // connection or another transient error stays at `debug`.
        static REFUSED: Once = Once::new();
        if matches!(err, sqlx::Error::Database(_)) {
            REFUSED.call_once(|| {
                warn!(
                    error = %ws_core::loggable_database_error(&err),
                    "the server does not check an export's client connection"
                );
            });
        }
        debug!(
            error = %ws_core::loggable_database_error(&err),
            "an export runs without the client connection check"
        );
    }
    lock(&mut conn, by, account, env, deadline).await?;
    let exported_at = store::peek_hub_clock(&mut conn, env).await?;
    hook!(env, ExportLocked);
    Ok(Prepared { conn, exported_at })
}

/// Takes the export's locks on `conn`, which then holds the open export
/// transaction. When the outcome is a refusal or an error, the caller
/// drops the connection, which ends the transaction, and nothing on the
/// connection can replace that outcome. When the account's row is missing
/// or changed, the transaction is rolled back first, and only then does
/// the route look at the account's standing, on a new snapshot of the same
/// connection.
async fn lock(
    conn: &mut PgConnection,
    by: ExportFor<'_>,
    account: &AccountId,
    env: &Env,
    deadline: Instant,
) -> Result<(), Failure> {
    for _ in 0..LOCK_ATTEMPTS {
        match store::lock_for_export(conn, by, account, env, deadline).await? {
            ExportLock::Held => return Ok(()),
            ExportLock::Unusable(why) => return Err(Failure::HubKeyUnusable(why)),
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
    chunks: Receiver<ExportChunk>,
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

/// The task that writes the bundle into the channel, on the connection
/// that holds the export transaction.
struct Writer {
    conn: Dedicated,
    #[cfg_attr(not(test), expect(dead_code, reason = "only the test hooks read it"))]
    env: Env,
    account: AccountId,
    header: BundleHeader,
    state: AppState,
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
                    self.state.block_check(),
                    self.state.account_exports(),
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
        hook!(self.env, ExportEnded);
        let Self { conn, sink, .. } = self;
        // The response ends as soon as the channel closes: without the
        // last chunk, unless the bundle was complete.
        drop(sink);
        // Nothing below waits for the database. Dropping the connection
        // gives the pool's permit back and closes the socket at once, see
        // `Dedicated`.
        drop(conn);
        match ending {
            Ending::Complete => debug!("an export completed"),
            Ending::Failed(err) => warn!(error = %describe(&err), "an export failed"),
            Ending::PastDeadline => warn!("an export ran past its deadline"),
            Ending::ReaderGone => debug!("the reader closed an export"),
        }
    }
}
