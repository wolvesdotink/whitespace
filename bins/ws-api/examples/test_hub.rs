//! A hub for end-to-end tests of clients, such as the hub tests of
//! `packages/crypto`. Not for production.
//!
//! It creates a fresh database on the Postgres server that `DATABASE_URL`
//! names, migrates it with the production registry, generates a hub root
//! key, a hub media key and a hub directory key, certifies both working
//! keys under the root from 60 seconds before the start until 30 days
//! after it, starts the hub's keys as `ws-api` does, and serves the
//! complete API on an ephemeral port of 127.0.0.1 with the accept loop of
//! `ws-api`. Hosted storage is on, as `ws-api` runs it: a grant key and a
//! provider identity key, both generated, the grant key certified like the
//! working keys, the objects in a fresh directory under the system's
//! temporary directory, named after the database, and the base URL
//! `http://127.0.0.1:PORT/hosted-storage`. Whatever drops the database
//! removes that directory too: the hub when it stops, and `--drop` after
//! a killed hub. The directory answers for
//! that one provider. The account byte limit and the upload limit are the
//! defaults of `ws-api`, or what `WS_STORAGE_MAX_ACCOUNT_BYTES` and
//! `WS_STORAGE_MAX_UPLOADS` give, for a test of those limits. Every rate limit is off, since every
//! client of the tests comes from 127.0.0.1, except the budgets that
//! `WS_API_RATE_LIMIT_<CLASS>` settings give, as for `ws-api`: a test that
//! wants to see a 429 sets one.
//! `WS_TEST_HUB_COSTS` holds cost entries in the JSON lines of
//! `ws-api --enter-costs` (costs module README, "Entering costs from a
//! file"); the hub
//! takes them into its ledger before it serves, and refuses to start if
//! the ledger refuses them. Without it the ledger is empty. The hub does
//! not close cost months, so every month it serves has no number of
//! accounts.
//! `WS_TEST_HUB_COST_PAYMENTS` holds what a hub that takes payments would
//! have stored beside those costs: a JSON object with the rows of
//! `costs.month_payments` in `months` and those of `costs.rates` in `rates`.
//! `WS_TEST_HUB_PROVES_WEBSITES=yes` counts each website an owner names as
//! proven for 14 days, and as showing the code of every new root key, since
//! the hub fetches codes only from public addresses, where a test has no
//! website. Without it no website is proven.
//! `WS_TEST_HUB_REVIEWER` hands the hub's state a stand-in
//! `CommentReviewer` and runs the comments module's review task in this
//! process, as `ws-worker` runs it beside `ws-api`, so a test can see what
//! the review does: `pass` passes every comment, `rephrase` sends every
//! comment back with the reason `mockery`. Without it comments wait, as on
//! a hub without a reviewer; another value refuses to start.
//! `WS_TEST_HUB_MAILS` names a file. With it the hub keeps email addresses,
//! under a key of its own, and this process hands its mails out as `ws-worker`
//! does: it adds each to the file, one line of JSON with `to`, `subject` and
//! `text`, so a test can read a code or the token of a link, which leads to
//! `https://app.example`. No mail leaves the computer. Without it the
//! hub takes no address, as every hub does today.
//! `WS_TEST_HUB_WAY_BACK_OPENS=yes` counts each way back by mail as begun 14
//! days before it was, so the device that began it can take the account at once.
//! `WS_TEST_HUB_OLD_DEVICES=yes` counts the last device of an account as the one
//! that created it, which never is too new for a root key change.
//! `WS_TEST_HUB_VOICES=yes` lets organisations have a voice of their own, which
//! `ws-api` does not do yet (decision 0007, step 18).
//! `WS_TEST_HUB_NODES=yes` sends new uploads of an account that connected a
//! storage node to that node, which `ws-api` does not do yet (decision 0005,
//! step 11), and renews every lease at a node once a second, as if each were
//! due. This process itself fetches from the nodes, by the rules of `ws-fetch`,
//! and relays what lies there to viewers. It also converts videos, with the
//! service of `ws-transcode` in this process, without the walls its unit gives
//! it: `test_hub/ffmpeg.sh` stands in for ffmpeg, and knows one video. That
//! service runs on Linux alone, so a test hub on a Mac converts none. Its
//! storage removes once a second what nobody keeps, not every five minutes.
//! Without it nobody can connect a node.
//! `WS_TEST_HUB_AVIF=yes` takes photos as AVIF, which `aomdec` of the package
//! `aom-tools` decodes, one process for each, without the walls its unit gives
//! it. Without it the hub refuses them, as `ws-api` without a decoder.
//! `WS_TEST_HUB_PAYMENTS` holds the origin of the app, and gives the hub
//! the payment provider of `test_hub/payments.rs`, which sends the browser
//! back there: the double of `ws-core` with its pages and the controls of
//! a test under `/test-provider`. The test moves the database's clock and
//! with it the time of the payments module, and no worker runs the steps of
//! that module: a control does. It also takes the likes and views of parts
//! that are due by then, and moves the months of a partnership into the past.
//! Another control moves the hub's own clock and with it the last day of a part.
//! Without the setting the hub takes no payments, as every hub does today.
//! `WS_TEST_HUB_PAID_WORK=yes` opens all paid work between two sides that
//! signed terms, which no hub does yet (decision 0011, section 12): the parts
//! with a price and the partnerships, at the commission the ledger holds. It
//! opens projects with it, where a paid part takes place. Nobody can pay for
//! any without `WS_TEST_HUB_PAYMENTS`.
//! The hub writes the views of posts and stories once a second, not every half
//! minute as `ws-api` does.
//! `WS_TEST_HUB_ROOT_SEED` is the seed of the hub root key, 32 bytes in
//! base64url without padding, and `WS_TEST_HUB_PORT` the port. The browser
//! suite sets both: the app holds the hub's key and address from its build,
//! so a build serves more than one hub only if they stay the same. Without
//! them the key is generated and the port is a free one.
//! `WS_API_LEGAL_TEXTS_DIR` names the operator's legal texts, as for
//! `ws-api`. Without it, or with `none`, the hub publishes none.
//! The `WS_WEB_PUSH`, `WS_APPLE_PUSH` and `WS_GOOGLE_PUSH` settings turn
//! pushes on, as for `ws-api`. A push goes out only with `--handlers`.
//! `WS_STAFF_FIRST_OWNER_KEY` is the staff key of the first owner, as for
//! `ws-api`: the hub enrols it in its fresh database before it serves and
//! prints the owner's staff id in `first_owner`, where `ws-api` logs it.
//! Without it `first_owner` is null and the hub has no staff.
//! The database is named by `WS_TEST_HUB_DATABASE` if
//! that is set, and otherwise gets a random name; either way it is
//! `ws_test_hub_` followed by 16 lowercase hex digits. `WS_TEST_HUB_OWNER`
//! is the owner token, 16 lowercase hex digits, random if unset. Once the
//! hub accepts connections it prints one line of JSON to stdout:
//!
//! ```json
//! {"url":"http://127.0.0.1:PORT","hub_root_key":"<base64url>","database":"ws_test_hub_...","first_owner":null}
//! ```
//!
//! `hub_root_key` is the encoded ML-DSA-87 hub root key whose key id is
//! the audience of signed requests. The keys exist only in memory. When
//! stdin closes, the hub shuts down and attempts to drop its database.
//!
//! With `--handlers`, the hub also delivers outbox events to every
//! module's handlers, as `ws-worker` does beside `ws-api` in a deployment,
//! so a test can see what the handlers do, such as the erasure after an
//! account deletion. The dispatcher stops with the hub when stdin closes,
//! so one process and one guard do what a deployment's two processes do.
//!
//! Creating and dropping both hold a session-level advisory lock on the
//! maintenance database, keyed by the database name, so a drop waits for a
//! creation in progress, also one whose hub was killed. Creation makes a
//! staging database whose name includes the owner token, adds the token as
//! a comment, and then renames it to the final name. If the name is taken,
//! the rename fails and leaves that database alone. A drop removes the
//! staging database, and removes the database only if its comment is the
//! token; a database of that name with another comment stays, and the drop
//! fails.
//!
//! If the hub is killed, the launcher can use `--drop` with the same
//! database name and owner token to attempt cleanup. Set
//! `WS_TEST_HUB_DATABASE` and `WS_TEST_HUB_OWNER` explicitly on startup to
//! use the same name and token in a later `--drop` command:
//!
//! ```sh
//! DATABASE_URL=postgres://... WS_TEST_HUB_DATABASE=ws_test_hub_0123456789abcdef WS_TEST_HUB_OWNER=0123456789abcdef cargo run -p ws-api --example test_hub
//! DATABASE_URL=postgres://... cargo run -p ws-api --example test_hub -- --drop ws_test_hub_0123456789abcdef 0123456789abcdef
//! ```

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "the test hub tells the test that starts it its address on stdout and its errors on stderr"
)]

