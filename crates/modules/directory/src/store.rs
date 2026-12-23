//! The module's records: the signed answers it serves, the configuration
//! that serves them, and the hub key certificates it accepted. Every query
//! of the schema `directory` lives here. The identity module's records are
//! read only through [`KeyRecords`] and the hub clock only through
//! [`KeyDirectory`], on the same connection.
//!
//! # What a stored answer is
//!
//! A row of `key_standings`, `root_key_statements` or `provider_entries`
//! is the latest answer the hub signed for its subject, with the facts it
//! states. The hub serves a stored answer only if, in the serving
//! transaction:
//!
//! 1. the facts it states equal the identity module's records, read in
//!    that transaction, or the provider settings of the process, or the
//!    media module's record of a connected node, read in that transaction;
//! 2. the directory key the process signs with signed it;
//! 3. it is younger than [`REFRESH_AGE_SECS`](crate::fresh::REFRESH_AGE_SECS)
//!    at the final hub clock reading of the transaction, the one it
//!    stores before it commits;
//! 4. the hub may sign with that directory key at every reading the
//!    transaction took ([`HubKeys::check_signing`]).
//!
//! Otherwise it signs a new answer. A failed check 4 refuses the request
//! instead. On demand, the hub refreshes answers whose stated facts
//! changed or whose age reached 21,600 seconds. A lookup can commit usable
//! answers in chunks and return 503 `busy` if it reaches its work limit.
//! Committed answers remain available to subsequent requests while they
//! are fresh. A lookup compares the cached facts with the current identity
//! records or provider settings. Key standing lookups hold the device
//! key's shared lock.
//!
//! # The hub clock
//!
//! Every transaction here that reads the hub clock stores its final
//! reading with [`KeyDirectory::hub_clock_at_least`] before it commits,
//! also one that refuses because the directory key's window closed, and
//! keeps the largest reading it took: a later peek never lowers it. So a
//! decision taken at a reading, that an answer is too old or that the
//! window closed, is never undone by a system clock that steps back: the
//! stored clock is at least that reading from then on. Answers carry a
//! reading taken before the final one, and are checked again at the final
//! one, after they were signed, so a signing that takes long never serves
//! an answer that is too old or signed after the window closed.
//!
//! # Isolation
//!
//! Every transaction runs at `READ COMMITTED`, set explicitly by
//! [`begin`]. After a statement waited for a lock, the next statement must
//! see what the lock holder committed: a revocation, an enrollment, or an
//! answer another request signed.
//!
//! # Configuration
//!
//! The row of `configuration` holds the fingerprint of the hub key
//! configuration that may serve and sign. The fingerprint covers the hub
//! root key, every working key with its role, the directory key, the
//! provider settings and the set of hub key certificates the process
//! loaded (see `SignedDirectory::start`). A process attempts activation at
//! startup. [`begin_activation`] takes the row `FOR UPDATE`, so startup
//! waits for transactions holding the row shared and for other starts
//! holding it exclusively. Startup reads the committed certificates with
//! [`stored_certificates`], verifies the combined set with the configured
//! files, and stores new certificates with [`store_certificates`] if the
//! set verifies. It then rejects superseded working keys with
//! [`is_superseded`] and checks the configured working keys. On successful
//! activation, [`write_activation`] ensures the row holds the process's
//! fingerprint, records the last working key for each configured role, and
//! marks replaced working keys as superseded. Omitting a role deactivates it and
//! preserves the identity of its last working key. Activating a different
//! key for that role supersedes the previous key.
//!
//! When a verification or working-key refusal commits, the stored hub
//! clock is at least as late as the reading that decided the refusal. A
//! working-key refusal that commits new certificates also marks a
//! previously activated configuration unusable in the same transaction
//! ([`mark_unusable`]). Before the first successful activation, a
//! committed refusal leaves the configuration row at its never-activated
//! value, creating the row if needed. A refusal that commits no new
//! certificate preserves the existing fingerprint and last working keys.
//! After successful activation, the configuration row holds the process's
//! fingerprint, which covers the certificate set. So whenever a process
//! passes the configuration check, the certificate set it loaded at start
//! equals the set the database retains, and every operation under the
//! configuration row can rely on the process's loaded keyring as the
//! retained set.
//!
//! Every directory transaction takes the row `FOR SHARE` first, through
//! [`begin`] or [`check_fingerprint`], and refuses with `hub_key_unusable`
//! unless it names this process's fingerprint. That covers every directory
//! route, the hub key certificate list and the check for an unknown
//! provider included, and the answers the posts module asks for. The posts
//! module takes the same row shared in every publication transaction,
//! through `HubDirectory::check_configuration`. Processes with the same
//! working keys, provider settings and loaded certificate set have the
//! same fingerprint and can serve together. A successful activation with
//! any other working key, provider setting or certificate set, a renewal
//! included, changes the active fingerprint. Each fenced operation checks
//! the active fingerprint while holding the configuration row shared. A
//! matching process can serve, and a mismatch at that check returns 503
//! `hub_key_unusable`. A response based on a transaction that completed
//! before cutover can arrive after cutover. A later start that configures
//! a superseded key for that role refuses. When the refusal commits, the
//! stored hub clock is at least as late as the reading that decided it.
//! The retained certificates can still make the active configuration
//! unusable.
//! Provider settings follow the last successful start.
//!
//! # Locking
//!
//! A route request first takes an admission permit of the process
//! (`ROUTE_LOOKUPS` of them), before it reads anything. At most
//! [`ROUTE_WAITING`] requests wait for one, each at most [`ROUTE_WAIT`],
//! and every other one answers 503 `busy`. Lookups for post reads take no
//! admission permit.
//!
//! A key standing lookup for a set of device keys takes, in this order:
//!
//! 0. a signing permit of its class ([`Context::permits`]: route requests
//!    and post reads have separate permits), only when it must sign, and
//!    before any lock of the database: a lookup that finds an answer to
//!    sign without a permit rolls back, waits for a permit and starts
//!    again. It gives the permit back when a signing transaction commits,
//!    and queues for it again before the next one;
//! 1. the row of `configuration`, `FOR SHARE`;
//! 2. the shared lock on each key's row in the identity module, through
//!    [`KeyRecords::lock_recorded_device`], in ascending order of key id,
//!    each held until the commit. The recording of a revocation takes the
//!    same row exclusively before it reads the hub clock for R, and a root
//!    key change takes the row of every device key of the account that way,
//!    in ascending order of key id. A key that a change left out has no
//!    record here, whatever is stored for it;
//! 3. no lock: it reads the stored answers, keyed by key id, and peeks at
//!    the hub clock with [`KeyDirectory::peek_hub_clock`], which takes no
//!    lock and waits for none;
//! 4. only if an answer must be signed again: the signing locks of at most
//!    [`SIGN_CHUNK`] such keys, transaction-scoped advisory locks of class
//!    [`STANDING_LOCK_CLASS`], in ascending order of the lock's key. Then
//!    it reads the stored answers and peeks at the clock again, since
//!    another lookup may have signed while it waited, and signs what is
//!    still stale, holding no clock lock, after it read the root key and
//!    the root key changes of each account it signs for, without a lock,
//!    and checked the records as a verifier would ([`root_key_chains`],
//!    [`sign_standing`]);
//! 5. the hub clock row, through [`KeyDirectory::hub_clock_at_least`],
//!    which locks the row until the commit when it moves the stored clock
//!    forward;
//! 6. the rows of `key_standings` it writes, which only a holder of the
//!    key's signing lock writes.
//!
//! Then it checks every answer of the lookup at the stored reading. If one
//! is stale and its signing lock is not held, it commits what it signed
//! and starts again, so it never takes a signing lock out of order and
//! every committed transaction is progress that a cancelled request keeps.
//! A lookup of the keys of an account reads the account's key ids before
//! step 2 and again after it, and starts again if they changed: then the
//! keys it locked, the revocations it read and the account's key ids are
//! the state at one moment, the second reading.
//!
//! A root key statement takes a permit if it must sign, the configuration
//! row, the account's row in the identity module shared, through
//! [`KeyRecords::lock_root_key`], the signing lock of its account (class
//! [`ROOT_LOCK_CLASS`]), the clock row and its row, in that order. A
//! provider entry takes the same but the account row, with the signing
//! lock of its provider (class [`PROVIDER_LOCK_CLASS`]). Each gives its
//! permit back after a signing transaction commits. A root key change
//! replaces the root key and an account deletion removes it. The account
//! row lock makes both wait until a statement about the account is stored,
//! so the deletion's handler removes it ([`erase`]). The provider settings
//! are the process's own. The record of a connected node is read without a
//! lock, and again once the signing lock is held: a change that commits
//! after that read shows in the next lookup.
//!
//! The activation at start takes the configuration row exclusively, then
//! the rows of `hub_key_certificates` it inserts, then the clock row
//! through [`KeyDirectory::hub_clock_at_least`], then rows of
//! `working_keys` and `superseded_keys`, and nothing else. Only startup
//! writes these tables. A provider lookup that signed deletes the entries
//! that are too old to serve and skips the ones another lookup holds.
//!
//! The other transactions that take these locks:
//!
//! - The identity module takes reservation rows, then account rows, then
//!   device key rows, shared or exclusive, then the clock row, and nothing
//!   after the clock row that another transaction holds while it waits
//!   for a lock. An account deletion takes the account row and the device
//!   key rows exclusively.
//! - A publication of the posts module takes a post id lock, the
//!   configuration row shared, a device key row shared, the publication
//!   counter, the clock row, then its media key row and the outbox. A
//!   deletion of a post takes a post id lock and then the account row
//!   shared.
//! - An account export of the identity module takes an export slot, the
//!   account row shared and its `account_ids` row, and then the
//!   configuration row shared, through the export signer's configuration
//!   check, inside a savepoint it rolls back to once the export header is
//!   signed. It takes the configuration row after the account rows, but
//!   only a start takes that row exclusively, and a start takes no account
//!   row, so this closes no cycle.
//! - None of these takes a permit, a signing lock of this module or a row
//!   of its tables, and the identity module takes the configuration row
//!   only for an export.
//! - The erasure handler of this module ([`erase`]) deletes rows of
//!   `key_standings` and `root_key_statements` in a transaction that takes
//!   no other lock.
//!
//! So there is one order: admission and signing permits, then reservation
//! rows and post id locks, the configuration row, account rows, device
//! key rows, the publication counter and this module's signing locks (no
//! transaction takes both),
//! the clock row, then the rows each module writes last. Each transaction
//! but the export takes its locks in that order and holds them until it
//! commits, so it waits only for a lock later in the order than every lock
//! it holds, and no chain of waits closes into a cycle. The export waits
//! after its account rows only for a start, which waits for no account
//! row, so it adds no cycle either. A permit is taken only while no
//! database lock is held, so a permit holder never waits for a lookup
//! that waits for a permit. Shared locks on one device key do not
//! conflict with each other, so lookups never wait for each other at
//! step 2.
//!
//! The signing locks are keyed by four bytes of the key id, account or
//! provider id, so two subjects can share a lock. A lookup sorts and
//! dedupes the lock keys, not the subjects, so sharing makes lookups wait
//! for each other, never in a cycle.
//!
//! # The work of a lookup
//!
//! A lookup can make at most 256 signatures
//! ([`MAX_SIGNED_PER_REQUEST`]), including at most 32 per transaction
//! ([`SIGN_CHUNK`]). Once it spends the budget, it returns 503 `busy` if it
//! finds an answer that still needs signing. Every signature counts, also
//! one that a later check discards. A lookup of any kind starts at most 16
//! transactions before it answers `busy`, so one can answer `busy` without storing anything when
//! the account's keys or the answers keep changing under it. A process
//! runs at most [`ROUTE_SIGNING_PERMITS`] signing transactions of route
//! requests and [`POST_SIGNING_PERMITS`] of post reads at once. The
//! protocol sets no limit on the device keys of an account, so an account
//! with many keys can take several requests to answer in full the first
//! time, and one afterwards while its answers are fresh.
//!
//! # No stale "active" answer
//!
//! An answer without a revocation is signed and stored by a transaction
//! that holds the shared lock on the key from step 2 until it commits, and
//! that read the key's revocation, in a statement after the lock was
//! granted, as absent. Its answered at A is a reading of the hub clock
//! taken after that, and the transaction stores a reading at least A
//! before it commits. A revocation of the key is one of two things:
//!
//! - Committed before the lookup's shared lock was granted. Then the
//!   lookup reads it, and its answer carries it with R.
//! - Waiting for the lookup to commit. Then it reads the hub clock after
//!   the lookup committed its reading, so R is at or after A: the answer
//!   was true when the hub signed it.
//!
//! A lookup that serves a stored answer holds the same lock and reads the
//! revocation the same way. It serves an answer without a revocation only
//! if it read none. A lookup whose shared lock is granted after a
//! revocation commits sees that revocation. A lookup that held the lock
//! first can finish sending its earlier answer after the revocation
//! commits. What a cache outside the hub keeps is
//! bounded by the `max-age` of [`crate::fresh`], as section 13 allows.
//! This holds with any number of processes on one database, and across
//! restarts: nothing but the database is shared or kept.
//!
//! R can equal A: a revocation recorded in the same second as an answer
//! that does not carry it. The answer states the hub's records at A,
//! which held no revocation then.
//!
//! # Serving the same answer to everyone
//!
//! Two lookups that both find an answer stale take its signing lock one
//! after the other. The second reads the answer the first stored and
//! serves it, unless it became stale in between. So at any time one
//! answer per subject is stored, and every lookup that reuses it serves
//! the same bytes.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use tokio::sync::{Semaphore, SemaphorePermit};
use ws_core::{ConnectedNodes, KeyDirectory, KeyRecords, RecordedDevice};
use ws_crypto::{ContentHash, VerifyingKey};
use ws_protocol::directory::{
    HubKeyRole, KeyStanding, ProviderEntry, Revocation, RootKeyChain, RootKeyPins, RootKeyStatement,
};
use ws_protocol::identity::{Audience, SignedDeviceCertificate};
use ws_protocol::{AccountId, KeyId, ProviderId, UnixTime};

