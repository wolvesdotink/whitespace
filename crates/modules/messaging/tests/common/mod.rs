//! The messaging module on a database from `sqlx::test`, stand-ins for the
//! modules it asks, and devices that make real key packages.

use std::collections::{HashMap, HashSet};
use std::future::ready;
use std::sync::{Arc, Mutex, MutexGuard};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Request, StatusCode};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use openmls::prelude::KeyPackage;
use openmls::prelude::tls_codec::Serialize as _;
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use tower::ServiceExt as _;
use ws_core::{
    AccountStanding, AppState, BlockCheck, Caller, DeviceKeyRecord, KeyDirectory, LookupError,
    LookupFuture, ModuleRegistry, Problem, RequestVerifier, Standing, UnverifiedRequest,
    VerifyFuture,
};
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::{AccountId, KeyId, UnixTime};

pub fn account(seed: u8) -> AccountId {
    AccountId::from_bytes([seed; 16])
}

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
    pub devices: HashMap<KeyId, DeviceKeyRecord>,
    pub blocks: HashSet<(AccountId, AccountId)>,
}

impl Others {
    pub fn world(&self) -> MutexGuard<'_, World> {
        self.0.lock().expect("the world")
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
            .map(|(id, record)| Caller::new(record.account, *id))
            .ok_or_else(|| Problem::new(StatusCode::UNAUTHORIZED));
        Box::pin(ready(caller))
    }
}

impl AccountStanding for Others {
    fn lock_standing<'a>(
        &'a self,
        _: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<Standing>> {
        let world = self.world();
        let known = |account: &_| world.devices.values().any(|d| d.account == *account);
        let standing = |account| match (world.deleted.contains(account), known(account)) {
            (true, _) => Standing::Deleted,
            (false, true) => Standing::Active,
            (false, false) => Standing::Unknown,
        };
        answer(accounts.iter().map(standing).collect())
    }

    fn deleted<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        not_asked()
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
        not_asked()
    }

    fn peek_hub_clock<'a>(&'a self, _: &'a mut PgConnection) -> LookupFuture<'a, UnixTime> {
        not_asked()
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
    identity: ws_mls::MlsIdentity,
}

impl Device {
    /// A new key package in base64url, with the lifetime OpenMLS gives it:
    /// 84 days.
    pub fn package(&self) -> String {
        let provider = ws_mls::provider().expect("provider");
        let (signer, credential) = (&self.identity.signer, self.identity.credential.clone());
        let bundle = KeyPackage::builder()
            .leaf_node_capabilities(ws_mls::capabilities())
            .leaf_node_extensions(self.identity.leaf_extensions.clone())
            .build(ws_mls::CIPHERSUITE, &provider, signer, credential)
            .expect("key package");
        let bytes = bundle.key_package().tls_serialize_detached();
        URL_SAFE_NO_PAD.encode(bytes.expect("bytes"))
    }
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
    pool: PgPool,
    pub others: Others,
}

impl Site {
    pub async fn start(pool: PgPool) -> Self {
        let mut registry = ModuleRegistry::new();
        let registered = registry.register(ws_messaging::Messaging);
        registered.expect("register");
        registry.migrate(&pool).await.expect("migrate");
        let others = Others::default();
        let state = AppState::new(pool.clone())
            .with_request_verifier(others.clone())
            .with_account_standing(others.clone())
            .with_block_check(others.clone())
            .with_key_directory(others.clone());
        let (router, _) = registry.router().split_for_parts();
        let router = router.with_state(state);
        Self {
            router,
            pool,
            others,
        }
    }

    /// A new device of `account`, known to the directory.
    pub fn device(&self, account: AccountId) -> Device {
        let key = SigningKey::generate(SignatureAlgorithm::MlDsa65).expect("random source");
        let id = KeyId::of(key.verifying_key());
        self.know(account, id, key.verifying_key().as_bytes().to_vec());
        let certified_at = UnixTime::from_secs(1_700_000_000);
        let identity = ws_mls::new_mls_identity(&key, account, certified_at);
        let identity = identity.expect("identity");
        Device { id, identity }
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

    pub async fn call(&self, method: &str, path: &str, caller: &Device, body: String) -> Reply {
        let request = Request::builder()
            .method(method)
            .uri(format!("/messaging/key-packages{path}"))
            .header("whitespace-signature", hex(caller.id.as_bytes()))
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