#[path = "test_hub/payments.rs"]
mod payments;

use std::io::Read;
use std::process::ExitCode;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sqlx::postgres::PgPoolOptions;
use sqlx::{AssertSqlSafe, Connection, PgConnection};
use tokio::net::TcpListener;
use ws_api::HubKeySettings;
use ws_api::HubMediaKey;
use ws_api::config::{HostedConfig, STORAGE_PATH};
use ws_api::config::{Limits, RateLimits};
use ws_crypto::{SignatureAlgorithm, SigningKey, VerifyingKey};
use ws_directory::{CertificateFile, DirectoryKey, ProviderSetting};
use ws_fetch::{Answer, CheckedAddress, Egress, FetchError};
use ws_organisations::{CodePlace, Organisations, ReadFuture, RecordFuture, WebsiteReader};
use ws_protocol::directory::{HubKeyCertificate, HubKeyRole, HubKeyState};
use ws_protocol::identity::Audience;
use ws_protocol::{ProviderId, UnixTime};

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
/// and the database if its comment is the token, and then the database's
/// storage directory. A database of that name with another comment stays,
/// with its directory, and this fails.
async fn drop_database(admin: &mut PgConnection, claim: &Claim) -> Result<(), Error> {
    lock(admin, claim).await?;
    let dropped = drop_locked(admin, claim).await;
    let unlocked = unlock(admin, claim).await;
    dropped?;
    unlocked?;
    match std::fs::remove_dir_all(storage_path(&claim.name)) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err.into()),
        _ => Ok(()),
    }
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

