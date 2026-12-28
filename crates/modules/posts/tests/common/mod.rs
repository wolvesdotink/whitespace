//! Helpers shared by the posts tests: the module on a database from
//! `sqlx::test`, stand-ins for the request verifier, the key directory
//! and the follow graph, signed posts, and requests to the routes.
//!
//! The integration tests in `tests/` and the unit tests in `src/tests`
//! both include this file. In the second case it is part of the crate,
//! which names itself `ws_posts` for that reason.
//!
//! This crate may not depend on the identity or the social module, so the
//! three are stand-ins:
//!
//! - The verifier trusts a `Whitespace-Signature: test <account>` header.
//!   What the module must get right is that it takes the account only
//!   from the verified caller.
//! - The key directory keeps device keys, a hand-set system time and the
//!   stored hub clock in the test schema `test_directory`. It locks a
//!   key's row `FOR SHARE`. It reads the hub clock as the identity module
//!   does: the later of the system time and the stored value, stored with
//!   an `UPDATE` that locks the clock row until the commit when it moves
//!   the value forward, so the lock conflicts of the real clock happen
//!   here too. A peek reads the same without the `UPDATE`. [`Site::revoke`]
//!   revokes a key as the identity module does: it locks the row
//!   `FOR NO KEY UPDATE`, then reads the clock, and records that reading
//!   as R.
//! - The follow graph is one table of the same schema.
//! - The manifest records of the media module, [`TestManifests`], are
//!   tables of the schema `test_media`: a receipt and the display hints of
//!   each original, which [`Site::accept_manifest`] records as the media
//!   module would after its scan. A manifest's lock is a transaction-scoped
//!   advisory lock, shared for [`ws_core::ManifestRecords::lock_manifest`]
//!   and exclusive for [`Site::delete_manifest`], which refuses while a
//!   post names the manifest, as the media module does.
//! - A staff request signed `staff curate` is the staff member [`CURATOR`], and
//!   any other is refused as one without the permission. The staff log is a table
//!   of the schema `test_staff`, see [`Site::staff_log`].
//! - The signing directory, [`TestHubDirectory`], signs nothing. It records
//!   every call and answers each key with bytes that name it, so a test
//!   sees which keys a route asked for, and how often.
//!
//! The tests in `bins/ws-api` run the same routes with the real ones.

#![allow(dead_code, reason = "each test target uses part of these helpers")]

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Request, StatusCode, header};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use tower::ServiceExt;
use utoipa::openapi::OpenApi;
use ws_core::{
    AnsweredStanding, AppState, BlockCheck, Caller, DerivationView, DeviceKeyRecord, FollowGraph,
    HubDirectory, HubRecordSigner, ImageHints, KeyDirectory, LookupError, LookupFuture,
    ManifestReceipt, ManifestRecords, ManifestUsers, ModuleRegistry, ObjectHints, Problem,
    Recording, RequestVerifier, SignedAnswers, StaffAction, StaffCaller, StaffId, StaffLog,
    StaffLogEntry, StaffLogFuture, StaffRequestVerifier, StaffVerifyFuture, UnverifiedRequest,
    VerifyFuture,
};
use ws_crypto::{SignatureAlgorithm, SigningKey, VerifyingKey};
use ws_posts::{Posts, PostsManifests};
use ws_protocol::post::{
    AspectRatio, Block, DirectoryAnswers, ImageBlock, KeyStatus, Post, PublishedPost, SignedPost,
    SignedPublication, TextBlock,
};
use ws_protocol::{
    AccountId, ContentId, KeyId, Manifest, MediaType, ObjectEntry, ObjectRole, SignedManifest,
    StructureType, UnixTime,
};

/// Upper bound for any wait. Tests that pass never wait this long.
pub const WAIT_LIMIT: Duration = Duration::from_secs(30);

/// How many tests of one test binary hold a site at once.
///
/// `sqlx::test` gives all tests of one process their connections from one
/// pool of at most 20, and each test at most 5 of them. A test that parks a
/// transaction at a hook while another connection waits for its lock holds
/// several connections at once. Without a bound, enough such tests could
/// hold all 20 while each waits for one more, and the waits would time out.
/// Three sites at a time hold at most 15, so the harness and the tests
/// without a site always find one. The observer that counts lock waiters
/// uses a connection of its own outside the pool, see [`lock_waiters`].
pub const DATABASE_SLOTS: usize = 3;

static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(DATABASE_SLOTS);

/// One of the [`DATABASE_SLOTS`], held for as long as any clone of the site
/// that took it lives.
pub async fn database_slot() -> Arc<tokio::sync::SemaphorePermit<'static>> {
    Arc::new(SLOTS.acquire().await.unwrap_or_else(|err| panic!("{err}")))
}

/// Waits until `n` backends in the database of `pool` wait for a lock.
///
/// It polls on a connection of its own, opened outside `pool`, so a test
/// whose pool connections all wait for locks can still observe them.
pub async fn lock_waiters(pool: &PgPool, n: i64) {
    use sqlx::Connection;
    let mut conn = sqlx::PgConnection::connect_with(&pool.connect_options())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let deadline = Instant::now() + WAIT_LIMIT;
    loop {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(DISTINCT l.pid) FROM pg_locks l
             JOIN pg_stat_activity a ON a.pid = l.pid
             WHERE a.datname = current_database() AND NOT l.granted",
        )
        .fetch_one(&mut conn)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        if waiting >= n {
            assert_eq!(waiting, n, "more backends wait than expected");
            break;
        }
        assert!(
            Instant::now() < deadline,
            "only {waiting} of {n} backends ever waited for a lock"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    conn.close().await.unwrap_or_else(|err| panic!("{err}"));
}

/// The hub clock when a site starts.
pub const START: u64 = 1_800_000_000;

/// The key id the stand-in verifier gives every caller.
pub const REQUEST_KEY_ID: [u8; 32] = [0x5a; 32];

/// An account id from a seed byte.
pub fn account(seed: u8) -> AccountId {
    AccountId::from_bytes([seed; 16])
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The account id as the routes write it.
pub fn id(account: AccountId) -> String {
    hex(account.as_bytes())
}

pub fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn unb64(text: &str) -> Vec<u8> {
    URL_SAFE_NO_PAD
        .decode(text)
        .unwrap_or_else(|err| panic!("{err}: {text}"))
}

/// The stand-in signature header for `account`.
pub fn signature(account: AccountId) -> String {
    format!("test {}", hex(account.as_bytes()))
}

/// The ML-DSA-65 key of a seed byte. Tests make their own keys.
pub fn device_key(seed: u8) -> SigningKey {
    SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &[seed; 32])
}

/// The seed of the hub media key of every site.
pub const MEDIA_SEED: [u8; 32] = [0x6d; 32];

/// The stand-in for the hub media key, which only the hub binary holds: a
/// key from a seed, with an optional signing window, that signs the two
/// records of the [`HubRecordSigner`] as the hub's key does.
#[derive(Clone)]
pub struct TestMediaKey {
    key: Arc<SigningKey>,
    window: Option<(UnixTime, UnixTime)>,
}

impl TestMediaKey {
    /// The ML-DSA-65 key that `seed` generates, with no window.
    pub fn from_seed(seed: &[u8; 32]) -> Self {
        Self {
            key: Arc::new(SigningKey::from_random_seed(
                SignatureAlgorithm::MlDsa65,
                seed,
            )),
            window: None,
        }
    }

    /// The key that may sign from `from` up to, but not at, `until`.
    #[must_use]
    pub fn with_signing_window(mut self, from: UnixTime, until: UnixTime) -> Self {
        self.window = Some((from, until));
        self
    }

    /// The key id of the verifying key.
    pub fn key_id(&self) -> KeyId {
        KeyId::of(self.key.verifying_key())
    }

    /// The verifying key.
    pub fn verifying_key(&self) -> &VerifyingKey {
        self.key.verifying_key()
    }
}

impl HubRecordSigner for TestMediaKey {
    fn key_id(&self) -> KeyId {
        Self::key_id(self)
    }

    fn verifying_key(&self) -> &VerifyingKey {
        Self::verifying_key(self)
    }

    fn check_signing(&self, at: UnixTime) -> Result<(), String> {
        match self.window {
            Some((from, until)) if at < from || at >= until => {
                Err("the test media key is outside its window".to_owned())
            }
            _ => Ok(()),
        }
    }

    fn sign_publication(
        &self,
        record: &ws_protocol::post::Publication,
    ) -> Result<SignedPublication, ws_protocol::Error> {
        record.sign(&self.key)
    }

    fn sign_comment_record(
        &self,
        record: &ws_protocol::comment::CommentRecord,
    ) -> Result<ws_protocol::comment::SignedCommentRecord, ws_protocol::Error> {
        record.sign(&self.key)
    }
}

/// The stand-in verifier: `Whitespace-Signature: test <account>` signs as
/// `account`. No header is `missing_signature`, anything else is
/// `bad_signature`.
pub struct TestVerifier;

impl RequestVerifier for TestVerifier {
    fn verify<'a>(&'a self, _pool: &'a PgPool, request: UnverifiedRequest<'a>) -> VerifyFuture<'a> {
        let header = request
            .headers
            .get("whitespace-signature")
            .map(|v| v.as_bytes().to_vec());
        Box::pin(async move {
            let refuse = |code: &str| {
                Problem::new(StatusCode::UNAUTHORIZED)
                    .with_code(code)
                    .with_detail("Refused by the test verifier.")
            };
            let Some(header) = header else {
                return Err(refuse("missing_signature"));
            };
            let text = String::from_utf8(header).unwrap_or_default();
            let account = text
                .strip_prefix("test ")
                .filter(|rest| rest.len() == 32)
                .and_then(|rest| {
                    (0..16)
                        .map(|i| u8::from_str_radix(&rest[2 * i..2 * i + 2], 16).ok())
                        .collect::<Option<Vec<u8>>>()
                })
                .and_then(|bytes| <[u8; 16]>::try_from(bytes).ok())
                .ok_or_else(|| refuse("bad_signature"))?;
            Ok(Caller::new(
                AccountId::from_bytes(account),
                KeyId::from_bytes(REQUEST_KEY_ID),
            ))
        })
    }
}

