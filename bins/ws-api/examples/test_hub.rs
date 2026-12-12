//! A hub for end-to-end tests of clients, such as the hub tests of
//! `packages/crypto`. Not for production.
//!
//! It creates a fresh database on the Postgres server that `DATABASE_URL`
//! names, migrates it with the production registry, generates a hub root
//! key and a hub media key, and serves the complete API on an ephemeral
//! port of 127.0.0.1. The database is named by `WS_TEST_HUB_DATABASE` if
//! that is set, and otherwise gets a random name; either way it is
//! `ws_test_hub_` followed by 16 lowercase hex digits. `WS_TEST_HUB_OWNER`
//! is the owner token, 16 lowercase hex digits, random if unset. Once the
//! hub accepts connections it prints one line of JSON to stdout:
//!
//! ```json
//! {"url":"http://127.0.0.1:PORT","hub_root_key":"<base64url>","database":"ws_test_hub_..."}
//! ```
//!
//! `hub_root_key` is the encoded ML-DSA-87 hub root key whose key id is
//! the audience of signed requests. The keys exist only in memory. The
//! hub runs until its stdin closes, then stops and drops its database.
//!
//! Creating and dropping both hold a session-level advisory lock on the
//! maintenance database, keyed by the database name, so a drop waits for a
//! creation in progress, also one whose hub was killed. Creation makes a
//! staging database named after the database and the owner token, comments
//! it with the token and renames it, so the database never exists without
//! the token. If the name is taken, the rename fails and leaves that
//! database alone. A drop removes the staging database, and removes the
//! database only if its comment is the token; a database of that name with
//! another comment stays, and the drop fails.
//!
//! A hub that is killed cannot drop its database, so a launcher that names
//! the database and the token drops it afterwards with `--drop`:
//!
//! ```sh
//! DATABASE_URL=postgres://... cargo run -p ws-api --example test_hub
//! DATABASE_URL=postgres://... cargo run -p ws-api --example test_hub -- --drop ws_test_hub_0123456789abcdef 0123456789abcdef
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

