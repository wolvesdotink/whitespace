//! The messaging module on a database from `sqlx::test`, stand-ins for the
//! modules it asks, and devices that make real key packages and groups.

#![allow(dead_code, reason = "each test target uses part of these helpers")]

/// The MLS client of the tests of `ws-mls`.
#[path = "../../../../ws-mls/tests/support/mod.rs"]
pub mod mls;

use std::collections::{HashMap, HashSet};
use std::future::ready;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Request, StatusCode};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use tower::ServiceExt as _;
use ws_core::{
    AccountStanding, AppState, BlockCheck, Caller, CollaborationRequests, DeviceKeyRecord,
    HeldRequest, KeyDirectory, LookupError, LookupFuture, MessagePushes, MessageTagger,
    ModuleRegistry, Problem, ReportedRequest, RequestPlace, RequestVerifier, Standing,
    ThreadPeople, UnverifiedRequest, VerifyFuture,
};
use ws_crypto::SymmetricKey;
use ws_protocol::{AccountId, KeyId, TaggedFields, UnixTime};

pub use mls::account;
use mls::{CertifiedClient, hub, serialize_key_package};

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// What the other modules know. It also verifies requests:
/// `Whitespace-Signature: <key id>` signs as that device.
#[derive(Clone, Default)]
pub struct Others(Arc<Mutex<World>>);

#[derive(Default)]
pub struct World {
    pub deleted: HashSet<AccountId>,
    pub closed: HashSet<AccountId>,
    pub suspended: HashMap<AccountId, UnixTime>,
    pub devices: HashMap<KeyId, DeviceKeyRecord>,
    pub blocks: HashSet<(AccountId, AccountId)>,
    /// Who belongs to the thread of each request.
    pub threads: HashMap<[u8; 16], ThreadPeople>,
    /// Who sent a message, and the devices it waits for.
    pub arrived: Vec<(AccountId, Vec<KeyId>)>,
    /// The devices that read their queue.
    pub read: Vec<KeyId>,
    /// The hub clock, in seconds since the Unix epoch.
    pub clock: u64,
}

impl Others {
    pub fn world(&self) -> MutexGuard<'_, World> {
        self.0.lock().expect("the world")
    }
}

/// The franking key of the test hub.
pub fn franking_key() -> SymmetricKey {
    SymmetricKey::from_random_bytes(&[0xf4; 32])
}

impl MessageTagger for Others {
    fn tag(&self, fields: &TaggedFields, commitment: &[u8; 32]) -> [u8; 32] {
        fields.tag(&franking_key(), commitment)
    }
}

fn answer<'a, T: Send + 'a>(value: T) -> LookupFuture<'a, T> {
    Box::pin(ready(Ok(value)))
}

fn not_asked<'a, T: Send + 'a>() -> LookupFuture<'a, T> {
    Box::pin(ready(Err(LookupError::Internal("not asked by the module"))))
}

impl RequestVerifier for Others {
    fn verify<'a>(&'a self, _: &'a PgPool, request: UnverifiedRequest<'a>) -> VerifyFuture<'a> {
        let signer = &request.headers["whitespace-signature"];
        let world = self.world();
        let mut devices = world.devices.iter();
        let caller = devices
            .find(|(id, _)| *signer == hex(id.as_bytes()))
            .map(|(id, record)| {
                let until = world.suspended.get(&record.account).copied();
                Caller::new(record.account, *id)
                    .with_suspension(until.map(ws_core::Suspended::Until))
            })
            .ok_or_else(|| Problem::new(StatusCode::UNAUTHORIZED));
        Box::pin(ready(caller))
    }
}

impl AccountStanding for Others {
    /// Takes the lock the identity module takes, which waits for a deletion:
    /// see [`Site::lock_for_deletion`].
    fn lock_standing<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<Standing>> {
        Box::pin(async move {
            let ids: Vec<_> = accounts.iter().map(|a| a.as_bytes().to_vec()).collect();
            sqlx::query(
                "SELECT 1 FROM test_identity.accounts WHERE account = ANY($1) \
                 ORDER BY account FOR SHARE",
            )
            .bind(&ids)
            .execute(conn)
            .await
            .map_err(LookupError::Database)?;
            let world = self.world();
            let known = |account: &_| world.devices.values().any(|d| d.account == *account);
            let standing = |account| match (world.deleted.contains(account), known(account)) {
                (true, _) => Standing::Deleted,
                (false, true) => Standing::Active,
                (false, false) => Standing::Unknown,
            };
            Ok(accounts.iter().map(standing).collect())
        })
    }