/// The staff member who signs in [`Site::staff`].
pub const CURATOR: [u8; 16] = [0xc0; 16];

pub struct TestStaff;

impl StaffRequestVerifier for TestStaff {
    fn verify<'a>(
        &'a self,
        _pool: &'a PgPool,
        request: UnverifiedRequest<'a>,
        permission: Option<ws_core::Permission>,
    ) -> StaffVerifyFuture<'a> {
        let signature = request.headers.get("whitespace-signature");
        let curator = signature.is_some_and(|value| value == "staff curate")
            && permission == Some(ws_core::Permission::Curate);
        let answer = (StaffId::from_bytes(CURATOR), KeyId::from_bytes([2; 32]));
        let refused = || Problem::new(StatusCode::FORBIDDEN).with_code("missing_permission");
        Box::pin(async move { curator.then_some(answer).ok_or_else(refused) })
    }
}

impl StaffLog for TestStaff {
    fn append<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        caller: StaffCaller,
        entry: StaffLogEntry,
    ) -> StaffLogFuture<'a> {
        Box::pin(async move {
            sqlx::query("INSERT INTO test_staff.log (actor, action, resource) VALUES ($1, $2, $3)")
                .bind(&caller.staff().as_bytes()[..])
                .bind(entry.action.as_str())
                .bind(entry.resource.as_bytes())
                .execute(conn)
                .await
                .map(drop)
                .map_err(|_| Problem::new(StatusCode::INTERNAL_SERVER_ERROR))
        })
    }

    fn last_by_other<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _reader: StaffId,
        _entry: StaffLogEntry,
        _since: StaffAction,
        _within_secs: i64,
    ) -> LookupFuture<'a, Option<(StaffId, i64)>> {
        Box::pin(async { Ok(None) })
    }

    fn others_with<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _staff: StaffId,
        _permission: ws_core::Permission,
    ) -> LookupFuture<'a, Vec<StaffId>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// The schema of the stand-in key directory, follow graph and staff log.
const TEST_SCHEMA: &str = "
    CREATE SCHEMA IF NOT EXISTS test_directory;
    CREATE TABLE IF NOT EXISTS test_directory.devices (
        key_id bytea PRIMARY KEY,
        account bytea NOT NULL,
        device_key bytea NOT NULL,
        revoked_at bigint
    );
    CREATE TABLE IF NOT EXISTS test_directory.clock (value bigint NOT NULL);
    CREATE TABLE IF NOT EXISTS test_directory.system_time (value bigint NOT NULL);
    CREATE TABLE IF NOT EXISTS test_directory.follows (
        follower bytea NOT NULL,
        followee bytea NOT NULL,
        PRIMARY KEY (follower, followee)
    );
    CREATE SCHEMA IF NOT EXISTS test_staff;
    CREATE TABLE IF NOT EXISTS test_staff.log (
        seq bigint GENERATED ALWAYS AS IDENTITY, actor bytea, action text, resource bytea);
    CREATE SCHEMA IF NOT EXISTS test_media;
    CREATE TABLE IF NOT EXISTS test_media.manifests (
        manifest_id bytea PRIMARY KEY,
        account bytea NOT NULL,
        signer bytea NOT NULL,
        received_at bigint NOT NULL,
        expires_at bigint,
        envelope bytea
    );
    CREATE TABLE IF NOT EXISTS test_media.hints (
        manifest_id bytea NOT NULL,
        position integer NOT NULL,
        content_id bytea NOT NULL,
        width integer NOT NULL,
        height integer NOT NULL,
        blurhash text NOT NULL,
        colour bytea NOT NULL,
        luminance smallint NOT NULL,
        PRIMARY KEY (manifest_id, position)
    );
    CREATE TABLE IF NOT EXISTS test_media.versions (
        manifest_id bytea NOT NULL,
        derivation bytea NOT NULL
    );
";

/// The first key of the advisory lock of a manifest in [`TestManifests`].
pub const MANIFEST_LOCK_CLASS: i32 = 0x6d65_6469;

/// The second key of the advisory lock of the manifest `id`.
pub fn manifest_lock_key(id: &ContentId) -> i32 {
    let bytes = id.to_bytes();
    i32::from_be_bytes([bytes[1], bytes[2], bytes[3], bytes[4]])
}

type HintRow = (Vec<u8>, Vec<u8>, i32, i32, String, Vec<u8>, i16);

type ReceiptRow = (Vec<u8>, Vec<u8>, Vec<u8>, i64, Option<i64>, Option<Vec<u8>>);

fn receipt(row: ReceiptRow) -> (ContentId, ManifestReceipt) {
    let (id, account, signer, received_at, expires_at, envelope) = row;
    (
        ContentId::from_bytes(&id).unwrap_or_else(|err| panic!("{err}")),
        ManifestReceipt {
            account: AccountId::from_bytes(account.try_into().unwrap_or([0; 16])),
            signer: KeyId::from_bytes(signer.try_into().unwrap_or([0; 32])),
            received_at: UnixTime::from_secs(received_at.unsigned_abs()),
            expires_at: expires_at.map(|at| UnixTime::from_secs(at.unsigned_abs())),
            envelope,
        },
    )
}

/// The stand-in manifest records of the media module, see the module docs.
pub struct TestManifests;

