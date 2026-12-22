//! The composition root of the Whitespace backend.
//!
//! [`registry`] lists every module of the product. The API server and the
//! worker both build their [`ModuleRegistry`] from it, so the two processes
//! always agree on which modules, migrations and subscriptions exist.
//!
//! The crate also holds the process setup both binaries share:
//! configuration from environment variables ([`config`]), logging
//! ([`init_logging`]), the database pool ([`connect`]) and shutdown on
//! SIGTERM or Ctrl-C ([`listen_for_shutdown`]).
//!
//! # Migrations
//!
//! Both processes run [`ModuleRegistry::migrate`] at startup, before they
//! do any work. The migration runner holds a Postgres advisory lock, so when
//! both start at once one applies the migrations and the other waits, then
//! finds nothing left to do. Either process can start first, and neither
//! ever runs against a schema older than its code.

pub mod config;

use std::io::{self, IsTerminal};
use std::time::Duration;

use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use tracing::info;
use tracing_subscriber::EnvFilter;
use ws_core::{AppState, CancellationToken, ModuleRegistry};

use crate::config::{CommonConfig, LogFormat};

/// How long a caller waits for a free pool connection before it gets an
/// error. Short, so a database outage shows up as fast errors and failed
/// readiness checks rather than requests that hang.
const ACQUIRE_TIMEOUT: Duration = Duration::from_secs(5);

/// Builds the registry with every module of the product.
///
/// Fails only on a programming mistake in a module, such as a duplicate
/// name or a malformed migration list, so callers treat an error as fatal.
pub fn registry() -> Result<ModuleRegistry, ws_core::Error> {
    registry_with_costs(ws_costs::Costs::new())
}

/// [`registry`] with `costs` as the costs module, such as one on a test
/// clock.
///
/// # Errors
///
/// As [`registry`].
pub fn registry_with_costs(costs: ws_costs::Costs) -> Result<ModuleRegistry, ws_core::Error> {
    let mut registry = ModuleRegistry::new();

    // Register each feature module here, one `register` call per module.
    // Registration order is the order in which migrations run, so append
    // new modules at the end and never reorder existing ones.
    registry.register(ws_identity::Identity::new())?;
    registry.register(ws_profiles::Profiles::new())?;
    registry.register(ws_social::Social::new())?;
    registry.register(ws_posts::Posts::new())?;
    registry.register(ws_media::Media::new())?;
    registry.register(ws_directory::Directory::new())?;
    registry.register(costs)?;
    registry.register(ws_comments::Comments::new())?;
    registry.register(ws_staff::Staff::new())?;
    registry.register(ws_stories::Stories::new())?;
    registry.register(ws_moderation::Moderation::new())?;
    registry.register(ws_notifications::Notifications::new())?;
    registry.register(ws_organisations::Organisations::new())?;

    Ok(registry)
}

/// The state the dispatcher runs event handlers with, and the worker runs
/// the modules' tasks with: the pool and the identity module's account
/// standing, which a handler that writes data about an account locks first
/// (see `ws_core::erase_account`), and for the review of comments the
/// identity module's hub clock and the posts module's published posts,
/// and for the delisting of a removed post's media the posts module's
/// answer which manifest a post names.
///
/// It holds no comment reviewer: the worker adds the one its settings name
/// ([`config::comment_reviewer`]). Without one, the review of comments
/// does nothing and comments wait.
pub fn handler_state(pool: PgPool) -> AppState {
    AppState::new(pool)
        .with_account_standing(ws_identity::IdentityDirectory::new())
        .with_key_directory(ws_identity::IdentityDirectory::new())
        .with_published_posts(ws_posts::PostsRecords)
        .with_manifest_users(ws_posts::PostsManifests)
}

/// Sets up the global `tracing` subscriber that writes to standard output.
///
/// Text output uses colours only when standard output is a terminal. Fails
/// if the filter is invalid or a global subscriber is already set.
pub fn init_logging(
    format: LogFormat,
    filter: &str,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let filter = EnvFilter::try_new(filter)?;
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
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
