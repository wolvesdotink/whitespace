//! Entry point of `ws-ops`. See the library docs for the behaviour and the
//! README for the settings.
//!
//! `ws-ops --print-openapi` prints the API document and exits without
//! reading any setting.

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a command-line program: the API document goes to stdout, start errors to stderr"
)]

use std::io::Write;
use std::process::ExitCode;

use ws_app::config::Vars;
use ws_ops::config::Config;

const USAGE: &str = "usage: ws-ops [--print-openapi]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        [] => serve(),
        ["--print-openapi"] => match ws_ops::openapi_json()
            .map_err(|err| err.to_string())
            .and_then(|json| {
                std::io::stdout()
                    .write_all(json.as_bytes())
                    .map_err(|err| err.to_string())
            }) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("ws-ops: cannot print the API document: {err}");
                ExitCode::FAILURE
            }
        },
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
            eprintln!("ws-ops: invalid configuration: {err}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(err) = ws_app::init_logging(config.common.log_format, &config.common.log_filter) {
        eprintln!("ws-ops: cannot set up logging: {err}");
        return ExitCode::FAILURE;
    }
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(err) => {
            tracing::error!(error = %err, "cannot start the async runtime");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(ws_ops::run(config)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            tracing::error!(error = %err, "ws-ops failed");
            ExitCode::FAILURE
        }
    }
}
