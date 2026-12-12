//! A hub for end-to-end tests of clients, such as the hub tests of
//! `packages/crypto`. Not for production.
//!
//! It creates a fresh database on the Postgres server that `DATABASE_URL`
//! names, migrates it with the production registry, generates a hub root
//! key and a hub media key, and serves the complete API on an ephemeral
//! port of 127.0.0.1. The database is named by `WS_TEST_HUB_DATABASE` if
//! that is set, and otherwise gets a random name; either way it is
//! `ws_test_hub_` followed by 16 lowercase hex digits. Once the hub accepts
//! connections it prints one line of JSON to stdout:
//!
//! ```json
//! {"url":"http://127.0.0.1:PORT","hub_root_key":"<base64url>","database":"ws_test_hub_..."}
//! ```
//!
//! `hub_root_key` is the encoded ML-DSA-87 hub root key whose key id is
//! the audience of signed requests. The keys exist only in memory. The
//! hub runs until its stdin closes, then stops and drops its database.
//!
//! A hub that is killed cannot drop its database, so a launcher that names
//! the database drops it afterwards with `--drop`, which drops the named
//! database if it exists and exits:
//!
//! ```sh
//! DATABASE_URL=postgres://... cargo run -p ws-api --example test_hub
//! DATABASE_URL=postgres://... cargo run -p ws-api --example test_hub -- --drop ws_test_hub_0123456789abcdef
//! ```

use std::io::Read;
use std::process::ExitCode;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sqlx::postgres::PgPoolOptions;
use sqlx::{AssertSqlSafe, Connection, PgConnection};
use tokio::net::TcpListener;
use ws_api::config::Limits;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_posts::HubMediaKey;
use ws_protocol::identity::Audience;

type Error = Box<dyn std::error::Error + Send + Sync>;

const PREFIX: &str = "ws_test_hub_";

/// `base` with its database name, the last path segment, replaced.
fn with_database(base: &str, database: &str) -> Result<String, Error> {
    let (location, query) = match base.split_once('?') {
        Some((location, query)) => (location, format!("?{query}")),
        None => (base, String::new()),
    };
    let (server, _) = location
        .rsplit_once('/')
        .ok_or("DATABASE_URL has no database name")?;
    Ok(format!("{server}/{database}{query}"))
}

/// Checks that `name` is the prefix and 16 lowercase hex digits, so it
/// needs no quoting in SQL.
fn checked_name(name: &str) -> Result<&str, Error> {
    let digits = name
        .strip_prefix(PREFIX)
        .ok_or("the database name lacks the test hub prefix")?;
    if digits.len() != 16
        || !digits
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("the database name needs 16 lowercase hex digits".into());
    }
    Ok(name)
}

async fn serve(base: &str, database: &str) -> Result<(), Error> {
    let pool = PgPoolOptions::new()
        .max_connections(8)
        .connect(&with_database(base, database)?)
        .await?;
    let registry = ws_app::registry()?;
    registry.migrate(&pool).await?;

    let hub_root = SigningKey::generate(SignatureAlgorithm::MlDsa87)?;
    let audience = Audience::of(hub_root.verifying_key());
    let media_key = HubMediaKey::generate()?;
    let state = ws_api::state(pool.clone(), audience, media_key);
    let app = ws_api::app(&registry, state, Limits::default())?;

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let line = serde_json::json!({
        "url": format!("http://{}", listener.local_addr()?),
        "hub_root_key": URL_SAFE_NO_PAD.encode(hub_root.verifying_key().as_bytes()),
        "database": database,
    });
    println!("{line}");

    let stdin_closed = async {
        // Reading stdin blocks, so it runs on a thread of its own.
        let _ = tokio::task::spawn_blocking(|| {
            let mut sink = Vec::new();
            let _ = std::io::stdin().read_to_end(&mut sink);
        })
        .await;
    };
    axum::serve(listener, app)
        .with_graceful_shutdown(stdin_closed)
        .await?;
    pool.close().await;
    Ok(())
}

async fn drop_database(admin: &mut PgConnection, database: &str) -> Result<(), Error> {
    sqlx::raw_sql(AssertSqlSafe(format!(
        "DROP DATABASE IF EXISTS {database} WITH (FORCE)"
    )))
    .execute(admin)
    .await?;
    Ok(())
}

async fn run() -> Result<(), Error> {
    let base = std::env::var("DATABASE_URL").map_err(|_| "DATABASE_URL is not set")?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [flag, name] = args.as_slice()
        && flag == "--drop"
    {
        let mut admin = PgConnection::connect(&base).await?;
        return drop_database(&mut admin, checked_name(name)?).await;
    }
    if !args.is_empty() {
        return Err("the only argument is --drop <database>".into());
    }
    let database = match std::env::var("WS_TEST_HUB_DATABASE") {
        Ok(name) => checked_name(&name)?.to_owned(),
        Err(_) => {
            let suffix: [u8; 8] = ws_crypto::random_bytes()?;
            let digits: String = suffix.iter().map(|b| format!("{b:02x}")).collect();
            format!("{PREFIX}{digits}")
        }
    };
    let mut admin = PgConnection::connect(&base).await?;
    sqlx::raw_sql(AssertSqlSafe(format!("CREATE DATABASE {database}")))
        .execute(&mut admin)
        .await?;
    let served = serve(&base, &database).await;
    let dropped = drop_database(&mut admin, &database).await;
    served?;
    dropped?;
    Ok(())
}

fn main() -> ExitCode {
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("test_hub: {err}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("test_hub: {err}");
            ExitCode::FAILURE
        }
    }
}