use crate::env::Env;
use crate::error::Failure;
use crate::fresh;
use crate::hooks::hook;
use crate::keys::HubKeys;
use crate::settings::{DirectoryKey, ProviderSetting};
use crate::text;

/// The advisory lock class of the signing lock of a device key.
pub(crate) const STANDING_LOCK_CLASS: i32 = 0x6469_7201;
/// The advisory lock class of the signing lock of an account's root key.
pub(crate) const ROOT_LOCK_CLASS: i32 = 0x6469_7202;
/// The advisory lock class of the signing lock of a provider.
pub(crate) const PROVIDER_LOCK_CLASS: i32 = 0x6469_7203;

/// The most key standing answers one transaction signs.
pub const SIGN_CHUNK: usize = 32;
/// The most signatures one key standing lookup makes before it answers
/// 503 `busy`.
pub const MAX_SIGNED_PER_REQUEST: usize = 256;
/// The most directory route requests of one process that run at once. More
/// wait for their turn, see [`ROUTE_WAITING`].
pub const ROUTE_LOOKUPS: usize = 4;
/// The most directory route requests of one process that wait for their
/// turn. One more gets 503 `busy` at once. A waiting request holds its
/// connection and nothing of the database. 64 take three readers who each
/// ask for the 20 authors of a page at the same moment.
pub const ROUTE_WAITING: usize = 64;
/// How long a directory route request waits for its turn before it gets
/// 503 `busy`: four lookups at a time reach the end of a full queue within it if
/// one takes at most 125 ms.
pub const ROUTE_WAIT: Duration = Duration::from_secs(2);
/// The most signing transactions of directory route requests that run at
/// once in one process.
pub const ROUTE_SIGNING_PERMITS: usize = 2;
/// The most signing transactions of lookups for post reads that run at
/// once in one process. Route requests never use these.
pub const POST_SIGNING_PERMITS: usize = 2;
/// The most transactions one lookup starts before it answers 503 `busy`.
const MAX_ATTEMPTS: usize = 16;

