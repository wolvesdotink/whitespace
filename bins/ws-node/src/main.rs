//! Entry point of `ws-node`. See the library docs for the behaviour and
//! the README for the settings.
//!
//! `ws-node --adopt-storage` adopts existing unbound storage and exits.
//! `ws-node --print-provider-id` prints the provider id and exits.
//! `ws-node --connect` records an account the node serves, prints the
//! connect code and exits.
//! `ws-node --disconnect` ends that for an account and exits.

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a command-line program: start errors go to stderr"
)]

use std::error::Error;
use std::future::Future;
use std::process::ExitCode;
use std::time::Duration;

use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use ws_node::NodeError;
use ws_node::config::Config;
use ws_process::config::{CommonConfig, Vars};
use ws_protocol::UnixTime;
use ws_protocol::limits::MAX_CONNECTION_AGE_SECS;

const USAGE: &str = "usage: ws-node [--adopt-storage | --print-provider-id | \
                     --connect <hub root key id> <account id> <https base URL> | \
                     --disconnect <account id>]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let ended = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => configured().and_then(|config| {
            // The log holds why a running node ended, for its supervisor.
            block_on(serve(config)).inspect_err(|error| tracing::error!(%error, "ws-node failed"))
        }),
        ["--adopt-storage"] => configured().and_then(|config| block_on(adopt(config))),
        ["--print-provider-id"] => CommonConfig::from_vars(&Vars::from_process())
            .map_err(Into::into)
            .and_then(|common| block_on(print_provider_id(common))),
        ["--connect", hub, account, url] => connect(hub, account, url),
        ["--disconnect", account] => disconnect(account),
        ["--help" | "-h"] => {
            println!("{USAGE}");
            Ok(())
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match ended {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ws-node: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Reads the settings and sets up logging.
fn configured() -> Result<Config, Box<dyn Error>> {
    let config = Config::from_vars(&Vars::from_process())
        .map_err(|error| format!("invalid configuration: {error}"))?;
    ws_process::init_logging(config.common.log_format, &config.common.log_filter)
        .map_err(|error| format!("cannot set up logging: {error}"))?;
    Ok(config)
}

fn block_on(step: impl Future<Output = Result<(), NodeError>>) -> Result<(), Box<dyn Error>> {
    let runtime = tokio::runtime::Runtime::new()
        .map_err(|error| format!("cannot start the async runtime: {error}"))?;
    Ok(runtime.block_on(step)?)
}

async fn serve(config: Config) -> Result<(), NodeError> {
    let shutdown = ws_process::listen_for_shutdown().map_err(NodeError::Signal)?;
    let pool = ws_process::connect(&config.common, "ws-node").await?;
    let listener = tokio::net::TcpListener::bind(config.addr)
        .await
        .map_err(|source| NodeError::Listen {
            addr: config.addr,
            source,
        })?;
    ws_node::run(&config, pool, listener, shutdown).await
}

async fn adopt(config: Config) -> Result<(), NodeError> {
    let pool = ws_process::connect(&config.common, "ws-node-adopt").await?;
    let adopted = ws_node::adopt(&config, pool.clone()).await;
    pool.close().await;
    adopted?;
    println!("ws-node: storage adopted");
    Ok(())
}

async fn print_provider_id(common: CommonConfig) -> Result<(), NodeError> {
    let pool = ws_process::connect(&common, "ws-node-id").await?;
    let id = ws_node::provider_id(&pool).await?;
    pool.close().await;
    println!("{}", ws_node::hex(id.as_bytes()));
    Ok(())
}

/// Prints the code to standard output and the rest to standard error, so
/// that a pipe carries the code alone.
fn connect(hub: &str, account: &str, url: &str) -> Result<(), Box<dyn Error>> {
    let now = OffsetDateTime::now_utc().replace_nanosecond(0)?;
    let until = now + Duration::from_secs(MAX_CONNECTION_AGE_SECS);
    let until = until.format(&Rfc3339)?;
    let now = UnixTime::from_secs(now.unix_timestamp().try_into()?);
    let statement = ws_node::connect::statement(hub, account, url, now)?;
    let common = CommonConfig::from_vars(&Vars::from_process())?;
    block_on(async {
        let pool = ws_process::connect(&common, "ws-node-connect").await?;
        let code = ws_node::connect::connect(&pool, &statement).await?;
        pool.close().await;
        println!("{code}");
        Ok(())
    })?;
    eprintln!(
        "ws-node: this node now serves the account {account}. Paste the connect code in the \
         app. It is good until {until}."
    );
    Ok(())
}

fn disconnect(account: &str) -> Result<(), Box<dyn Error>> {
    let id = ws_node::connect::account_id(account)?;
    let common = CommonConfig::from_vars(&Vars::from_process())?;
    block_on(async {
        let pool = ws_process::connect(&common, "ws-node-disconnect").await?;
        let served = ws_node::connect::disconnect(&pool, id).await?;
        pool.close().await;
        if served {
            println!(
                "ws-node: this node no longer serves the account {account}. It refuses new \
                 uploads and leases of the account from now on. What it holds for the account \
                 stays readable until the leases on it end, and the running node then deletes \
                 it. The first photos can end in three and a half days. To keep the media, run \
                 --connect again within three days."
            );
        } else {
            println!("ws-node: this node does not serve the account {account}. Nothing changed.");
        }
        Ok(())
    })
}