/// An active certificate for `key` in `role`, signed by `hub_root`, valid
/// from 60 seconds before `now` until 30 days after `now`.
fn certificate(
    hub_root: &SigningKey,
    name: &str,
    role: HubKeyRole,
    key: &VerifyingKey,
    now: u64,
) -> Result<CertificateFile, Error> {
    let signed = HubKeyCertificate::new(
        role,
        key,
        UnixTime::from_secs(now.saturating_sub(60)),
        UnixTime::from_secs(now + 30 * 86_400),
        HubKeyState::Active,
    )?
    .sign(hub_root)?;
    Ok(CertificateFile {
        name: name.to_owned(),
        bytes: signed.as_bytes().to_vec(),
    })
}

/// The storage limits: the defaults, or `WS_STORAGE_MAX_ACCOUNT_BYTES` and
/// `WS_STORAGE_MAX_UPLOADS`.
fn storage_limits() -> Result<ws_media::Limits, Error> {
    let mut limits = ws_media::Limits::default();
    if let Ok(bytes) = std::env::var("WS_STORAGE_MAX_ACCOUNT_BYTES") {
        limits.max_stored_bytes = bytes.parse()?;
    }
    if let Ok(uploads) = std::env::var("WS_STORAGE_MAX_UPLOADS") {
        limits.max_uploads = uploads.parse()?;
    }
    Ok(limits)
}

/// Where the hub of `database` keeps its objects.
fn storage_path(database: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("{database}_storage"))
}

/// The storage directory of a running hub, removed on drop. A killed hub
/// never drops it: `drop_database` removes it then.
struct StorageDir(std::path::PathBuf);

impl StorageDir {
    fn new(database: &str) -> Result<Self, Error> {
        let path = storage_path(database);
        std::fs::create_dir_all(&path)?;
        Ok(Self(path))
    }
}

impl Drop for StorageDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// How long the dispatcher of `--handlers`, and the review task of
/// `WS_TEST_HUB_REVIEWER`, may take to finish its round once stdin closed.
/// A round waits for its handlers, so a test that ends
/// while one runs gets a stop within this time; the deliveries of a round
/// cut short keep their lease, as after a crash, and the database goes
/// anyway.
const HANDLERS_STOP: std::time::Duration = std::time::Duration::from_secs(5);

/// The port of `WS_TEST_HUB_PORT`, or 0 for a free one.
fn chosen_port() -> Result<u16, Error> {
    match std::env::var("WS_TEST_HUB_PORT") {
        Ok(port) => Ok(port.parse().map_err(|_| "WS_TEST_HUB_PORT is not a port")?),
        Err(_) => Ok(0),
    }
}

/// The hub root key of `WS_TEST_HUB_ROOT_SEED`, or a new one.
fn root_key() -> Result<SigningKey, Error> {
    let Ok(text) = std::env::var("WS_TEST_HUB_ROOT_SEED") else {
        return Ok(SigningKey::generate(SignatureAlgorithm::MlDsa87)?);
    };
    let seed: [u8; 32] = URL_SAFE_NO_PAD
        .decode(text)
        .ok()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or("WS_TEST_HUB_ROOT_SEED is not 32 bytes in base64url")?;
    Ok(SigningKey::from_random_seed(
        SignatureAlgorithm::MlDsa87,
        &seed,
    ))
}

/// After this time a connection that nothing uses goes back to the server. A test file runs its hubs
/// until its end, and all files together would take more connections than a server gives.
const IDLE: Duration = Duration::from_secs(2);

