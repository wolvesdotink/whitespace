//! The system time, injected so that tests control it.
//!
//! This is not the provider clock of section 10.3. The provider clock is
//! the larger of this time and the largest value stored durably, and lives
//! in the [`StateStore`](crate::StateStore), so that it never goes back and
//! every process of one provider shares it.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use ws_protocol::UnixTime;

/// A source of the system time, in seconds since the Unix epoch.
pub trait SystemClock: Send + Sync + 'static {
    /// The current system time. It may go back.
    fn now(&self) -> UnixTime;
}

/// The operating system's clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct OsClock;

impl SystemClock for OsClock {
    fn now(&self) -> UnixTime {
        // A clock before 1970 reads as 0. The provider clock then keeps
        // the last stored value, which is the safe direction.
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        UnixTime::from_secs(secs)
    }
}

/// A clock that a test sets by hand. Clones share the same time.
#[derive(Debug, Clone, Default)]
pub struct ManualClock(Arc<AtomicU64>);

impl ManualClock {
    /// A clock that reads `now` until it is set again.
    pub fn new(now: UnixTime) -> Self {
        Self(Arc::new(AtomicU64::new(now.as_secs())))
    }

    /// Sets the time, forwards or back.
    pub fn set(&self, now: UnixTime) {
        self.0.store(now.as_secs(), Ordering::SeqCst);
    }

    /// Moves the time by `secs`, saturating at the largest value.
    pub fn advance(&self, secs: u64) {
        let now = self.now().saturating_add(secs);
        self.set(now);
    }
}

impl SystemClock for ManualClock {
    fn now(&self) -> UnixTime {
        UnixTime::from_secs(self.0.load(Ordering::SeqCst))
    }
}