impl ManifestRecords for TestManifests {
    fn image_for_case<'a>(
        &'a self,
        _state: &'a AppState,
        _manifest_id: ContentId,
        _object: ContentId,
    ) -> LookupFuture<'a, Option<Vec<u8>>> {
        Box::pin(async { Ok(None) })
    }

    fn preview_for_case<'a>(
        &'a self,
        _state: &'a AppState,
        _manifest_id: ContentId,
        _original: ContentId,
    ) -> LookupFuture<'a, Option<Vec<u8>>> {
        Box::pin(async { Ok(None) })
    }

    fn lock_manifest<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<ManifestReceipt>> {
        Box::pin(async move {
            sqlx::query("SELECT pg_advisory_xact_lock_shared($1, $2)")
                .bind(MANIFEST_LOCK_CLASS)
                .bind(manifest_lock_key(manifest_id))
                .execute(&mut *conn)
                .await
                .map_err(lookup)?;
            let row: Option<ReceiptRow> = sqlx::query_as(
                "SELECT manifest_id, account, signer, received_at, expires_at, envelope
                 FROM test_media.manifests WHERE manifest_id = $1",
            )
            .bind(&manifest_id.to_bytes()[..])
            .fetch_optional(&mut *conn)
            .await
            .map_err(lookup)?;
            Ok(row.map(|row| receipt(row).1))
        })
    }

    fn manifests<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<(ContentId, ManifestReceipt)>> {
        Box::pin(async move {
            let ids: Vec<Vec<u8>> = manifest_ids
                .iter()
                .map(|id| id.to_bytes().to_vec())
                .collect();
            let rows: Vec<ReceiptRow> = sqlx::query_as(
                "SELECT manifest_id, account, signer, received_at, expires_at, envelope
                 FROM test_media.manifests WHERE manifest_id = ANY($1)",
            )
            .bind(&ids)
            .fetch_all(&mut *conn)
            .await
            .map_err(lookup)?;
            Ok(rows.into_iter().map(receipt).collect())
        })
    }

    fn image_hints<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<ObjectHints>> {
        Box::pin(async move {
            let ids: Vec<Vec<u8>> = manifest_ids
                .iter()
                .map(|id| id.to_bytes().to_vec())
                .collect();
            let rows: Vec<HintRow> = sqlx::query_as(
                "SELECT manifest_id, content_id, width, height, blurhash, colour, luminance
                 FROM test_media.hints WHERE manifest_id = ANY($1)
                 ORDER BY manifest_id, position",
            )
            .bind(&ids)
            .fetch_all(&mut *conn)
            .await
            .map_err(lookup)?;
            Ok(rows
                .into_iter()
                .map(
                    |(manifest_id, content_id, width, height, blurhash, colour, luminance)| {
                        ObjectHints {
                            manifest_id: ContentId::from_bytes(&manifest_id)
                                .unwrap_or_else(|err| panic!("{err}")),
                            content_id: ContentId::from_bytes(&content_id)
                                .unwrap_or_else(|err| panic!("{err}")),
                            hints: ImageHints {
                                width: width.unsigned_abs(),
                                height: height.unsigned_abs(),
                                blurhash,
                                dominant_colour: colour.try_into().unwrap_or([0; 3]),
                                luminance: luminance.unsigned_abs(),
                            },
                        }
                    },
                )
                .collect())
        })
    }

    fn image_versions<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<(ContentId, Vec<u8>)>> {
        Box::pin(async move {
            let ids: Vec<_> = manifest_ids
                .iter()
                .map(|id| id.to_bytes().to_vec())
                .collect();
            let sql = "SELECT manifest_id, derivation FROM test_media.versions
                       WHERE manifest_id = ANY($1)";
            let rows: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(sql)
                .bind(ids)
                .fetch_all(conn)
                .await
                .map_err(lookup)?;
            let rows = rows.into_iter();
            Ok(rows
                .map(|(id, row)| (ContentId::from_bytes(&id).unwrap(), row))
                .collect())
        })
    }

    /// No test of this module scans: the hub's tests do, with the real media
    /// module.
    fn recordings<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a ContentId,
    ) -> LookupFuture<'a, Vec<(ContentId, Recording)>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn derivations<'a>(
        &'a self,
        _: &'a AppState,
        _: ContentId,
    ) -> LookupFuture<'a, Vec<DerivationView>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// No test of this module delists: the hub's tests do, with the real
    /// media module.
    fn delisted<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<(ContentId, ContentId)>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// One object of a manifest for a post: an original JPEG by default, and
/// the pixel size the hub's scan found, or none for an object the hub
/// holds no hints for.
#[derive(Debug, Clone)]
pub struct Image {
    pub id: ContentId,
    pub media_type: MediaType,
    pub role: ObjectRole,
    pub size: Option<(u32, u32)>,
}

impl Image {
    /// An original JPEG named by `seed`, of `width` by `height` pixels as
    /// shown.
    pub fn new(seed: u8, width: u32, height: u32) -> Self {
        Self {
            id: ContentId::of(&[b'i', seed]),
            media_type: MediaType::Jpeg,
            role: ObjectRole::Original,
            size: Some((width, height)),
        }
    }

    /// The same object with role `role`.
    pub fn role(mut self, role: ObjectRole) -> Self {
        self.role = role;
        self
    }

    /// The same object of media type `media_type`.
    pub fn media_type(mut self, media_type: MediaType) -> Self {
        self.media_type = media_type;
        self
    }

    /// The same object without hints, as the hub holds an object it
    /// accepted before it kept them.
    pub fn unscanned(mut self) -> Self {
        self.size = None;
        self
    }

    /// The image block for this object.
    pub fn block(&self, ratio: AspectRatio, alt_text: &str) -> Block {
        Block::Image(
            ImageBlock::new(self.id, ratio, alt_text).unwrap_or_else(|err| panic!("{err}")),
        )
    }

    fn entry(&self) -> ObjectEntry {
        ObjectEntry::new(self.id, 1000, self.media_type, self.role, Vec::new())
            .unwrap_or_else(|err| panic!("{err}"))
    }
}

/// The display hints [`Site::accept_manifest`] records for an image of
/// `width` by `height` pixels.
pub fn hints_for(width: u32, height: u32) -> ImageHints {
    ImageHints {
        width,
        height,
        blurhash: "LEHV6nWB2yk8".to_owned(),
        dominant_colour: [0x40, 0x80, 0xc0],
        luminance: 420,
    }
}

fn lookup(err: sqlx::Error) -> LookupError {
    LookupError::Database(err)
}

type DeviceRow = (Vec<u8>, Vec<u8>, Vec<u8>, Option<i64>);

fn device_record(row: DeviceRow) -> (KeyId, DeviceKeyRecord) {
    let (key_id, account, key, revoked_at) = row;
    (
        KeyId::from_bytes(key_id.try_into().unwrap_or([0; 32])),
        DeviceKeyRecord {
            account: AccountId::from_bytes(account.try_into().unwrap_or([0; 16])),
            key,
            revoked_at: revoked_at.map(|at| UnixTime::from_secs(at.unsigned_abs())),
        },
    )
}

/// The stand-in key directory, see the module docs.
pub struct TestDirectory;

