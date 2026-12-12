//! The claim of one process on a provider state, the instance id that
//! binds a backend directory to it, adoption of existing unbound storage,
//! the resumption of an interrupted binding, and shared-mode stores on a
//! claimed database.

// Every test here uses the filesystem backend, which is Unix only.
#![cfg(unix)]

mod common;

use std::sync::Mutex;

use common::*;
use sqlx::PgPool;
use ws_protocol::{ContentId, ProviderId};
use ws_storage::{
    BackendBinding, BackendId, ClaimMode, FsBackend, GenerationId, Inventory, ManualClock,
    PgStateStore, StagedWriter, StateClaim, StateStore, StorageBackend, StorageError, SystemClock,
};

/// Ends the session that holds the claim lock of this test's database,
/// and counts the sessions it ended. The claim lock's first key is
/// 0x5753_4f31; tests run in parallel, each on a database of its own.
const TERMINATE_CLAIM: &str = "SELECT count(pg_terminate_backend(pid)) FROM pg_locks \
     WHERE locktype = 'advisory' AND classid = 1465077553 AND objid = 0 AND objsubid = 2 \
       AND database = (SELECT oid FROM pg_database WHERE datname = current_database())";

const PROVIDER: ProviderId = ProviderId::from_bytes([0x70; 32]);

/// A backend directory in memory: its instance id and what it holds, and
/// a way to stop a binding between its two writes.
#[derive(Debug, Default)]
struct FakeDir {
    instance: Mutex<Option<BackendId>>,
    inventory: Mutex<Inventory>,
    /// `Some(false)`: the next write fails before it writes, as a crash
    /// before the instance id reached the directory. `Some(true)`: it
    /// writes and then fails, as a crash after the sync.
    fail_write: Mutex<Option<bool>>,
}

impl FakeDir {
    fn with(instance: Option<BackendId>) -> Self {
        Self {
            instance: Mutex::new(instance),
            ..Self::default()
        }
    }

    fn instance(&self) -> Option<BackendId> {
        *self.instance.lock().unwrap()
    }

    fn fail_next_write(&self, after_writing: bool) {
        *self.fail_write.lock().unwrap() = Some(after_writing);
    }
}

impl BackendBinding for FakeDir {
    async fn instance_id(&self) -> Result<Option<BackendId>, StorageError> {
        Ok(self.instance())
    }

    async fn write_instance_id(&self, id: BackendId) -> Result<(), StorageError> {
        let fail = self.fail_write.lock().unwrap().take();
        if fail == Some(false) {
            return Err(StorageError::Task);
        }
        let mut instance = self.instance.lock().unwrap();
        if instance.is_some() {
            return Err(StorageError::Corrupt("instance id exists"));
        }
        *instance = Some(id);
        if fail == Some(true) {
            return Err(StorageError::Task);
        }
        Ok(())
    }

    async fn inventory(&self) -> Result<Inventory, StorageError> {
        Ok(self.inventory.lock().unwrap().clone())
    }
}

async fn migrated(pool: &PgPool) -> PgStateStore {
    let store = PgStateStore::new(pool.clone());
    store.migrate().await.unwrap();
    store
}

async fn claim<T: BackendBinding>(
    store: PgStateStore,
    dir: &T,
) -> Result<(PgStateStore, StateClaim), StorageError> {
    store.claim(PROVIDER, dir, ClaimMode::Bind).await
}

async fn adopt<T: BackendBinding>(
    store: PgStateStore,
    dir: &T,
) -> Result<(PgStateStore, StateClaim), StorageError> {
    store.claim(PROVIDER, dir, ClaimMode::Adopt).await
}

fn id(byte: u8) -> BackendId {
    BackendId::from_bytes([byte; 16])
}

fn clock() -> impl SystemClock {
    ManualClock::new(t(T0))
}

/// The owner row: its backend id, state and whether it adopted.
async fn owner(pool: &PgPool) -> Option<(BackendId, String, bool)> {
    let row: Option<(Vec<u8>, String, bool)> =
        sqlx::query_as("SELECT backend_id, state, adopted FROM storage.provider_owner")
            .fetch_optional(pool)
            .await
            .unwrap();
    row.map(|(backend, state, adopted)| (BackendId::from_slice(&backend).unwrap(), state, adopted))
}

/// Encodes a time as the storage schema stores it.
fn db_time(secs: u64) -> i64 {
    i64::from_ne_bytes((secs ^ (1 << 63)).to_ne_bytes())
}

