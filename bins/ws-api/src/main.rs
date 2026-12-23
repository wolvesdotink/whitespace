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
//! `ws-api --enter-costs FILE` takes the operator's file of manual cost
//! entries into the cost ledger, all of them or none, and exits. Taking
//! the same file in again changes nothing. It needs only `DATABASE_URL`
//! and the other shared settings. It migrates nothing: it refuses a
//! database that is not at the version of its own binary, so it never
//! upgrades the schema under a running hub of an older version. The format
//! is in `crates/modules/costs/README.md`.
//!
//! `ws-api --invite USES DAYS` makes an invitation for that many new
//! accounts within that many days and prints its code. It
//! needs only `DATABASE_URL`, and a running hub takes the code at once.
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
use std::num::NonZeroU16;
use std::process::ExitCode;

use ws_api::config::Config;
use ws_app::config::{CommonConfig, Vars};

const USAGE: &str = "usage: ws-api [--print-openapi | --print-grant-key | --adopt-storage | \
                     --enter-costs FILE | --invite USES DAYS]\n\
                     USES and DAYS are from 1 to 65535";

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
        ["--enter-costs", path] => enter_costs(path),
        ["--invite", uses, days] => match (uses.parse(), days.parse()) {
            (Ok(uses), Ok(days)) => invite(uses, days),
            _ => usage(),
        },
        ["--help" | "-h"] => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        _ => usage(),
    }
}

fn usage() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}

fn invite(uses: NonZeroU16, days: NonZeroU16) -> ExitCode {
    let run = || {
        let config =
            CommonConfig::from_vars(&Vars::from_process()).map_err(|err| err.to_string())?;
        let runtime = tokio::runtime::Runtime::new().map_err(|err| err.to_string())?;
        runtime.block_on(async {
            let pool = ws_app::connect(&config, "ws-api-invite").await;
            let pool = pool.map_err(|err| err.to_string())?;
            let code = ws_identity::invite(&pool, uses, days).await;
            pool.close().await;
            code.map_err(|err| err.to_string())
        })
    };
    match run() {
        Ok(code) => {
            println!("{code}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("ws-api: cannot make an invitation: {err}");
            ExitCode::FAILURE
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

/// Reads at most one byte more than the ledger takes, so a wrong file of
/// any size costs no more memory than that.
fn read_cost_file(path: &str) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let limit = u64::try_from(ws_costs::MAX_FILE_BYTES).unwrap_or(u64::MAX);
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn enter_costs(path: &str) -> ExitCode {
    let config = match CommonConfig::from_vars(&Vars::from_process()) {
        Ok(config) => config,
        Err(err) => {
            eprintln!("ws-api: invalid configuration: {err}");
            return ExitCode::FAILURE;
        }
    };
    let file = match read_cost_file(path) {
        Ok(bytes) => ws_costs::ManualFile::new(bytes),
        Err(err) => {
            eprintln!("ws-api: cannot read {path}: {err}");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("ws-api: cannot start the async runtime: {err}");
            return ExitCode::FAILURE;
        }
    };
    let entered = runtime.block_on(async {
        let pool = ws_app::connect(&config, "ws-api-costs")
            .await
            .map_err(|err| format!("cannot connect to the database: {err}"))?;
        let result = async {
            ws_app::registry()
                .map_err(|err| err.to_string())?
                .check_migrated(&pool)
                .await
                .map_err(|err| {
                    let advice = match &err {
                        ws_core::Error::PendingMigration { .. } => {
                            "Start the hub of this version first, which migrates the database, \
                             then run this command again"
                        }
                        ws_core::Error::MissingMigration { .. } => {
                            "The database is newer than this ws-api: run the command from the \
                             version of the running hub"
                        }
                        ws_core::Error::ChecksumMismatch { .. } => {
                            "A migration of this ws-api differs from the one the database \
                             applied: run the command from the version of the running hub"
                        }
                        _ => {
                            return format!(
                                "the cost ledger took in nothing: cannot confirm that the \
                                 database is at the version of this ws-api ({err})"
                            );
                        }
                    };
                    format!(
                        "the cost ledger took in nothing: the database is not at the version \
                         of this ws-api ({err}). {advice}"
                    )
                })?;
            ws_costs::take_in(&pool, &file)
                .await
                .map_err(|err| match err {
                    ws_costs::TakeInError::Refused(_) => {
                        format!("the cost ledger took in nothing from {path}:\n{err}")
                    }
                    ws_costs::TakeInError::Database(_) | ws_costs::TakeInError::Internal(_) => {
                        format!("the cost ledger took in nothing: {err}")
                    }
                })
        }
        .await;
        pool.close().await;
        result
    });
    match entered {
        Ok(taken) => {
            println!(
                "ws-api: {} entries added to the cost ledger, {} were in it already",
                taken.added, taken.already
            );
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("ws-api: {err}");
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
