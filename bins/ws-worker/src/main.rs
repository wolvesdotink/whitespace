//! The Whitespace worker: delivers outbox events to the handlers of every
//! module, and runs the tasks of every module, such as the review of
//! comments, until SIGTERM or Ctrl-C.
//!
//! It reads the shared settings from `ws_app::config::CommonConfig` and
//! nothing else. At startup it migrates the database, like the API server
//! (see the `ws_app` docs for why both do), then runs the ws-core
//! dispatcher.
//!
//! A shutdown signal during startup stops the startup work at once, even
//! while migrating waits for another process's migration lock. The worker
//! closes the pool and exits with status 0.
//!
//! On a shutdown signal while running, the dispatcher gets its handler
//! timeout (30 seconds) plus [`SHUTDOWN_MARGIN`] (10 seconds) to finish its
//! current round, and the tasks the same time to return. After that the
//! worker stops the round and the tasks where they are. Then
//! it closes the pool, which takes at most [`POOL_CLOSE_TIMEOUT`] (5
//! seconds), and exits with status 0. So the worker exits at most 45
//! seconds after the signal.

#![expect(
    clippy::print_stderr,
    reason = "a command-line program: startup errors go to stderr before logging is set up"
)]

use std::process::ExitCode;
use std::time::Duration;

use tracing::{info, warn};
use ws_app::config::{CommonConfig, Vars};
use ws_core::{Dispatcher, DispatcherConfig};

/// How long the pool may take to close after the dispatcher stopped.
const POOL_CLOSE_TIMEOUT: Duration = Duration::from_secs(5);

/// After a shutdown signal, the dispatcher's current round gets its
/// handler timeout plus this margin to finish. The margin covers the
/// queries around the handlers. The handler timeout bounds the handlers,
/// but nothing bounds those queries when the database stalls.
const SHUTDOWN_MARGIN: Duration = Duration::from_secs(10);

fn main() -> ExitCode {
    if std::env::args().len() > 1 {
        eprintln!("usage: ws-worker\nThe worker takes no arguments, only environment variables.");
        return ExitCode::from(2);
    }
    let config = match CommonConfig::from_vars(&Vars::from_process()) {
        Ok(config) => config,
        Err(err) => {
            eprintln!("ws-worker: invalid configuration: {err}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(err) = ws_app::init_logging(config.log_format, &config.log_filter) {
        eprintln!("ws-worker: cannot set up logging: {err}");
        return ExitCode::FAILURE;
    }
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(err) => {
            tracing::error!(error = %err, "cannot start the async runtime");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run(config)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            tracing::error!(error = %err, "ws-worker failed");
            ExitCode::FAILURE
        }
    }
}

async fn run(config: CommonConfig) -> Result<(), Box<dyn std::error::Error>> {
    let shutdown = ws_app::listen_for_shutdown()?;
    let registry = ws_app::registry()?;
    let connected = tokio::select! {
        () = shutdown.cancelled() => None,
        pool = ws_app::connect(&config, "ws-worker") => Some(pool?),
    };
    let Some(pool) = connected else {
        info!("stopped");
        return Ok(());
    };
    // Dropping the migration future closes its connection, which releases
    // the migration lock if it held it.
    let migrated = tokio::select! {
        () = shutdown.cancelled() => false,
        result = registry.migrate(&pool) => {
            result?;
            true
        }
    };

    if migrated {
        let dispatcher_config = DispatcherConfig::default();
        let grace = dispatcher_config
            .handler_timeout
            .saturating_add(SHUTDOWN_MARGIN);
        let state = ws_app::handler_state(pool.clone());
        let dispatcher = Dispatcher::new(state.clone(), &registry, dispatcher_config)?;
        // Each module task runs on its own until the shutdown signal. The
        // set aborts every task still running when it is dropped.
        let mut tasks = tokio::task::JoinSet::new();
        for (module, task) in registry.tasks() {
            info!(module, task = task.name(), "starting a module task");
            tasks.spawn(task.run(state.clone(), shutdown.clone()));
        }
        let work = async {
            tokio::join!(dispatcher.run(shutdown.clone()), async {
                while tasks.join_next().await.is_some() {}
            });
        };
        let deadline = async {
            shutdown.cancelled().await;
            tokio::time::sleep(grace).await;
        };
        tokio::select! {
            () = work => {}
            // Dropping the dispatcher's future cancels its round, including
            // any handlers still running. Deliveries it claimed and did not
            // record keep their claim until the lease runs out. Then a
            // dispatcher retries them, as after a crash. That is what the
            // leases are for. A module task returns as soon as the signal
            // comes, so only the dispatcher can run out the deadline. A
            // task cut off anyway keeps its state in its module's tables
            // and goes on from its last commit on the next start.
            () = deadline => warn!(
                grace_secs = grace.as_secs(),
                "the dispatcher did not finish its round in time and was stopped",
            ),
        }
    }

    if tokio::time::timeout(POOL_CLOSE_TIMEOUT, pool.close())
        .await
        .is_err()
    {
        warn!("database pool did not close in time");
    }
    info!("stopped");
    Ok(())
}
