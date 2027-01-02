//! The Whitespace worker: delivers outbox events to the handlers of every
//! module, and runs the tasks of every module, such as the review of
//! comments, until SIGTERM or Ctrl-C.
//!
//! It reads the shared settings from `ws_app::config::CommonConfig`, the
//! comment reviewer's and the push senders' from
//! `ws_app::config::comment_reviewer` and `PushSenders`, who carries the
//! hub's emails from `emails`, how long a reporter's contact data
//! stays from `contact_retention`, the operator's legal texts from `ws_app::legal`, the payment provider from
//! `ws_app::payments`, which closed parts of the product are open from
//! `ws_app::open_parts`, and nothing else. At
//! startup it migrates the database, like the API server (see the `ws_app`
//! docs for why both do), then runs the ws-core dispatcher.
//!
//! It does not run beside a hub whose settings open other parts than its own:
//! it says so at `error` and exits with status 1, at the start or within ten
//! seconds of the hub's. Its supervisor starts it again until both agree.
//!
//! A shutdown signal during startup stops the startup work at once, even
//! while migrating waits for another process's migration lock. The worker
//! closes the pool and exits with status 0.
//!
//! On a shutdown signal while running, the dispatcher gets its handler
//! timeout (30 seconds) plus [`SHUTDOWN_MARGIN`] (10 seconds) to finish its
//! current round, and the tasks the same time to return. After that the
//! worker stops the round and the tasks where they are, also a task that
//! never returns. Then it closes the pool, which takes at most
//! [`POOL_CLOSE_TIMEOUT`] (5 seconds), and exits with status 0. So the
//! worker exits at most 45 seconds after the signal.
//!
//! A module task that ends before the shutdown signal, by a panic or by
//! returning, is a fault (see [`ws_core::Task`]): the worker logs the
//! module and the task at `error`, stops as on a signal, within the same
//! bounds, and exits with status 1, so that its supervisor starts it again.
//! A task that says it has nothing to run is not a fault.
//!
//! A debug build reads two more variables, for the process tests only:
//! `WS_WORKER_TEST_FAULT` set to `panic`, `return` or `hang` adds a task
//! `fault` of the module `test` that panics, returns at once, or never
//! returns and ignores the signal. `WS_WORKER_TEST_GRACE_SECS` replaces the
//! 40 seconds after the signal. A release build ignores both.

#![expect(
    clippy::print_stderr,
    reason = "a command-line program: startup errors go to stderr before logging is set up"
)]

use std::cell::OnceCell;
use std::collections::HashMap;
use std::process::ExitCode;
use std::time::Duration;