impl KeyDirectory for TestDirectory {
    fn lock_device_key<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        key_id: &'a KeyId,
    ) -> LookupFuture<'a, Option<DeviceKeyRecord>> {
        Box::pin(async move {
            let row: Option<DeviceRow> = sqlx::query_as(
                "SELECT key_id, account, device_key, revoked_at FROM test_directory.devices
                 WHERE key_id = $1 FOR SHARE",
            )
            .bind(&key_id.as_bytes()[..])
            .fetch_optional(&mut *conn)
            .await
            .map_err(lookup)?;
            Ok(row.map(|row| device_record(row).1))
        })
    }

    fn device_keys<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        key_ids: &'a [KeyId],
    ) -> LookupFuture<'a, Vec<(KeyId, DeviceKeyRecord)>> {
        Box::pin(async move {
            let ids: Vec<Vec<u8>> = key_ids.iter().map(|id| id.as_bytes().to_vec()).collect();
            let rows: Vec<DeviceRow> = sqlx::query_as(
                "SELECT key_id, account, device_key, revoked_at FROM test_directory.devices
                 WHERE key_id = ANY($1)",
            )
            .bind(&ids)
            .fetch_all(&mut *conn)
            .await
            .map_err(lookup)?;
            Ok(rows.into_iter().map(device_record).collect())
        })
    }

    fn hub_clock<'a>(&'a self, conn: &'a mut PgConnection) -> LookupFuture<'a, UnixTime> {
        self.hub_clock_at_least(conn, UnixTime::from_secs(0))
    }

    fn peek_hub_clock<'a>(&'a self, conn: &'a mut PgConnection) -> LookupFuture<'a, UnixTime> {
        Box::pin(async move {
            let value: i64 = sqlx::query_scalar(
                "SELECT GREATEST((SELECT value FROM test_directory.system_time), value)
                 FROM test_directory.clock",
            )
            .fetch_one(&mut *conn)
            .await
            .map_err(lookup)?;
            Ok(UnixTime::from_secs(value.unsigned_abs()))
        })
    }

    fn hub_clock_at_least<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        floor: UnixTime,
    ) -> LookupFuture<'a, UnixTime> {
        Box::pin(async move {
            let system: i64 = sqlx::query_scalar("SELECT value FROM test_directory.system_time")
                .fetch_one(&mut *conn)
                .await
                .map_err(lookup)?;
            let reading = system.max(i64::try_from(floor.as_secs()).unwrap_or(i64::MAX));
            sqlx::query("UPDATE test_directory.clock SET value = $1 WHERE value < $1")
                .bind(reading)
                .execute(&mut *conn)
                .await
                .map_err(lookup)?;
            let value: i64 = sqlx::query_scalar("SELECT value FROM test_directory.clock")
                .fetch_one(&mut *conn)
                .await
                .map_err(lookup)?;
            Ok(UnixTime::from_secs(value.unsigned_abs()))
        })
    }
}

/// One call into the [`TestHubDirectory`]: the device keys and the hub
/// keys asked for.
pub type HubCall = (Vec<KeyId>, Vec<KeyId>);

/// The stand-in signing directory, see the module docs.
#[derive(Clone, Default)]
pub struct TestHubDirectory {
    calls: Arc<Mutex<Vec<HubCall>>>,
    /// The hub keys no verifier uses any more.
    pub ended: Arc<Mutex<Vec<KeyId>>>,
}

impl TestHubDirectory {
    /// The answer bytes the stand-in gives for the device key `key`.
    pub fn standing(key: &KeyId) -> Vec<u8> {
        [&b"standing:"[..], key.as_bytes()].concat()
    }

    /// The answer bytes the stand-in gives for the hub key `key`.
    pub fn certificate(key: &KeyId) -> Vec<u8> {
        [&b"certificate:"[..], key.as_bytes()].concat()
    }

    /// The calls so far, and forgets them.
    pub fn take_calls(&self) -> Vec<HubCall> {
        std::mem::take(&mut *self.calls.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl HubDirectory for TestHubDirectory {
    fn answers<'a>(
        &'a self,
        state: &'a AppState,
        device_keys: &'a [KeyId],
        hub_keys: &'a [KeyId],
    ) -> LookupFuture<'a, SignedAnswers> {
        Box::pin(async move {
            self.calls
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push((device_keys.to_vec(), hub_keys.to_vec()));
            // The standings come from the stand-in device table, read now,
            // as the real directory reads them after the posts.
            let mut standings = Vec::with_capacity(device_keys.len());
            for key_id in device_keys {
                let row: Option<DeviceRow> = sqlx::query_as(
                    "SELECT key_id, account, device_key, revoked_at FROM test_directory.devices
                     WHERE key_id = $1",
                )
                .bind(&key_id.as_bytes()[..])
                .fetch_optional(state.pool())
                .await
                .map_err(lookup)?;
                let Some(row) = row else {
                    return Err(LookupError::Internal("no record for a device key"));
                };
                let (key_id, record) = device_record(row);
                standings.push(AnsweredStanding {
                    key_id,
                    account: record.account,
                    revoked_at: record.revoked_at,
                });
            }
            Ok(SignedAnswers {
                standings,
                key_standings: device_keys.iter().map(Self::standing).collect(),
                hub_key_certificates: hub_keys.iter().map(Self::certificate).collect(),
            })
        })
    }

    fn check_configuration<'a>(&'a self, _conn: &'a mut PgConnection) -> LookupFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }

    fn check_hub_keys(&self, hub_keys: &[KeyId], _now: UnixTime) -> Result<(), LookupError> {
        let ended = self.ended.lock().unwrap();
        match hub_keys.iter().any(|key| ended.contains(key)) {
            true => Err(LookupError::HubKeyUnusable(
                "a key of the test ended".into(),
            )),
            false => Ok(()),
        }
    }

    fn certified_hub_keys(&self, _ids: &[KeyId]) -> Vec<KeyId> {
        Vec::new()
    }
}

/// The stand-in follow graph.
pub struct TestGraph;

impl FollowGraph for TestGraph {
    fn following<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async move {
            let rows: Vec<Vec<u8>> = sqlx::query_scalar(
                "SELECT followee FROM test_directory.follows WHERE follower = $1",
            )
            .bind(&account.as_bytes()[..])
            .fetch_all(&mut *conn)
            .await
            .map_err(lookup)?;
            Ok(rows
                .into_iter()
                .map(|id| AccountId::from_bytes(id.try_into().unwrap_or([0; 16])))
                .collect())
        })
    }

    fn followers_among<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _account: &'a AccountId,
        _others: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// Nobody blocks anybody.
impl BlockCheck for TestGraph {
    fn blocked_among<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _account: &'a AccountId,
        _others: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn lock_blocked_between<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _a: &'a AccountId,
        _b: &'a AccountId,
    ) -> LookupFuture<'a, [bool; 2]> {
        Box::pin(async { Ok([false; 2]) })
    }
}

/// A creator: an account and one of its device keys.
pub struct Creator {
    pub account: AccountId,
    pub key: SigningKey,
}

impl Creator {
    /// A post of the creator with `texts` as text blocks, created at
    /// `created_at`, as envelope bytes.
    pub fn post_at(&self, texts: &[&str], created_at: u64) -> Vec<u8> {
        let blocks = texts.iter().map(|text| text_block(text)).collect();
        self.sign(
            &Post::new(self.account, UnixTime::from_secs(created_at), None, blocks)
                .unwrap_or_else(|err| panic!("{err}")),
        )
    }

    /// A post of the creator with one text block, created at [`START`].
    pub fn post(&self, text: &str) -> Vec<u8> {
        self.post_at(&[text], START)
    }

    pub fn sign(&self, post: &Post) -> Vec<u8> {
        post.sign(&self.key)
            .unwrap_or_else(|err| panic!("{err}"))
            .as_bytes()
            .to_vec()
    }

    pub fn key_id(&self) -> KeyId {
        KeyId::of(self.key.verifying_key())
    }

    /// A manifest of the creator listing `images`, created at `created_at`,
    /// a story's ending at `expires_at` if given, as envelope bytes.
    pub fn manifest_with(
        &self,
        images: &[Image],
        created_at: u64,
        expires_at: Option<u64>,
    ) -> Vec<u8> {
        let mut manifest = Manifest::new(
            self.account,
            UnixTime::from_secs(created_at),
            images.iter().map(Image::entry).collect(),
        )
        .unwrap_or_else(|err| panic!("{err}"));
        if let Some(expires_at) = expires_at {
            manifest = manifest
                .with_expiry(UnixTime::from_secs(expires_at))
                .unwrap_or_else(|err| panic!("{err}"));
        }
        manifest
            .sign(&self.key)
            .unwrap_or_else(|err| panic!("{err}"))
            .as_bytes()
            .to_vec()
    }

    /// A manifest of the creator listing `images`, created at [`START`].
    pub fn manifest(&self, images: &[Image]) -> Vec<u8> {
        self.manifest_with(images, START, None)
    }

