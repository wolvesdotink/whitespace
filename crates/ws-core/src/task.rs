//! Work a module runs in the background of the worker, beside the outbox
//! dispatcher.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use crate::AppState;

type TaskFuture = Pin<Box<dyn Future<Output = ()> + Send + 'static>>;
type ErasedTask = Arc<dyn Fn(AppState, CancellationToken) -> TaskFuture + Send + Sync>;

/// A loop a module runs in the worker until shutdown, such as the review
/// of comments. The worker starts each task of each module once, with the
/// handler state and its shutdown token, and waits for it to return after
/// the token is cancelled.
///
/// A task must converge like an event handler: the worker may stop it at
/// any await point, and two workers run it at once. It keeps its queue in
/// its module's own tables, so a task that stopped picks up where the
/// last committed transaction left off.
#[derive(Clone)]
pub struct Task {
    name: &'static str,
    run: ErasedTask,
}

impl Task {
    /// A task named `name` that runs `f`. `name` is for the log.
    pub fn new<F, Fut>(name: &'static str, f: F) -> Self
    where
        F: Fn(AppState, CancellationToken) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        Self {
            name,
            run: Arc::new(move |state, shutdown| Box::pin(f(state, shutdown))),
        }
    }

    /// The task's name.
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// Runs the task until it returns.
    pub fn run(
        &self,
        state: AppState,
        shutdown: CancellationToken,
    ) -> impl Future<Output = ()> + Send + 'static {
        (self.run)(state, shutdown)
    }
}

impl fmt::Debug for Task {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Task")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}
