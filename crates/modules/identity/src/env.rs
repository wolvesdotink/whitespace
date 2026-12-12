//! What the routes, the verifier and the store share: the system clock and,
//! in tests, the hooks.

use std::sync::Arc;
use std::time::Duration;

use ws_protocol::UnixTime;

use crate::clock::Clock;

/// How long an account deletion waits for a lock by default: five seconds.
/// An export holds the account's standing lock for its whole run, every
/// other lock holder for one short transaction.
pub(crate) const DELETION_LOCK_TIMEOUT: Duration = Duration::from_secs(5);

/// The limits of an export. Tests change them, the hub uses the defaults.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ExportLimits {
    /// How long an export may take from the moment the route accepted the
    /// request: 15 minutes. It covers taking the locks and writing the
    /// whole bundle, so it also bounds how long an export can make a
    /// deletion of the account wait.
    pub(crate) deadline: Duration,
    /// The largest plaintext of one sealed chunk.
    pub(crate) chunk_len: usize,
    /// How many sealed chunks wait for the reader at most.
    pub(crate) channel_chunks: usize,
    /// How long a statement of the export waits for a lock: five seconds.
    /// Only a deletion holds the account's row for long.
    pub(crate) lock_timeout: Duration,
}

impl Default for ExportLimits {
    fn default() -> Self {
        Self {
            deadline: Duration::from_secs(15 * 60),
            chunk_len: 32 * 1024,
            channel_chunks: 8,
            lock_timeout: Duration::from_secs(5),
        }
    }
}

/// The system clock, the deletion's lock timeout, the export limits and,
/// in this crate's unit tests, the hooks.
#[derive(Clone)]
pub(crate) struct Env {
    clock: Arc<dyn Clock>,
    /// How long an account deletion waits for any one lock before it gives
    /// up with `account_busy`.
    deletion_lock_timeout: Duration,
    /// The limits of an export.
    pub(crate) export: ExportLimits,
    #[cfg(test)]
    hooks: Option<Arc<dyn crate::hooks::Hooks>>,
}

impl Env {
    pub(crate) fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            deletion_lock_timeout: DELETION_LOCK_TIMEOUT,
            export: ExportLimits::default(),
            #[cfg(test)]
            hooks: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_hooks(mut self, hooks: Arc<dyn crate::hooks::Hooks>) -> Self {
        self.hooks = Some(hooks);
        self
    }

    #[cfg(test)]
    pub(crate) fn with_deletion_lock_timeout(mut self, timeout: Duration) -> Self {
        self.deletion_lock_timeout = timeout;
        self
    }

    /// The deletion's lock timeout as a value of the `lock_timeout`
    /// setting. At least one millisecond: zero would mean no timeout.
    pub(crate) fn deletion_lock_timeout(&self) -> String {
        let millis = self.deletion_lock_timeout.as_millis().clamp(1, 3_600_000);
        format!("{millis}ms")
    }

    /// The system time. Not the hub clock, see `store::hub_clock`.
    pub(crate) fn now(&self) -> UnixTime {
        self.clock.now()
    }

    #[cfg(test)]
    pub(crate) async fn reached(&self, point: crate::hooks::Point) {
        if let Some(hooks) = &self.hooks {
            hooks.reached(point).await;
        }
    }
}
