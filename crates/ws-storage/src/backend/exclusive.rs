//! What keeps the users of one backend object apart, in this process: the
//! fences of the generations and the claim of a provider. A backend that
//! uses these keeps every other backend object off its bytes itself.

use std::io::ErrorKind;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use tokio::sync::OwnedMutexGuard;

use super::{ClaimReleased, ClaimSignal};
use crate::{GenerationId, StorageError};

/// How many mutexes the fences of a backend share.
const FENCES: usize = 64;

/// The fences of one backend: a fixed array of Tokio mutexes, one picked by
/// a hash of the generation id. Two generations that share a mutex only
/// wait for each other.
#[derive(Debug)]
pub(super) struct Fences(Box<[Arc<tokio::sync::Mutex<()>>]>);

impl Fences {
    pub(super) fn new() -> Self {
        Self((0..FENCES).map(|_| Arc::default()).collect())
    }

    /// Waits for the fence of `generation`.
    pub(super) async fn take(&self, generation: GenerationId) -> Fence {
        let mutex = Arc::clone(self.mutex(generation));
        Fence {
            generation,
            guard: mutex.lock_owned().await,
        }
    }

    /// Takes the fence of `generation` if its mutex is free.
    pub(super) fn try_take(&self, generation: GenerationId) -> Option<Fence> {
        let mutex = Arc::clone(self.mutex(generation));
        let guard = mutex.try_lock_owned().ok()?;
        Some(Fence { generation, guard })
    }

    /// Fails unless `fence` is the fence of `generation` that this backend,
    /// or a clone of it, issued: it guards this backend's mutex of the
    /// generation.
    pub(super) fn check(
        &self,
        fence: &Fence,
        generation: GenerationId,
    ) -> Result<(), StorageError> {
        let what = if fence.generation != generation {
            "the fence belongs to another generation"
        } else if !Arc::ptr_eq(OwnedMutexGuard::mutex(&fence.guard), self.mutex(generation)) {
            "the fence belongs to another backend"
        } else {
            return Ok(());
        };
        Err(StorageError::Io {
            what,
            source: ErrorKind::InvalidInput.into(),
        })
    }

    fn mutex(&self, generation: GenerationId) -> &Arc<tokio::sync::Mutex<()>> {
        let folded = generation.as_bytes().iter().fold(0usize, |acc, byte| {
            acc.wrapping_mul(31).wrapping_add(usize::from(*byte))
        });
        &self.0[folded % FENCES]
    }
}

/// The fence of one generation, see the
/// [`StorageBackend`](super::StorageBackend) contract. Held until dropped.
#[derive(Debug)]
pub struct Fence {
    generation: GenerationId,
    guard: OwnedMutexGuard<()>,
}

/// The claim of a provider on one backend and its clones. It is held while
/// the [`ClaimHold`] of the current claim lives.
#[derive(Debug, Default)]
pub(super) struct Claims(Mutex<Weak<ClaimHold>>);

/// What keeps a claim held: the claim and every job that started while it
/// was held own a share. Dropping the last share drops the signal, which
/// ends the wait of [`ClaimReleased`].
#[derive(Debug)]
pub(super) struct ClaimHold {
    _signal: ClaimSignal,
}

impl Claims {
    /// Takes the claim, or fails with [`StorageError::BackendClaimed`].
    pub(super) fn claim(&self) -> Result<(Arc<ClaimHold>, ClaimReleased), StorageError> {
        let mut claim = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if claim.upgrade().is_some() {
            return Err(StorageError::BackendClaimed);
        }
        let signal = ClaimSignal::new();
        let released = signal.released();
        let hold = Arc::new(ClaimHold { _signal: signal });
        *claim = Arc::downgrade(&hold);
        Ok((hold, released))
    }

    /// A share of the hold of the current claim, if one is held, for a job
    /// to keep until it returns.
    #[cfg(unix)]
    pub(super) fn hold(&self) -> Option<Arc<ClaimHold>> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .upgrade()
    }
}