async fn serve(base: &str, database: &str, handlers: bool) -> Result<(), Error> {
    let url = with_database(base, database)?;
    let app_url = std::env::var("WS_TEST_HUB_PAYMENTS").ok();
    if app_url.is_some() {
        payments::movable_clock(&url, database).await?;
    }
    let pool = PgPoolOptions::new()
        .max_connections(8)
        .idle_timeout(IDLE)
        .connect(&url)
        .await?;
    let organisations = if proves_websites() {
        Organisations::with_reader(EveryCode)
    } else {
        Organisations::new()
    };
    let mails = std::env::var("WS_TEST_HUB_MAILS").ok();
    let mut identity = ws_identity::Identity::new();
    if mails.is_some() {
        let key = ws_identity::EmailKey::from_random_bytes(&ws_crypto::random_bytes()?);
        identity = identity.with_email_key(Some(key));
    }
    let registry = ws_app::registry_with(identity, ws_costs::Costs::new(), organisations)?;
    registry.migrate(&pool).await?;
    take_in_costs(&pool).await?;
    prove_websites(&pool).await?;
    open_ways_back(&pool).await?;
    age_devices(&pool).await?;
    let first_owner = enrol_first_owner(&pool).await?;

    // Bound first, so the provider's base URL can name the port.
    let listener = TcpListener::bind(("127.0.0.1", chosen_port()?)).await?;
    let address = format!("http://{}", listener.local_addr()?);

    let hub_root = root_key()?;
    let audience = Audience::of(hub_root.verifying_key());
    let media_key = HubMediaKey::generate()?;
    let directory_key = DirectoryKey::generate()?;
    let grant_key = ws_media::GrantKey::from_seed(&ws_crypto::random_bytes()?);
    let provider_key = SigningKey::generate(SignatureAlgorithm::MlDsa65)?;
    let storage_dir = StorageDir::new(database)?;
    let hosted = HostedConfig {
        dir: storage_dir.0.clone(),
        provider_id: ProviderId::of(provider_key.verifying_key()),
        base_url: format!("{address}{}", STORAGE_PATH),
        grant_key,
        retired_grant_key: None,
        limits: storage_limits()?,
        sweep_interval: std::time::Duration::from_secs(if has_nodes() { 1 } else { 300 }),
        meter_interval: std::time::Duration::from_secs(3600),
        meter_lock_timeout: ws_api::config::DEFAULT_METER_LOCK_TIMEOUT,
        meter_read_timeout: ws_storage::DEFAULT_METER_READ_TIMEOUT,
    };
    // check-allow(test-clock): the hub this starts checks its certificates against the system clock.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    let settings = HubKeySettings {
        root_key: hub_root.verifying_key().clone(),
        certificates: vec![
            certificate(
                &hub_root,
                "media.cert",
                HubKeyRole::Media,
                media_key.verifying_key(),
                now,
            )?,
            certificate(
                &hub_root,
                "directory.cert",
                HubKeyRole::Directory,
                directory_key.verifying_key(),
                now,
            )?,
            certificate(
                &hub_root,
                "grant.cert",
                HubKeyRole::Grant,
                hosted.grant_key.verifying_key(),
                now,
            )?,
        ],
        media_key,
        directory_key,
        grant_key: Some(hosted.grant_key.verifying_key().clone()),
        providers: vec![ProviderSetting::new(
            provider_key.verifying_key().clone(),
            vec![hosted.base_url.clone()],
        )?],
    };
    // The hub starts as `ws-api` does: hosted storage claims its state,
    // the keys are checked against the hub clock, then the provider
    // recovers, all before it serves.
    let provider_pool = PgPoolOptions::new()
        .max_connections(4)
        .idle_timeout(IDLE)
        .connect(&url)
        .await?;
    let clock = ws_identity::IdentityDirectory::new();
    let started = ws_api::start_hub(
        &pool,
        &clock,
        settings,
        None,
        Some((&hosted, provider_pool)),
    )
    .await?;
    let stored = started.hosted.ok_or("hosted storage did not start")?;
    let media = match std::env::var("WS_TEST_HUB_AVIF").as_deref() {
        Ok("yes") => stored.media.clone().with_avif_decoder(avif_decoder()?),
        _ => stored.media.clone(),
    };
    let reviewer = comment_reviewer()?;
    let state = ws_api::with_hosted_media(
        ws_api::state(
            &registry,
            pool.clone(),
            audience,
            started.media_key,
            ws_api::FrankingKeys::new(ws_crypto::SymmetricKey::generate()?, Vec::new()),
            started.directory,
        ),
        media,
    );
    let state = match reviewer {
        Some(reviewer) => state.with_comment_reviewer(reviewer),
        None => state,
    };
    let vars = ws_app::config::Vars::from_process();
    let state = match ws_app::legal::LegalTexts::from_vars(&vars)? {
        Some(texts) => texts.publish(state),
        None => state,
    };
    let state = ws_app::config::PushSenders::from_vars(&vars)?
        .install(state)
        .with_extension(ws_stories::VideoStories::On)
        .with_extension(ws_costs::Stated {
            hosting: Some(ws_costs::Hosting::new(
                "Example Hosting",
                "https://hosting.example/energy",
            )?),
            prices: Some(ws_costs::UnitPrices::new("0.044", "0.001")?),
            electricity: Some(ws_costs::Electricity::new("5-40", "1000-10000")?),
        });
    let state = with_nodes(state, hub_root.verifying_key())?;
    let provider = match app_url {
        Some(app_url) => Some(payments::Provider::new(pool.clone(), &app_url).await?),
        None => None,
    };
    let state = match &provider {
        Some(provider) => state
            .with_request_verifier(ws_identity::IdentityVerifier::with_clock(
                audience,
                provider.clock.clone(),
            ))
            .with_extension(provider.service.clone())
            .with_extension(ws_core::ShareOffers(std::sync::Arc::new(
                provider.service.clone(),
            )))
            .with_extension(ws_core::PartsMoney(std::sync::Arc::new(payments::Parts)))
            .with_extension(ws_core::MonthsMoney(std::sync::Arc::new(payments::Months))),
        None => state,
    };
    let state = match std::env::var("WS_TEST_HUB_VOICES").as_deref() {
        Ok("yes") => state.with_extension(ws_core::VoicesOpen),
        _ => state,
    };
    let state = match std::env::var("WS_TEST_HUB_PAID_WORK").as_deref() {
        Ok("yes") => {
            state
                .with_extension(ws_core::ProjectsOpen)
                .with_extension(ws_core::PaidWorkOpen(std::sync::Arc::new(
                    ws_costs::StoredRate,
                )))
        }
        _ => state,
    };
    let sends = mails.is_some();
    let state = match mails {
        Some(file) => state
            .with_mail_sender(MailFile(file.into()))
            .with_extension(ws_identity::AppUrl("https://app.example".to_owned())),
        None => state,
    };
    let review_state = state.clone();
    // Every client of the tests comes from 127.0.0.1, so the budgets are
    // off but for the `WS_API_RATE_LIMIT_<CLASS>` settings a test passes.
    let limits = Limits {
        rate: RateLimits::off().read_classes(&vars)?,
        ..Limits::default()
    };
    let scans = tokio::spawn(ws_api::scan_videos(state.clone()));
    let views = tokio::spawn(write_views(state.clone()));
    let app = ws_api::mount_storage(
        ws_api::app(&registry, state, limits)?,
        stored.router.clone(),
    );
    let app = match provider {
        Some(provider) => app
            .clone()
            .merge(provider.routes(review_state.clone(), app)),
        None => app,
    };

    let line = serde_json::json!({
        "url": address,
        "hub_root_key": URL_SAFE_NO_PAD.encode(hub_root.verifying_key().as_bytes()),
        "database": database,
        "first_owner": first_owner,
    });
    println!("{line}");

    let shutdown = ws_core::CancellationToken::new();
    let dispatcher = if handlers {
        let dispatcher = ws_core::Dispatcher::new(
            ws_app::handler_state(pool.clone()),
            &registry,
            ws_core::DispatcherConfig::default(),
        )?;
        Some(tokio::spawn(dispatcher.run(shutdown.clone())))
    } else {
        None
    };
    let review: Vec<_> = registry
        .tasks()
        .filter(|(module, task)| match *module {
            "comments" => reviewer.is_some(),
            "identity" => sends && task.name() == "send_mails",
            _ => false,
        })
        .map(|(_, task)| tokio::spawn(task.run(review_state.clone(), shutdown.clone())))
        .collect();
    let stdin_closed = shutdown.clone();
    tokio::spawn(async move {
        // Reading stdin blocks, so it runs on a thread of its own.
        let _ = tokio::task::spawn_blocking(|| {
            let mut sink = Vec::new();
            let _ = std::io::stdin().read_to_end(&mut sink);
        })
        .await;
        stdin_closed.cancel();
    });
    // The accept loop of `ws-api`, with the provider's connection limits.
    let limits = stored.connection_limits;
    ws_api::serve(
        listener,
        app,
        ws_storage_http::ConnectionAdmission::new(&limits),
        limits.header_read_timeout,
        shutdown,
    )
    .await;
    scans.abort();
    views.abort();
    if let Some(dispatcher) = dispatcher {
        stop(dispatcher).await;
    }
    for task in review {
        stop(task).await;
    }
    stored.shut_down(std::time::Duration::from_secs(30)).await;
    pool.close().await;
    drop(storage_dir);
    Ok(())
}

