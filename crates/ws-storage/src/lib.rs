//! The storage provider side of the Whitespace storage protocol, version
//! 1, as `docs/protocol/storage.md` defines it.
//!
//! A storage provider takes uploads under hub-signed grants, keeps each
//! object as long as hub-signed leases and the upload hold say, serves the
//! bytes by content id, and deletes them afterwards. The hosted hub and the
//! self-hostable `ws-node` both wrap this crate with HTTP. This crate has
//! no HTTP.
//!
//! # Parts
//!
//! - [`Provider`]: the operations a transport calls. See its documentation
//!   for the list.
//! - [`StorageBackend`]: where the bytes live, by [`GenerationId`].
//!   [`FsBackend`] stores them in a local directory. It exists on Unix
//!   only: it needs directory-relative file operations and hard links to
//!   be safe against links planted in its directories.
//! - [`StateStore`]: grant records, retain untils, attached generations,
//!   the list of generations to delete, the delist list and the provider
//!   clock. Each method is one atomic step of the specification.
//!   [`PgStateStore`] keeps them in Postgres.
//! - [`KeySource`]: the hub grant key, standing in for the key directory
//!   of section 12. [`HubKeys`] takes it from configuration.
//! - [`SystemClock`]: the system time, injected so tests control it.
//!   [`OsClock`] reads the operating system clock.
//!
//! # Errors
//!
//! A [`ProviderError`] is either a [`Refusal`], which the protocol
//! decides and which carries an error code of section 18, or a
//! [`StorageError`], which is the provider's own failure.
//!
//! # What callers must still do
//!
//! - Run [`Provider::recover`] once at start, before anything else, and
//!   only while no process of the provider runs an upload. Several
//!   processes can share the stores, but recovery deletes every reserved
//!   record and its staged bytes, so it would end the uploads that another
//!   process is running. Start or restart all processes together, or stop
//!   the others' uploads first. See [`Provider::recover`].
//! - Run [`Provider::sweep`] every few minutes.
//! - Authenticate upload requests if the HTTP API document requires it.

mod backend;
mod clock;
mod error;
mod hooks;
mod ids;
mod keys;
mod provider;
pub mod rules;
mod state;

#[cfg(unix)]
pub use backend::FsBackend;
pub use backend::{StagedWriter, StorageBackend};
pub use clock::{ManualClock, OsClock, SystemClock};
pub use error::{ProviderError, Refusal, StorageError};
pub use ids::{GenerationId, UploadId};
pub use keys::{HubGrantKey, HubKeys, KeySource};
pub use provider::{
    ByteRange, CHUNK_LEN, Download, Provider, RecoveryReport, SweepReport, Upload, UploadReceipt,
};
#[cfg(all(test, unix))]
mod tests;

// The tests in `src/tests` share their helpers with the integration tests,
// which name this crate `ws_storage`. This lets the same helper file name
// it the same way inside the crate.
#[cfg(test)]
extern crate self as ws_storage;

pub use state::{
    CompleteOutcome, Decision, LeaseOutcome, MIGRATIONS, PgStateStore, RemovalOutcome, Reservation,
    ReserveOutcome, SCHEMA, ServableOutcome, Served, StagedObject, StateStore,
};
