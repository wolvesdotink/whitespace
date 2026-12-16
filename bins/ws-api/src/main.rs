//! Entry point of the API server. See the library docs for the behaviour
//! and `config` for the environment variables.
//!
//! `ws-api --print-openapi` prints the OpenAPI document and exits without
//! reading any configuration.
//!
//! `ws-api --print-grant-key` prints the verification key of the hub grant
//! key from `WS_HUB_GRANT_KEY_SEED`, in the form `WS_HUB_RETIRED_GRANT_KEY`
//! takes, and exits without starting the server or reading any other
//! setting.
//!
//! `ws-api --adopt-storage` adopts existing unbound hosted storage: it
//! checks the backend directory's files against the provider state and
//! binds them only if they match (see [`ws_api::hosted::adopt`]), then
//! exits. It needs the same settings as the server.

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a command-line program: the OpenAPI document and the grant key go to stdout, startup errors to stderr"
)]

use std::io::Write;
use std::process::ExitCode;

use ws_api::config::Config;
use ws_app::config::Vars;

const USAGE: &str = "usage: ws-api [--print-openapi | --print-grant-key | --adopt-storage]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        [] => serve(),
        ["--print-openapi"] => print_openapi(),
        ["--print-grant-key"] => print_grant_key(),
        ["--adopt-storage"] => adopt_storage(),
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

fn print_openapi() -> ExitCode {
    let json = ws_app::registry()
        .map_err(|err| err.to_string())
        .and_then(|registry| ws_api::openapi_json(&registry).map_err(|err| err.to_string()));
    match json {
        Ok(json) => match std::io::stdout().write_all(json.as_bytes()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("ws-api: cannot write the OpenAPI document: {err}");
                ExitCode::FAILURE
            }
        },
        Err(err) => {
            eprintln!("ws-api: cannot build the OpenAPI document: {err}");
            ExitCode::FAILURE
        }
    }
}

fn print_grant_key() -> ExitCode {
    match ws_api::config::grant_verifying_key(&Vars::from_process()) {
        Ok(key) => {
            println!("{key}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("ws-api: {err}");
            ExitCode::FAILURE
        }
    }
}

fn adopt_storage() -> ExitCode {
    let config = match Config::from_vars(&Vars::from_process()) {
        Ok(config) => config,
        Err(err) => {
            eprintln!("ws-api: invalid configuration: {err}");
            return ExitCode::FAILURE;
        }
    };
    let Some(hosted) = config.hosted.as_ref() else {
        eprintln!("ws-api: hosted storage is not configured, so there is nothing to adopt");
        return ExitCode::FAILURE;
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("ws-api: cannot start the async runtime: {err}");
            return ExitCode::FAILURE;
        }
    };
    let adopted = runtime.block_on(async {
        let pool = ws_app::connect(&config.common, "ws-api-adopt")
            .await
            .map_err(|err| err.to_string())?;
        let result = ws_api::hosted::adopt(hosted, pool.clone())
            .await
            .map_err(|err| err.to_string());
        pool.close().await;
        result
    });
    match adopted {
        Ok(()) => {
            println!("ws-api: hosted storage adopted");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("ws-api: adopting hosted storage failed: {err}");
            ExitCode::FAILURE
        }
    }
}

fn serve() -> ExitCode {
    let config = match Config::from_vars(&Vars::from_process()) {
        Ok(config) => config,
        Err(err) => {
            eprintln!("ws-api: invalid configuration: {err}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(err) = ws_app::init_logging(config.common.log_format, &config.common.log_filter) {
        eprintln!("ws-api: cannot set up logging: {err}");
        return ExitCode::FAILURE;
    }
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(err) => {
            tracing::error!(error = %err, "cannot start the async runtime");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(ws_api::run(config)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            tracing::error!(error = %err, "ws-api failed");
            ExitCode::FAILURE
        }
    }
}
