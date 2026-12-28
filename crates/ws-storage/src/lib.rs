//! The storage provider side of the Whitespace storage protocol, version
//! 1, as `docs/protocol/storage.md` defines it.
//!
//! A storage provider takes uploads under hub-signed grants, keeps each
//! object as long as hub-signed leases and the upload hold say, serves the
//! bytes by content id, and deletes them afterwards. The hosted hub and the
//! self-hostable `ws-node` both wrap this crate with the HTTP binding of
//! `docs/protocol/storage-http.md`. This crate has no HTTP.
//!
//! # Parts
//!
//! - [`Provider`]: the operations a transport calls. See its documentation
//!   for the list.
//! - [`StorageBackend`]: where the bytes live, by [`GenerationId`].
//!   [`FsBackend`] stores them in a local directory. It exists on Unix
//!   only: it needs directory-relative file operations and hard links to
//!   be safe against links planted in its directories. [`S3Backend`]
//!   stores them in an S3-compatible bucket.
//! - [`StateStore`]: grant records, retain untils, attached generations,
//!   the list of generations to delete, the delist list, the delist
//!   cursor and the provider clock. Each method is one atomic step of the specification.
//!   [`PgStateStore`] keeps them in Postgres.
//! - [`KeySource`]: the hub grant keys of section 12. [`HubKeys`] takes
//!   them from configuration.
//! - [`ProviderOptions`]: which accounts the provider stores for and their
//!   limits ([`UploadPolicy`]), and how a download watches whether its
//!   object is still live ([`WatchTimings`]).
//! - [`UsageSink`] and [`Provider::meter`]: usage metering, bytes stored
//!   and served per account and UTC day, for the costs module. Requesters
//!   are never counted. See [`Metered`].
//! - [`SystemClock`]: the system time, injected so tests control it.
//!   [`OsClock`] reads the operating system clock.
//!
//! # Errors
//!
//! A [`ProviderError`] is either a [`Refusal`], which the protocol
//! decides and which carries an error code of section 18, or a
//! [`StorageError`], which is the provider's own failure.
//!
//! # Cancellation and cleanup
//!
//! A transport drops a request future when its client goes away, at any
//! await point. The provider is built so that this never leaves stored
//! state or files half changed. It relies on these invariants:
//!
//! 1. No sequence of steps that changes stored state or files is ever
//!    cancelled half way. Each operation runs that sequence in a Tokio
//!    task of its own, see `Provider::detached`, and the caller only
//!    awaits the task's result. A dropped caller leaves the task running
//!    to its end. So no state store transaction is ever dropped while it
//!    runs, and no cleanup starts while a step it depends on may still
//!    commit. Only a panic or the end of the runtime stops such a task.
//!    For the stored state that is a crash, and restart recovery handles
//!    it as one; a reservation the task owned goes back on the cleanup
//!    queue, see 4.
//! 2. A result that holds a reservation reaches its caller as an
//!    [`Upload`]. If the caller is gone when the task of
//!    [`Provider::start_upload`] ends, that task releases the reservation
//!    itself.
//! 3. A staged file exists only while a reserved or completed record
//!    names its generation, or while its generation is attached or on the
//!    list of generations to delete. The staging step creates the file
//!    under the grant id lock, after it found the reserved record that
//!    holds this upload, and every step that removes a reserved record
//!    takes the same lock and lists the generation. The database releases
//!    that lock if the session of the staging step ends, so the step
//!    also holds the backend fence of the generation while it confirms
//!    that its session is still there and creates the file, and every
//!    deletion of a generation's bytes waits for that fence first. A
//!    release or a record removal that lists the generation holds the
//!    fence too, before it commits. A record removal only takes a free
//!    fence and otherwise changes nothing, and the sweep waits for the
//!    fence outside the step and tries again. So no creation runs after
//!    the listing, and a deletion either comes first, and the staging
//!    step's confirming read fails, or waits until the file exists and
//!    then deletes it. See [`StorageBackend`]. The only other way a
//!    file appears is the publish of [`StagedWriter::make_durable`], which
//!    links the staged file to its final name, and a delete removes the
//!    staged name before the final one, so a publish either fails or
//!    comes before the delete. So no file of a generation appears after
//!    the generation was listed, and a cleanup that deleted its files and
//!    then forgot it never leaves a file behind. The staged generation of
//!    a completed record is attached or listed once: the step that
//!    decides it notes that in the record, in the same transaction, and a
//!    later step for the same record changes nothing. A sequence that
//!    finds it decided by another may still delete a listed generation's
//!    files again; that only deletes files that no longer exist.
//! 4. Until step 1 took a reservation over or a release settled it, its
//!    owner is a guard whose drop puts it on the provider's cleanup queue,
//!    a plain list behind a mutex, which needs no runtime. The guard lives
//!    in the [`Upload`], and moves into the task of `finish` or `abort`,
//!    so a dropped caller, a panic in the task or a runtime that shuts
//!    down all leave the reservation on the queue. An [`Upload`] dropped
//!    inside a Tokio runtime also starts a task that drains the queue.
//!    Otherwise the next [`Provider::start_upload`], [`Provider::sweep`]
//!    or [`Provider::recover`] drains it before it does anything else. A
//!    drain takes one entry at a time, under a guard of its own, so a
//!    drain that is dropped or panics loses nothing. A release that fails
//!    goes back on the queue for the next drain. A release on the queue
//!    for a reservation that step 1 completed meanwhile changes nothing:
//!    it deletes only a record still reserved for that upload.
//! 5. The grant id lock exists whether or not a record does: the state
//!    store takes it before any statement that reads or writes the
//!    record. So a release, a staging step or a removal that comes while a
//!    reservation has not committed waits for it and then sees it. The
//!    locks are taken in one order: the grant id lock, then content id
//!    locks in ascending order, then the provider clock. No step holds a
//!    grant id lock and a content id lock together.
//!
//! # What callers must still do
//!
//! - Run [`Provider::recover`] once at start, before anything else, and
//!   only while no process of the provider runs an upload. Several
//!   processes can share the state store, if they share a backend whose
//!   fences reach across processes. [`FsBackend`] does not: it allows one
//!   backend object per root, so a provider on it runs as one process.
//!   Every provider claims its backend until its last clone is gone and
//!   every backend job it started ended, so a process runs one provider
//!   per backend. To restart a provider
//!   inside a process, [`Provider::close`] it, wait, and build a new one.
//!   Recovery deletes every reserved record and its staged bytes, so it
//!   would end the uploads that another process is running. Start or
//!   restart all processes together, or stop the others' uploads first.
//!   See [`Provider::recover`].
//! - Run [`Provider::sweep`] every few minutes. It also releases the
//!   reservations of uploads that were dropped on a thread without a
//!   Tokio runtime, see [`Upload`], and deletes the bytes of every
//!   generation whose deletion failed before, such as one a delisting
//!   detached. A step that stops serving an object sets the end signal
//!   of the object's open downloads in its own provider instance, after
//!   the step is durable and before it deletes any bytes, so a deletion
//!   that blocks or fails never keeps an object served.
//! - Keep each callback of [`Download::on_end`] short: it must not block,
//!   panic or call back into the provider or the download. It runs inside
//!   the task of the step that detached the object, after that step is
//!   durable and before the step deletes any bytes, so a callback that
//!   blocks holds up that deletion and the rest of a delist page, and one
//!   that panics stops the task as a crash would (invariant 1 above).
//! - Call the provider inside a Tokio runtime. Every operation runs its
//!   steps in a task of its own, so that a dropped request never stops a
//!   step half way. See "Cancellation and cleanup" above.
//! - Serve the HTTP binding, `docs/protocol/storage-http.md`. It
//!   authenticates an upload by its grant alone, so the transport adds no
//!   request signature.