/// Waits up to [`HANDLERS_STOP`] for `background` to see the shutdown,
/// then aborts it.
async fn stop<T>(background: tokio::task::JoinHandle<T>) {
    let abort = background.abort_handle();
    if tokio::time::timeout(HANDLERS_STOP, background)
        .await
        .is_err()
    {
        abort.abort();
    }
}

/// The file `WS_TEST_HUB_MAILS` names, which takes every mail.
struct MailFile(std::path::PathBuf);

impl MailFile {
    fn add(&self, mail: &ws_core::Mail<'_>) -> std::io::Result<()> {
        use std::io::Write;
        let line = serde_json::json!({"to": mail.to, "subject": mail.subject, "text": mail.text});
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.0)?;
        file.write_all(format!("{line}\n").as_bytes())
    }
}

impl ws_core::MailSender for MailFile {
    fn send<'a>(&'a self, mail: ws_core::Mail<'a>) -> ws_core::MailFuture<'a> {
        Box::pin(async move {
            self.add(&mail).map_err(|_| ws_core::MailError {
                step: "write",
                status: None,
            })
        })
    }
}

/// The stand-in reviewer `WS_TEST_HUB_REVIEWER` names: the one verdict it
/// gives every comment.
#[derive(Clone, Copy)]
struct StandIn(ws_core::Verdict);

impl ws_core::CommentReviewer for StandIn {
    fn review<'a>(&'a self, _: &'a ws_core::ReviewInput) -> ws_core::ReviewFuture<'a> {
        Box::pin(async move { Ok(self.0) })
    }
}

