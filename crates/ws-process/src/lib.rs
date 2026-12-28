//! Process setup that every Whitespace binary shares: configuration from
//! environment variables ([`config`]), logging ([`init_logging`]), the
//! database pool ([`connect`]) and shutdown on SIGTERM or Ctrl-C
//! ([`listen_for_shutdown`]), and what tells one running program from another:
//! its [`VERSION`] and its [`host`].

pub mod config;

use std::io::{self, IsTerminal};
use std::time::Duration;

use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use tokio_util::sync::CancellationToken;
use tracing::info;
use tracing_subscriber::EnvFilter;

use crate::config::{CommonConfig, LogFormat};

/// How long a caller waits for a free pool connection before it gets an
/// error. Short, so a database outage shows up as fast errors and failed
/// readiness checks rather than requests that hang.
const ACQUIRE_TIMEOUT: Duration = Duration::from_secs(5);

/// The version of the release this program was built for, such as
/// `20261224-0123456789ab`, with `-modified` at its end if a file differed
/// from the commit. `deploy/release.sh` names it to the build as
/// `WHITESPACE_VERSION`; `None` in every other build.
pub const VERSION: Option<&str> = option_env!("WHITESPACE_VERSION");

/// The name of the host this program runs on.
pub fn host() -> String {
    let system = rustix::system::uname();
    system.nodename().to_string_lossy().into_owned()
}

/// Sets up the global `tracing` subscriber that writes to standard output.
///
/// A line that cannot be written is lost, and the process goes on. Text
/// output uses colours only when standard output is a terminal. Fails
/// if the filter is invalid or a global subscriber is already set.
pub fn init_logging(
    format: LogFormat,
    filter: &str,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let filter = EnvFilter::try_new(filter)?;
    // By default a failed write is reported on standard error, and that panics
    // where standard error is gone too: in the task that waits for SIGTERM,
    // the process would never stop.
    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .log_internal_errors(false);
    match format {
        LogFormat::Text => builder.with_ansi(io::stdout().is_terminal()).try_init()?,
        LogFormat::Json => builder.json().try_init()?,
    }
    Ok(())
}

/// Opens the Postgres pool described by `config`.
///
/// Connects once before it returns, so a wrong URL or an unreachable
/// database fails at startup. `application_name` shows up in
/// `pg_stat_activity` and tells the processes apart.
pub async fn connect(config: &CommonConfig, application_name: &str) -> Result<PgPool, sqlx::Error> {
    let options = config
        .database_url
        .connect_options()
        .application_name(application_name);
    PgPoolOptions::new()
        .max_connections(config.pool_size)
        .acquire_timeout(ACQUIRE_TIMEOUT)
        .connect_with(options)
        .await
}

/// Returns a token that is cancelled when the process receives SIGTERM or
/// Ctrl-C (SIGINT).
///
/// On Unix the signal handlers are in place when this returns, so a signal
/// that arrives afterwards is never lost. Must be called inside a Tokio
/// runtime. Fails if a handler cannot be installed.
pub fn listen_for_shutdown() -> io::Result<CancellationToken> {
    let token = CancellationToken::new();
    let cancel = token.clone();

    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut terminate = signal(SignalKind::terminate())?;
        let mut interrupt = signal(SignalKind::interrupt())?;
        tokio::spawn(async move {
            let name = tokio::select! {
                _ = terminate.recv() => "SIGTERM",
                _ = interrupt.recv() => "SIGINT",
            };
            info!(signal = name, "shutdown signal received");
            cancel.cancel();
        });
    }

    #[cfg(not(unix))]
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            info!(signal = "Ctrl-C", "shutdown signal received");
            cancel.cancel();
        }
    });

    Ok(token)
}
