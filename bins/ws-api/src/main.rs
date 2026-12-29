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
//! `ws-api --export-account` and `ws-api --delete-account` do for a person
//! who lost their keys what the person's own export and deletion do (see
//! [`ws_api::operator`]). Both need the shared settings and a database at
//! the version of this binary, the export also `WS_HUB_ROOT_KEY_FILE`.
//!
//! `ws-api --export-kept` and `ws-api --extend-kept` serve an authority or a
//! court that asks for what a removal as terrorist content keeps. The export
//! reads `WS_STORAGE_DIR` for the media.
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

use std::io::{IsTerminal, Write};
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use ws_api::config::Config;
use ws_api::operator::{self, ForAuthority, Order, Subject};
use ws_app::config::{CommonConfig, Vars};

const USAGE: &str = "\
usage: ws-api [--print-openapi | --print-grant-key | --adopt-storage | --enter-costs FILE]
       ws-api --invite USES DAYS
       ws-api --export-account ACCOUNT --for-the-person --by OWNER --reason TEXT --to FILE [--confirm HANDLE]
       ws-api --export-account ACCOUNT --order ORDER --records NAMES --by OWNER --to FILE [--confirm HANDLE]
       ws-api --delete-account ACCOUNT --by OWNER --reason TEXT [--confirm HANDLE]
       ws-api --export-kept CASE --by OWNER --reason TEXT --to DIRECTORY
       ws-api --extend-kept CASE --by OWNER --reason TEXT --until DAY

USES     how many accounts the invitation is for, DAYS how long it stands: 1 to 65535
ACCOUNT  an account id, or the handle the account has now
ORDER    the id of an authority's order for information, as the admin app shows it
         to owners once one of them entered it
NAMES    what the order asks for and nothing else, with commas between, such as
         identity,profiles: the sections of the account export
CASE     the case id of a removal as terrorist content, DIRECTORY a new one for
         what the hub keeps of it, DAY the last on which it does, YYYY-MM-DD
FILE     a new file, which only you can read: delete it once it is handed over
OWNER    the staff id of a current owner: yours. The staff log names it with the
         account and the time, and nothing proves that it is you
TEXT     why, in one line: the kind of request and the number of your own file on
         it, such as \"asked by the person, file 14\". Write no name, no address
         and nothing about the person: the hub keeps this line
HANDLE   the account's handle, or its id if it has no profile: goes on without
         asking for it at the terminal

Read \"When somebody who cannot sign in asks\" or, for an order, \"When an authority
asks for information about somebody\" in docs/deploy.md first.";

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
            _ => usage_error(),
        },
        [
            "--export-account",
            id,
            "--for-the-person",
            "--by",
            owner,
            "--reason",
            why,
            "--to",
            file,
            rest @ ..,
        ] => match confirmed(rest) {
            Some(confirm) => export_account([id, owner, why], None, confirm, file),
            None => usage_error(),
        },
        [
            "--export-account",
            id,
            "--order",
            order,
            "--records",
            records,
            "--by",
            owner,
            "--to",
            file,
            rest @ ..,
        ] => match (confirmed(rest), ForAuthority::parse(order, records)) {
            (Some(confirm), Ok(authority)) => {
                let why = authority.reason();
                export_account([id, owner, &why], Some(&authority), confirm, file)
            }
            (Some(_), Err(why)) => finish(Err(why)),
            (None, _) => usage_error(),
        },
        ["--export-account", ..] => finish(Err(
            "say for whom this export is: --for-the-person, or for an authority --order and \
             --records. ws-api --help shows both"
                .to_owned(),
        )),
        [command, id, "--by", owner, "--reason", why, rest @ ..] => {
            let (rest, confirm) = match rest {
                [rest @ .., "--confirm", handle] => (rest, Some(*handle)),
                _ => (rest, None),
            };
            match (*command, rest) {
                ("--delete-account", []) => delete_account([id, owner, why], confirm),
                ("--export-kept", ["--to", to]) if confirm.is_none() => {
                    let storage = std::env::var_os("WS_STORAGE_DIR").map(PathBuf::from);
                    on_case([owner, why], async |pool, order| {
                        let to = Path::new(to);
                        operator::export_kept(pool, storage.as_deref(), id, order, to).await?;
                        Ok(format!(
                            "exported to {}, which only you can read. Delete it once it is \
                             handed over",
                            to.display()
                        ))
                    })
                }
                ("--extend-kept", ["--until", day]) if confirm.is_none() => {
                    on_case([owner, why], async |pool, order| {
                        operator::extend_kept(pool, id, order, day).await?;
                        Ok(format!("kept until the end of {day}"))
                    })
                }
                _ => usage_error(),
            }
        }
        ["--help" | "-h"] => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        _ => usage_error(),
    }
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

fn usage_error() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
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

/// Runs `work` on the database of the shared settings, which must be at the
/// version of this binary.
fn on_database<T>(
    config: &CommonConfig,
    name: &str,
    work: impl AsyncFnOnce(&sqlx::PgPool) -> Result<T, String>,
) -> Result<T, String> {
    let runtime = tokio::runtime::Runtime::new()
        .map_err(|err| format!("cannot start the async runtime: {err}"))?;
    runtime.block_on(async {
        let pool = ws_app::connect(config, name)
            .await
            .map_err(|err| format!("cannot connect to the database: {err}"))?;
        let result = match at_this_version(&pool).await {
            Ok(()) => work(&pool).await,
            Err(err) => Err(err),
        };
        pool.close().await;
        result
    })
}

