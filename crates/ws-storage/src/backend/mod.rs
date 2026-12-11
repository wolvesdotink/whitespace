//! Where the bytes live: the `StorageBackend` seam.
//!
//! A backend stores storage generations (section 10.4) by
//! [`GenerationId`] and knows nothing about content ids, grants or leases.
//! The state store decides which generation is attached to which content
//! id. So a backend never deletes or serves bytes by content id, and a
//! later backend, such as S3, needs only these few operations.

#[cfg(unix)]
mod fs;

use std::future::Future;

#[cfg(unix)]
pub use fs::FsBackend;

use crate::{GenerationId, StorageError};

/// A store of byte generations, keyed by generation id.
///
/// Contract:
///
/// - A staged generation is never readable through
///   [`read_range`](Self::read_range) while it is incomplete.
///   [`StagedWriter::make_durable`] publishes it, complete, under its
///   final name, and from that moment it may be readable, before
///   `make_durable` returned. A crash before the publish leaves at most a
///   temporary copy, which [`list`](Self::list) reports and
///   [`delete`](Self::delete) removes. A crash after the publish and
///   before `make_durable` returned may leave the complete generation
///   readable after the restart, or leave none.
/// - After `make_durable` returned successfully, the bytes survive a
///   crash. So the provider awaits a successful `make_durable` before it
///   completes the reservation (section 10.3 step 1). Until a step
///   attaches the generation, the provider serves none of its bytes,
///   whatever the backend would read.
/// - A publish never replaces a generation published before under the
///   same id: `make_durable` fails instead.
/// - [`delete`](Self::delete) removes both the temporary and the durable
///   copy, and succeeds if neither exists. A publish that runs at the
///   same time either fails or publishes before the delete removes it.
/// - A publish makes readable exactly the bytes its writer wrote and
///   synced, or fails and leaves nothing under the final name.
/// - A published generation is immutable: its size and bytes never change
///   until it is deleted. So [`size`](Self::size) and every range read of
///   one generation agree, and a range checked against the size the
///   provider stored stays valid.
/// - The provider needs exclusive control of where the backend keeps the
///   bytes. Nothing else creates, replaces or changes them. A backend
///   that cannot keep others out must detect their changes and fail.
pub trait StorageBackend: Send + Sync + 'static {
    /// The writer of one staged generation.
    type Writer: StagedWriter;

    /// Creates a new staged generation with no bytes. Fails if the
    /// generation already exists in any form.
    fn create(
        &self,
        generation: GenerationId,
    ) -> impl Future<Output = Result<Self::Writer, StorageError>> + Send;

    /// Reads `len` bytes of a durable generation, starting at `offset`.
    /// Fails if the generation has fewer bytes, and with
    /// [`StorageError::MissingGeneration`] if it does not exist or is
    /// still staged.
    fn read_range(
        &self,
        generation: GenerationId,
        offset: u64,
        len: usize,
    ) -> impl Future<Output = Result<Vec<u8>, StorageError>> + Send;

    /// The number of bytes of a published generation. Fails with
    /// [`StorageError::MissingGeneration`] if it does not exist or is
    /// still staged.
    fn size(
        &self,
        generation: GenerationId,
    ) -> impl Future<Output = Result<u64, StorageError>> + Send;

    /// Deletes every copy of a generation, durable or temporary.
    fn delete(
        &self,
        generation: GenerationId,
    ) -> impl Future<Output = Result<(), StorageError>> + Send;

    /// Every generation the backend holds in any form, for restart
    /// recovery.
    fn list(&self) -> impl Future<Output = Result<Vec<GenerationId>, StorageError>> + Send;
}

/// Writes the bytes of one staged generation.
///
/// Dropping a writer without [`make_durable`](Self::make_durable) leaves
/// a temporary copy that is never readable. Delete it with
/// [`StorageBackend::delete`].
pub trait StagedWriter: Send + 'static {
    /// Appends bytes.
    fn append(&mut self, bytes: &[u8]) -> impl Future<Output = Result<(), StorageError>> + Send;

    /// Publishes the bytes under the generation id and makes them durable.
    /// They may be readable from the publish on, before this returns.
    ///
    /// Fails with [`StorageError::MissingGeneration`] if the staged
    /// generation was deleted while it was written, and with
    /// [`StorageError::Io`] if a generation with this id was published
    /// before. It never replaces one.
    fn make_durable(self) -> impl Future<Output = Result<(), StorageError>> + Send;
}