    fn deleted<'a>(
        &'a self,
        _: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        let deleted = &self.world().deleted;
        let deleted = accounts.iter().filter(|id| deleted.contains(id));
        answer(deleted.copied().collect())
    }

    fn hidden<'a>(
        &'a self,
        _: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        let world = self.world();
        let hidden = |id: &&_| world.deleted.contains(id) || world.closed.contains(id);
        answer(accounts.iter().filter(hidden).copied().collect())
    }
}

impl MessagePushes for Others {
    fn arrived<'a>(
        &'a self,
        _: &'a mut PgConnection,
        sender: &'a AccountId,
        devices: &'a [KeyId],
    ) -> LookupFuture<'a, ()> {
        let mut devices = devices.to_vec();
        devices.sort_unstable();
        self.world().arrived.push((*sender, devices));
        answer(())
    }

    fn read<'a>(&'a self, _: &'a mut PgConnection, device: &'a KeyId) -> LookupFuture<'a, ()> {
        self.world().read.push(*device);
        answer(())
    }
}

impl BlockCheck for Others {
    fn blocked_among<'a>(
        &'a self,
        _: &'a mut PgConnection,
        account: &'a AccountId,
        others: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        let blocks = &self.world().blocks;
        let blocked =
            |b: &&AccountId| blocks.contains(&(*account, **b)) || blocks.contains(&(**b, *account));
        answer(others.iter().filter(blocked).copied().collect())
    }

    fn lock_blocked_between<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a AccountId,
        _: &'a AccountId,
    ) -> LookupFuture<'a, [bool; 2]> {
        not_asked()
    }
}

impl CollaborationRequests for Others {
    fn request_places<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a dyn AccountStanding,
        _: &'a dyn BlockCheck,
        _: &'a AccountId,
        _: &'a [[u8; 16]],
    ) -> LookupFuture<'a, Vec<([u8; 16], RequestPlace)>> {
        not_asked()
    }

    fn reported_request<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [u8; 16],
        _: &'a AccountId,
        _: bool,
    ) -> LookupFuture<'a, Option<ReportedRequest>> {
        not_asked()
    }

    fn held_request<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [u8; 16],
        _: &'a AccountId,
    ) -> LookupFuture<'a, Option<HeldRequest>> {
        not_asked()
    }

    fn withhold_request<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [u8; 16],
        _: [u8; 16],
    ) -> LookupFuture<'a, bool> {
        not_asked()
    }

    fn lift_request<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [u8; 16],
        _: [u8; 16],
    ) -> LookupFuture<'a, ()> {
        not_asked()
    }

    fn thread_people<'a>(
        &'a self,
        _: &'a AppState,
        _: &'a mut PgConnection,
        request: &'a [u8; 16],
    ) -> LookupFuture<'a, ThreadPeople> {
        answer(
            self.world()
                .threads
                .get(request)
                .cloned()
                .unwrap_or_default(),
        )
    }

    fn offered_threads<'a>(
        &'a self,
        _: &'a AppState,
        _: &'a mut PgConnection,
        _: &'a AccountId,
        _: &'a [[u8; 16]],
    ) -> LookupFuture<'a, Vec<([u8; 16], AccountId)>> {
        not_asked()
    }
}

impl KeyDirectory for Others {
    fn lock_device_key<'a>(
        &'a self,
        _: &'a mut PgConnection,
        key_id: &'a KeyId,
    ) -> LookupFuture<'a, Option<DeviceKeyRecord>> {
        answer(self.world().devices.get(key_id).cloned())
    }

    fn device_keys<'a>(
        &'a self,
        _: &'a mut PgConnection,
        key_ids: &'a [KeyId],
    ) -> LookupFuture<'a, Vec<(KeyId, DeviceKeyRecord)>> {
        let devices = &self.world().devices;
        let record = |id: &KeyId| Some((*id, devices.get(id)?.clone()));
        answer(key_ids.iter().filter_map(record).collect())
    }

    fn hub_clock<'a>(&'a self, _: &'a mut PgConnection) -> LookupFuture<'a, UnixTime> {
        answer(UnixTime::from_secs(self.world().clock))
    }

    fn peek_hub_clock<'a>(&'a self, conn: &'a mut PgConnection) -> LookupFuture<'a, UnixTime> {
        self.hub_clock(conn)
    }

    fn hub_clock_at_least<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: UnixTime,
    ) -> LookupFuture<'a, UnixTime> {
        not_asked()
    }
}

/// A device with a key the directory knows.
pub struct Device {
    pub id: KeyId,
    pub client: CertifiedClient,
}

