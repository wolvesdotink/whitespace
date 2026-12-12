//! The end signal of open downloads: how the provider tells a download,
//! synchronously, that its object stopped being served.
//!
//! # Where the signal is set
//!
//! Each place that sets the signal or deletes bytes, with where the
//! signal comes relative to the step being durable and to the deletion
//! of the bytes. Bytes are deleted only by `Provider::delete_listed` and
//! by the recovery's deletion of unnamed generations, and both set the
//! signal before they delete, so no deletion by this provider instance
//! starts before it set the signals in its own registry. A registry holds
//! the downloads of one provider instance. Another process that shares
//! the state store sets only the signals in its own registry, so it can
//! delete the bytes of a download that this instance serves; that
//! download learns of it from its own checks.
//!
//! - Delisting, `Provider::delist`: after the delisting commits, in its
//!   task; its own deletion follows and sets it again.
//! - Entries of a delist page: after each entry commits, in the page's
//!   task; the deletions run after the cursor is stored and set it again.
//! - Sweep decision: after the decision commits, before its deletion,
//!   which sets it again.
//! - Upload step 2 that ends an expired object: after step 2 commits; the
//!   old bytes are deleted later by a cleanup, which sets it again.
//! - Lease acceptance that ends an expired object: after the acceptance
//!   commits; a later cleanup deletes the bytes and sets it again.
//! - Recovery: after a pending record's step commits for an object it
//!   ends; the deletion of an unnamed generation sets it after the check
//!   that nothing names the generation and before the bytes go.
//! - `Provider::delete_listed`, every cleanup of a listed generation:
//!   after it read that the generation is detached, which is durable,
//!   and before it takes the backend fence and deletes the bytes.
//! - Expiry watch and recheck, `Download::ended`: when a fresh read finds
//!   the object no longer served. Before deleting the generation's bytes,
//!   a sweep sets the end signals in its own provider instance's
//!   registry.
//! - State store error, in `Download::ended` and in
//!   `Download::next_chunk`: when the read fails; it deletes nothing.
//! - Check before a chunk, `Download::next_chunk`: when the check finds
//!   the object no longer served or the bytes missing. The deleting
//!   instance signals its own registry before deleting bytes. A download
//!   in another instance can discover the deletion through its own check.
//!
//! # Locks
//!
//! A signal's callbacks run under the signal's own lock, with no lock of
//! the registry held. The transport's callback takes the connection's
//! lock, so the only nesting is the signal's lock, then the connection's
//! lock; nothing that holds the connection's lock takes a signal's lock or
//! calls into the provider. No caller of [`Downloads::ended`] or of
//! [`EndSignal::set`] has a state store transaction open: each calls it
//! after the state store call returned, and every transaction ends inside
//! that call. The recovery's deletion of an unnamed generation holds the
//! backend fence of that generation while it sets the signal; the
//! callbacks take no fence, and they wait at most for one transport call
//! of a connection, which does not block.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use crate::GenerationId;

/// A callback that a transport registers on a download, see
/// [`Download::on_end`](crate::Download::on_end).
type Callback = Box<dyn FnOnce() + Send>;

/// The open downloads of a provider, by the generation each serves.
///
/// A step that detaches a generation sets the end signal of every open
/// download of that generation, right after the step is durable, see
/// [`Downloads::ended`].
#[derive(Default)]
pub(crate) struct Registry {
    by_generation: HashMap<GenerationId, HashMap<u64, Weak<EndSignal>>>,
    /// The id of the next signal.
    next_id: u64,
    /// Counts the calls of [`Downloads::ended`]. A download reads it before
    /// its serving check and again when it registers, to learn whether a
    /// detach may have come between, see [`Downloads::register`].
    epoch: u64,
}

/// The shared registry of a provider and its clones.
#[derive(Clone, Default)]
pub(crate) struct Downloads(Arc<Mutex<Registry>>);

impl Downloads {
    fn lock(&self) -> MutexGuard<'_, Registry> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The current epoch, which a download reads before its serving check.
    pub(crate) fn epoch(&self) -> u64 {
        self.lock().epoch
    }

