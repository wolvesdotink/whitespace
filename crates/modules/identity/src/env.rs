//! What the routes, the verifier and the store share: the system clock and,
//! in tests, the hooks.

use std::sync::Arc;

use ws_protocol::UnixTime;

use crate::clock::Clock;

/// The system clock and, with the `test-hooks` feature, the hooks.
#[derive(Clone)]
pub(crate) struct Env {
    clock: Arc<dyn Clock>,
    #[cfg(feature = "test-hooks")]
    hooks: Option<Arc<dyn crate::hooks::Hooks>>,
}

impl Env {
    pub(crate) fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            #[cfg(feature = "test-hooks")]
            hooks: None,
        }
    }

    #[cfg(feature = "test-hooks")]
    pub(crate) fn with_hooks(mut self, hooks: Arc<dyn crate::hooks::Hooks>) -> Self {
        self.hooks = Some(hooks);
        self
    }

    /// The system time. Not the hub clock, see `store::hub_clock`.
    pub(crate) fn now(&self) -> UnixTime {
        self.clock.now()
    }

    #[cfg(feature = "test-hooks")]
    pub(crate) async fn reached(&self, point: crate::hooks::Point) {
        if let Some(hooks) = &self.hooks {
            hooks.reached(point).await;
        }
    }
}