/// Whether `digits` is 16 lowercase hex digits.
fn is_hex16(digits: &str) -> bool {
    digits.len() == 16
        && digits
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// 16 random lowercase hex digits.
fn random_hex16() -> Result<String, Error> {
    let bytes: [u8; 8] = ws_crypto::random_bytes()?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// A database name and the owner token that marks the database as made by
/// the launcher that chose both. Both are checked, so they need no quoting
/// in SQL.
#[derive(Clone, Debug)]
struct Claim {
    name: String,
    token: String,
}

impl Claim {
    fn new(name: &str, token: &str) -> Result<Self, Error> {
        let digits = name
            .strip_prefix(PREFIX)
            .ok_or("the database name lacks the test hub prefix")?;
        if !is_hex16(digits) {
            return Err("the database name needs 16 lowercase hex digits".into());
        }
        if !is_hex16(token) {
            return Err("the owner token needs 16 lowercase hex digits".into());
        }
        Ok(Self {
            name: name.to_owned(),
            token: token.to_owned(),
        })
    }

    /// The database that creation renames. Its name carries the token, so
    /// only this claim makes it.
    fn staging(&self) -> String {
        format!("{}_{}", self.name, self.token)
    }

    /// The advisory lock key: the 64 bits of the name's hex digits.
    fn lock_key(&self) -> i64 {
        let digits = &self.name[PREFIX.len()..];
        let value = u64::from_str_radix(digits, 16).unwrap_or_default();
        i64::from_be_bytes(value.to_be_bytes())
    }
}

async fn execute(admin: &mut PgConnection, sql: String) -> Result<(), Error> {
    sqlx::raw_sql(AssertSqlSafe(sql)).execute(admin).await?;
    Ok(())
}

async fn lock(admin: &mut PgConnection, claim: &Claim) -> Result<(), Error> {
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(claim.lock_key())
        .execute(admin)
        .await?;
    Ok(())
}

async fn unlock(admin: &mut PgConnection, claim: &Claim) -> Result<(), Error> {
    sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(claim.lock_key())
        .execute(admin)
        .await?;
    Ok(())
}

/// Creates the database of `claim` under its advisory lock: a staging
/// database, commented with the token, then renamed. If the name is taken,
/// the rename fails and the staging database stays for the drop.
async fn create_database(admin: &mut PgConnection, claim: &Claim) -> Result<(), Error> {
    lock(admin, claim).await?;
    let created = create_locked(admin, claim).await;
    let unlocked = unlock(admin, claim).await;
    created?;
    unlocked
}

async fn create_locked(admin: &mut PgConnection, claim: &Claim) -> Result<(), Error> {
    let staging = claim.staging();
    execute(admin, format!("CREATE DATABASE {staging}")).await?;
    execute(
        admin,
        format!("COMMENT ON DATABASE {staging} IS '{}'", claim.token),
    )
    .await?;
    execute(
        admin,
        format!("ALTER DATABASE {staging} RENAME TO {}", claim.name),
    )
    .await
}

/// Drops what `claim` owns under its advisory lock: the staging database,
/// and the database if its comment is the token. A database of that name
/// with another comment stays, and this fails.
async fn drop_database(admin: &mut PgConnection, claim: &Claim) -> Result<(), Error> {
    lock(admin, claim).await?;
    let dropped = drop_locked(admin, claim).await;
    let unlocked = unlock(admin, claim).await;
    dropped?;
    unlocked
}

async fn drop_locked(admin: &mut PgConnection, claim: &Claim) -> Result<(), Error> {
    let staging = claim.staging();
    execute(
        admin,
        format!("DROP DATABASE IF EXISTS {staging} WITH (FORCE)"),
    )
    .await?;
    let comment: Option<Option<String>> = sqlx::query_scalar(
        "SELECT shobj_description(oid, 'pg_database') FROM pg_database WHERE datname = $1",
    )
    .bind(&claim.name)
    .fetch_optional(&mut *admin)
    .await?;
    match comment {
        None => Ok(()),
        Some(Some(token)) if token == claim.token => {
            execute(admin, format!("DROP DATABASE {} WITH (FORCE)", claim.name)).await
        }
        Some(_) => Err(format!(
            "the database {} does not carry this owner token, so it stays",
            claim.name
        )
        .into()),
    }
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

async fn run() -> Result<(), Error> {
    let base = std::env::var("DATABASE_URL").map_err(|_| "DATABASE_URL is not set")?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [flag, name, token] = args.as_slice()
        && flag == "--drop"
    {
        let claim = Claim::new(name, token)?;
        let mut admin = PgConnection::connect(&base).await?;
        return drop_database(&mut admin, &claim).await;
    }
    if !args.is_empty() {
        return Err("the only argument is --drop <database> <owner token>".into());
    }
    let name = match std::env::var("WS_TEST_HUB_DATABASE") {
        Ok(name) => name,
        Err(_) => format!("{PREFIX}{}", random_hex16()?),
    };
    let token = match std::env::var("WS_TEST_HUB_OWNER") {
        Ok(token) => token,
        Err(_) => random_hex16()?,
    };
    let claim = Claim::new(&name, &token)?;
    let mut admin = PgConnection::connect(&base).await?;
    if let Err(err) = create_database(&mut admin, &claim).await {
        // Removes the staging database. A taken name stays, and the
        // creation error is the one to report.
        let _ = drop_database(&mut admin, &claim).await;
        return Err(err);
    }
    let served = serve(&base, &claim.name).await;
    let dropped = drop_database(&mut admin, &claim).await;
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

#[cfg(test)]
mod tests {
    //! The creation and drop protocol against the Postgres server of
    //! `DATABASE_URL`. A "killed hub" is a task that holds its own
    //! connection and is aborted: its backend sees the socket close, as it
    //! does when the launcher kills the hub's process group.

    use std::time::{Duration, Instant};

    use super::*;

    const WAIT_LIMIT: Duration = Duration::from_secs(30);

    fn base() -> String {
        std::env::var("DATABASE_URL").expect("the test hub tests need DATABASE_URL")
    }

    async fn connect() -> PgConnection {
        PgConnection::connect(&base())
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    fn new_claim() -> Claim {
        let name = format!("{PREFIX}{}", random_hex16().unwrap());
        Claim::new(&name, &random_hex16().unwrap()).unwrap()
    }

    async fn backend_pid(conn: &mut PgConnection) -> i32 {
        sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(conn)
            .await
            .unwrap()
    }

    /// Waits until the backend `pid` waits for a lock it has not been
    /// granted.
    async fn wait_until_blocked(conn: &mut PgConnection, pid: i32) {
        let deadline = Instant::now() + WAIT_LIMIT;
        loop {
            let blocked: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM pg_locks WHERE pid = $1 AND NOT granted)",
            )
            .bind(pid)
            .fetch_one(&mut *conn)
            .await
            .unwrap();
            if blocked {
                return;
            }
            assert!(Instant::now() < deadline, "backend {pid} never waited");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    async fn exists(conn: &mut PgConnection, name: &str) -> bool {
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_database WHERE datname = $1)")
            .bind(name)
            .fetch_one(conn)
            .await
            .unwrap()
    }

    /// Drops the claim's databases whatever their comment, under its lock,
    /// when the test ends, also when it fails.
    struct Cleanup(Claim);

    impl Drop for Cleanup {
        fn drop(&mut self) {
            let claim = self.0.clone();
            let cleaned = std::thread::spawn(move || {
                let runtime = tokio::runtime::Runtime::new()?;
                runtime.block_on(async {
                    let mut admin = PgConnection::connect(&base()).await?;
                    lock(&mut admin, &claim).await?;
                    for name in [claim.staging(), claim.name.clone()] {
                        execute(
                            &mut admin,
                            format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"),
                        )
                        .await?;
                    }
                    unlock(&mut admin, &claim).await
                })
            })
            .join();
            if !matches!(cleaned, Ok(Ok(()))) && !std::thread::panicking() {
                panic!("could not drop the test databases of {}", self.0.name);
            }
        }
    }

    #[tokio::test]
    async fn a_drop_waits_for_a_creation_whose_hub_was_killed() {
        let claim = new_claim();
        let _cleanup = Cleanup(claim.clone());
        let mut observer = connect().await;

        // Holding a lock that conflicts with CREATE DATABASE's lock on the
        // template keeps the creation running after its hub is gone.
        let mut template = connect().await;
        execute(&mut template, "BEGIN".into()).await.unwrap();
        execute(
            &mut template,
            "COMMENT ON DATABASE template1 IS 'held by a test_hub test'".into(),
        )
        .await
        .unwrap();

        let mut hub = connect().await;
        let hub_pid = backend_pid(&mut hub).await;
        let creating = {
            let claim = claim.clone();
            tokio::spawn(async move { create_database(&mut hub, &claim).await })
        };
        wait_until_blocked(&mut observer, hub_pid).await;
        creating.abort();
        assert!(creating.await.unwrap_err().is_cancelled());

        let mut launcher = connect().await;
        let launcher_pid = backend_pid(&mut launcher).await;
        let dropping = {
            let claim = claim.clone();
            tokio::spawn(async move { drop_database(&mut launcher, &claim).await })
        };
        // The drop waits for the advisory lock that the killed hub's
        // backend still holds while its creation runs.
        wait_until_blocked(&mut observer, launcher_pid).await;
        assert!(!dropping.is_finished());

        execute(&mut template, "ROLLBACK".into()).await.unwrap();
        tokio::time::timeout(WAIT_LIMIT, dropping)
            .await
            .expect("the drop never finished")
            .unwrap()
            .unwrap();
        assert!(!exists(&mut observer, &claim.staging()).await);
        assert!(!exists(&mut observer, &claim.name).await);
    }

    #[tokio::test]
    async fn a_taken_name_fails_the_claim_and_the_drop_leaves_it() {
        let claim = new_claim();
        let _cleanup = Cleanup(claim.clone());
        let mut admin = connect().await;
        execute(&mut admin, format!("CREATE DATABASE {}", claim.name))
            .await
            .unwrap();

        let mut hub = connect().await;
        assert!(create_database(&mut hub, &claim).await.is_err());
        let refused = drop_database(&mut admin, &claim).await.unwrap_err();
        assert!(refused.to_string().contains(&claim.name), "{refused}");
        assert!(exists(&mut admin, &claim.name).await);
        assert!(!exists(&mut admin, &claim.staging()).await);
    }

    #[tokio::test]
    async fn only_the_owner_token_drops_the_database() {
        let claim = new_claim();
        let _cleanup = Cleanup(claim.clone());
        let mut admin = connect().await;
        create_database(&mut admin, &claim).await.unwrap();
        assert!(exists(&mut admin, &claim.name).await);
        assert!(!exists(&mut admin, &claim.staging()).await);

        let other = Claim::new(&claim.name, &random_hex16().unwrap()).unwrap();
        assert!(drop_database(&mut admin, &other).await.is_err());
        assert!(exists(&mut admin, &claim.name).await);

        drop_database(&mut admin, &claim).await.unwrap();
        assert!(!exists(&mut admin, &claim.name).await);
        // A drop that finds nothing is done.
        drop_database(&mut admin, &claim).await.unwrap();
    }

    #[test]
    fn claims_need_the_prefix_and_hex_digits() {
        assert!(Claim::new("ws_test_hub_0123456789abcdef", "0123456789abcdef").is_ok());
        assert!(Claim::new("other_0123456789abcdef", "0123456789abcdef").is_err());
        assert!(Claim::new("ws_test_hub_0123456789ABCDEF", "0123456789abcdef").is_err());
        assert!(Claim::new("ws_test_hub_0123456789abcdef", "0123").is_err());
    }
}