    /// Registers a download of `generation` whose serving check started
    /// at `epoch`. Returns its signal, and whether a detach was signalled
    /// since `epoch`: the download must then check again that its object
    /// is served, since that detach may have come after its serving check
    /// read the state and before this registration.
    ///
    /// The registration and a call of [`ended`](Self::ended) are ordered
    /// by the registry's lock. A detach whose call comes after the
    /// registration finds the signal; one whose call comes before changes
    /// the epoch.
    pub(crate) fn register(&self, generation: GenerationId, epoch: u64) -> (Arc<EndSignal>, bool) {
        let mut registry = self.lock();
        let id = registry.next_id;
        registry.next_id = registry.next_id.wrapping_add(1);
        let signal = Arc::new(EndSignal {
            generation,
            id,
            registry: self.clone(),
            state: Mutex::new(EndState::default()),
            ended: tokio::sync::watch::Sender::new(false),
        });
        registry
            .by_generation
            .entry(generation)
            .or_default()
            .insert(id, Arc::downgrade(&signal));
        let missed = registry.epoch != epoch;
        (signal, missed)
    }

    /// Sets the end signal of every open download of `generation`, which
    /// a step of this provider has just detached durably. Runs each
    /// download's callbacks before it returns, with no lock of the
    /// provider held.
    pub(crate) fn ended(&self, generation: GenerationId) {
        let signals: Vec<Arc<EndSignal>> = {
            let mut registry = self.lock();
            registry.epoch = registry.epoch.wrapping_add(1);
            registry
                .by_generation
                .get(&generation)
                .map(|open| open.values().filter_map(Weak::upgrade).collect())
                .unwrap_or_default()
        };
        // The registry's lock is free here, so a signal whose last clone
        // goes at the end of this loop can unregister itself.
        for signal in signals {
            signal.set();
        }
    }
}

/// What the lock of an [`EndSignal`] guards.
#[derive(Default)]
struct EndState {
    set: bool,
    callbacks: Vec<Callback>,
}

/// The end signal of one open download. Once set, it stays set.
///
/// The download, its [`ended`](crate::Download::ended) futures and
/// whoever holds those share it. It stays in the provider's registry
/// until the last of them is gone, so a transport that still holds an
/// `ended` future after it dropped the download keeps hearing of a detach.
pub(crate) struct EndSignal {
    generation: GenerationId,
    id: u64,
    registry: Downloads,
    state: Mutex<EndState>,
    /// Becomes true once the signal is set and its callbacks ran, for the
    /// futures that wait on it.
    ended: tokio::sync::watch::Sender<bool>,
}

impl EndSignal {
    fn lock(&self) -> MutexGuard<'_, EndState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sets the signal and runs every registered callback, unless it was
    /// set before. The callbacks run under the signal's own lock, which
    /// nothing else of the provider takes, so a second caller, or a
    /// registration, waits until they returned: every call of this
    /// returns only after the callbacks ran.
    pub(crate) fn set(&self) {
        let mut state = self.lock();
        if state.set {
            return;
        }
        state.set = true;
        for callback in std::mem::take(&mut state.callbacks) {
            callback();
        }
        drop(state);
        self.ended.send_replace(true);
    }

    /// Registers `callback`, to run when the signal is set, or runs it at
    /// once if the signal is set already.
    pub(crate) fn on_end(&self, callback: Callback) {
        let mut state = self.lock();
        if state.set {
            drop(state);
            callback();
        } else {
            state.callbacks.push(callback);
        }
    }

    /// Whether the signal is set.
    pub(crate) fn is_set(&self) -> bool {
        self.lock().set
    }

    /// Ends once the signal is set and its callbacks ran.
    pub(crate) async fn wait(&self) {
        let mut ended = self.ended.subscribe();
        // The sender lives in `self`, so the wait never fails.
        let _ = ended.wait_for(|set| *set).await;
    }
}

impl Drop for EndSignal {
    fn drop(&mut self) {
        let mut registry = self.registry.lock();
        if let Some(open) = registry.by_generation.get_mut(&self.generation) {
            open.remove(&self.id);
            if open.is_empty() {
                registry.by_generation.remove(&self.generation);
            }
        }
    }
}