mod backend;
mod clock;
mod error;
mod hooks;
mod ids;
mod keys;
mod meter;
mod policy;
mod provider;
pub mod rules;
mod state;

pub use backend::{
    CHUNK_LEN, ClaimReleased, ClaimSignal, ClaimTimings, Fence, S3Backend, S3Claim, S3Writer,
    StagedWriter, StorageBackend,
};
#[cfg(unix)]
pub use backend::{FsBackend, FsClaim};
pub use clock::{ManualClock, OsClock, SystemClock};
pub use error::{MeteringPart, ProviderError, Refusal, StorageError};
pub use ids::{BackendId, GenerationId, UploadId};
pub use keys::{Cutoffs, DuplicateHubKey, HubKeys, KeySource, parse_grant_verifying_key};
pub use meter::{
    MAX_SERVED_KEYS, METERING_SOURCE, Metered, ServedTotals, SinkError, SinkFuture, SinkTimedOut,
    UsageReport, UsageSink,
};
pub use policy::{
    AccountLimits, AccountUsage, DEFAULT_CHECK_TIMEOUT, DEFAULT_MAX_STORED_BYTES,
    DEFAULT_MAX_UPLOADS, DEFAULT_METER_READ_TIMEOUT, ProviderOptions, ServedAccounts, ServesFuture,
    UploadPolicy, WatchTimings,
};
pub use provider::{
    ByteRange, Conditional, DelistApplied, DelistStatus, Download, Provider, RangeRequest,
    RecoveryReport, SweepReport, Upload, UploadReceipt,
};
#[cfg(all(test, unix))]
mod tests;

// The tests in `src/tests` share their helpers with the integration tests,
// which name this crate `ws_storage`. This lets the same helper file name
// it the same way inside the crate.
#[cfg(test)]
extern crate self as ws_storage;

pub use state::{
    AccountEnded, AttachedObjects, BackendBinding, CandidatePage, ClaimMode, CompleteOutcome,
    Decision, DelistFeed, EndedGrant, Fencer, HeldFence, Inventory, LeaseOutcome, LeaseRequest,
    MIGRATIONS, MissingCheck, MissingOutcome, PgStateStore, RemovalOutcome, RenewedFuture,
    RenewedObjects, Reservation, ReserveOutcome, SCHEMA, ServableOutcome, Served, StagedObject,
    StateClaim, StateStore, TryFencer, WithheldFuture, WithheldObject, delist_content, end_account,
    has_state, held_by, hold_end, limit_hold, object_file,
};