/// The reviewer `WS_TEST_HUB_REVIEWER` names, or `None` without it.
fn comment_reviewer() -> Result<Option<StandIn>, Error> {
    use ws_core::{ReviewReason, Verdict};
    match std::env::var("WS_TEST_HUB_REVIEWER").as_deref() {
        Err(std::env::VarError::NotPresent) => Ok(None),
        Ok("pass") => Ok(Some(StandIn(Verdict::Pass))),
        Ok("rephrase") => Ok(Some(StandIn(Verdict::Rephrase(ReviewReason::Mockery)))),
        _ => Err("WS_TEST_HUB_REVIEWER is pass, rephrase, or unset".into()),
    }
}

/// Whether `WS_TEST_HUB_NODES` is `yes`.
fn has_nodes() -> bool {
    std::env::var("WS_TEST_HUB_NODES").as_deref() == Ok("yes")
}

/// `state` with uploads to storage nodes and the renewal of their leases, if
/// [`has_nodes`].
fn with_nodes(
    state: ws_core::AppState,
    hub_root: &VerifyingKey,
) -> Result<ws_core::AppState, Error> {
    if !has_nodes() {
        return Ok(state);
    }
    let egress = ws_fetch::Egress::Own;
    // Longer than `ws-api` waits, so a slow machine changes no answer.
    let nodes = ws_media::Nodes::new(hub_root, &egress)?
        .with_uploads()
        .with_patience(std::time::Duration::from_secs(20));
    let relay = ws_media::Relay::new(&egress)?;
    let state = state
        .with_extension(egress)
        .with_extension(nodes)
        .with_extension(relay);
    #[cfg(target_os = "linux")]
    let state = state.with_extension(converter()?);
    tokio::spawn(renew_node_leases(state.clone()));
    tokio::spawn(convert_videos(state.clone()));
    Ok(state)
}

/// What decodes a photo that comes as AVIF, on a socket of this process.
fn avif_decoder() -> Result<ws_media::AvifDecoder, Error> {
    let name = format!("ws-test-hub-{}-aomdec.sock", std::process::id());
    let path = std::env::temp_dir().join(name);
    // One that an earlier process of this number left.
    let _ = std::fs::remove_file(&path);
    let listener = std::os::unix::net::UnixListener::bind(&path)?;
    std::thread::spawn(move || {
        for connection in listener.incoming() {
            let done = connection.and_then(|connection| {
                let input = std::os::fd::OwnedFd::from(connection.try_clone()?);
                // The command of deploy/files/ws-avif-decoder@.service.
                std::process::Command::new("aomdec")
                    .args(["--codec=av1", "--rawvideo", "--threads=1", "-o", "-", "-"])
                    .stdin(input)
                    .stdout(std::os::fd::OwnedFd::from(connection))
                    .status()
            });
            if !matches!(done, Ok(status) if status.success()) {
                eprintln!("a photo was not decoded: {done:?}");
            }
        }
    });
    Ok(ws_media::AvifDecoder::new(path))
}

/// The service that makes smaller versions, on a port of this process.
#[cfg(target_os = "linux")]
fn converter() -> Result<ws_media::Transcoders, Error> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let address = format!("http://{}", listener.local_addr()?);
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/test_hub/ffmpeg.sh");
    std::thread::spawn(move || {
        let service = ws_transcode::Service {
            folder: std::env::temp_dir(),
            ..ws_transcode::Service::new(script.into())
        };
        for connection in listener.incoming() {
            let done = connection
                .and_then(|connection| Ok(service.run(connection.try_clone()?, connection)));
            if !matches!(done, Ok(Ok(()))) {
                eprintln!("a video was not converted: {done:?}");
            }
        }
    });
    Ok(ws_media::Transcoders::new([address.as_str()])?)
}

/// Has the videos of posts converted, and looks for the next once a second, as
/// if a video whose post came after its manifest were due at once.
async fn convert_videos(state: ws_core::AppState) {
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
    loop {
        interval.tick().await;
        let due = "UPDATE media.renditions SET free_at = now() WHERE claim IS NULL";
        if let Err(error) = sqlx::query(due).execute(state.pool()).await {
            eprintln!("could not make the videos due: {error}");
        }
        if let Err(error) = ws_media::convert_next_video(&state).await {
            eprintln!("could not have a video converted: {error}");
        }
    }
}

/// Writes the views that wait once a second.
async fn write_views(state: ws_core::AppState) {
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
    loop {
        interval.tick().await;
        ws_api::write_views(&state).await;
    }
}

/// Renews the leases at storage nodes until the process ends.
async fn renew_node_leases(state: ws_core::AppState) {
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
    loop {
        interval.tick().await;
        let due = sqlx::query("UPDATE media.leases SET next_attempt_at = 0 WHERE renew")
            .execute(state.pool())
            .await;
        if let Err(error) = due {
            eprintln!("could not make the leases due: {error}");
        }
        if let Err(error) = ws_media::renew_node_leases(&state).await {
            eprintln!("could not renew the leases at nodes: {error}");
        }
    }
}

