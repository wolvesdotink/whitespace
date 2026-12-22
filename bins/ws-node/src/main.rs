//! Entry point of `ws-node`. See the library docs for the behaviour and
//! the README for the settings.
//!
//! `ws-node --adopt-storage` adopts existing unbound storage and exits.
//! `ws-node --print-provider-id` prints the provider id and exits.

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a command-line program: start errors go to stderr"
)]

use std::process::ExitCode;

use ws_node::config::Config;
use ws_process::config::Vars;

const USAGE: &str = "usage: ws-node [--adopt-storage | --print-provider-id]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        [] => serve(),
        ["--adopt-storage"] => adopt_storage(),
        ["--print-provider-id"] => print_provider_id(),
        ["--help" | "-h"] => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn serve() -> ExitCode {
    let config = match Config::from_vars(&Vars::from_process()) {
        Ok(config) => config,
        Err(err) => {
            eprintln!("ws-node: invalid configuration: {err}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(err) = ws_process::init_logging(config.common.log_format, &config.common.log_filter)
    {
        eprintln!("ws-node: cannot set up logging: {err}");
        return ExitCode::FAILURE;
    }
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(err) => {
            tracing::error!(error = %err, "cannot start the async runtime");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(async {
        let shutdown = ws_process::listen_for_shutdown().map_err(ws_node::NodeError::Signal)?;
        let pool = ws_process::connect(&config.common, "ws-node")
            .await
            .map_err(ws_node::NodeError::Database)?;
        let listener = tokio::net::TcpListener::bind(config.addr)
            .await
            .map_err(|source| ws_node::NodeError::Listen {
                addr: config.addr,
                source,
            })?;
        ws_node::run(&config, pool, listener, shutdown).await
    }) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            tracing::error!(error = %err, "ws-node failed");
            ExitCode::FAILURE
        }
    }
}

fn adopt_storage() -> ExitCode {
    let config = match Config::from_vars(&Vars::from_process()) {
        Ok(config) => config,
        Err(err) => {
            eprintln!("ws-node: invalid configuration: {err}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(err) = ws_process::init_logging(config.common.log_format, &config.common.log_filter)
    {
        eprintln!("ws-node: cannot set up logging: {err}");
        return ExitCode::FAILURE;
    }
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(err) => {
            tracing::error!(error = %err, "cannot start the async runtime");
            return ExitCode::FAILURE;
        }
    };
    let adopted = runtime.block_on(async {
        let pool = ws_process::connect(&config.common, "ws-node-adopt")
            .await
            .map_err(ws_node::NodeError::Database)?;
        let adopted = ws_node::adopt(&config, pool.clone()).await;
        pool.close().await;
        adopted
    });
    match adopted {
        Ok(()) => {
            println!("ws-node: storage adopted");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("ws-node: adopting storage failed: {err}");
            ExitCode::FAILURE
        }
    }
}

fn print_provider_id() -> ExitCode {
    let common = match ws_process::config::CommonConfig::from_vars(&Vars::from_process()) {
        Ok(c) => c,
        Err(err) => {
            eprintln!("ws-node: {err}");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(r) => r,
        Err(err) => {
            eprintln!("ws-node: cannot start the async runtime: {err}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(async {
        let pool = ws_process::connect(&common, "ws-node-id")
            .await
            .map_err(ws_node::NodeError::Database)?;
        ws_node::identity::migrate(&pool)
            .await
            .map_err(|e| ws_node::NodeError::Identity(e.to_string()))?;
        let identity = ws_node::identity::identity_key(&pool)
            .await
            .map_err(|e| ws_node::NodeError::Identity(e.to_string()))?;
        pool.close().await;
        Ok::<_, ws_node::NodeError>(identity.provider_id())
    });
    match result {
        Ok(id) => {
            let hex: String = id.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
            println!("{hex}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("ws-node: {err}");
            ExitCode::FAILURE
        }
    }
}
