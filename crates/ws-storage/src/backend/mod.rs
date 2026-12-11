//! Where the bytes live: the `StorageBackend` seam.
//!
//! A backend stores storage generations (section 10.4) by
//! [`GenerationId`] and knows nothing about content ids, grants or leases.
//! The state store decides which generation is attached to which content
//! id. So a backend never deletes or serves bytes by content id, and a
//! later backend, such as S3, needs only these few operations.

mod fs;

use std::future::Future;

pub use fs::FsBackend;

use crate::{GenerationId, StorageError};

/// A store of byte generations, keyed by generation id.
///
/// Contract:
///
/// - Bytes of a staged generation are never readable through
///   [`read_range`](Self::read_range) before
///   [`StagedWriter::make_durable`] returned. A crash before that leaves
///   at most a temporary copy, which [`list`](Self::list) reports and
///   [`delete`](Self::delete) removes.
/// - After `make_durable` returned, the bytes survive a crash.
/// - [`delete`](Self::delete) removes both the temporary and the durable
///   copy, and succeeds if neither exists.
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

    /// Makes the bytes durable and readable under the generation id.
    ///
    /// Fails with [`StorageError::MissingGeneration`] if the staged
    /// generation was deleted while it was written.
    fn make_durable(self) -> impl Future<Output = Result<(), StorageError>> + Send;
}