/// The fingerprint the configuration row holds before any process
/// activated one. No configuration has it: it is not a BLAKE3 output
/// anyone can find.
const NEVER_ACTIVATED: [u8; 32] = [0; 32];

/// The fingerprint a working-key refusal sets when it commits new
/// certificates after a successful activation. Every process fails its
/// next configuration check until a start activates again.
const CERTIFICATES_CHANGED: [u8; 32] = [0xff; 32];

/// The work limits of a directory. Tests use smaller ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Limits {
    pub(crate) sign_chunk: usize,
    pub(crate) max_signed: usize,
    pub(crate) route_lookups: usize,
    pub(crate) route_waiting: usize,
    pub(crate) route_wait: Duration,
    pub(crate) route_signing: usize,
    pub(crate) post_signing: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            sign_chunk: SIGN_CHUNK,
            max_signed: MAX_SIGNED_PER_REQUEST,
            route_lookups: ROUTE_LOOKUPS,
            route_waiting: ROUTE_WAITING,
            route_wait: ROUTE_WAIT,
            route_signing: ROUTE_SIGNING_PERMITS,
            post_signing: POST_SIGNING_PERMITS,
        }
    }
}

/// What a lookup needs besides its subject.
pub(crate) struct Context<'a> {
    pub(crate) pool: &'a PgPool,
    pub(crate) records: &'a dyn KeyRecords,
    /// The storage nodes people connected, if the app has their records.
    pub(crate) nodes: Option<&'a dyn ConnectedNodes>,
    pub(crate) clock: &'a dyn KeyDirectory,
    pub(crate) keys: &'a HubKeys,
    pub(crate) signer: &'a DirectoryKey,
    pub(crate) fingerprint: &'a [u8; 32],
    /// The signing permits of the lookup's class: route requests or post
    /// reads.
    pub(crate) permits: &'a Semaphore,
    pub(crate) limits: Limits,
    pub(crate) env: &'a Env,
}

impl Context<'_> {
    /// Refuses with `hub_key_unusable` unless the hub may sign with its
    /// directory key at `at`.
    fn check_signing(&self, at: UnixTime) -> Result<(), Failure> {
        self.keys
            .check_signing(HubKeyRole::Directory, &self.signer.key_id(), at)
            .map_err(|err| Failure::HubKeyUnusable(err.to_string()))
    }

    /// How long a cache may keep `answers` served at `now`, see
    /// [`fresh::cache_seconds`].
    fn cache_seconds<'b>(
        &self,
        answers: impl IntoIterator<Item = &'b Answer>,
        now: UnixTime,
    ) -> u64 {
        let until = self
            .keys
            .window(&self.signer.key_id())
            .map_or(now, |window| window.until);
        answers
            .into_iter()
            .map(|answer| fresh::cache_seconds(answer.answered_at, now, until))
            .min()
            .unwrap_or(0)
    }

    /// A signing permit, taken while the caller holds no database lock.
    async fn permit(&self) -> Result<SemaphorePermit<'_>, Failure> {
        self.permits
            .acquire()
            .await
            .map_err(|_| Failure::Internal("the signing permits are closed"))
    }
}

/// A signed answer the hub serves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Answer {
    pub(crate) envelope: Vec<u8>,
    pub(crate) answered_at: UnixTime,
}

/// Answers, the stored hub clock reading they are served at, and how long
/// a cache may keep them, in seconds: 0 for none.
#[derive(Debug, Clone)]
pub(crate) struct Served<T> {
    pub(crate) answers: T,
    pub(crate) now: UnixTime,
    pub(crate) cache_seconds: u64,
}

/// A key standing answer and what it states about the key.
#[derive(Debug, Clone)]
pub(crate) struct Standing {
    pub(crate) key_id: KeyId,
    pub(crate) account: AccountId,
    pub(crate) revoked_at: Option<UnixTime>,
    pub(crate) answer: Answer,
}

/// Takes the configuration row shared on `conn` and refuses with
/// `hub_key_unusable` unless it names `fingerprint`. See the module docs.
pub(crate) async fn check_fingerprint(
    conn: &mut PgConnection,
    fingerprint: &[u8; 32],
) -> Result<(), Failure> {
    let current: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT fingerprint FROM directory.configuration WHERE singleton FOR SHARE",
    )
    .fetch_optional(&mut *conn)
    .await?;
    match current {
        Some(active) if active == fingerprint[..] => Ok(()),
        Some(active) if active == CERTIFICATES_CHANGED[..] => Err(Failure::HubKeyUnusable(
            "a start stored hub key certificates this process has not loaded, and no process \
             serves or signs until a start activates"
                .to_owned(),
        )),
        Some(active) if active != NEVER_ACTIVATED[..] => Err(Failure::HubKeyUnusable(
            "another process activated a different hub key configuration (working keys, \
             certificates, root key or providers), and this process serves and signs nothing \
             more. Stop it"
                .to_owned(),
        )),
        _ => Err(Failure::HubKeyUnusable(
            "the hub key configuration was never activated".to_owned(),
        )),
    }
}

/// Begins a transaction at `READ COMMITTED`, see the module docs, and
/// takes the configuration row: it refuses unless the row names the
/// configuration of this process.
async fn begin(cx: &Context<'_>) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = cx.pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    check_fingerprint(&mut tx, cx.fingerprint).await?;
    Ok(tx)
}

/// Checks in a transaction of its own that this process's configuration
/// is the active one, for an answer that reads nothing else from the
/// database.
pub(crate) async fn check_active(cx: &Context<'_>) -> Result<(), Failure> {
    let tx = begin(cx).await?;
    tx.commit().await?;
    Ok(())
}

/// Stores `now`, the latest reading a transaction took, commits, and
/// returns the refusal: the hub may not sign at `now`. So a closed window
/// stays closed after the system clock steps back.
async fn refuse_at(
    mut tx: Transaction<'static, Postgres>,
    cx: &Context<'_>,
    now: UnixTime,
) -> Failure {
    let stored = match cx.clock.hub_clock_at_least(&mut tx, now).await {
        Ok(stored) => stored,
        Err(err) => return err.into(),
    };
    if let Err(err) = tx.commit().await {
        return err.into();
    }
    match cx.check_signing(stored) {
        Err(failure) => failure,
        Ok(()) => Failure::Internal("a refusal at a time the hub may sign"),
    }
}

