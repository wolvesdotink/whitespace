//! Where the bytes live: the `StorageBackend` seam.
//!
//! A backend stores storage generations (section 10.4) by
//! [`GenerationId`] and knows nothing about content ids, grants or leases.
//! The state store decides which generation is attached to which content
//! id. So a backend never deletes or serves bytes by content id.

mod exclusive;
#[cfg(unix)]
mod fs;
mod s3;

use std::future::Future;

pub use exclusive::Fence;
#[cfg(unix)]
pub use fs::{FsBackend, FsClaim};
pub use s3::{ClaimTimings, S3Backend, S3Claim, S3Writer};

use crate::{GenerationId, StorageError};

/// The default of [`StorageBackend::READ_LEN`]. Reads of 1 MiB would save
/// statements of the check before each, but take four times the memory.
pub const CHUNK_LEN: usize = 256 * 1024;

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
/// - A backend that cannot tell whether it holds a generation, because its
///   storage does not answer, fails with [`StorageError::Unavailable`] and
///   never with [`StorageError::MissingGeneration`]: the provider detaches
///   a missing generation for good.
/// - Every generation has a fence, which [`fence`](Self::fence) waits
///   for. A fence excludes every other holder of the fence of the same
///   generation, in every process that uses the backend's bytes, and it
///   does not depend on the state store: it stays held when a database
///   session ends. [`create`](Self::create) and [`delete`](Self::delete)
///   take the fence by value, so nobody calls them without it, and they
///   keep it held until their work on the bytes ended, even if their
///   future is dropped before that. Fences of two generations may share
///   a lock, so holders of different generations may wait for each other,
///   but never for long: a holder of a fence waits for no database lock.
///   [`try_fence`](Self::try_fence) takes a fence only if nobody holds
///   its lock, without waiting.
/// - One provider at a time uses a backend. [`claim`](Self::claim) gives
///   the claim to the first caller and refuses every other caller until
///   that claim is released, also callers that use a clone of the backend
///   object. A claim is released once its guard is dropped and every
///   backend job that started while it was held ended, also a job whose
///   future was dropped and that still runs, such as a blocking job of a
///   runtime that shut down. Then the backend drops the [`ClaimSignal`]
///   of the claim. A [`Provider`](crate::Provider) holds the claim for as
///   long as any clone of it lives, so a second provider, whose restart
///   recovery would delete the reservations and staged files of the
///   first, cannot start next to it or next to a job of it.
///
/// # Why the fence
///
/// The staging step creates a generation while its state store
/// transaction holds the grant id lock. If the database session of that
/// transaction ends, the database releases the lock, and a step that
/// removes the record can list the generation, delete its bytes and
/// forget it before the creation runs. The fence closes that gap without
/// the database: the staging step waits for the fence, confirms with a
/// read on its own session that the session still holds its locks, and
/// creates the generation while it holds the fence. Every deletion waits
/// for the fence first. So a deletion either comes first, and the read
/// then fails and nothing is created, or waits until the creation ended,
/// and then deletes what it created.
pub trait StorageBackend: Send + Sync + 'static {
    /// The writer of one staged generation.
    type Writer: StagedWriter;

    /// The fence of one generation, held until dropped. See the contract
    /// above.
    type Fence: Send + 'static;

    /// The guard of one provider's claim on the backend, whose release
    /// conditions are defined by [`Self::claim`].
    type Claim: Send + Sync + 'static;

    /// How many bytes a download reads at once, and restart recovery when
    /// it verifies staged bytes again. Each open download can hold this
    /// much in memory while its reader is slow: at the default, the 4096
    /// downloads that `ws-storage-http` serves at once unless configured
    /// otherwise take 1 GiB. A backend where each read costs a round trip
    /// asks for more, and its operator for fewer downloads.
    const READ_LEN: usize = CHUNK_LEN;

    /// Claims the backend for one provider. Fails with
    /// [`StorageError::BackendClaimed`] while a claim on this backend
    /// object or on any clone of it is held. Returns the guard of the
    /// claim and a [`ClaimReleased`] that ends once the claim is
    /// released: once the guard is dropped and every backend job that
    /// started while the claim was held ended.
    fn claim(&self) -> Result<(Self::Claim, ClaimReleased), StorageError>;

    /// Waits for the fence of `generation` and takes it.
    fn fence(
        &self,
        generation: GenerationId,
    ) -> impl Future<Output = Result<Self::Fence, StorageError>> + Send;

    /// Takes the fence of `generation` if nobody holds its lock, without
    /// waiting. Returns `None` if somebody does, which may be the holder
    /// of the fence of another generation that shares the lock.
    fn try_fence(&self, generation: GenerationId) -> Result<Option<Self::Fence>, StorageError>;

    /// Creates a new staged generation with no bytes, holding `fence`
    /// until the creation ended. Fails if the generation already exists
    /// in any form, or if `fence` is not the fence of `generation` that
    /// this backend, or a clone of it, issued.
    fn create(
        &self,
        generation: GenerationId,
        fence: Self::Fence,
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

    /// The [`size`](Self::size) of each of `generations`, in their order,
    /// or `None` for one that `size` calls missing. A lease asks for all
    /// its objects at once, up to 2048, while it holds their database
    /// locks. So a backend where each answer costs a round trip asks for
    /// several at a time. The default asks for one after the other.
    fn sizes(
        &self,
        generations: &[GenerationId],
    ) -> impl Future<Output = Result<Vec<Option<u64>>, StorageError>> + Send {
        async move {
            let mut sizes = Vec::with_capacity(generations.len());
            for generation in generations {
                sizes.push(match self.size(*generation).await {
                    Ok(size) => Some(size),
                    Err(StorageError::MissingGeneration(_)) => None,
                    Err(error) => return Err(error),
                });
            }
            Ok(sizes)
        }
    }

    /// Deletes every copy of a generation, durable or temporary, holding
    /// `fence` until the deletion ended. Fails if `fence` is not the fence
    /// of `generation` that this backend, or a clone of it, issued.
    fn delete(
        &self,
        generation: GenerationId,
        fence: Self::Fence,
    ) -> impl Future<Output = Result<(), StorageError>> + Send;

    /// Every generation the backend holds in any form, for restart
    /// recovery.
    fn list(&self) -> impl Future<Output = Result<Vec<GenerationId>, StorageError>> + Send;
}

/// Ends the wait of every [`ClaimReleased`] made from it when it is
/// dropped. A backend keeps the signal of a claim until the claim is
/// released, see [`StorageBackend::claim`].
#[derive(Debug)]
pub struct ClaimSignal(tokio::sync::watch::Sender<()>);

impl Default for ClaimSignal {
    fn default() -> Self {
        Self::new()
    }
}

impl ClaimSignal {
    /// A signal that has not ended yet.
    pub fn new() -> Self {
        Self(tokio::sync::watch::Sender::new(()))
    }

    /// A wait that ends when this signal is dropped.
    pub fn released(&self) -> ClaimReleased {
        ClaimReleased(self.0.subscribe())
    }
}

/// Waits until a backend claim is released, see
/// [`StorageBackend::claim`]. Clones wait for the same claim.
#[derive(Debug, Clone)]
pub struct ClaimReleased(tokio::sync::watch::Receiver<()>);

impl ClaimReleased {
    /// Ends once the [`ClaimSignal`] this was made from is dropped. Needs
    /// no runtime of its own.
    pub async fn wait(mut self) {
        // Nothing is ever sent, so this ends when the sender is dropped.
        while self.0.changed().await.is_ok() {}
    }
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