impl Device {
    /// A new key package in base64url, with the lifetime OpenMLS gives it:
    /// 84 days.
    pub fn package(&self) -> String {
        base64(&serialize_key_package(&self.client.key_package()))
    }
}

pub fn base64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// An answer with its body read.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Value,
}

impl Reply {
    #[track_caller]
    pub fn assert(&self, status: StatusCode) -> &Self {
        assert_eq!(self.status, status, "{:#}", self.body);
        self
    }

    #[track_caller]
    pub fn assert_refused(&self, status: u16, code: &str) {
        let found = (self.status.as_u16(), self.body["code"].as_str());
        assert_eq!(found, (status, Some(code)), "{:#}", self.body);
    }

    /// The data of each key package a fetch handed out.
    pub fn packages(&self) -> Vec<&str> {
        let packages = self.body["key_packages"].as_array().expect("a list");
        packages.iter().filter_map(|p| p["data"].as_str()).collect()
    }
}

/// The module on a test database.
pub struct Site {
    router: Router,
    registry: ModuleRegistry,
    pub pool: PgPool,
    pub state: AppState,
    pub others: Others,
}

impl Site {
    pub async fn start(pool: PgPool) -> Self {
        let mut registry = ModuleRegistry::new();
        let registered = registry.register(ws_messaging::Messaging);
        registered.expect("register");
        registry.migrate(&pool).await.expect("migrate");
        // The rows that carry the locks: one for each `account(n)`.
        let accounts = "CREATE SCHEMA test_identity; \
             CREATE TABLE test_identity.accounts AS \
             SELECT decode(repeat(lpad(to_hex(n), 2, '0'), 16), 'hex') AS account \
             FROM generate_series(1, 9) n";
        sqlx::raw_sql(accounts).execute(&pool).await.expect("rows");
        let others = Others::default();
        let state = AppState::new(pool.clone())
            .with_request_verifier(others.clone())
            .with_account_standing(others.clone())
            .with_block_check(others.clone())
            .with_collaboration_requests(others.clone())
            .with_message_tagger(others.clone())
            .with_message_pushes(others.clone())
            .with_key_directory(others.clone());
        let (router, _) = registry.router().split_for_parts();
        Self {
            router: router.with_state(state.clone()),
            registry,
            pool,
            state,
            others,
        }
    }

    /// A new device of `account`, known to the directory.
    pub fn device(&self, account: AccountId) -> Device {
        let client = CertifiedClient::new(account);
        let id = hub::key_id(&client);
        let key = client.device_key.verifying_key().as_bytes().to_vec();
        self.know(account, id, key);
        Device { id, client }
    }

    fn know(&self, account: AccountId, id: KeyId, key: Vec<u8>) {
        let record = DeviceKeyRecord {
            account,
            key,
            revoked_at: None,
        };
        self.others.world().devices.insert(id, record);
    }

    /// Stores `count` regular rows for a device without the route: enough
    /// to reach a limit without making as many key packages. A row that is
    /// not `expired` never expires.
    pub async fn stock(&self, account: AccountId, device: KeyId, count: i32, expired: bool) {
        sqlx::query(
            "INSERT INTO messaging.key_packages \
             (id, account, device_key_id, key_package, published_at, expires_at) \
             SELECT decode(md5($2::text || n), 'hex'), $1, $2, '', 0, $3 \
             FROM generate_series(1, $4) n",
        )
        .bind(&account.as_bytes()[..])
        .bind(&device.as_bytes()[..])
        .bind(if expired { 1 } else { i64::MAX })
        .bind(count)
        .execute(&self.pool)
        .await
        .expect("stock");
    }

    /// `count` more devices of `account`, each with one stocked row.
    pub async fn stocked_devices(&self, account: AccountId, count: u8, expired: bool) {
        for n in 0..count {
            let id = KeyId::from_bytes([n; 32]);
            self.know(account, id, Vec::new());
            self.stock(account, id, 1, expired).await;
        }
    }

    /// The number that `query` reads.
    pub async fn number(&self, query: &'static str) -> i64 {
        let number = sqlx::query_scalar(query).fetch_one(&self.pool).await;
        number.expect("a number")
    }

