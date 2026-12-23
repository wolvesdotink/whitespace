//! Work a module runs in the background of the worker, beside the outbox
//! dispatcher.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::AppState;

type TaskFuture = Pin<Box<dyn Future<Output = TaskExit> + Send + 'static>>;
type ErasedTask = Arc<dyn Fn(AppState, CancellationToken) -> TaskFuture + Send + Sync>;

/// How a task ended, as it tells the worker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskExit {
    /// The module has nothing to run in this process, such as the review
    /// of comments when no reviewer is configured. The task returns this at
    /// once, and the worker goes on without it.
    NothingToRun,
    /// The task saw its shutdown token cancelled and stopped.
    ShutDown,
}

/// A loop a module runs in the worker until shutdown, such as the review
/// of comments. The worker starts each task of each module once, with the
/// handler state and its shutdown token, and waits for it to return after
/// the token is cancelled.
///
/// The contract with the worker:
///
/// - A task runs until its token is cancelled, then returns
///   [`TaskExit::ShutDown`].
/// - A task that has nothing to run returns [`TaskExit::NothingToRun`].
/// - Anything else is a fault: a task that panics, or returns
///   [`TaskExit::ShutDown`] while its token is not cancelled. The worker
///   logs the module and the task, stops, and exits with a status other
///   than 0, so that its supervisor starts it again. A task must therefore
///   handle the failures it can recover from, such as a database error in
///   one round, itself.
/// - The worker waits a bounded time for a task after the token is
///   cancelled, and then drops it at its next await point.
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
        Fut: Future<Output = TaskExit> + Send + 'static,
    {
        Self {
            name,
            run: Arc::new(move |state, shutdown| Box::pin(f(state, shutdown))),
        }
    }

    /// A task named `name` that runs `round` at once and then every
    /// `interval`. It logs why a round failed, which names no person, and
    /// goes on with the next.
    pub fn every<F, Fut>(name: &'static str, interval: Duration, round: F) -> Self
    where
        F: Fn(AppState) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), String>> + Send + 'static,
    {
        let round = Arc::new(round);
        Self::new(name, move |state, shutdown| {
            let round = Arc::clone(&round);
            async move {
                loop {
                    tokio::select! {
                        () = shutdown.cancelled() => return TaskExit::ShutDown,
                        done = round(state.clone()) => if let Err(why) = done {
                            tracing::warn!(task = name, why, "a round of a task failed");
                        },
                    }
                    tokio::select! {
                        () = shutdown.cancelled() => return TaskExit::ShutDown,
                        () = tokio::time::sleep(interval) => {}
                    }
                }
            }
        })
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
    ) -> impl Future<Output = TaskExit> + Send + 'static {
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