#[sqlx::test(migrations = false)]
async fn a_second_claim_is_refused_while_the_first_holds(pool: PgPool) {
    let store = migrated(&pool).await;
    let dir = FakeDir::default();
    let (first, held) = claim(store.clone(), &dir).await.unwrap();
    assert!(matches!(
        claim(store.clone(), &dir).await,
        Err(StorageError::StateClaimed)
    ));
    // The first store works on.
    first.clock(&clock()).await.unwrap();

    // Once released, the state can be claimed again by its own directory.
    held.release().await;
    assert!(matches!(
        first.clock(&clock()).await,
        Err(StorageError::StateLost)
    ));
    let (second, _held) = claim(store, &dir).await.unwrap();
    second.clock(&clock()).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn a_claim_checks_the_provider_and_the_directory(pool: PgPool) {
    let store = migrated(&pool).await;
    let dir = FakeDir::default();
    let (_, held) = claim(store.clone(), &dir).await.unwrap();
    held.release().await;
    let bound = dir.instance().unwrap();
    assert_eq!(owner(&pool).await, Some((bound, "bound".to_owned(), false)));

    // Another directory, one without an instance id, and another provider
    // are all refused, and refusing releases the claim lock.
    for other in [FakeDir::with(Some(id(2))), FakeDir::with(None)] {
        assert!(
            matches!(
                claim(store.clone(), &other).await,
                Err(StorageError::StateMismatch(_))
            ),
            "{other:?}"
        );
        assert!(matches!(
            adopt(store.clone(), &other).await,
            Err(StorageError::StateMismatch(_))
        ));
    }
    let other = store
        .clone()
        .claim(ProviderId::from_bytes([0x71; 32]), &dir, ClaimMode::Bind)
        .await;
    assert!(matches!(other, Err(StorageError::StateMismatch(_))));
    claim(store.clone(), &dir).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn a_directory_with_an_instance_id_does_not_bind_to_state_without_an_owner(pool: PgPool) {
    let store = migrated(&pool).await;
    for mode in [ClaimMode::Bind, ClaimMode::Adopt] {
        assert!(matches!(
            store
                .clone()
                .claim(PROVIDER, &FakeDir::with(Some(id(1))), mode)
                .await,
            Err(StorageError::StateMismatch(_))
        ));
    }
    assert_eq!(owner(&pool).await, None);
}

/// A process whose claim connection ended changes nothing once another
/// process claimed the state, even before it noticed the loss itself.
#[sqlx::test(migrations = false)]
async fn a_claim_taken_over_fences_the_process_that_lost_it(pool: PgPool) {
    let store = migrated(&pool).await;
    let dir = FakeDir::default();
    let (first, held) = claim(store.clone(), &dir).await.unwrap();
    let lost = held.lost();
    let ended: i64 = sqlx::query_scalar(TERMINATE_CLAIM)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(ended, 1);
    // The database releases the lock when it ends the session, which it
    // may finish a moment after the call returned.
    let deadline = std::time::Instant::now() + WAIT_LIMIT;
    let (second, _second_held) = loop {
        match claim(store.clone(), &dir).await {
            Ok(claimed) => break claimed,
            Err(StorageError::StateClaimed) if std::time::Instant::now() < deadline => {
                tokio::task::yield_now().await;
            }
            Err(err) => panic!("{err}"),
        }
    };
    assert!(matches!(
        first.clock(&clock()).await,
        Err(StorageError::StateLost)
    ));
    // The step that found another epoch marked the claim lost.
    tokio::time::timeout(WAIT_LIMIT, lost).await.unwrap();
    assert!(!held.holds());
    second.clock(&clock()).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn a_lost_claim_connection_stops_the_store(pool: PgPool) {
    let store = migrated(&pool).await;
    let (first, held) = claim(store, &FakeDir::default()).await.unwrap();
    let ended: i64 = sqlx::query_scalar(TERMINATE_CLAIM)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(ended, 1);
    tokio::time::timeout(WAIT_LIMIT, held.lost())
        .await
        .expect("the loss went unnoticed");
    assert!(matches!(
        first.clock(&clock()).await,
        Err(StorageError::StateLost)
    ));
}

/// A claim marked lost, as a failed claim connection marks it, stops the
/// store and wakes every waiter at once, without waiting for a ping.
#[sqlx::test(migrations = false)]
async fn marking_a_claim_lost_stops_the_store_and_wakes_its_waiters(pool: PgPool) {
    let store = migrated(&pool).await;
    let (first, held) = claim(store.clone(), &FakeDir::default()).await.unwrap();
    let (a, b) = (held.lost(), held.lost());
    first.clock(&clock()).await.unwrap();
    held.mark_lost();
    tokio::time::timeout(WAIT_LIMIT, async { tokio::join!(a, b) })
        .await
        .unwrap();
    assert!(matches!(
        first.clock(&clock()).await,
        Err(StorageError::StateLost)
    ));
    // The claim lock stays held until the claim is released.
    assert!(matches!(
        claim(store, &FakeDir::default()).await,
        Err(StorageError::StateClaimed)
    ));
    // A waiter that starts after the loss completes at once.
    tokio::time::timeout(WAIT_LIMIT, held.lost()).await.unwrap();
}

#[tokio::test]
async fn a_directory_keeps_its_instance_id() {
    let dir = TempDir::new();
    let backend = FsBackend::open(dir.path()).await.unwrap();
    assert_eq!(backend.instance_id().await.unwrap(), None);
    let created = backend.create_instance_id().await.unwrap();
    assert_eq!(backend.instance_id().await.unwrap(), Some(created));
    // It is never replaced, and no temporary file stays.
    assert!(backend.create_instance_id().await.is_err());
    assert!(backend.write_instance_id(id(5)).await.is_err());
    drop(backend);
    let backend = FsBackend::open(dir.path()).await.unwrap();
    assert_eq!(backend.instance_id().await.unwrap(), Some(created));
    std::fs::write(dir.path().join("instance"), b"short").unwrap();
    assert!(matches!(
        backend.instance_id().await,
        Err(StorageError::Corrupt(_))
    ));
}

// Shared mode against a claimed database.

/// A store in shared mode, as a library consumer or an older process
/// builds it with `PgStateStore::new`, refuses every step, reading or
/// writing, while a claimed store owns the database. A provider on it
/// cannot run recovery against the claimed state from another root.
#[sqlx::test(migrations = false)]
async fn a_store_without_the_claim_changes_nothing_on_a_claimed_database(pool: PgPool) {
    let mut f = Fixture::new(pool.clone()).await;
    let kept = f.put(&object(1, 2000)).await;
    f.close_provider().await;
    // A reservation the claimed process holds while an upload runs.
    sqlx::query(
        "INSERT INTO storage.grant_records (grant_id, state, grant_expires_at, upload_id, \
                                            generation) VALUES ($1, 'reserved', $2, $3, $4)",
    )
    .bind(vec![9u8; 16])
    .bind(db_time(T0 + GRANT_LIFETIME))
    .bind(vec![8u8; 16])
    .bind(GenerationId::random().unwrap().as_bytes().to_vec())
    .execute(&pool)
    .await
    .unwrap();

    let backend = f.backend.clone();
    let (claimed, held) = PgStateStore::new(pool.clone())
        .claim(f.provider_id, &backend, ClaimMode::Adopt)
        .await
        .unwrap();
    let reserved = "SELECT count(*) FROM storage.grant_records WHERE state = 'reserved'";
    assert_eq!(f.sql_count(reserved).await, 1);

    let shared = PgStateStore::new(pool.clone());
    assert!(matches!(
        shared.clock(&clock()).await,
        Err(StorageError::StateOwned)
    ));
    assert!(matches!(
        shared.pending_records().await,
        Err(StorageError::StateOwned)
    ));
    assert!(matches!(
        shared.take_reserved_records().await,
        Err(StorageError::StateOwned)
    ));
    // A whole provider on another root, with the shared store.
    let other_dir = TempDir::new();
    let other = FsBackend::open(other_dir.path()).await.unwrap();
    let provider = ws_storage::Provider::new(
        f.provider_id,
        other,
        PgStateStore::new(pool.clone()),
        ws_storage::HubKeys::new(f.hub.verifying_key().clone()),
        f.clock.clone(),
    )
    .unwrap();
    assert!(provider.recover().await.is_err());
    close(provider).await;

    // Nothing of the claimed state changed.
    assert_eq!(f.sql_count(reserved).await, 1);
    assert!(claimed.attached_generation(kept).await.unwrap().is_some());
    held.release().await;
}

// Adoption and binding of unbound state, against the schema of main.

/// Builds the storage schema as main left it: migrations 1 to 3.
async fn main_schema(pool: &PgPool) {
    ws_core::migrate(pool, ws_storage::SCHEMA, &ws_storage::MIGRATIONS[..3])
        .await
        .unwrap();
}

/// Writes `bytes` as a published generation of `backend`.
async fn publish(backend: &FsBackend, generation: GenerationId, bytes: &[u8]) {
    let fence = backend.fence(generation).await.unwrap();
    let mut writer = backend.create(generation, fence).await.unwrap();
    writer.append(bytes).await.unwrap();
    writer.make_durable().await.unwrap();
}

/// Inserts an attached object as main's code stored it, with the account
/// of its uploader.
async fn legacy_object(pool: &PgPool, bytes: &[u8], generation: GenerationId) -> ContentId {
    let content_id = ContentId::of(bytes);
    sqlx::query(
        "INSERT INTO storage.objects (content_id, retain_until, generation, size, media_type, \
                                      account) VALUES ($1, $2, $3, $4, 1, $5)",
    )
    .bind(content_id.to_bytes().to_vec())
    .bind(db_time(T0 + 3600))
    .bind(generation.as_bytes().to_vec())
    .bind(i64::try_from(bytes.len()).unwrap())
    .bind(vec![1u8; 16])
    .execute(pool)
    .await
    .unwrap();
    content_id
}

/// A legacy directory pointed at an empty database: binding is refused,
/// adoption is refused because the directory holds files the state does
/// not name, and nothing binds or deletes them.
#[sqlx::test(migrations = false)]
async fn a_legacy_directory_does_not_bind_to_an_empty_database(pool: PgPool) {
    main_schema(&pool).await;
    let store = migrated(&pool).await;
    let dir = TempDir::new();
    let backend = FsBackend::open(dir.path()).await.unwrap();
    let generation = GenerationId::random().unwrap();
    publish(&backend, generation, &object(1, 500)).await;

    assert!(matches!(
        claim(store.clone(), &backend).await,
        Err(StorageError::StateMismatch(_))
    ));
    assert!(matches!(
        adopt(store.clone(), &backend).await,
        Err(StorageError::AdoptionRefused {
            missing: 0,
            unnamed: 1
        })
    ));
    assert_eq!(owner(&pool).await, None);
    assert_eq!(backend.instance_id().await.unwrap(), None);
    assert_eq!(files(dir.path()).objects, vec![generation.to_text()]);
}

/// An existing database pointed at an empty directory: binding is
/// refused, and adoption is refused because attached objects have no file.
#[sqlx::test(migrations = false)]
async fn an_existing_database_does_not_bind_to_an_empty_directory(pool: PgPool) {
    main_schema(&pool).await;
    legacy_object(&pool, &object(1, 500), GenerationId::random().unwrap()).await;
    let store = migrated(&pool).await;
    let dir = TempDir::new();
    let backend = FsBackend::open(dir.path()).await.unwrap();

    assert!(matches!(
        claim(store.clone(), &backend).await,
        Err(StorageError::StateMismatch(_))
    ));
    assert!(matches!(
        adopt(store.clone(), &backend).await,
        Err(StorageError::AdoptionRefused {
            missing: 1,
            unnamed: 0
        })
    ));
    assert_eq!(owner(&pool).await, None);
    assert_eq!(backend.instance_id().await.unwrap(), None);
}

/// Matching legacy state and files: binding still needs adoption, and
/// adoption binds them, after which recovery keeps every file and the
/// object is served.
#[sqlx::test(migrations = false)]
async fn adoption_binds_matching_legacy_state_and_files(pool: PgPool) {
    main_schema(&pool).await;
    let bytes = object(1, 500);
    let generation = GenerationId::random().unwrap();
    let content_id = legacy_object(&pool, &bytes, generation).await;
    let store = migrated(&pool).await;
    let dir = TempDir::new();
    let backend = FsBackend::open(dir.path()).await.unwrap();
    publish(&backend, generation, &bytes).await;
    // Debris of an interrupted upload: a staged file nothing names.
    std::fs::write(
        dir.path().join("staging").join(format!(
            "{}.part",
            GenerationId::random().unwrap().to_text()
        )),
        b"partial",
    )
    .unwrap();

    assert!(matches!(
        claim(store.clone(), &backend).await,
        Err(StorageError::StateMismatch(_))
    ));
    let (claimed, held) = adopt(store, &backend).await.unwrap();
    let bound = backend.instance_id().await.unwrap().unwrap();
    assert_eq!(owner(&pool).await, Some((bound, "bound".to_owned(), true)));

    let clock = ManualClock::new(t(T0));
    let provider = ws_storage::Provider::new(
        PROVIDER,
        backend.clone(),
        claimed,
        ws_storage::HubKeys::new(
            ws_crypto::SigningKey::generate(ws_crypto::SignatureAlgorithm::MlDsa65)
                .unwrap()
                .verifying_key()
                .clone(),
        ),
        clock,
    )
    .unwrap();
    provider.recover().await.unwrap();
    assert_eq!(files(dir.path()).objects, vec![generation.to_text()]);
    assert!(files(dir.path()).staging.is_empty());
    assert_eq!(read(&provider, content_id, None).await.unwrap(), bytes);
    close(provider).await;
    held.release().await;
}

/// Legacy holds have no account provenance: migration 4 records none, so
/// the uploader of a legacy object is charged nothing for it until a new
/// hold of its own is recorded.
#[sqlx::test(migrations = false)]
async fn legacy_objects_stay_unattributed(pool: PgPool) {
    main_schema(&pool).await;
    legacy_object(&pool, &object(1, 500), GenerationId::random().unwrap()).await;
    let store = migrated(&pool).await;
    let holds: i64 = sqlx::query_scalar("SELECT count(*) FROM storage.account_holds")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(holds, 0);
    let usage = store
        .account_usage(ws_protocol::AccountId::from_bytes([1; 16]), &clock())
        .await
        .unwrap();
    assert_eq!(usage.stored_bytes, 0);
}

// Interrupted bindings.

/// A binding that stopped before the directory named the id leaves an
/// intent. The next claim validates again, writes the intended id and
/// binds. A directory that gained another id or files meanwhile fails.
#[sqlx::test(migrations = false)]
async fn a_binding_interrupted_before_the_directory_write_resumes(pool: PgPool) {
    let store = migrated(&pool).await;
    let dir = FakeDir::default();
    dir.fail_next_write(false);
    assert!(claim(store.clone(), &dir).await.is_err());
    let (intended, state, adopted) = owner(&pool).await.unwrap();
    assert_eq!((state.as_str(), adopted), ("binding", false));
    assert_eq!(dir.instance(), None);
    // A shared-mode store already stays off the state.
    assert!(matches!(
        PgStateStore::new(pool.clone()).clock(&clock()).await,
        Err(StorageError::StateOwned)
    ));

    // Mismatches still fail closed: another id, or files that appeared.
    let foreign = FakeDir::with(Some(id(9)));
    assert!(matches!(
        claim(store.clone(), &foreign).await,
        Err(StorageError::StateMismatch(_))
    ));
    let filled = FakeDir::default();
    filled.inventory.lock().unwrap().published = vec![GenerationId::random().unwrap()];
    assert!(matches!(
        claim(store.clone(), &filled).await,
        Err(StorageError::StateMismatch(_))
    ));
    assert_eq!(owner(&pool).await.unwrap().1, "binding");

    let (resumed, held) = claim(store, &dir).await.unwrap();
    assert_eq!(dir.instance(), Some(intended));
    assert_eq!(owner(&pool).await.unwrap().1, "bound");
    resumed.clock(&clock()).await.unwrap();
    held.release().await;
}

/// A binding that stopped after the directory named the id and before the
/// owner row was set to bound: the next claim finds the intended id in the
/// directory and finishes the binding.
#[sqlx::test(migrations = false)]
async fn a_binding_interrupted_after_the_directory_write_resumes(pool: PgPool) {
    let store = migrated(&pool).await;
    let dir = FakeDir::default();
    dir.fail_next_write(true);
    assert!(claim(store.clone(), &dir).await.is_err());
    let (intended, state, _) = owner(&pool).await.unwrap();
    assert_eq!(state, "binding");
    assert_eq!(dir.instance(), Some(intended));

    let (resumed, held) = claim(store, &dir).await.unwrap();
    assert_eq!(owner(&pool).await.unwrap().1, "bound");
    resumed.clock(&clock()).await.unwrap();
    held.release().await;
}

/// An interrupted adoption validates as an adoption when it resumes: it
/// binds the matching state and files, and fails if they stopped matching.
#[sqlx::test(migrations = false)]
async fn an_interrupted_adoption_validates_again(pool: PgPool) {
    main_schema(&pool).await;
    let generation = GenerationId::random().unwrap();
    legacy_object(&pool, &object(1, 500), generation).await;
    let store = migrated(&pool).await;
    let dir = FakeDir::default();
    dir.inventory.lock().unwrap().published = vec![generation];
    dir.fail_next_write(false);
    assert!(adopt(store.clone(), &dir).await.is_err());
    assert_eq!(owner(&pool).await.unwrap().1, "binding");
    assert!(owner(&pool).await.unwrap().2);

    // The file went missing in between: the resumed adoption refuses.
    dir.inventory.lock().unwrap().published.clear();
    assert!(matches!(
        claim(store.clone(), &dir).await,
        Err(StorageError::AdoptionRefused {
            missing: 1,
            unnamed: 0
        })
    ));
    dir.inventory.lock().unwrap().published = vec![generation];
    let (_, held) = claim(store, &dir).await.unwrap();
    assert_eq!(owner(&pool).await.unwrap().1, "bound");
    held.release().await;
}