    /// What the export of `account` says of its groups.
    pub async fn exported_groups(&self, account: AccountId) -> Vec<Value> {
        let mut tx = self.pool.begin().await.expect("begin");
        let header = ws_core::BundleHeader {
            account: hex(account.as_bytes()),
            hub: String::new(),
            exported_at: 0,
        };
        let (mut sink, mut chunks) = ws_core::ExportSink::channel(16_384, 65_536);
        let exports = self.registry.account_exports();
        let others = &self.others;
        ws_core::write_bundle(
            &mut tx, others, None, &exports, &account, &header, &mut sink,
        )
        .await
        .expect("export");
        drop(sink);
        let mut bundle = Vec::new();
        while let Some(chunk) = chunks.recv().await {
            bundle.extend_from_slice(&chunk.bytes);
        }
        let lines = bundle.split(|byte| *byte == b'\n');
        let lines = lines.filter_map(|line| serde_json::from_slice::<Value>(line).ok());
        let records = lines.filter(|line| line["type"] == "record");
        records.map(|record| record["data"].clone()).collect()
    }

    /// Begins the deletion of `account` as the identity module does: with
    /// its row locked against everybody who holds the standing.
    pub async fn lock_for_deletion(&self, account: AccountId) -> Transaction<'_, Postgres> {
        let mut tx = self.pool.begin().await.expect("begin");
        sqlx::query("SELECT 1 FROM test_identity.accounts WHERE account = $1 FOR UPDATE")
            .bind(&account.as_bytes()[..])
            .execute(&mut *tx)
            .await
            .expect("lock");
        tx
    }

    /// Records the deletion and its event in `tx`, and commits it.
    pub async fn delete(&self, mut tx: Transaction<'_, Postgres>, account: AccountId) {
        ws_core::erase_account(&mut tx, &account)
            .await
            .expect("erase");
        self.others.world().deleted.insert(account);
        tx.commit().await.expect("commit");
    }

    /// Delivers `event`, and everything that waits, to the module.
    pub async fn deliver(&self, event: &impl ws_core::Event) {
        let mut tx = self.pool.begin().await.expect("begin");
        ws_core::publish(&mut tx, event).await.expect("publish");
        tx.commit().await.expect("commit");
        let config = ws_core::DispatcherConfig::default();
        let dispatcher = ws_core::Dispatcher::new(self.state.clone(), &self.registry, config);
        let dispatcher = dispatcher.expect("dispatcher");
        dispatcher.run_until_idle().await.expect("dispatch");
        let open = "SELECT count(*) FROM ws_core.deliveries WHERE status <> 'done'";
        assert_eq!(self.number(open).await, 0);
    }

    /// Waits until `count` transactions of this database wait for a lock.
    pub async fn lock_waiters(&self, count: i64) {
        let waiting = "SELECT count(DISTINCT l.pid) FROM pg_locks l \
             JOIN pg_stat_activity a USING (pid) \
             WHERE a.datname = current_database() AND NOT l.granted";
        let deadline = Instant::now() + Duration::from_secs(60);
        while self.number(waiting).await < count {
            assert!(Instant::now() < deadline, "nobody waits for a lock");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// A request to a key package route.
    pub async fn call(&self, method: &str, path: &str, caller: &Device, body: String) -> Reply {
        let path = format!("/key-packages{path}");
        self.request(method, &path, caller.id, body).await
    }

    pub async fn request(&self, method: &str, path: &str, caller: KeyId, body: String) -> Reply {
        let request = Request::builder()
            .method(method)
            .uri(format!("/messaging{path}"))
            .header("whitespace-signature", hex(caller.as_bytes()))
            .body(Body::from(body))
            .expect("request");
        let response = self.router.clone().oneshot(request).await;
        let (parts, body) = response.unwrap_or_else(|err| match err {}).into_parts();
        let bytes = to_bytes(body, usize::MAX).await.expect("body");
        Reply {
            status: parts.status,
            headers: parts.headers,
            body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        }
    }

    /// Publishes a batch: each key package and whether it is last-resort.
    pub async fn publish(&self, caller: &Device, batch: &[(&str, bool)]) -> Reply {
        let entry = |(data, last): &(&str, bool)| json!({"data": data, "last_resort": last});
        let entries: Vec<Value> = batch.iter().map(entry).collect();
        let body = json!({ "key_packages": entries }).to_string();
        self.call("POST", "", caller, body).await
    }

    pub async fn fetch(&self, caller: &Device, target: AccountId) -> Reply {
        let path = format!("/{}", hex(target.as_bytes()));
        self.call("GET", &path, caller, String::new()).await
    }

    /// The caller's stock: `(regular, last_resort)` of `device`, if listed.
    pub async fn count(&self, device: &Device) -> Option<(i64, bool)> {
        let reply = self.call("GET", "", device, String::new()).await;
        let devices = reply.body["devices"].as_array().expect("a list");
        let id = hex(device.id.as_bytes());
        let own = devices.iter().find(|d| d["device_key_id"] == id)?;
        Some((own["regular"].as_i64()?, own["last_resort"].as_bool()?))
    }
}