async fn at_this_version(pool: &sqlx::PgPool) -> Result<(), String> {
    ws_app::registry()
        .map_err(|err| err.to_string())?
        .check_migrated(pool)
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
                        "cannot confirm that the database is at the version of this \
                         ws-api ({err})"
                    );
                }
            };
            format!("the database is not at the version of this ws-api ({err}). {advice}")
        })
}

/// Prints how a command ended.
fn finish(done: Result<String, String>) -> ExitCode {
    match done {
        Ok(text) => {
            println!("ws-api: {text}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("ws-api: {err}");
            ExitCode::FAILURE
        }
    }
}

fn common_config(vars: &Vars<'_>) -> Result<CommonConfig, String> {
    CommonConfig::from_vars(vars).map_err(|err| format!("invalid configuration: {err}"))
}

fn enter_costs(path: &str) -> ExitCode {
    let entered = common_config(&Vars::from_process()).and_then(|config| {
        let file = read_cost_file(path)
            .map(ws_costs::ManualFile::new)
            .map_err(|err| format!("cannot read {path}: {err}"))?;
        on_database(&config, "ws-api-costs", async |pool| {
            Ok(ws_costs::take_in(pool, &file).await)
        })
        .map_err(|err| format!("the cost ledger took in nothing: {err}"))?
        .map_err(|err| match err {
            ws_costs::TakeInError::Refused(_) => {
                format!("the cost ledger took in nothing from {path}:\n{err}")
            }
            ws_costs::TakeInError::Database(_) | ws_costs::TakeInError::Internal(_) => {
                format!("the cost ledger took in nothing: {err}")
            }
        })
    });
    finish(entered.map(|taken| {
        format!(
            "{} entries added to the cost ledger, {} were in it already",
            taken.added, taken.already
        )
    }))
}

/// Runs `work` on the account a command names, once it is shown with
/// `warning` and the operator confirmed its handle, in `confirm` or at the
/// terminal. Logging is on, so they see what an export or a deletion reports.
fn on_account(
    [account, owner, reason]: [&str; 3],
    confirm: Option<&str>,
    warning: &str,
    work: impl AsyncFnOnce(&sqlx::PgPool, &Subject, &Order) -> Result<String, String>,
) -> ExitCode {
    finish(Order::parse(owner, reason).and_then(|order| {
        let config = common_config(&Vars::from_process())?;
        ws_app::init_logging(config.log_format, &config.log_filter)
            .map_err(|err| format!("cannot set up logging: {err}"))?;
        on_database(&config, "ws-api-operator", async |pool| {
            let subject = Subject::find(pool, account).await?;
            println!("{subject}\n{warning}");
            let expected = subject.confirmation();
            let typed = confirm.map_or_else(|| ask(&expected), |typed| Ok(typed.to_owned()))?;
            if typed.trim() != expected {
                return Err(format!("that is not {expected}, so nothing was done"));
            }
            work(pool, &subject, &order).await
        })
    }))
}

/// Runs `work` for the owner and the reason a command about a case names.
fn on_case(
    [owner, reason]: [&str; 2],
    work: impl AsyncFnOnce(&sqlx::PgPool, &Order) -> Result<String, String>,
) -> ExitCode {
    finish(Order::parse(owner, reason).and_then(|order| {
        let config = common_config(&Vars::from_process())?;
        on_database(&config, "ws-api-operator", async |pool| {
            work(pool, &order).await
        })
    }))
}

/// The handle after `--confirm` in `rest`, if it says nothing else.
fn confirmed<'a>(rest: &[&'a str]) -> Option<Option<&'a str>> {
    match rest {
        [] => Some(None),
        ["--confirm", handle] => Some(Some(handle)),
        _ => None,
    }
}

fn export_account(
    named: [&str; 3],
    authority: Option<&ForAuthority>,
    confirm: Option<&str>,
    file: &str,
) -> ExitCode {
    let holds = match authority {
        Some(authority) => format!("of what this account can export: {}", authority.records()),
        None => "what this account can export".to_owned(),
    };
    let warning = format!(
        "The file will hold {holds}, in the clear. Compare the dates above with what you were told."
    );
    on_account(named, confirm, &warning, async |pool, subject, order| {
        let audience = ws_api::config::hub_audience(&Vars::from_process())
            .map_err(|err| format!("invalid configuration: {err}"))?;
        let email_key = ws_app::config::email_key(&Vars::from_process())
            .map_err(|err| format!("invalid configuration: {err}"))?;
        let hub = (&audience, email_key);
        operator::export(pool, hub, subject, order, authority, file.as_ref()).await?;
        let first = match authority {
            Some(_) => "Take out what the order does not name, and send it encrypted. ",
            None => "",
        };
        Ok(format!(
            "exported to {file}, which only you can read. {first}Delete it once it is handed over"
        ))
    })
}

fn delete_account(named: [&str; 3], confirm: Option<&str>) -> ExitCode {
    let warning = "This cannot be undone, and takes effect at once on every device that still \
                   has the account's keys.";
    on_account(named, confirm, warning, async |pool, subject, order| {
        operator::delete(pool, subject, order).await?;
        Ok("deleted. The worker now removes the account's data: \
            GET /identity/accounts/ID/deletion, with the account id above, says \"complete\" \
            once it is done"
            .to_owned())
    })
}

/// What a person types at the terminal to go on with the account shown.
fn ask(expected: &str) -> Result<String, String> {
    if !std::io::stdin().is_terminal() {
        return Err("no terminal to ask at, so nothing was done: see --confirm".to_owned());
    }
    println!("Type {expected} to go on:");
    let mut typed = String::new();
    std::io::stdin()
        .read_line(&mut typed)
        .map_err(|err| format!("cannot read the answer: {err}"))?;
    Ok(typed)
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