use tracing::{error, info, warn};
use ws_app::config::{
    CommonConfig, ConfigError, ContactRetention, Egress, Emails, PushSenders, Vars, egress,
};
use ws_app::legal::LegalTexts;
use ws_app::open_parts::OpenParts;
use ws_app::payments::Payments;
use ws_core::{Dispatcher, DispatcherConfig, PushKind, Task, TaskExit, loggable_database_error};
use ws_reviewer_http::HttpReviewer;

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
    let vars = Vars::from_process();
    let settings = match Settings::from_vars(&vars) {
        Ok(settings) => settings,
        Err(err) => {
            eprintln!("ws-worker: invalid configuration: {err}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(err) = ws_app::init_logging(settings.config.log_format, &settings.config.log_filter)
    {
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
    match runtime.block_on(run(settings)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            tracing::error!(error = %err, "ws-worker failed");
            ExitCode::FAILURE
        }
    }
}

/// Everything the worker reads from its environment.
struct Settings {
    config: CommonConfig,
    reviewer: Option<HttpReviewer>,
    push: PushSenders,
    fetches_itself: bool,
    emails: Option<Emails>,
    contacts: ContactRetention,
    texts: Option<LegalTexts>,
    payments: Payments,
    parts: OpenParts,
}

impl Settings {
    fn from_vars(vars: &Vars<'_>) -> Result<Self, ConfigError> {
        let texts = LegalTexts::from_vars(vars)?;
        let payments = Payments::from_vars(vars, texts.as_ref())?;
        Ok(Self {
            config: CommonConfig::from_vars(vars)?,
            reviewer: ws_app::config::comment_reviewer(vars)?,
            push: PushSenders::from_vars(vars)?,
            fetches_itself: egress(vars) == Egress::Own,
            emails: ws_app::config::emails(vars)?,
            contacts: ws_app::config::contact_retention(vars)?,
            parts: OpenParts::from_vars(vars, &payments)?,
            texts,
            payments,
        })
    }
}

async fn run(settings: Settings) -> Result<(), Box<dyn std::error::Error>> {
    let Settings {
        config,
        reviewer,
        push,
        fetches_itself,
        emails,
        contacts,
        texts,
        payments,
        parts,
    } = settings;
    let shutdown = ws_app::listen_for_shutdown()?;
    let (key, emails) = emails
        .map(|with| (with.key, (with.sender, with.per_day, with.app)))
        .unzip();
    let registry = ws_app::registry_with_email(key)?;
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

    // Why the worker stops itself: the first reason counts.
    let fault = OnceCell::new();
    if migrated {
        // Before it wakes a device or asks for money by the wrong settings.
        let differs = parts.disagreement(&pool).await;
        if let Some(differs) = differs.map_err(|err| loggable_database_error(&err))? {
            return Err(differs.into());
        }
        let dispatcher_config = DispatcherConfig::default();
        let grace = test_grace().unwrap_or(
            dispatcher_config
                .handler_timeout
                .saturating_add(SHUTDOWN_MARGIN),
        );
        let mut state = ws_app::worker_state(pool.clone(), texts).with_extension(contacts);
        if let Some(reviewer) = reviewer {
            state = state.with_comment_reviewer(reviewer);
        }
        info!(on = emails.is_some(), "whether this hub can send emails");
        if let Some((sender, per_day, app)) = emails {
            state = state
                .with_mail_sender(sender)
                .with_extension(per_day)
                .with_extension(app);
        }
        state = parts.install(payments.install(push.install(state)));
        if fetches_itself && state.push_provider(PushKind::UnifiedPush).is_some() {
            warn!(
                "this process itself sends to the servers of distributors, which strangers name: \
                 set WS_FETCH_SOCKET to have one without its network and secrets do it"
            );
        }
        let dispatcher = Dispatcher::new(state.clone(), &registry, dispatcher_config)?;
        let program = ws_app::this_program("ws-worker", parts.names());
        let reporting = tokio::spawn(program.keep_reporting(pool.clone()));
        // `stop` ends the dispatcher and the tasks: on the signal, or when
        // a task fails.
        let stop = shutdown.child_token();
        // Each module task runs on its own until `stop`. The set aborts
        // every task still running when it is dropped.
        let mut tasks = tokio::task::JoinSet::new();
        let mut names = HashMap::new();
        let all_tasks = registry
            .tasks()
            .map(|(module, task)| (module, task.clone()))
            .chain(test_fault());
        for (module, task) in all_tasks {
            info!(module, task = task.name(), "starting a module task");
            let handle = tasks.spawn(task.run(state.clone(), stop.clone()));
            names.insert(handle.id(), (module, task.name()));
        }
        let work = async {
            tokio::join!(dispatcher.run(stop.clone()), async {
                while let Some(joined) = tasks.join_next_with_id().await {
                    let (id, panicked) = match &joined {
                        Ok((id, _)) => (*id, false),
                        Err(err) => (err.id(), err.is_panic()),
                    };
                    let (module, task) = names.get(&id).copied().unwrap_or(("?", "?"));
                    match joined {
                        Ok((_, TaskExit::NothingToRun)) => {
                            info!(module, task, "a module task has nothing to run");
                        }
                        Ok((_, TaskExit::ShutDown)) if stop.is_cancelled() => {}
                        Ok((_, TaskExit::ShutDown)) | Err(_) => {
                            error!(
                                module,
                                task,
                                panicked,
                                "a module task ended before the shutdown signal, so the worker stops",
                            );
                            fault.get_or_init(|| {
                                format!("the task {task} of the module {module} failed")
                            });
                            stop.cancel();
                        }
                    }
                }
            });
        };
        // The hub alone started again with other settings.
        let differs = async {
            tokio::select! {
                found = parts.until_a_hub_differs(&pool) => {
                    fault.get_or_init(|| found);
                    stop.cancel();
                }
                () = stop.cancelled() => {}
            }
        };
        let deadline = async {
            stop.cancelled().await;
            tokio::time::sleep(grace).await;
        };
        tokio::select! {
            _ = async { tokio::join!(work, differs) } => {}
            // Dropping the dispatcher's future cancels its round, including
            // any handlers still running. Deliveries it claimed and did not
            // record keep their claim until the lease runs out. Then a
            // dispatcher retries them, as after a crash. That is what the
            // leases are for. Dropping the set of tasks below aborts every
            // task still running at its next await point. A task cut off
            // keeps its state in its module's tables and goes on from its
            // last commit on the next start.
            () = deadline => warn!(
                grace_secs = grace.as_secs(),
                "the dispatcher or a module task did not stop in time and was stopped",
            ),
        }
        drop(tasks);
        reporting.abort();
    }

    if tokio::time::timeout(POOL_CLOSE_TIMEOUT, pool.close())
        .await
        .is_err()
    {
        warn!("database pool did not close in time");
    }
    info!("stopped");
    match fault.into_inner() {
        None => Ok(()),
        Some(fault) => Err(fault.into()),
    }
}

/// The time to stop that `WS_WORKER_TEST_GRACE_SECS` asks for, in a debug
/// build: see the crate docs.
#[cfg(debug_assertions)]
fn test_grace() -> Option<Duration> {
    let secs = std::env::var("WS_WORKER_TEST_GRACE_SECS").ok()?;
    secs.parse().ok().map(Duration::from_secs)
}

/// A release build always waits the whole time.
#[cfg(not(debug_assertions))]
fn test_grace() -> Option<Duration> {
    None
}

/// The task `WS_WORKER_TEST_FAULT` asks for, in a debug build: see the
/// crate docs.
#[cfg(debug_assertions)]
fn test_fault() -> Option<(&'static str, Task)> {
    let fault = std::env::var("WS_WORKER_TEST_FAULT").ok()?;
    let task = match fault.as_str() {
        "panic" => Task::new("fault", |_, _| async {
            panic!("the test fault task panics")
        }),
        "return" => Task::new("fault", |_, _| async { TaskExit::ShutDown }),
        "hang" => Task::new("fault", |_, _| std::future::pending()),
        _ => return None,
    };
    Some(("test", task))
}

/// A release build runs no test task.
#[cfg(not(debug_assertions))]
fn test_fault() -> Option<(&'static str, Task)> {
    None
}
