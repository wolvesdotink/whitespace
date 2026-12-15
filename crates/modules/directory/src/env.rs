//! What the routes, the [`SignedDirectory`](crate::SignedDirectory) and the
//! store share. Today that is only the test hooks, in this crate's unit
//! tests. The module has no clock of its own: every time it signs comes
//! from the hub clock of the identity module, through
//! [`ws_core::KeyDirectory`], so an answered at compares with the R and
//! the certified at of the same clock.

/// The test hooks, in this crate's unit tests, and nothing otherwise.
#[derive(Clone, Default)]
pub(crate) struct Env {
    #[cfg(test)]
    hooks: Option<std::sync::Arc<dyn crate::hooks::Hooks>>,
}

impl Env {
    #[cfg(test)]
    pub(crate) fn with_hooks(mut self, hooks: std::sync::Arc<dyn crate::hooks::Hooks>) -> Self {
        self.hooks = Some(hooks);
        self
    }

    #[cfg(test)]
    pub(crate) async fn reached(&self, point: crate::hooks::Point) {
        if let Some(hooks) = &self.hooks {
            hooks.reached(point).await;
        }
    }
}