/// The second key of a signing lock: four bytes of the subject.
fn lock_key(bytes: &[u8]) -> i32 {
    i32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

/// Takes the signing locks of class `class` with the keys `keys`, in
/// ascending order, each once.
async fn lock_signing(
    conn: &mut PgConnection,
    class: i32,
    mut keys: Vec<i32>,
) -> Result<(), Failure> {
    keys.sort_unstable();
    keys.dedup();
    for key in keys {
        sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
            .bind(class)
            .bind(key)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

fn hash(bytes: &[u8]) -> [u8; 32] {
    *ContentHash::of(bytes).as_bytes()
}

// Key standings.

/// What a key standing answer for one key must state, from the identity
/// module's records.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Expected {
    account: AccountId,
    certified_at: UnixTime,
    certificate_hash: [u8; 32],
    revocation: Option<(UnixTime, [u8; 32])>,
}

impl Expected {
    fn of(device: &RecordedDevice) -> Self {
        Self {
            account: device.account,
            certified_at: device.certified_at,
            certificate_hash: hash(&device.certificate),
            revocation: device
                .revocation
                .as_ref()
                .map(|r| (r.revoked_at, hash(&r.envelope))),
        }
    }
}

/// A stored key standing answer and what it states.
#[derive(Debug, Clone)]
struct StoredStanding {
    states: Expected,
    signer: KeyId,
    answer: Answer,
}

/// Whether the hub may serve `stored` for a key whose records say
/// `expected`, signed by `signer`, at `now`. See the module docs.
fn standing_reusable(
    stored: Option<&StoredStanding>,
    expected: &Expected,
    signer: &KeyId,
    now: UnixTime,
) -> bool {
    stored.is_some_and(|stored| {
        stored.signer == *signer
            && stored.states == *expected
            && fresh::reusable(stored.answer.answered_at, now)
    })
}

type StandingRow = (
    Vec<u8>,
    Vec<u8>,
    Vec<u8>,
    i64,
    i64,
    Vec<u8>,
    Option<i64>,
    Option<Vec<u8>>,
    Vec<u8>,
);

/// The stored answers of `ids`, keyed by key id.
async fn stored_standings(
    conn: &mut PgConnection,
    ids: &[KeyId],
) -> Result<BTreeMap<KeyId, StoredStanding>, Failure> {
    let keys: Vec<Vec<u8>> = ids.iter().map(|id| id.as_bytes().to_vec()).collect();
    let rows: Vec<StandingRow> = sqlx::query_as(
        "SELECT key_id, account, signer_key_id, answered_at, certified_at, certificate_hash,
                revoked_at, revocation_hash, answer
         FROM directory.key_standings WHERE key_id = ANY($1)",
    )
    .bind(&keys)
    .fetch_all(&mut *conn)
    .await?;
    rows.into_iter()
        .map(|row| {
            let (id, account, signer, answered_at, certified_at, cert, revoked_at, rev, answer) =
                row;
            let fixed = |bytes: Vec<u8>| {
                <[u8; 32]>::try_from(bytes)
                    .map_err(|_| Failure::Internal("a hash of the wrong length in the database"))
            };
            let revocation = match (revoked_at, rev) {
                (Some(at), Some(rev)) => Some((text::time_from_db(at)?, fixed(rev)?)),
                (None, None) => None,
                _ => return Err(Failure::Internal("half a revocation in the database")),
            };
            Ok((
                text::key_id_from_db(&id)?,
                StoredStanding {
                    states: Expected {
                        account: text::account_from_db(&account)?,
                        certified_at: text::time_from_db(certified_at)?,
                        certificate_hash: fixed(cert)?,
                        revocation,
                    },
                    signer: text::key_id_from_db(&signer)?,
                    answer: Answer {
                        envelope: answer,
                        answered_at: text::time_from_db(answered_at)?,
                    },
                },
            ))
        })
        .collect()
}

/// The recorded root keys of `accounts` with their root key changes, each
/// verified at the time the hub recorded the last one. Read after the locks
/// on the keys, so a root key change either shows here or waits for this
/// transaction.
///
/// An account can have 32 changes with two signatures each, so they are
/// verified on a blocking thread, and only for answers the lookup signs.
async fn root_key_chains(
    conn: &mut PgConnection,
    cx: &Context<'_>,
    accounts: BTreeSet<AccountId>,
) -> Result<RootKeyPins, Failure> {
    let mut recorded = Vec::with_capacity(accounts.len());
    for account in accounts {
        let root_key = cx.records.root_key(conn, &account).await?;
        let missing = Failure::Internal("a device key of an account without a root key");
        recorded.push((account, root_key.ok_or(missing)?));
    }
    let audience = Audience::of(cx.keys.root_key());
    let verify = move || {
        let mut pins = RootKeyPins::new();
        for (account, recorded) in &recorded {
            let root_key = VerifyingKey::from_bytes(&recorded.root_key)
                .map_err(|_| Failure::Internal("a recorded root key that does not parse"))?;
            let changes: Vec<&[u8]> = recorded.changes.iter().map(Vec::as_slice).collect();
            let at = recorded.recorded_at;
            RootKeyChain::verify(account, &root_key, &changes, &audience, at)
                .and_then(|chain| pins.insert_chain(*account, chain))
                .map_err(|_| Failure::Internal("recorded root key changes that do not verify"))?;
        }
        Ok(pins)
    };
    tokio::task::spawn_blocking(verify)
        .await
        .map_err(|_| Failure::Internal("the check of the root key changes panicked"))?
}

/// Signs the key standing answer of `device` at `at`.
///
/// Before it signs, it checks the evidence as a verifier with the root keys
/// `pins` checks it (steps 6 to 8 of section 11.3 of the directory
/// protocol), which includes that the certificate is issued, and the
/// revocation signed, no more than the clock skew after the hub recorded
/// it. If that fails, the lookup returns 500 and logs the evidence failure
/// without returning a signed answer. The identity module checks those
/// times when it records new evidence, but a record from before that check
/// can still fail here. Its recorded times are kept as they are.
fn sign_standing(
    device: &RecordedDevice,
    pins: &RootKeyPins,
    at: UnixTime,
    signer: &DirectoryKey,
) -> Result<Answer, Failure> {
    let certificate = SignedDeviceCertificate::from_bytes(&device.certificate)
        .map_err(|_| Failure::Internal("a recorded certificate that does not parse"))?;
    let revoked = device
        .revocation
        .as_ref()
        .map(|r| Ok((r.revoked_at, Revocation::from_bytes(&r.envelope)?)))
        .transpose()
        .map_err(|_: ws_protocol::Error| {
            Failure::Internal("a recorded revocation that does not parse")
        })?;
    let standing = KeyStanding::new(
        device.account,
        at,
        device.certified_at,
        certificate,
        revoked,
    )
    .map_err(|_| Failure::Internal("recorded times of a device key that are out of order"))?;
    standing.check_evidence(pins, at).map_err(|_| {
        Failure::Internal("a recorded certificate or revocation that no verifier accepts")
    })?;
    let envelope = standing
        .sign(signer.signing_key())
        .map_err(|_| Failure::Internal("signing a key standing answer failed"))?;
    Ok(Answer {
        envelope: envelope.as_bytes().to_vec(),
        answered_at: at,
    })
}

async fn store_standing(
    conn: &mut PgConnection,
    key_id: &KeyId,
    states: &Expected,
    signer: &KeyId,
    answer: &Answer,
) -> Result<(), Failure> {
    sqlx::query(
        "INSERT INTO directory.key_standings
             (key_id, account, signer_key_id, answered_at, certified_at, certificate_hash,
              revoked_at, revocation_hash, answer)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         ON CONFLICT (key_id) DO UPDATE SET
             account = EXCLUDED.account, signer_key_id = EXCLUDED.signer_key_id,
             answered_at = EXCLUDED.answered_at, certified_at = EXCLUDED.certified_at,
             certificate_hash = EXCLUDED.certificate_hash, revoked_at = EXCLUDED.revoked_at,
             revocation_hash = EXCLUDED.revocation_hash, answer = EXCLUDED.answer",
    )
    .bind(&key_id.as_bytes()[..])
    .bind(&states.account.as_bytes()[..])
    .bind(&signer.as_bytes()[..])
    .bind(text::time_to_db(answer.answered_at)?)
    .bind(text::time_to_db(states.certified_at)?)
    .bind(&states.certificate_hash[..])
    .bind(
        states
            .revocation
            .map(|(at, _)| text::time_to_db(at))
            .transpose()?,
    )
    .bind(states.revocation.as_ref().map(|(_, h)| h.to_vec()))
    .bind(&answer.envelope)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Which keys a key standing lookup answers for.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Keys<'a> {
    /// These device keys, each once.
    Listed(&'a [KeyId]),
    /// Every device key of the account.
    Account(&'a AccountId),
}

/// How one transaction of a lookup ended.
enum Attempt {
    /// The answers, or `None` for an account that does not exist.
    Done(Option<Served<Vec<Standing>>>),
    /// An answer must be signed, and the lookup holds no permit.
    NeedPermit,
    /// The transaction committed what it signed, and the lookup must go
    /// on.
    Progress,
    /// The account's keys changed while the transaction locked them.
    Changed,
    /// An answer must be signed, and the lookup has no signatures left.
    OverBudget,
}

/// The key standing answers of `keys`, in ascending order of key id, by
/// the steps of the module docs. A key the identity module has no record
/// of gets no answer, nor does one that the account's root key changes
/// leave out. `None` for an account that does not exist.
///
/// Every signature counts against [`Limits::max_signed`], also one that
/// a later check discards, and no transaction signs more than is left.
/// Once it spends the budget, it returns 503 `busy` if it finds an answer
/// that still needs signing. The lookup holds a
/// signing permit only from a transaction that must sign until it
/// commits, and queues for it again behind other lookups before the next.
pub(crate) async fn key_standings(
    cx: &Context<'_>,
    keys: Keys<'_>,
) -> Result<Option<Served<Vec<Standing>>>, Failure> {
    let mut permit = None;
    let mut signed = 0;
    for _ in 0..MAX_ATTEMPTS {
        let budget = cx.limits.max_signed.saturating_sub(signed);
        let (attempt, count) = standings_attempt(cx, keys, permit.is_some(), budget).await?;
        signed += count;
        match attempt {
            Attempt::Done(served) => return Ok(served),
            Attempt::NeedPermit => permit = Some(cx.permit().await?),
            Attempt::Progress => {
                // Back in the queue, behind the lookups that wait.
                permit = None;
                hook!(cx.env, StandingsCommitted);
                if signed < cx.limits.max_signed {
                    permit = Some(cx.permit().await?);
                }
            }
            Attempt::Changed => {}
            Attempt::OverBudget => return Err(Failure::Busy),
        }
    }
    Err(Failure::Busy)
}

/// One transaction of a key standing lookup, which signs at most `budget`
/// answers. Returns how it ended and how many signatures it made.
async fn standings_attempt(
    cx: &Context<'_>,
    keys: Keys<'_>,
    may_sign: bool,
    budget: usize,
) -> Result<(Attempt, usize), Failure> {
    let mut tx = begin(cx).await?;
    let ids = match keys {
        Keys::Listed(ids) => {
            let mut ids = ids.to_vec();
            ids.sort_unstable();
            ids.dedup();
            ids
        }
        Keys::Account(account) => match cx.records.account_device_keys(&mut tx, account).await? {
            Some(ids) => ids,
            None => return Ok((Attempt::Done(None), 0)),
        },
    };
    // Step 2: the shared locks, in ascending order of key id.
    let mut recorded: BTreeMap<KeyId, (RecordedDevice, Expected)> = BTreeMap::new();
    for id in &ids {
        if let Some(device) = cx.records.lock_recorded_device(&mut tx, id).await? {
            let expected = Expected::of(&device);
            recorded.insert(*id, (device, expected));
        }
    }
    if let Keys::Account(account) = keys {
        // The key ids again, after every lock: an enrollment that
        // committed in between shows here, and the lookup starts again.
        let again = cx.records.account_device_keys(&mut tx, account).await?;
        if again.as_ref() != Some(&ids) {
            tx.rollback().await?;
            return Ok((Attempt::Changed, 0));
        }
    }
    hook!(cx.env, StandingsLocked);
    if recorded.is_empty() {
        // Nothing to answer, and nothing to sign: no signing check.
        let now = cx.clock.hub_clock(&mut tx).await?;
        tx.commit().await?;
        let served = Served {
            answers: Vec::new(),
            now,
            cache_seconds: 0,
        };
        return Ok((Attempt::Done(Some(served)), 0));
    }
    let signer = cx.signer.key_id();
    let present: Vec<KeyId> = recorded.keys().copied().collect();

    // Step 3: what is stored, at a peeked time.
    let mut now = cx.clock.peek_hub_clock(&mut tx).await?;
    if cx.check_signing(now).is_err() {
        return Err(refuse_at(tx, cx, now).await);
    }
    let mut stored = stored_standings(&mut tx, &present).await?;
    let stale_at = |stored: &BTreeMap<KeyId, StoredStanding>, at: UnixTime| -> Vec<KeyId> {
        recorded
            .iter()
            .filter(|(id, (_, expected))| !standing_reusable(stored.get(id), expected, &signer, at))
            .map(|(id, _)| *id)
            .collect()
    };
    let stale = stale_at(&stored, now);

    let mut signed: Vec<(KeyId, Answer)> = Vec::new();
    if !stale.is_empty() {
        if budget == 0 {
            tx.rollback().await?;
            return Ok((Attempt::OverBudget, 0));
        }
        if !may_sign {
            tx.rollback().await?;
            return Ok((Attempt::NeedPermit, 0));
        }
        // Step 4: the signing locks of a chunk, then look again.
        let chunk = cx.limits.sign_chunk.min(budget);
        let locked: BTreeSet<KeyId> = stale.into_iter().take(chunk).collect();
        let locks = locked.iter().map(|id| lock_key(id.as_bytes())).collect();
        lock_signing(&mut tx, STANDING_LOCK_CLASS, locks).await?;
        stored = stored_standings(&mut tx, &present).await?;
        now = now.max(cx.clock.peek_hub_clock(&mut tx).await?);
        if cx.check_signing(now).is_err() {
            return Err(refuse_at(tx, cx, now).await);
        }
        let to_sign: Vec<KeyId> = stale_at(&stored, now)
            .into_iter()
            .filter(|id| locked.contains(id))
            .collect();
        if !to_sign.is_empty() {
            hook!(cx.env, StandingsSigning);
            let accounts = to_sign.iter().map(|id| recorded[id].0.account).collect();
            let pins = root_key_chains(&mut tx, cx, accounts).await?;
            for id in to_sign {
                let (device, _) = &recorded[&id];
                signed.push((id, sign_standing(device, &pins, now, cx.signer)?));
                hook!(cx.env, StandingSigned);
            }
        }
    }

    // Step 5: the final reading, stored, after the signing.
    let at = cx.clock.hub_clock_at_least(&mut tx, now).await?;
    if cx.check_signing(at).is_err() {
        // Nothing is stored but the clock.
        return Err(refuse_at(tx, cx, at).await);
    }
    // Step 6, for the answers that still hold at the final reading. Every
    // signature counts, also one discarded here.
    let count = signed.len();
    for (id, answer) in signed {
        let (_, expected) = &recorded[&id];
        let fresh = StoredStanding {
            states: expected.clone(),
            signer,
            answer,
        };
        if standing_reusable(Some(&fresh), expected, &signer, at) {
            store_standing(&mut tx, &id, expected, &signer, &fresh.answer).await?;
            stored.insert(id, fresh);
        }
    }
    if count > 0 {
        hook!(cx.env, StandingsStored);
    }
    // Every answer of the lookup at the final reading.
    if !stale_at(&stored, at).is_empty() {
        tx.commit().await?;
        return Ok((Attempt::Progress, count));
    }
    tx.commit().await?;
    let mut answers = Vec::with_capacity(recorded.len());
    for (id, (device, _)) in &recorded {
        let answer = stored
            .remove(id)
            .ok_or(Failure::Internal("a key standing answer went missing"))?
            .answer;
        answers.push(Standing {
            key_id: *id,
            account: device.account,
            revoked_at: device.revocation.as_ref().map(|r| r.revoked_at),
            answer,
        });
    }
    let cache_seconds = cx.cache_seconds(answers.iter().map(|s| &s.answer), at);
    let served = Served {
        answers,
        now: at,
        cache_seconds,
    };
    Ok((Attempt::Done(Some(served)), count))
}

/// The stored hub clock, read and stored in a transaction of its own, for
/// a check that signs nothing.
pub(crate) async fn current_clock(cx: &Context<'_>) -> Result<UnixTime, Failure> {
    let mut tx = begin(cx).await?;
    let now = cx.clock.hub_clock(&mut tx).await?;
    tx.commit().await?;
    Ok(now)
}

/// A stored root key statement: its signer, the recorded at and root key
/// hash it states, and the answer.
type StoredRoot = (KeyId, UnixTime, Vec<u8>, Answer);

/// A row of `root_key_statements`: signer, answered at, recorded at, root
/// key hash and answer.
type RootRow = (Vec<u8>, i64, i64, Vec<u8>, Vec<u8>);

async fn stored_root(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<StoredRoot>, Failure> {
    let row: Option<RootRow> = sqlx::query_as(
        "SELECT signer_key_id, answered_at, recorded_at, root_key_hash, answer
         FROM directory.root_key_statements WHERE account = $1",
    )
    .bind(&account.as_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    row.map(|(signer, answered_at, recorded_at, root_hash, answer)| {
        Ok((
            text::key_id_from_db(&signer)?,
            text::time_from_db(recorded_at)?,
            root_hash,
            Answer {
                envelope: answer,
                answered_at: text::time_from_db(answered_at)?,
            },
        ))
    })
    .transpose()
}

/// A stored provider entry: its signer, the hash of what it states, and
/// the answer.
type StoredProvider = (KeyId, Vec<u8>, Answer);

/// A row of `provider_entries`: signer, answered at, entry hash and answer.
type ProviderRow = (Vec<u8>, i64, Vec<u8>, Vec<u8>);

async fn stored_provider(
    conn: &mut PgConnection,
    provider: &ProviderId,
) -> Result<Option<StoredProvider>, Failure> {
    let row: Option<ProviderRow> = sqlx::query_as(
        "SELECT signer_key_id, answered_at, entry_hash, answer
         FROM directory.provider_entries WHERE provider = $1",
    )
    .bind(&provider.as_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    row.map(|(signer, answered_at, entry_hash, answer)| {
        Ok((
            text::key_id_from_db(&signer)?,
            entry_hash,
            Answer {
                envelope: answer,
                answered_at: text::time_from_db(answered_at)?,
            },
        ))
    })
    .transpose()
}

// Root key statements.

/// The root key statement of `account` and its root key changes, oldest
/// first, all of one moment, or `None` if it does not exist.
pub(crate) async fn root_key_statement(
    cx: &Context<'_>,
    account: &AccountId,
) -> Result<Option<(Served<Answer>, Vec<Vec<u8>>)>, Failure> {
    let signer = cx.signer.key_id();
    let mut permit = None;
    for _ in 0..MAX_ATTEMPTS {
        let mut tx = begin(cx).await?;
        let Some(recorded) = cx.records.lock_root_key(&mut tx, account).await? else {
            return Ok(None);
        };
        let root_hash = hash(&recorded.root_key);
        let reusable = |stored: &Option<StoredRoot>, now| {
            stored
                .as_ref()
                .is_some_and(|(by, recorded_at, hash, answer)| {
                    *by == signer
                        && *recorded_at == recorded.recorded_at
                        && hash.as_slice() == root_hash
                        && fresh::reusable(answer.answered_at, now)
                })
        };
        let mut now = cx.clock.peek_hub_clock(&mut tx).await?;
        if cx.check_signing(now).is_err() {
            return Err(refuse_at(tx, cx, now).await);
        }
        let mut stored = stored_root(&mut tx, account).await?;
        let mut signed = None;
        if !reusable(&stored, now) {
            if permit.is_none() {
                tx.rollback().await?;
                permit = Some(cx.permit().await?);
                continue;
            }
            lock_signing(&mut tx, ROOT_LOCK_CLASS, vec![lock_key(account.as_bytes())]).await?;
            stored = stored_root(&mut tx, account).await?;
            now = now.max(cx.clock.peek_hub_clock(&mut tx).await?);
            if cx.check_signing(now).is_err() {
                return Err(refuse_at(tx, cx, now).await);
            }
            if !reusable(&stored, now) {
                let root_key = VerifyingKey::from_bytes(&recorded.root_key)
                    .map_err(|_| Failure::Internal("a recorded root key that does not parse"))?;
                let envelope =
                    RootKeyStatement::new(*account, &root_key, recorded.recorded_at, now)
                        .and_then(|statement| statement.sign(cx.signer.signing_key()))
                        .map_err(|_| Failure::Internal("signing a root key statement failed"))?;
                signed = Some(Answer {
                    envelope: envelope.as_bytes().to_vec(),
                    answered_at: now,
                });
            }
        }
        let at = cx.clock.hub_clock_at_least(&mut tx, now).await?;
        if cx.check_signing(at).is_err() {
            return Err(refuse_at(tx, cx, at).await);
        }
        let signed_now = signed.is_some();
        if let Some(answer) = signed {
            let fresh = Some((signer, recorded.recorded_at, root_hash.to_vec(), answer));
            if reusable(&fresh, at) {
                let Some((_, _, _, answer)) = &fresh else {
                    return Err(Failure::Internal(
                        "a signed root key statement went missing",
                    ));
                };
                sqlx::query(
                    "INSERT INTO directory.root_key_statements
                         (account, signer_key_id, answered_at, recorded_at, root_key_hash, answer)
                     VALUES ($1, $2, $3, $4, $5, $6)
                     ON CONFLICT (account) DO UPDATE SET
                         signer_key_id = EXCLUDED.signer_key_id,
                         answered_at = EXCLUDED.answered_at,
                         recorded_at = EXCLUDED.recorded_at,
                         root_key_hash = EXCLUDED.root_key_hash, answer = EXCLUDED.answer",
                )
                .bind(&account.as_bytes()[..])
                .bind(&signer.as_bytes()[..])
                .bind(text::time_to_db(answer.answered_at)?)
                .bind(text::time_to_db(recorded.recorded_at)?)
                .bind(&root_hash[..])
                .bind(&answer.envelope)
                .execute(&mut *tx)
                .await?;
                stored = fresh;
            }
        }
        tx.commit().await?;
        // A signing transaction gives its permit back: the next one queues
        // for it again.
        if signed_now {
            permit = None;
        }
        if reusable(&stored, at) {
            let (_, _, _, answer) =
                stored.ok_or(Failure::Internal("no root key statement to serve"))?;
            let cache_seconds = cx.cache_seconds([&answer], at);
            let served = Served {
                answers: answer,
                now: at,
                cache_seconds,
            };
            return Ok(Some((served, recorded.changes)));
        }
        // Stale at the final reading: the next transaction signs, with
        // the lock this one did not hold, or again after a long signing.
    }
    Err(Failure::Busy)
}

// Provider entries.

/// What an entry for `provider` states now: `setting`, the one of the
/// process's settings, or else the record of a connected node. `None` when
/// the hub answers for no such provider, a suspended node included.
async fn stated(
    cx: &Context<'_>,
    conn: &mut PgConnection,
    provider: &ProviderId,
    setting: Option<&ProviderSetting>,
) -> Result<Option<ProviderSetting>, Failure> {
    if let Some(setting) = setting {
        return Ok(Some(setting.clone()));
    }
    let Some(nodes) = cx.nodes else {
        return Ok(None);
    };
    let Some(node) = nodes.node_address(conn, provider).await? else {
        return Ok(None);
    };
    VerifyingKey::from_bytes(&node.identity_key)
        .ok()
        .and_then(|key| ProviderSetting::new(key, vec![node.base_url]).ok())
        .map(Some)
        .ok_or(Failure::Internal(
            "the record of a connected node makes no provider entry",
        ))
}

/// The provider entry of `provider`, which `setting` describes if the
/// process's settings name it, or `None` if the hub answers for no such
/// provider.
pub(crate) async fn provider_entry(
    cx: &Context<'_>,
    provider: &ProviderId,
    setting: Option<&ProviderSetting>,
) -> Result<Option<Served<Answer>>, Failure> {
    let signer = cx.signer.key_id();
    let reusable = |stored: &Option<StoredProvider>, setting: &ProviderSetting, now| {
        stored.as_ref().is_some_and(|(by, digest, answer)| {
            *by == signer
                && digest.as_slice() == setting.digest()
                && fresh::reusable(answer.answered_at, now)
        })
    };
    let mut permit = None;
    for _ in 0..MAX_ATTEMPTS {
        let mut tx = begin(cx).await?;
        let Some(mut current) = stated(cx, &mut tx, provider, setting).await? else {
            return Ok(None);
        };
        let mut now = cx.clock.peek_hub_clock(&mut tx).await?;
        if cx.check_signing(now).is_err() {
            return Err(refuse_at(tx, cx, now).await);
        }
        let mut stored = stored_provider(&mut tx, provider).await?;
        let mut signed = None;
        if !reusable(&stored, &current, now) {
            if permit.is_none() {
                tx.rollback().await?;
                permit = Some(cx.permit().await?);
                continue;
            }
            lock_signing(
                &mut tx,
                PROVIDER_LOCK_CLASS,
                vec![lock_key(provider.as_bytes())],
            )
            .await?;
            // A node can move or be suspended while this waits.
            let Some(after) = stated(cx, &mut tx, provider, setting).await? else {
                return Ok(None);
            };
            current = after;
            stored = stored_provider(&mut tx, provider).await?;
            now = now.max(cx.clock.peek_hub_clock(&mut tx).await?);
            if cx.check_signing(now).is_err() {
                return Err(refuse_at(tx, cx, now).await);
            }
            if !reusable(&stored, &current, now) {
                let envelope =
                    ProviderEntry::new(current.identity_key(), now, current.addresses().to_vec())
                        .and_then(|entry| entry.sign(cx.signer.signing_key()))
                        .map_err(|_| Failure::Internal("signing a provider entry failed"))?;
                signed = Some(Answer {
                    envelope: envelope.as_bytes().to_vec(),
                    answered_at: now,
                });
            }
        }
        let at = cx.clock.hub_clock_at_least(&mut tx, now).await?;
        if cx.check_signing(at).is_err() {
            return Err(refuse_at(tx, cx, at).await);
        }
        let signed_now = signed.is_some();
        if let Some(answer) = signed {
            let fresh = Some((signer, current.digest().to_vec(), answer));
            if reusable(&fresh, &current, at) {
                let Some((_, _, answer)) = &fresh else {
                    return Err(Failure::Internal("a signed provider entry went missing"));
                };
                sqlx::query(
                    "INSERT INTO directory.provider_entries
                         (provider, signer_key_id, answered_at, entry_hash, answer)
                     VALUES ($1, $2, $3, $4, $5)
                     ON CONFLICT (provider) DO UPDATE SET
                         signer_key_id = EXCLUDED.signer_key_id,
                         answered_at = EXCLUDED.answered_at,
                         entry_hash = EXCLUDED.entry_hash, answer = EXCLUDED.answer",
                )
                .bind(&provider.as_bytes()[..])
                .bind(&signer.as_bytes()[..])
                .bind(text::time_to_db(answer.answered_at)?)
                .bind(&current.digest()[..])
                .bind(&answer.envelope)
                .execute(&mut *tx)
                .await?;
                drop_stale_entries(&mut tx, at).await?;
                stored = fresh;
            }
        }
        tx.commit().await?;
        if signed_now {
            permit = None;
        }
        if reusable(&stored, &current, at) {
            let (_, _, answer) = stored.ok_or(Failure::Internal("no provider entry to serve"))?;
            let cache_seconds = cx.cache_seconds([&answer], at);
            return Ok(Some(Served {
                answers: answer,
                now: at,
                cache_seconds,
            }));
        }
    }
    Err(Failure::Busy)
}

/// Deletes the entries no lookup at `now` serves any more because of their
/// age, so that the address of a node nobody has any more does not stay.
/// It skips one another lookup writes.
async fn drop_stale_entries(conn: &mut PgConnection, now: UnixTime) -> Result<(), Failure> {
    sqlx::query(
        "DELETE FROM directory.provider_entries WHERE provider IN (
             SELECT provider FROM directory.provider_entries WHERE answered_at <= $1
             FOR UPDATE SKIP LOCKED)",
    )
    .bind(text::time_to_db(now)?.saturating_sub(fresh::REFRESH_AGE_SECS.cast_signed()))
    .execute(&mut *conn)
    .await?;
    Ok(())
}

// The configuration and the certificates.

/// Begins the transaction that activates a configuration at start, and
/// takes the configuration row exclusively. It waits for every
/// transaction that holds the row shared, and every other activation
/// waits for it. See the module docs.
pub(crate) async fn begin_activation(
    pool: &PgPool,
) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO directory.configuration (singleton, fingerprint, activated_at)
         VALUES (true, $1, 0) ON CONFLICT (singleton) DO NOTHING",
    )
    .bind(&NEVER_ACTIVATED[..])
    .execute(&mut *tx)
    .await?;
    sqlx::query("SELECT 1 FROM directory.configuration WHERE singleton FOR UPDATE")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// The hub key certificates committed to the database, in the order the
/// hub first accepted them. Read in the activation transaction, after it
/// took the configuration row, so no other activation commits one before
/// this one commits.
pub(crate) async fn stored_certificates(
    conn: &mut PgConnection,
) -> Result<Vec<Vec<u8>>, sqlx::Error> {
    sqlx::query_scalar("SELECT certificate FROM directory.hub_key_certificates ORDER BY seq")
        .fetch_all(&mut *conn)
        .await
}

/// Stores every certificate of `certificates` the database does not hold
/// yet, with the key id it names, in the activation transaction, and
/// returns how many it stored. The caller verified them under the hub root
/// key.
pub(crate) async fn store_certificates<'a>(
    conn: &mut PgConnection,
    certificates: impl Iterator<Item = (&'a KeyId, &'a [u8])>,
    now: UnixTime,
) -> Result<u64, sqlx::Error> {
    let at = i64::try_from(now.as_secs()).unwrap_or(i64::MAX);
    let mut stored = 0;
    for (key_id, certificate) in certificates {
        stored += sqlx::query(
            "INSERT INTO directory.hub_key_certificates
                 (certificate_hash, key_id, certificate, stored_at)
             VALUES ($1, $2, $3, $4) ON CONFLICT (certificate_hash) DO NOTHING",
        )
        .bind(&hash(certificate)[..])
        .bind(&key_id.as_bytes()[..])
        .bind(certificate)
        .bind(at)
        .execute(&mut *conn)
        .await?
        .rows_affected();
    }
    Ok(stored)
}

/// Whether an activation replaced the key `key_id` as the working key of
/// the role with code `role`.
pub(crate) async fn is_superseded(
    conn: &mut PgConnection,
    role: i16,
    key_id: &KeyId,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM directory.superseded_keys WHERE role = $1 AND key_id = $2)",
    )
    .bind(role)
    .bind(&key_id.as_bytes()[..])
    .fetch_one(&mut *conn)
    .await
}

/// Sets the unusable fingerprint in the activation transaction of a
/// working-key refusal that commits new certificates, so every process
/// fails its next configuration check until a start activates again. A
/// configuration row that was never activated stays as it is: no process
/// serves under it anyway. See the module docs.
pub(crate) async fn mark_unusable(conn: &mut PgConnection) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE directory.configuration SET fingerprint = $1
         WHERE singleton AND fingerprint <> $2",
    )
    .bind(&CERTIFICATES_CHANGED[..])
    .bind(&NEVER_ACTIVATED[..])
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Makes `fingerprint` the configuration that serves, records the working
/// keys `working`, as role codes and key ids, as the last working key of
/// their roles, in the activation transaction. The last working key of a
/// role that `working` gives another key is recorded as superseded. A
/// role that `working` leaves out keeps its last working key, so the next
/// start that activates a different key for it supersedes that key. See
/// the module docs.
pub(crate) async fn write_activation(
    conn: &mut PgConnection,
    fingerprint: &[u8; 32],
    working: &[(i16, KeyId)],
    now: UnixTime,
) -> Result<(), sqlx::Error> {
    let at = i64::try_from(now.as_secs()).unwrap_or(i64::MAX);
    sqlx::query(
        "UPDATE directory.configuration SET fingerprint = $1, activated_at = $2
         WHERE singleton AND fingerprint <> $1",
    )
    .bind(&fingerprint[..])
    .bind(at)
    .execute(&mut *conn)
    .await?;
    for (role, key_id) in working {
        let last: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT key_id FROM directory.working_keys WHERE role = $1")
                .bind(role)
                .fetch_optional(&mut *conn)
                .await?;
        if let Some(old) = last.filter(|old| old.as_slice() != key_id.as_bytes()) {
            sqlx::query(
                "INSERT INTO directory.superseded_keys (role, key_id, superseded_at)
                 VALUES ($1, $2, $3) ON CONFLICT (role, key_id) DO NOTHING",
            )
            .bind(role)
            .bind(old)
            .bind(at)
            .execute(&mut *conn)
            .await?;
        }
        sqlx::query(
            "INSERT INTO directory.working_keys (role, key_id) VALUES ($1, $2)
             ON CONFLICT (role) DO UPDATE SET key_id = EXCLUDED.key_id",
        )
        .bind(role)
        .bind(&key_id.as_bytes()[..])
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// Removes the stored key standing answers and the root key statement of
/// `account`, which the hub deleted. Publishes nothing. One transaction:
/// an account has few device keys, and the index of migration 2 finds
/// them. Idempotent, so a repeated delivery changes nothing.
pub(crate) async fn erase(pool: &PgPool, account: &AccountId) -> Result<(), Failure> {
    let id = &account.as_bytes()[..];
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM directory.key_standings WHERE account = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM directory.root_key_statements WHERE account = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod unit {
    use super::*;

    fn expected(revoked_at: Option<u64>) -> Expected {
        Expected {
            account: AccountId::from_bytes([1; 16]),
            certified_at: UnixTime::from_secs(100),
            certificate_hash: [2; 32],
            revocation: revoked_at.map(|at| (UnixTime::from_secs(at), [3; 32])),
        }
    }

    fn stored(states: Expected, signer: KeyId, answered_at: u64) -> StoredStanding {
        StoredStanding {
            states,
            signer,
            answer: Answer {
                envelope: Vec::new(),
                answered_at: UnixTime::from_secs(answered_at),
            },
        }
    }

    #[test]
    fn a_stored_answer_is_reused_only_when_it_states_the_records() {
        let signer = KeyId::from_bytes([9; 32]);
        let other = KeyId::from_bytes([8; 32]);
        let now = UnixTime::from_secs(1_000);
        let active = expected(None);
        let revoked = expected(Some(500));
        assert!(standing_reusable(
            Some(&stored(active.clone(), signer, 900)),
            &active,
            &signer,
            now
        ));
        // A revocation the stored answer does not carry.
        assert!(!standing_reusable(
            Some(&stored(active.clone(), signer, 900)),
            &revoked,
            &signer,
            now
        ));
        // Another R, or another revocation envelope.
        assert!(!standing_reusable(
            Some(&stored(expected(Some(501)), signer, 900)),
            &revoked,
            &signer,
            now
        ));
        let mut other_envelope = revoked.clone();
        other_envelope.revocation = Some((UnixTime::from_secs(500), [4; 32]));
        assert!(!standing_reusable(
            Some(&stored(other_envelope, signer, 900)),
            &revoked,
            &signer,
            now
        ));
        // Another certificate or account.
        let mut cert = active.clone();
        cert.certificate_hash = [5; 32];
        assert!(!standing_reusable(
            Some(&stored(cert, signer, 900)),
            &active,
            &signer,
            now
        ));
        let mut account = active.clone();
        account.account = AccountId::from_bytes([6; 16]);
        assert!(!standing_reusable(
            Some(&stored(account, signer, 900)),
            &active,
            &signer,
            now
        ));
        // Another directory key, or none stored.
        assert!(!standing_reusable(
            Some(&stored(active.clone(), other, 900)),
            &active,
            &signer,
            now
        ));
        assert!(!standing_reusable(None, &active, &signer, now));
    }

    #[test]
    fn a_stored_answer_is_reused_below_the_refresh_age_only() {
        let signer = KeyId::from_bytes([9; 32]);
        let active = expected(None);
        let at = 1_800_000_000;
        let row = stored(active.clone(), signer, at);
        let age = |secs| UnixTime::from_secs(at + secs);
        let refresh = fresh::REFRESH_AGE_SECS;
        assert!(standing_reusable(
            Some(&row),
            &active,
            &signer,
            age(refresh - 1)
        ));
        assert!(!standing_reusable(
            Some(&row),
            &active,
            &signer,
            age(refresh)
        ));
        assert!(!standing_reusable(
            Some(&row),
            &active,
            &signer,
            age(refresh + 1)
        ));
    }

    #[test]
    fn signing_locks_are_taken_by_their_key() {
        assert_eq!(lock_key(&[0x80, 0, 0, 1, 7]), i32::MIN + 1);
        assert_eq!(lock_key(&[0, 0, 0, 2]), 2);
    }
}