    /// A post of the creator with `blocks`, naming the manifest `manifest`
    /// (envelope bytes), created at [`START`].
    pub fn image_post(&self, manifest: &[u8], blocks: Vec<Block>) -> Vec<u8> {
        self.image_post_at(manifest, blocks, START)
    }

    /// As [`Creator::image_post`], created at `created_at`.
    pub fn image_post_at(&self, manifest: &[u8], blocks: Vec<Block>, created_at: u64) -> Vec<u8> {
        self.sign(
            &Post::new(
                self.account,
                UnixTime::from_secs(created_at),
                Some(ContentId::of(manifest)),
                blocks,
            )
            .unwrap_or_else(|err| panic!("{err}")),
        )
    }
}

pub fn text_block(text: &str) -> Block {
    Block::Text(TextBlock::new(text).unwrap_or_else(|err| panic!("{err}")))
}

/// The publication time in `record`, a publication record that the hub
/// media key of [`MEDIA_SEED`] signed, after its signature verified.
pub fn signed_time(record: &[u8]) -> u64 {
    signed_times(record).1
}

/// The receipt time and the publication time in `record`, a publication
/// record that the hub media key of [`MEDIA_SEED`] signed, after its
/// signature verified.
pub fn signed_times(record: &[u8]) -> (u64, u64) {
    let key = TestMediaKey::from_seed(&MEDIA_SEED);
    let directory = DirectoryAnswers::from_hub_records()
        .with_hub_media_key(key.verifying_key(), KeyStatus::Active);
    let verified = SignedPublication::from_bytes(record)
        .and_then(|signed| signed.verify(&directory, UnixTime::NEVER))
        .unwrap_or_else(|err| panic!("the record does not verify: {err}"));
    let contents = verified.contents();
    (
        contents.received_at().as_secs(),
        contents.published_at().as_secs(),
    )
}

/// The post id of envelope bytes, as the routes write it.
pub fn post_id(envelope: &[u8]) -> String {
    ContentId::of(envelope).to_text()
}

/// An envelope built by hand, so a test can set any field to a wrong value
/// and still sign it.
pub struct EnvelopeSpec<'a> {
    pub structure_type: u8,
    pub key_id: [u8; 32],
    pub payload: Vec<u8>,
    pub signer: &'a SigningKey,
    pub context: StructureType,
}

impl<'a> EnvelopeSpec<'a> {
    /// A correct post envelope of `payload`, signed by `signer`.
    pub fn post(payload: Vec<u8>, signer: &'a SigningKey) -> Self {
        Self {
            structure_type: StructureType::Post.code(),
            key_id: *KeyId::of(signer.verifying_key()).as_bytes(),
            payload,
            signer,
            context: StructureType::Post,
        }
    }

    pub fn build(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"wssp");
        out.push(1);
        out.push(self.structure_type);
        out.extend_from_slice(&self.key_id);
        let len = u32::try_from(self.payload.len()).unwrap_or(u32::MAX);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(&self.payload);
        let signature = self
            .signer
            .sign(&self.context.context(), &out)
            .unwrap_or_else(|err| panic!("{err}"));
        out.extend_from_slice(signature.as_bytes());
        out
    }
}

/// A response with its body read.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Value,
}

impl Reply {
    /// Asserts a problem with this status and code, and no `block`.
    #[track_caller]
    pub fn assert_refused(&self, status: StatusCode, code: &str) {
        self.assert_problem(status, code);
        assert!(self.body["block"].is_null(), "{:#}", self.body);
    }

    /// Asserts a problem with this status and code, about block `block`.
    #[track_caller]
    pub fn assert_refused_block(&self, status: StatusCode, code: &str, block: u64) {
        self.assert_problem(status, code);
        assert_eq!(self.body["block"], block, "{:#}", self.body);
    }

    #[track_caller]
    fn assert_problem(&self, status: StatusCode, code: &str) {
        assert_eq!(self.status, status, "{:#}", self.body);
        assert_eq!(self.body["code"], code, "{:#}", self.body);
        assert_eq!(self.body["status"], status.as_u16());
        assert_eq!(
            self.header("content-type"),
            Some("application/problem+json")
        );
    }

    #[track_caller]
    pub fn assert_status(&self, status: StatusCode) -> &Value {
        assert_eq!(self.status, status, "{:#}", self.body);
        &self.body
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }

    /// The post ids of a page.
    #[track_caller]
    pub fn post_ids(&self) -> Vec<String> {
        self.assert_status(StatusCode::OK)["posts"]
            .as_array()
            .unwrap_or_else(|| panic!("no posts: {:#}", self.body))
            .iter()
            .map(|post| post["post_id"].as_str().unwrap_or_default().to_owned())
            .collect()
    }

    pub fn text(&self, name: &str) -> Option<String> {
        self.body[name].as_str().map(str::to_owned)
    }

    /// The publication record of a publication's answer.
    #[track_caller]
    pub fn record(&self) -> Vec<u8> {
        unb64(
            self.body["publication"]
                .as_str()
                .unwrap_or_else(|| panic!("no record: {:#}", self.body)),
        )
    }
}

/// The posts module on a test database, with the stand-ins.
#[derive(Clone)]
pub struct Site {
    pub router: Router,
    pub pool: PgPool,
    /// The API description of the module's routes, as the registry builds
    /// it: the paths start with `/posts`.
    pub openapi: OpenApi,
    pub registry: Arc<ModuleRegistry>,
    /// This test's database slot, see [`DATABASE_SLOTS`]. A site made by
    /// [`Site::build`] alone has none: a test that builds a second site on
    /// the same pool already holds one.
    pub slot: Option<Arc<tokio::sync::SemaphorePermit<'static>>>,
    /// The signing directory of the state.
    pub hub: TestHubDirectory,
}

impl Site {
    pub async fn start(pool: PgPool) -> Self {
        Self::start_with(pool, |posts| posts).await
    }

    /// A site whose module `configure` may change first, for example to
    /// add test hooks.
    pub async fn start_with(pool: PgPool, configure: impl FnOnce(Posts) -> Posts) -> Self {
        let slot = database_slot().await;
        let mut site =
            Self::build(pool, configure, Some(TestMediaKey::from_seed(&MEDIA_SEED))).await;
        site.slot = Some(slot);
        site
    }

