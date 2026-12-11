//! Entry point of the API server. See the library docs for the behaviour
//! and `config` for the environment variables.
//!
//! `ws-api --print-openapi` prints the OpenAPI document and exits without
//! reading any configuration.

use std::io::Write;
use std::process::ExitCode;

use ws_api::config::Config;
use ws_app::config::Vars;

const USAGE: &str = "usage: ws-api [--print-openapi]";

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