/// Takes the cost entries of `WS_TEST_HUB_COSTS` into the ledger, as
/// `ws-api --enter-costs` takes in a file, so a test can read
/// `GET /costs/months` with entries. Without the setting the ledger stays
/// empty.
async fn take_in_costs(pool: &sqlx::PgPool) -> Result<(), Error> {
    let Ok(lines) = std::env::var("WS_TEST_HUB_COSTS") else {
        return Ok(());
    };
    let file = ws_costs::ManualFile::new(lines.into_bytes());
    ws_costs::take_in(pool, &file).await?;
    let Ok(rows) = std::env::var("WS_TEST_HUB_COST_PAYMENTS") else {
        return Ok(());
    };
    for insert in [
        "INSERT INTO costs.month_payments SELECT rows.* FROM \
         jsonb_populate_recordset(NULL::costs.month_payments, $1::jsonb -> 'months') AS rows",
        "INSERT INTO costs.rates SELECT rows.* FROM \
         jsonb_populate_recordset(NULL::costs.rates, $1::jsonb -> 'rates') AS rows",
    ] {
        sqlx::query(insert).bind(&rows).execute(pool).await?;
    }
    Ok(())
}

fn proves_websites() -> bool {
    std::env::var("WS_TEST_HUB_PROVES_WEBSITES").as_deref() == Ok("yes")
}

/// Every website shows the code of every root key in its DNS, and answers
/// nothing else.
struct EveryCode;

impl WebsiteReader for EveryCode {
    fn read<'a>(&'a self, _: &'a CheckedAddress, _: CodePlace, _: &'a Egress) -> ReadFuture<'a> {
        Box::pin(async { Err::<Answer, _>(FetchError::Unavailable) })
    }

    fn has_record<'a>(
        &'a self,
        _: &'a CheckedAddress,
        place: CodePlace,
        _: &'a str,
        _: &'a Egress,
    ) -> RecordFuture<'a> {
        Box::pin(async move { Ok(place.record == "_whitespace-root-key") })
    }
}