    /// A site whose state has `media_key` as the hub media key. On a pool
    /// that a site used before, it keeps what that site stored, so a test
    /// can rotate the hub media key.
    pub async fn build(
        pool: PgPool,
        configure: impl FnOnce(Posts) -> Posts,
        media_key: Option<TestMediaKey>,
    ) -> Self {
        let posts = configure(Posts::new());
        let mut registry = ModuleRegistry::new();
        registry
            .register(posts)
            .unwrap_or_else(|err| panic!("{err}"));
        registry
            .migrate(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        sqlx::raw_sql(TEST_SCHEMA)
            .execute(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        sqlx::query(
            "INSERT INTO test_directory.clock (value)
             SELECT $1 WHERE NOT EXISTS (SELECT 1 FROM test_directory.clock)",
        )
        .bind(i64::try_from(START).unwrap_or(0))
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        sqlx::query(
            "INSERT INTO test_directory.system_time (value)
             SELECT value FROM test_directory.clock
             WHERE NOT EXISTS (SELECT 1 FROM test_directory.system_time)",
        )
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        TestStanding::install(&pool).await;
        let hub = TestHubDirectory::default();
        let mut state = AppState::new(pool.clone())
            .with_request_verifier(TestVerifier)
            .with_key_directory(TestDirectory)
            .with_follow_graph(TestGraph)
            .with_block_check(TestGraph)
            .with_account_standing(TestStanding)
            .with_reading_access(ws_core::ReadableByAll)
            .with_account_exports(registry.account_exports())
            .with_hub_directory(hub.clone())
            .with_manifest_records(TestManifests)
            .with_manifest_users(PostsManifests)
            .with_content_cases(NoCases)
            .with_staff_verifier(TestStaff)
            .with_staff_log(TestStaff);
        if let Some(key) = media_key {
            state = state.with_record_signer(key);
        }
        let (router, openapi) = registry.router().split_for_parts();
        Self {
            router: router.with_state(state),
            pool,
            openapi,
            registry: Arc::new(registry),
            slot: None,
            hub,
        }
    }

    /// Works off the outbox: runs the dispatcher of this site's module until
    /// nothing is due.
    pub async fn run_outbox(&self) {
        let dispatcher = ws_core::Dispatcher::new(
            AppState::new(self.pool.clone()),
            &self.registry,
            ws_core::DispatcherConfig::default(),
        )
        .unwrap_or_else(|err| panic!("{err}"));
        dispatcher
            .run_until_idle()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    /// The records of the posts section of `account`'s export, each as
    /// `{"kind": ..., "data": ...}`, read the way the export route of the
    /// identity module reads them: in one read-only transaction at
    /// `REPEATABLE READ`.
    pub async fn export(&self, account: AccountId) -> Vec<Value> {
        let exports = self.registry.account_exports();
        let mut tx = self
            .pool
            .begin()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let header = ws_core::BundleHeader {
            account: hex(account.as_bytes()),
            hub: String::new(),
            exported_at: 0,
        };
        // Large enough for every test bundle, so the writer never waits
        // for this reader.
        let (mut sink, mut chunks) = ws_core::ExportSink::channel(16_384, 65_536);
        ws_core::write_bundle(
            &mut tx,
            &TestStanding,
            None,
            &exports,
            &account,
            &header,
            &mut sink,
        )
        .await
        .unwrap_or_else(|err| panic!("{err:?}"));
        drop(sink);
        tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
        let mut records = Vec::new();
        let mut bundle = Vec::new();
        while let Some(chunk) = chunks.recv().await {
            bundle.extend_from_slice(&chunk.bytes);
        }
        for line in bundle.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
            let value: Value = serde_json::from_slice(line).unwrap_or_else(|err| panic!("{err}"));
            if value["type"] == "record" {
                assert_eq!(value["section"], "posts");
                records.push(serde_json::json!({"kind": value["kind"], "data": value["data"]}));
            }
        }
        records
    }

    /// The rows of `posts.posts` of `account`, deleted or not.
    pub async fn rows_of(&self, account: AccountId) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM posts.posts WHERE account = $1")
            .bind(&account.as_bytes()[..])
            .fetch_one(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    // The stand-ins.

    /// A creator with a device key of seed `seed`, recorded in good
    /// standing for `account`.
    pub async fn creator(&self, account: AccountId, seed: u8) -> Creator {
        let creator = Creator {
            account,
            key: device_key(seed),
        };
        self.add_key(account, creator.key.verifying_key()).await;
        creator
    }

    /// Records `key` as a device key of `account`.
    pub async fn add_key(&self, account: AccountId, key: &VerifyingKey) {
        sqlx::query(
            "INSERT INTO test_directory.devices (key_id, account, device_key) VALUES ($1, $2, $3)",
        )
        .bind(&KeyId::of(key).as_bytes()[..])
        .bind(&account.as_bytes()[..])
        .bind(key.as_bytes())
        .execute(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    }

    /// Records `envelope`, a manifest of `images` that `creator` signed, as
    /// the media module would once its gate accepted it: received at the
    /// hub clock now, with the hints of each image the scan found. Returns
    /// the manifest id.
    pub async fn accept_manifest(
        &self,
        creator: &Creator,
        envelope: &[u8],
        images: &[Image],
    ) -> ContentId {
        let signed = SignedManifest::from_bytes(envelope).unwrap_or_else(|err| panic!("{err}"));
        let id = ContentId::of(envelope);
        let expires_at = signed
            .verify_retained(creator.key.verifying_key(), UnixTime::NEVER)
            .unwrap_or_else(|err| panic!("{err}"))
            .contents()
            .expires_at()
            .map(|at| at.as_secs());
        let received_at: i64 = sqlx::query_scalar(
            "SELECT GREATEST((SELECT value FROM test_directory.system_time), value)
             FROM test_directory.clock",
        )
        .fetch_one(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        sqlx::query(
            "INSERT INTO test_media.manifests
                 (manifest_id, account, signer, received_at, expires_at, envelope)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(&id.to_bytes()[..])
        .bind(&creator.account.as_bytes()[..])
        .bind(&signed.signer_key_id().as_bytes()[..])
        .bind(received_at)
        .bind(expires_at.map(|at| i64::try_from(at).unwrap_or(i64::MAX)))
        .bind(envelope)
        .execute(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        for (position, image) in images.iter().enumerate() {
            let Some((width, height)) = image.size.filter(|_| image.role == ObjectRole::Original)
            else {
                continue;
            };
            let hints = hints_for(width, height);
            sqlx::query(
                "INSERT INTO test_media.hints (manifest_id, position, content_id, width, height,
                                               blurhash, colour, luminance)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            )
            .bind(&id.to_bytes()[..])
            .bind(i32::try_from(position).unwrap_or(0))
            .bind(&image.id.to_bytes()[..])
            .bind(i32::try_from(width).unwrap_or(i32::MAX))
            .bind(i32::try_from(height).unwrap_or(i32::MAX))
            .bind(&hints.blurhash)
            .bind(&hints.dominant_colour[..])
            .bind(i16::try_from(hints.luminance).unwrap_or(0))
            .execute(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        }
        id
    }

    /// Deletes the manifest `manifest_id` as the media module does: under
    /// its lock, held exclusively, it refuses while a post names the
    /// manifest, and otherwise drops the envelope. Returns whether it
    /// deleted the manifest.
    pub async fn delete_manifest(&self, manifest_id: &ContentId) -> bool {
        let mut tx = self
            .pool
            .begin()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
            .bind(MANIFEST_LOCK_CLASS)
            .bind(manifest_lock_key(manifest_id))
            .execute(&mut *tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let needed = PostsManifests
            .manifest_use(&mut tx, manifest_id)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        if needed == ws_core::ManifestUse::Unused {
            sqlx::query("UPDATE test_media.manifests SET envelope = NULL WHERE manifest_id = $1")
                .bind(&manifest_id.to_bytes()[..])
                .execute(&mut *tx)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
        }
        tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
        needed == ws_core::ManifestUse::Unused
    }

    /// Moves the system time to `at`, so the next reading of the hub clock
    /// is `at`. It stores nothing in the hub clock: the next reading does,
    /// as in the identity module. The tests never move the system time
    /// back, so a test that tries fails here.
    pub async fn set_clock(&self, at: u64) {
        let before: i64 = sqlx::query_scalar(
            "UPDATE test_directory.system_time SET value = $1
             RETURNING (SELECT value FROM test_directory.system_time)",
        )
        .bind(i64::try_from(at).unwrap_or(0))
        .fetch_one(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        assert!(
            before.unsigned_abs() <= at,
            "the hub clock never goes back: {before} to {at}"
        );
    }

    /// Revokes `key_id` as the identity module does: locks the key, reads
    /// the clock, and records that reading as R. Returns R.
    pub async fn revoke(&self, key_id: KeyId) -> u64 {
        let mut tx = self
            .pool
            .begin()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
            .execute(&mut *tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        sqlx::query("SELECT 1 FROM test_directory.devices WHERE key_id = $1 FOR NO KEY UPDATE")
            .bind(&key_id.as_bytes()[..])
            .execute(&mut *tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let r = TestDirectory
            .hub_clock(&mut tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
            .as_secs();
        sqlx::query("UPDATE test_directory.devices SET revoked_at = $2 WHERE key_id = $1")
            .bind(&key_id.as_bytes()[..])
            .bind(i64::try_from(r).unwrap_or(0))
            .execute(&mut *tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
        r
    }

    /// Records a revocation of `key_id` at `at`, straight in the table.
    pub async fn revoke_at(&self, key_id: KeyId, at: u64) {
        sqlx::query("UPDATE test_directory.devices SET revoked_at = $2 WHERE key_id = $1")
            .bind(&key_id.as_bytes()[..])
            .bind(i64::try_from(at).unwrap_or(0))
            .execute(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    /// `follower` follows `followee` in the stand-in graph.
    pub async fn follow(&self, follower: AccountId, followee: AccountId) {
        sqlx::query("INSERT INTO test_directory.follows VALUES ($1, $2)")
            .bind(&follower.as_bytes()[..])
            .bind(&followee.as_bytes()[..])
            .execute(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    pub async fn unfollow(&self, follower: AccountId, followee: AccountId) {
        sqlx::query("DELETE FROM test_directory.follows WHERE follower = $1 AND followee = $2")
            .bind(&follower.as_bytes()[..])
            .bind(&followee.as_bytes()[..])
            .execute(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    // Requests.

    pub async fn send(&self, request: Request<Body>) -> Reply {
        let response = self
            .router
            .clone()
            .oneshot(request)
            .await
            .unwrap_or_else(|err| match err {});
        let (parts, body) = response.into_parts();
        let bytes = to_bytes(body, usize::MAX)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        // Without the middleware of ws-api, the framework's own errors,
        // such as 413 and 405, have plain text bodies.
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes)
                .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
        };
        Reply {
            status: parts.status,
            headers: parts.headers,
            body,
        }
    }

    /// A request to `path`, signed as `caller` if it is given.
    pub async fn call(&self, method: &str, path: &str, caller: Option<AccountId>) -> Reply {
        self.send(request(method, path, caller, Body::empty()))
            .await
    }

    /// A request to `path` of the staff member [`CURATOR`], with the JSON `body`.
    pub async fn staff(&self, method: &str, path: &str, body: &Value) -> Reply {
        let body = if body.is_null() {
            Body::empty()
        } else {
            Body::from(body.to_string())
        };
        let mut request = request(method, path, None, body);
        let signature = header::HeaderValue::from_static("staff curate");
        request
            .headers_mut()
            .insert("whitespace-signature", signature);
        self.send(request).await
    }

    /// The action and the resource of each entry of the staff log, oldest first,
    /// and takes them out of it.
    pub async fn staff_log(&self) -> Vec<(String, String)> {
        let sql = "WITH gone AS (DELETE FROM test_staff.log RETURNING seq, action, resource)
                   SELECT action, encode(resource, 'hex') FROM gone ORDER BY seq";
        let entries = sqlx::query_as(sql).fetch_all(&self.pool).await;
        entries.unwrap_or_else(|err| panic!("{err}"))
    }

    /// `PUT /posts/{post_id}` as `caller` with the JSON `body`.
    pub async fn put_raw(&self, caller: AccountId, post_id: &str, body: Vec<u8>) -> Reply {
        let path = format!("/posts/{post_id}");
        self.send(request("PUT", &path, Some(caller), Body::from(body)))
            .await
    }

    /// Publishes `envelope` as `caller`, at the post id of the envelope.
    pub async fn publish_as(&self, caller: AccountId, envelope: &[u8]) -> Reply {
        let body = json!({ "post": b64(envelope) }).to_string().into_bytes();
        self.put_raw(caller, &post_id(envelope), body).await
    }

    /// Publishes `envelope` as its creator.
    pub async fn publish(&self, creator: &Creator, envelope: &[u8]) -> Reply {
        self.publish_as(creator.account, envelope).await
    }

    /// `GET /posts/{post_id}`.
    pub async fn read(&self, post_id: &str) -> Reply {
        self.call("GET", &format!("/posts/{post_id}"), None).await
    }

    /// `GET /posts/withheld/{post_id}`, signed as `caller` if it is given.
    pub async fn withheld(&self, caller: Option<AccountId>, post_id: &str) -> Reply {
        self.call("GET", &format!("/posts/withheld/{post_id}"), caller)
            .await
    }

    /// `DELETE /posts/{post_id}` as `caller`.
    pub async fn delete(&self, caller: AccountId, post_id: &str) -> Reply {
        self.call("DELETE", &format!("/posts/{post_id}"), Some(caller))
            .await
    }

    /// `GET /posts/by-account/{account}` with `query`.
    pub async fn account_page(&self, account: AccountId, query: &str) -> Reply {
        let path = with_query(&format!("/posts/by-account/{}", id(account)), query);
        self.call("GET", &path, None).await
    }

    /// `GET /posts/feed` as `reader` with `query`.
    pub async fn feed(&self, reader: AccountId, query: &str) -> Reply {
        self.call("GET", &with_query("/posts/feed", query), Some(reader))
            .await
    }

    /// Walks a creator's whole list with pages of `limit`.
    pub async fn walk_account(&self, account: AccountId, limit: u32) -> Vec<String> {
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let mut query = format!("limit={limit}");
            if let Some(cursor) = &cursor {
                query.push_str(&format!("&cursor={cursor}"));
            }
            let reply = self.account_page(account, &query).await;
            out.extend(reply.post_ids());
            match reply.text("next_cursor") {
                Some(next) => cursor = Some(next),
                None => return out,
            }
        }
    }

    /// Walks the whole feed of `reader` with pages of `limit`.
    pub async fn walk_feed(&self, reader: AccountId, limit: u32) -> Vec<String> {
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let mut query = format!("limit={limit}");
            if let Some(cursor) = &cursor {
                query.push_str(&format!("&cursor={cursor}"));
            }
            let reply = self.feed(reader, &query).await;
            out.extend(reply.post_ids());
            match reply.text("next_cursor") {
                Some(next) => cursor = Some(next),
                None => return out,
            }
        }
    }

    /// Verifies a post by `PublishedPost::verify_bytes`. The post and the
    /// record come from what `GET /posts/{post_id}` returned. The module
    /// serves no key standing, so the directory answers come from the
    /// hub's own records instead: the device key's standing through the
    /// stand-in [`KeyDirectory`], and `media_key`, the hub media key the
    /// site was configured with. This stands in for the signed key
    /// directory that does not exist yet.
    pub async fn verify_read(
        &self,
        reply: &Reply,
        media_key: &VerifyingKey,
        now: u64,
    ) -> PublishedPost {
        self.try_verify_read(reply, media_key, now)
            .await
            .unwrap_or_else(|err| panic!("the read post does not verify: {err}"))
    }

    /// As [`Site::verify_read`], returning the protocol error.
    pub async fn try_verify_read(
        &self,
        reply: &Reply,
        media_key: &VerifyingKey,
        now: u64,
    ) -> Result<PublishedPost, ws_protocol::Error> {
        let body = reply.assert_status(StatusCode::OK);
        assert!(body.get("keys").is_none(), "{body:#}");
        let post = unb64(body["post"].as_str().unwrap_or_default());
        let record = unb64(body["publication"].as_str().unwrap_or_default());
        let manifest = body["manifest"].as_str().map(unb64);
        let mut signers = vec![
            SignedPost::from_bytes(&post)
                .unwrap_or_else(|err| panic!("{err}"))
                .signer_key_id(),
        ];
        if let Some(manifest) = &manifest {
            signers.push(
                SignedManifest::from_bytes(manifest)
                    .unwrap_or_else(|err| panic!("{err}"))
                    .signer_key_id(),
            );
        }
        signers.sort_unstable();
        signers.dedup();
        let mut conn = self
            .pool
            .acquire()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let standings = TestDirectory
            .device_keys(&mut conn, &signers)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let mut device_keys = Vec::new();
        for (_, record) in &standings {
            device_keys.push((
                VerifyingKey::from_bytes(&record.key).unwrap_or_else(|err| panic!("{err}")),
                record.account,
                record
                    .revoked_at
                    .map_or(KeyStatus::Active, KeyStatus::RevokedAt),
            ));
        }
        let mut directory =
            DirectoryAnswers::from_hub_records().with_hub_media_key(media_key, KeyStatus::Active);
        for (key, account, status) in &device_keys {
            directory = directory.with_device_key(key, *account, *status);
        }
        let requested = ContentId::from_text(body["post_id"].as_str().unwrap_or_default())
            .unwrap_or_else(|err| panic!("{err}"));
        PublishedPost::verify_bytes(
            &record,
            &post,
            manifest.as_deref(),
            &directory,
            Some(&requested),
            None,
            UnixTime::from_secs(now),
        )
    }

    /// The number of events of `topic` in the outbox.
    pub async fn events(&self, topic: &str) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM ws_core.events WHERE topic = $1")
            .bind(topic)
            .fetch_one(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    /// Every event in the outbox, oldest first, as topic and payload.
    pub async fn all_events(&self) -> Vec<(String, Value)> {
        sqlx::query_as("SELECT topic, payload FROM ws_core.events ORDER BY occurred_at, id")
            .fetch_all(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    /// The publication time in the record of every post, deleted ones left
    /// out, in the order of their sequence numbers.
    pub async fn signed_times_by_seq(&self) -> Vec<u64> {
        let records: Vec<Vec<u8>> =
            sqlx::query_scalar("SELECT record FROM posts.posts WHERE NOT deleted ORDER BY seq")
                .fetch_all(&self.pool)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
        records.iter().map(|record| signed_time(record)).collect()
    }

    /// Writes a copy of the row of the post `of` as the post `id`, with the
    /// number `seq`, received and published at `at`, and moves the
    /// publication counter to it. For lists too long to publish through
    /// the route. Only the stored columns are copied: the copy's envelope
    /// is that of `of`.
    pub async fn copy_post(&self, of: ContentId, id: ContentId, seq: i64, at: u64) {
        let copy = "INSERT INTO posts.posts
            SELECT copy.* FROM posts.posts AS p,
                LATERAL jsonb_populate_record(p, jsonb_build_object(
                    'post_id', $2::bytea, 'seq', $3::bigint,
                    'received_at', $4::bigint, 'published_at', $4::bigint)) AS copy
            WHERE p.post_id = $1";
        let copied = sqlx::query(copy)
            .bind(&of.to_bytes()[..])
            .bind(&id.to_bytes()[..])
            .bind(seq)
            .bind(i64::try_from(at).unwrap_or(i64::MAX))
            .execute(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(copied.rows_affected(), 1);
        sqlx::query("UPDATE posts.publication_counter SET value = greatest(value, $1)")
            .bind(seq)
            .execute(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    /// The number of rows in `posts.posts`.
    pub async fn rows(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM posts.posts")
            .fetch_one(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    /// Waits until `n` backends in this test's database wait for a lock.
    pub async fn wait_for_lock_waiters(&self, n: i64) {
        lock_waiters(&self.pool, n).await;
    }
}

pub fn with_query(path: &str, query: &str) -> String {
    if query.is_empty() {
        path.to_owned()
    } else {
        format!("{path}?{query}")
    }
}

/// A request, signed as `caller` with the stand-in header if it is given.
pub fn request(method: &str, path: &str, caller: Option<AccountId>, body: Body) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(path);
    if let Some(caller) = caller {
        builder = builder.header("whitespace-signature", signature(caller));
    }
    builder
        .header(header::CONTENT_TYPE, "application/json")
        .body(body)
        .unwrap_or_else(|err| panic!("{err}"))
}

/// A stand-in for the identity module's account standing, in the test
/// schema `test_identity`, which only these tests create. An account is
/// active once [`TestStanding::add`] recorded it, and deleted once
/// [`TestStanding::delete`] did. Every other account is unknown.
///
/// The locks are the ones the identity module takes: a writer locks the
/// account row `FOR SHARE`, and a deletion locks it `FOR UPDATE` before it
/// moves the account to `deleted` and publishes the deletion event in the
/// same transaction.
pub struct TestStanding;

impl TestStanding {
    /// Creates the stand-in's tables.
    pub async fn install(pool: &PgPool) {
        for sql in [
            "CREATE SCHEMA IF NOT EXISTS test_identity",
            "CREATE TABLE IF NOT EXISTS test_identity.accounts (account bytea PRIMARY KEY)",
            "CREATE TABLE IF NOT EXISTS test_identity.deleted (account bytea PRIMARY KEY)",
        ] {
            sqlx::query(sql)
                .execute(pool)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
        }
    }

    /// Records `account` as active.
    pub async fn add(pool: &PgPool, account: AccountId) {
        sqlx::query(
            "INSERT INTO test_identity.accounts (account) VALUES ($1) ON CONFLICT DO NOTHING",
        )
        .bind(&account.as_bytes()[..])
        .execute(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    }

    /// Deletes `account` as the identity module does: locks its row, then
    /// its device keys in the stand-in key directory, deletes the keys,
    /// moves the account to `deleted` and calls `ws_core::erase_account`,
    /// in one transaction.
    pub async fn delete(pool: &PgPool, account: AccountId) {
        let id = &account.as_bytes()[..];
        let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
        sqlx::query("SELECT 1 FROM test_identity.accounts WHERE account = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        // Then every device key of the account, as the identity module
        // does, so a publication that holds a key's shared lock commits
        // first, and one that comes later finds no key.
        sqlx::query(
            "SELECT 1 FROM test_directory.devices WHERE account = $1 ORDER BY key_id FOR UPDATE",
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        sqlx::query("DELETE FROM test_directory.devices WHERE account = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        sqlx::query("DELETE FROM test_identity.accounts WHERE account = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        sqlx::query("INSERT INTO test_identity.deleted (account) VALUES ($1)")
            .bind(id)
            .execute(&mut *tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        ws_core::erase_account(&mut tx, &account)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    }
}

impl ws_core::AccountStanding for TestStanding {
    fn lock_standing<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
        accounts: &'a [AccountId],
    ) -> ws_core::LookupFuture<'a, Vec<ws_core::Standing>> {
        Box::pin(async move {
            let ids: Vec<Vec<u8>> = accounts.iter().map(|a| a.as_bytes().to_vec()).collect();
            let active: Vec<Vec<u8>> = sqlx::query_scalar(
                "SELECT account FROM test_identity.accounts WHERE account = ANY($1)
                 ORDER BY account FOR SHARE",
            )
            .bind(&ids)
            .fetch_all(&mut *conn)
            .await?;
            let deleted: Vec<Vec<u8>> = sqlx::query_scalar(
                "SELECT account FROM test_identity.deleted WHERE account = ANY($1)",
            )
            .bind(&ids)
            .fetch_all(&mut *conn)
            .await?;
            Ok(ids
                .iter()
                .map(|id| {
                    if active.contains(id) {
                        ws_core::Standing::Active
                    } else if deleted.contains(id) {
                        ws_core::Standing::Deleted
                    } else {
                        ws_core::Standing::Unknown
                    }
                })
                .collect())
        })
    }

    fn deleted<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
        accounts: &'a [AccountId],
    ) -> ws_core::LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async move {
            let ids: Vec<Vec<u8>> = accounts.iter().map(|a| a.as_bytes().to_vec()).collect();
            let rows: Vec<Vec<u8>> = sqlx::query_scalar(
                "SELECT account FROM test_identity.deleted WHERE account = ANY($1)",
            )
            .bind(&ids)
            .fetch_all(&mut *conn)
            .await?;
            Ok(rows
                .into_iter()
                .filter_map(|b| <[u8; 16]>::try_from(b).ok())
                .map(AccountId::from_bytes)
                .collect())
        })
    }
}

/// The case that an author may not know of.
pub const UNTOLD: [u8; 16] = [9; 16];

/// No moderation case needs any content.
struct NoCases;

impl ws_core::ContentCases for NoCases {
    fn needed<'a>(
        &'a self,
        _conn: &'a mut sqlx::PgConnection,
        _content_ids: &'a [ContentId],
        _deleted: bool,
    ) -> LookupFuture<'a, Vec<(ContentId, [u8; 16])>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn told<'a>(
        &'a self,
        _conn: &'a mut sqlx::PgConnection,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move { Ok(case_id != UNTOLD) })
    }
}