/// Makes the database prove each website an owner names, if
/// [`proves_websites`], as one that the hub has known for 14 days: at the
/// commit, since the hub ends the proof of the former website after it stores
/// the new one.
async fn prove_websites(pool: &sqlx::PgPool) -> Result<(), Error> {
    if !proves_websites() {
        return Ok(());
    }
    sqlx::raw_sql(
        "CREATE FUNCTION organisations.test_prove() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
             INSERT INTO organisations.verified_websites (website, organisation)
             VALUES (NEW.website, NEW.id);
             INSERT INTO organisations.proven_websites (organisation, website, proven_at)
             VALUES (NEW.id, NEW.website, now() - interval '14 days') ON CONFLICT DO NOTHING;
             RETURN NULL;
         END $$;
         CREATE CONSTRAINT TRIGGER test_prove AFTER UPDATE OF website
         ON organisations.organisations DEFERRABLE INITIALLY DEFERRED
         FOR EACH ROW EXECUTE FUNCTION organisations.test_prove();",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// With `WS_TEST_HUB_WAY_BACK_OPENS=yes`, puts the start of each way back by
/// mail 14 days back.
async fn open_ways_back(pool: &sqlx::PgPool) -> Result<(), Error> {
    if std::env::var("WS_TEST_HUB_WAY_BACK_OPENS").as_deref() != Ok("yes") {
        return Ok(());
    }
    sqlx::raw_sql(
        "CREATE FUNCTION identity.test_open() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
             NEW.started_at := NEW.started_at - 14 * 86400;
             RETURN NEW;
         END $$;
         CREATE TRIGGER test_open BEFORE INSERT ON identity.recoveries
         FOR EACH ROW EXECUTE FUNCTION identity.test_open();",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// With `WS_TEST_HUB_OLD_DEVICES=yes`, makes each device that comes to an
/// account the one that created it. Dating its key back would not do: the hub
/// gives out no standing from before the certificate.
async fn age_devices(pool: &sqlx::PgPool) -> Result<(), Error> {
    if std::env::var("WS_TEST_HUB_OLD_DEVICES").as_deref() != Ok("yes") {
        return Ok(());
    }
    sqlx::raw_sql(
        "CREATE FUNCTION identity.test_age() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
             UPDATE identity.accounts SET creation_key_id = NEW.key_id
             WHERE account = NEW.account;
             RETURN NULL;
         END $$;
         CREATE TRIGGER test_age AFTER UPDATE OF recorded_at ON identity.device_keys
         FOR EACH ROW EXECUTE FUNCTION identity.test_age();",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Enrols the key of `WS_STAFF_FIRST_OWNER_KEY` as the first owner with
/// the function `ws-api` starts with, and answers the owner's staff id in
/// hex, or `None` without the setting.
async fn enrol_first_owner(pool: &sqlx::PgPool) -> Result<Option<String>, Error> {
    // An empty value is no setting, as for `ws-api`.
    let Some(text) = std::env::var("WS_STAFF_FIRST_OWNER_KEY")
        .ok()
        .filter(|text| !text.is_empty())
    else {
        return Ok(None);
    };
    let key = ws_staff::parse_staff_key(&text)
        .ok_or("WS_STAFF_FIRST_OWNER_KEY is not an encoded ML-DSA-65 key in base64url")?;
    match ws_staff::enrol_first_owner(pool, &key).await? {
        ws_staff::FirstOwner::Enrolled(staff) | ws_staff::FirstOwner::Recorded(staff) => Ok(Some(
            staff
                .as_bytes()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
        )),
        ws_staff::FirstOwner::StaffExist => Err("the fresh database has staff".into()),
    }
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
    let handlers = match args.as_slice() {
        [] => false,
        [flag] if flag == "--handlers" => true,
        _ => return Err("the arguments are --handlers, or --drop <database> <owner token>".into()),
    };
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
    let served = serve(&base, &claim.name, handlers).await;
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
    //! `DATABASE_URL`.

    use std::time::Duration;

    use super::*;

    /// The limit of one wait or cleanup attempt.
    const WAIT_LIMIT: Duration = Duration::from_secs(30);

    fn base() -> String {
        std::env::var("DATABASE_URL").expect("the test hub tests need DATABASE_URL")
    }

    async fn connect() -> Result<PgConnection, Error> {
        Ok(PgConnection::connect(&base()).await?)
    }

    fn new_claim() -> Claim {
        let name = format!("{PREFIX}{}", random_hex16().unwrap());
        Claim::new(&name, &random_hex16().unwrap()).unwrap()
    }

    async fn exists(conn: &mut PgConnection, name: &str) -> Result<bool, Error> {
        Ok(
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_database WHERE datname = $1)")
                .bind(name)
                .fetch_one(conn)
                .await?,
        )
    }

    /// Attempts to drop both claim databases under the claim's advisory
    /// lock, with a time limit.
    struct Cleanup {
        claim: Claim,
    }

    impl Cleanup {
        fn new(claim: &Claim) -> Self {
            Self {
                claim: claim.clone(),
            }
        }
    }

    /// Drops the claim's databases whatever their comment, under its lock.
    async fn clean_claim(claim: &Claim) -> Result<(), Error> {
        let mut admin = connect().await?;
        lock(&mut admin, claim).await?;
        for name in [claim.staging(), claim.name.clone()] {
            execute(
                &mut admin,
                format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"),
            )
            .await?;
        }
        unlock(&mut admin, claim).await
    }

    /// `work` with `WAIT_LIMIT` as its time limit.
    async fn bounded(work: impl Future<Output = Result<(), Error>>) -> Result<(), Error> {
        match tokio::time::timeout(WAIT_LIMIT, work).await {
            Ok(done) => done,
            Err(_) => Err("it did not finish in time".into()),
        }
    }

    impl Drop for Cleanup {
        fn drop(&mut self) {
            let claim = self.claim.clone();
            let failure = std::thread::spawn(move || -> Option<String> {
                let runtime = match tokio::runtime::Runtime::new() {
                    Ok(runtime) => runtime,
                    Err(err) => return Some(format!("no runtime for the cleanup: {err}")),
                };
                runtime
                    .block_on(bounded(clean_claim(&claim)))
                    .err()
                    .map(|err| format!("the databases of {}: {err}", claim.name))
            })
            .join()
            .unwrap_or_else(|_| Some("the cleanup thread panicked".to_owned()));
            if let Some(failure) = failure
                && !std::thread::panicking()
            {
                panic!("could not drop {failure}");
            }
        }
    }

    #[tokio::test]
    async fn a_taken_name_fails_the_claim_and_the_drop_leaves_it() {
        let claim = new_claim();
        let _cleanup = Cleanup::new(&claim);
        let mut admin = connect().await.unwrap();
        execute(&mut admin, format!("CREATE DATABASE {}", claim.name))
            .await
            .unwrap();

        let mut hub = connect().await.unwrap();
        assert!(create_database(&mut hub, &claim).await.is_err());
        let refused = drop_database(&mut admin, &claim).await.unwrap_err();
        assert!(refused.to_string().contains(&claim.name), "{refused}");
        assert!(exists(&mut admin, &claim.name).await.unwrap());
        assert!(!exists(&mut admin, &claim.staging()).await.unwrap());
    }

    #[tokio::test]
    async fn only_the_owner_token_drops_the_database() {
        let claim = new_claim();
        let _cleanup = Cleanup::new(&claim);
        let mut admin = connect().await.unwrap();
        create_database(&mut admin, &claim).await.unwrap();
        assert!(exists(&mut admin, &claim.name).await.unwrap());
        assert!(!exists(&mut admin, &claim.staging()).await.unwrap());

        let other = Claim::new(&claim.name, &random_hex16().unwrap()).unwrap();
        assert!(drop_database(&mut admin, &other).await.is_err());
        assert!(exists(&mut admin, &claim.name).await.unwrap());

        drop_database(&mut admin, &claim).await.unwrap();
        assert!(!exists(&mut admin, &claim.name).await.unwrap());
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
