//! Crashes between the durable steps of section 10.3, and restart
//! recovery. A crash is simulated by a hook that stops the operation at a
//! point and runs nothing after it; the test then builds a new provider on
//! the same database and directory and runs recovery.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sqlx::PgPool;
use ws_protocol::{ContentId, GrantId, MediaType, ObjectState};
use ws_storage::{
    FsBackend, GenerationId, HubKeys, PgStateStore, Provider, ProviderError, ProviderOptions,
    Refusal, ServableOutcome, StagedObject, StateStore, StorageBackend, StorageError,
};

use super::common::*;
use super::{Hooked, Pause, crash_at, is_crash};
use crate::hooks::HookPoint;

/// Uploads `bytes` under `grant` and expects the crash hook to stop it.
async fn crash_upload(f: &Hooked, point: HookPoint, grant: &[u8], bytes: &[u8]) {
    crash_at(&f.hooks, point);
    let result = f.upload(grant, bytes).await;
    assert!(is_crash(&result), "{point:?}: {result:?}");
    f.hooks.clear(point);
}

#[sqlx::test(migrations = false)]
async fn crash_after_reserving(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    let bytes = object(1, 3000);
    let grant = f.grant(&bytes);
    crash_upload(&f, HookPoint::Reserved, &grant, &bytes).await;
    assert_eq!(f.record_state(&grant).await.as_deref(), Some("reserved"));

    let report = f.restart_and_recover().await;
    assert_eq!(report.reservations_dropped, 1);
    assert_eq!(f.record_state(&grant).await, None);
    // No object was made servable, so the app retries with the same grant.
    f.upload(&grant, &bytes).await.unwrap();
    assert_eq!(f.read(ContentId::of(&bytes)).await.unwrap(), bytes);
}

#[sqlx::test(migrations = false)]
async fn crash_with_a_temporary_file(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    let bytes = object(2, 3000);
    let grant = f.grant(&bytes);
    crash_upload(&f, HookPoint::BytesVerified, &grant, &bytes).await;
    assert_eq!(f.files().staging.len(), 1);
    assert!(f.files().objects.is_empty());

    f.restart_and_recover().await;
    assert_eq!(
        f.files(),
        Files {
            objects: vec![],
            staging: vec![]
        }
    );
    assert_eq!(f.record_state(&grant).await, None);
    f.upload(&grant, &bytes).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn crash_after_the_staged_bytes_are_durable(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    let bytes = object(3, 3000);
    let grant = f.grant(&bytes);
    crash_upload(&f, HookPoint::StagedDurable, &grant, &bytes).await;
    assert_eq!(f.files().objects.len(), 1);
    // Durable but not attached: never served.
    assert_eq!(code(f.read(ContentId::of(&bytes)).await), "not_found");

    let report = f.restart_and_recover().await;
    assert_eq!(report.reservations_dropped, 1);
    assert_eq!(
        f.files(),
        Files {
            objects: vec![],
            staging: vec![]
        }
    );
    assert_eq!(code(f.read(ContentId::of(&bytes)).await), "not_found");
    f.upload(&grant, &bytes).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn crash_after_step_one_attaches_on_restart(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    let bytes = object(4, 3000);
    let grant = f.grant(&bytes);
    crash_upload(&f, HookPoint::Completed, &grant, &bytes).await;
    assert_eq!(f.record_state(&grant).await.as_deref(), Some("completed"));
    assert_eq!(code(f.read(ContentId::of(&bytes)).await), "not_found");

    // The restart runs a little later, still before the deadline.
    f.clock.set(t(T0 + 600));
    let report = f.restart_and_recover().await;
    assert_eq!(report.records_attached, 1);
    assert_eq!(f.read(ContentId::of(&bytes)).await.unwrap(), bytes);
    // The upload hold starts at the clock of the restart.
    assert_eq!(
        f.retain_until(ContentId::of(&bytes)).await,
        Some(T0 + 600 + 21_600)
    );
    // The record stays completed: the grant lets no second upload pass.
    assert_eq!(
        refusal(f.provider.start_upload(&grant, None).await),
        Refusal::GrantInUse
    );
    // A second restart finds nothing left to do.
    let report = f.restart_and_recover().await;
    assert_eq!(report.records_attached + report.records_discarded, 0);
}

#[sqlx::test(migrations = false)]
async fn crash_after_step_one_with_bytes_that_fail_verification(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    let bytes = object(5, 3000);
    let grant = f.grant(&bytes);
    crash_upload(&f, HookPoint::Completed, &grant, &bytes).await;
    // The disk changed the staged bytes while the provider was down.
    let path = f.dir.path().join("objects").join(&f.files().objects[0]);
    let mut stored = std::fs::read(&path).unwrap();
    stored[100] ^= 1;
    std::fs::write(&path, stored).unwrap();

    let report = f.restart_and_recover().await;
    assert_eq!(report.records_discarded, 1);
    assert_eq!(
        f.files(),
        Files {
            objects: vec![],
            staging: vec![]
        }
    );
    assert_eq!(code(f.read(ContentId::of(&bytes)).await), "not_found");
    assert_eq!(f.record_state(&grant).await.as_deref(), Some("completed"));
}

#[sqlx::test(migrations = false)]
async fn crash_after_step_one_with_bytes_that_are_gone(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    let bytes = object(6, 3000);
    let grant = f.grant(&bytes);
    crash_upload(&f, HookPoint::Completed, &grant, &bytes).await;
    let path = f.dir.path().join("objects").join(&f.files().objects[0]);
    std::fs::write(&path, &bytes[..2000]).unwrap();

    let report = f.restart_and_recover().await;
    assert_eq!(report.records_discarded, 1);
    assert_eq!(code(f.read(ContentId::of(&bytes)).await), "not_found");
}

#[sqlx::test(migrations = false)]
async fn crash_after_step_one_and_a_restart_after_the_deadline(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    let bytes = object(7, 3000);
    let grant = f.grant(&bytes);
    crash_upload(&f, HookPoint::Completed, &grant, &bytes).await;

    // The provider comes back after the grant's validity ended. The old
    // record must not start an upload hold now.
    f.clock.set(t(T0 + GRANT_LIFETIME + 300));
    let report = f.restart_and_recover().await;
    assert_eq!(report.records_discarded, 1);
    assert_eq!(code(f.read(ContentId::of(&bytes)).await), "not_found");
    assert_eq!(f.retain_until(ContentId::of(&bytes)).await, None);
    assert!(f.files().objects.is_empty());
}

#[sqlx::test(migrations = false)]
async fn crash_after_step_two(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    let bytes = object(8, 3000);
    let grant = f.grant(&bytes);
    crash_upload(&f, HookPoint::Servable, &grant, &bytes).await;
    // Servable already, and step 2 noted that in the record in the same
    // transaction, so recovery has nothing left to handle.
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.grant_records WHERE pending")
            .await,
        0
    );
    let report = f.restart_and_recover().await;
    assert_eq!(report, ws_storage::RecoveryReport::default());
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.grant_records WHERE pending")
            .await,
        0
    );
    assert_eq!(f.read(ContentId::of(&bytes)).await.unwrap(), bytes);
    assert_eq!(f.files().objects.len(), 1);
}

#[sqlx::test(migrations = false)]
async fn crash_before_reporting_success(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    let bytes = object(9, 3000);
    let grant = f.grant(&bytes);
    crash_upload(&f, HookPoint::Settled, &grant, &bytes).await;
    let report = f.restart_and_recover().await;
    assert_eq!(report, ws_storage::RecoveryReport::default());
    assert_eq!(f.read(ContentId::of(&bytes)).await.unwrap(), bytes);
}

#[sqlx::test(migrations = false)]
async fn a_crash_inside_a_step_rolls_it_back(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(10, 300);
    let grant = f.grant(&bytes);
    crash_upload(&f, HookPoint::ReserveLocked, &grant, &bytes).await;
    assert_eq!(f.record_state(&grant).await, None);
    crash_upload(&f, HookPoint::CompleteLocked, &grant, &bytes).await;
    assert_eq!(f.record_state(&grant).await.as_deref(), Some("reserved"));
}

#[sqlx::test(migrations = false)]
async fn crash_between_the_deletion_decision_and_the_cleanup(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    let id = f.put(&object(11, 3000)).await;
    f.clock.set(t(T0 + 21_600 + 300));
    crash_at(&f.hooks, HookPoint::Decided);
    assert!(is_crash(&f.provider.sweep().await));
    // Decided: no longer served, but the bytes are still there.
    assert_eq!(code(f.read(id).await), "not_found");
    assert_eq!(f.files().objects.len(), 1);
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        1
    );

    let report = f.restart_and_recover().await;
    assert_eq!(report.generations_deleted, 1);
    assert!(f.files().objects.is_empty());
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        0
    );
}

#[sqlx::test(migrations = false)]
async fn record_removal_handles_a_pending_record_first(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(15, 3000);
    let grant = f.grant(&bytes);
    crash_upload(&f, HookPoint::Completed, &grant, &bytes).await;
    // No restart. The sweep reaches the record once its grant expired.
    f.clock.set(t(T0 + GRANT_LIFETIME + 300));
    let report = f.provider.sweep().await.unwrap();
    assert_eq!(report.records_removed, 1);
    assert_eq!(f.record_state(&grant).await, None);
    assert!(f.files().objects.is_empty());
    assert_eq!(code(f.read(ContentId::of(&bytes)).await), "not_found");
}

#[sqlx::test(migrations = false)]
async fn a_completed_record_of_a_delisted_content_id_is_discarded_on_restart(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    let bytes = object(16, 3000);
    let id = ContentId::of(&bytes);
    let grant = f.grant(&bytes);
    crash_upload(&f, HookPoint::Completed, &grant, &bytes).await;
    // Delisted while the provider was down, before step 2 ran.
    f.provider.delist(id).await.unwrap();

    let report = f.restart_and_recover().await;
    assert_eq!(report.records_discarded, 1);
    assert_eq!(report.records_attached, 0);
    assert_eq!(f.record_state(&grant).await.as_deref(), Some("completed"));
    assert_eq!(f.retain_until(id).await, None);
    assert_eq!(code(f.read(id).await), "not_found");
    assert_eq!(
        f.files(),
        Files {
            objects: vec![],
            staging: vec![]
        }
    );
}

#[sqlx::test(migrations = false)]
async fn a_sweep_stopped_after_a_record_removal_still_deletes_the_staged_bytes(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(17, 3000);
    let grant = f.grant(&bytes);
    let mut upload = f.provider.start_upload(&grant, None).await.unwrap();
    upload.write(&bytes[..1000]).await.unwrap();
    // The transport loses the upload without dropping it.
    std::mem::forget(upload);
    assert_eq!(f.files().staging.len(), 1);

    // The sweep removes the record and stops before it deletes the bytes.
    f.clock.set(t(T0 + GRANT_LIFETIME + 300));
    crash_at(&f.hooks, HookPoint::Removed);
    assert!(is_crash(&f.provider.sweep().await));
    f.hooks.clear(HookPoint::Removed);
    assert_eq!(f.record_state(&grant).await, None);
    assert_eq!(f.files().staging.len(), 1);
    // The removal listed the generation in its own step.
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        1
    );

    // The next sweep deletes it, without a restart.
    f.provider.sweep().await.unwrap();
    assert_eq!(
        f.files(),
        Files {
            objects: vec![],
            staging: vec![]
        }
    );
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        0
    );
}

#[sqlx::test(migrations = false)]
async fn crash_after_step_one_with_a_trailing_byte(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    let bytes = object(18, 3000);
    let grant = f.grant(&bytes);
    crash_upload(&f, HookPoint::Completed, &grant, &bytes).await;
    // The right bytes, and one more.
    let path = f.dir.path().join("objects").join(&f.files().objects[0]);
    let mut stored = std::fs::read(&path).unwrap();
    stored.push(0);
    std::fs::write(&path, stored).unwrap();

    let report = f.restart_and_recover().await;
    assert_eq!(report.records_discarded, 1);
    assert_eq!(report.records_attached, 0);
    assert_eq!(code(f.read(ContentId::of(&bytes)).await), "not_found");
    assert_eq!(
        f.files(),
        Files {
            objects: vec![],
            staging: vec![]
        }
    );
}

/// A backend that cannot delete the generations in `stuck`, as when a
/// disk refuses to unlink a file, and that answers no question about sizes
/// while it is `silent`.
struct StuckBackend {
    inner: FsBackend,
    stuck: Arc<Mutex<HashSet<GenerationId>>>,
    silent: Arc<AtomicBool>,
}

impl StorageBackend for StuckBackend {
    type Writer = <FsBackend as StorageBackend>::Writer;
    type Fence = <FsBackend as StorageBackend>::Fence;
    type Claim = <FsBackend as StorageBackend>::Claim;

    fn claim(&self) -> Result<(Self::Claim, ws_storage::ClaimReleased), StorageError> {
        self.inner.claim()
    }

    fn try_fence(&self, generation: GenerationId) -> Result<Option<Self::Fence>, StorageError> {
        self.inner.try_fence(generation)
    }

    async fn fence(&self, generation: GenerationId) -> Result<Self::Fence, StorageError> {
        self.inner.fence(generation).await
    }

    async fn create(
        &self,
        generation: GenerationId,
        fence: Self::Fence,
    ) -> Result<Self::Writer, StorageError> {
        self.inner.create(generation, fence).await
    }

    async fn read_range(
        &self,
        generation: GenerationId,
        offset: u64,
        len: usize,
    ) -> Result<Vec<u8>, StorageError> {
        self.inner.read_range(generation, offset, len).await
    }

    async fn size(&self, generation: GenerationId) -> Result<u64, StorageError> {
        if self.silent.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        self.inner.size(generation).await
    }

    async fn delete(
        &self,
        generation: GenerationId,
        fence: Self::Fence,
    ) -> Result<(), StorageError> {
        if self.stuck.lock().unwrap().contains(&generation) {
            return Err(StorageError::Io {
                what: "delete generation",
                source: std::io::ErrorKind::PermissionDenied.into(),
            });
        }
        self.inner.delete(generation, fence).await
    }

    async fn list(&self) -> Result<Vec<GenerationId>, StorageError> {
        self.inner.list().await
    }
}

type StuckProvider = Provider<StuckBackend, PgStateStore, HubKeys, ws_storage::ManualClock>;

/// Another process of the fixture's provider, without hooks, whose
/// backend cannot delete the generations in `stuck`. Recovery has not run
/// on it.
async fn stuck_provider(
    f: &mut Hooked,
    stuck: &Arc<Mutex<HashSet<GenerationId>>>,
) -> StuckProvider {
    let options = ProviderOptions::default();
    provider_on(f, stuck, &Arc::default(), options).await
}

async fn provider_on(
    f: &mut Hooked,
    stuck: &Arc<Mutex<HashSet<GenerationId>>>,
    silent: &Arc<AtomicBool>,
    options: ProviderOptions,
) -> StuckProvider {
    f.close_provider().await;
    Provider::with_options(
        f.provider_id,
        StuckBackend {
            inner: f.backend.clone(),
            stuck: Arc::clone(stuck),
            silent: Arc::clone(silent),
        },
        PgStateStore::new(f.pool.clone()),
        HubKeys::new(f.hub.verifying_key().clone()),
        f.clock.clone(),
        options,
    )
    .unwrap()
}

/// A backend that does not answer holds the database locks of a lease for a
/// fixed time. The provider then says that it cannot tell, and does not take
/// the object for lost.
#[sqlx::test(migrations = false)]
async fn a_backend_that_does_not_answer_loses_no_object(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    let id = f.put(&object(23, 100)).await;
    let before = f.retain_until(id).await;
    let silent = Arc::new(AtomicBool::new(false));
    let options = ProviderOptions {
        check_timeout: Duration::from_secs(1),
        ..ProviderOptions::default()
    };
    let p = provider_on(&mut f, &Arc::default(), &silent, options).await;
    p.recover().await.unwrap();

    silent.store(true, Ordering::SeqCst);
    let lease = f.lease(&[id], t(T0 + 86_400));
    let asked = async { tokio::join!(p.accept_lease(&lease), read(&p, id, None)) };
    let (leased, opened) = tokio::time::timeout(WAIT_LIMIT, asked).await.unwrap();
    for error in [leased.unwrap_err(), opened.unwrap_err()] {
        let unavailable = matches!(error, ProviderError::Storage(StorageError::Unavailable(_)));
        assert!(unavailable, "{error:?}");
    }
    assert_eq!(f.retain_until(id).await, before);

    silent.store(false, Ordering::SeqCst);
    let leased = p.accept_lease(&lease).await.unwrap();
    assert_eq!(states(&leased), vec![ObjectState::Present]);
}

async fn generation_of(f: &Hooked, grant: &[u8]) -> GenerationId {
    let bytes: Vec<u8> =
        sqlx::query_scalar("SELECT generation FROM storage.grant_records WHERE grant_id = $1")
            .bind(grant_id_of(grant).as_bytes().to_vec())
            .fetch_one(&f.pool)
            .await
            .unwrap();
    GenerationId::from_slice(&bytes).unwrap()
}

async fn pending(f: &Hooked) -> i64 {
    f.sql_count("SELECT count(*) FROM storage.grant_records WHERE pending")
        .await
}

#[sqlx::test(migrations = false)]
async fn a_pending_generation_that_cannot_be_deleted_stops_no_record_removal(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    // A completed record whose upload stopped after step 1. Its grant
    // expires first, so record removal reaches it first.
    let stuck_bytes = object(19, 3000);
    let mut spec = GrantSpec::new(&f, &stuck_bytes);
    spec.fields.expires_at = t(T0 + 100);
    let stuck_grant = f.grant_with(spec);
    crash_upload(&f, HookPoint::Completed, &stuck_grant, &stuck_bytes).await;
    // A reserved record with a staged file, of an upload that stopped
    // before its bytes were durable. Record removal can remove it on its
    // own.
    let lost_bytes = object(20, 3000);
    let lost_grant = f.grant(&lost_bytes);
    crash_upload(&f, HookPoint::BytesVerified, &lost_grant, &lost_bytes).await;

    let stuck = Arc::new(Mutex::new(HashSet::from([
        generation_of(&f, &stuck_grant).await
    ])));
    let p = stuck_provider(&mut f, &stuck).await;
    f.clock.set(t(T0 + GRANT_LIFETIME + 300));
    // The failed delete of the pending record's generation is logged,
    // and record removal goes on to the next record.
    let report = p.sweep().await.unwrap();
    assert_eq!(report.records_removed, 2);
    assert_eq!(pending(&f).await, 0);
    assert_eq!(f.record_state(&stuck_grant).await, None);
    assert_eq!(f.record_state(&lost_grant).await, None);
    assert!(f.files().staging.is_empty());
    assert_eq!(f.files().objects.len(), 1);
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        1
    );

    // The next sweep's cleanup fails on it again, after the whole pass.
    assert!(p.sweep().await.is_err());
    // Once the disk deletes again, the next sweep deletes the bytes.
    stuck.lock().unwrap().clear();
    p.sweep().await.unwrap();
    assert!(f.files().objects.is_empty());
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        0
    );
}

#[sqlx::test(migrations = false)]
async fn a_pending_generation_that_cannot_be_deleted_stops_no_recovery(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    // Two completed records whose uploads stopped after step 1. Recovery
    // handles them in grant id order: the first one's bytes are damaged
    // and cannot be deleted, the second one's are good.
    let bad_bytes = object(21, 3000);
    let mut spec = GrantSpec::new(&f, &bad_bytes);
    spec.fields.id = GrantId::from_bytes([0; 16]);
    let bad_grant = f.grant_with(spec);
    crash_upload(&f, HookPoint::Completed, &bad_grant, &bad_bytes).await;
    let good_bytes = object(22, 3000);
    let mut spec = GrantSpec::new(&f, &good_bytes);
    spec.fields.id = GrantId::from_bytes([0xff; 16]);
    let good_grant = f.grant_with(spec);
    crash_upload(&f, HookPoint::Completed, &good_grant, &good_bytes).await;

    let bad = generation_of(&f, &bad_grant).await;
    let path = f.dir.path().join("objects").join(bad.to_text());
    let mut stored = std::fs::read(&path).unwrap();
    stored[100] ^= 1;
    std::fs::write(&path, stored).unwrap();

    let stuck = Arc::new(Mutex::new(HashSet::from([bad])));
    let p = stuck_provider(&mut f, &stuck).await;
    // Recovery fails for the stuck generation, after the whole pass.
    assert!(p.recover().await.is_err());
    // The good record was handled all the same.
    assert_eq!(pending(&f).await, 0);
    let good = ContentId::of(&good_bytes);
    assert_eq!(f.retain_until(good).await, Some(T0 + 21_600));

    stuck.lock().unwrap().clear();
    p.recover().await.unwrap();
    let mut download = p.open(good, None).await.unwrap();
    assert_eq!(download.next_chunk().await.unwrap().unwrap(), good_bytes);
    assert_eq!(f.files().objects.len(), 1);
    assert_eq!(
        code(p.open(ContentId::of(&bad_bytes), None).await),
        "not_found"
    );
}

#[sqlx::test(migrations = false)]
async fn a_stale_handler_of_a_pending_record_attaches_nothing(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    let bytes = object(90, 3000);
    let id = ContentId::of(&bytes);
    // A first upload attached the object at T0. Its upload hold ends at
    // T0 + 21600.
    f.put(&bytes).await;
    // A later upload of the same bytes stops after step 1. Its deadline,
    // T0 + 22200, comes after the end of the attached object.
    f.clock.set(t(T0 + 21_000));
    let grant = f.grant(&bytes);
    crash_upload(&f, HookPoint::Completed, &grant, &bytes).await;
    let generation = generation_of(&f, &grant).await;
    assert_eq!(pending(&f).await, 1);

    // Restart recovery verifies the staged bytes of the pending record
    // and is held there.
    let verified = Pause::install(&f.hooks, HookPoint::PendingVerified, 1);
    let first = f.restart().await;
    let stale = tokio::spawn(async move { first.recover().await });
    verified.reached(1).await;
    // Another sequence decides the record first: it discards the staged
    // generation, deletes its bytes and forgets it. A discard starts no
    // upload hold.
    let store = PgStateStore::new(f.pool.clone());
    let staged = store.pending_records().await.unwrap()[0];
    assert_eq!(staged.generation, generation);
    assert_eq!(
        store.discard_generation(&staged).await.unwrap(),
        ServableOutcome::Discarded
    );
    let fence = f.backend.fence(generation).await.unwrap();
    f.backend.delete(generation, fence).await.unwrap();
    store.forget_generation(generation).await.unwrap();
    assert_eq!(pending(&f).await, 0);
    assert_eq!(f.files().objects.len(), 1);
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        0
    );

    // The attached object ends. The pending record's deadline has not
    // passed. Recovery goes on.
    f.clock.set(t(T0 + 21_600 + 300));
    verified.release(1);
    let report = join(stale).await.unwrap();
    assert_eq!(report.records_attached, 0);
    assert_eq!(report.records_discarded, 1);
    // It attached nothing: the generation whose bytes are gone is not
    // served, and the object that ended is gone with its bytes.
    let attached: i64 =
        sqlx::query_scalar("SELECT count(*) FROM storage.objects WHERE generation = $1")
            .bind(generation.as_bytes().to_vec())
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert_eq!(attached, 0);
    assert_eq!(code(f.read(id).await), "not_found");
    assert_eq!(
        f.files(),
        Files {
            objects: vec![],
            staging: vec![]
        }
    );
}

#[sqlx::test(migrations = false)]
async fn step_two_for_a_removed_record_attaches_nothing(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(91, 3000);
    let id = ContentId::of(&bytes);
    let grant = f.grant(&bytes);
    let mut upload = f.provider.start_upload(&grant, None).await.unwrap();
    upload.write(&bytes).await.unwrap();
    let generation = generation_of(&f, &grant).await;
    // The release removes the record and deletes the staged bytes.
    upload.abort().await;
    assert_eq!(f.record_state(&grant).await, None);

    // A step 2 for that record, well before its deadline, finds no
    // pending record and changes nothing.
    let staged = StagedObject {
        grant_id: grant_id_of(&grant),
        generation,
        content_id: id,
        size: bytes.len() as u64,
        media_type: MediaType::Jpeg,
        grant_expires_at: t(T0 + GRANT_LIFETIME),
        account: None,
    };
    let store = PgStateStore::new(f.pool.clone());
    assert_eq!(
        store
            .make_servable(
                &staged,
                &ws_storage::AccountLimits::default(),
                &*f.provider.missing_check(),
                &f.clock
            )
            .await
            .unwrap(),
        ServableOutcome::Discarded
    );
    assert_eq!(
        store.discard_generation(&staged).await.unwrap(),
        ServableOutcome::Discarded
    );
    assert_eq!(f.retain_until(id).await, None);
    assert_eq!(code(f.read(id).await), "not_found");
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        0
    );
}

#[sqlx::test(migrations = false)]
async fn a_recovery_whose_caller_is_gone_runs_alone_and_once(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    // A reservation is left from before the restart.
    let old = object(93, 3000);
    crash_upload(&f, HookPoint::Reserved, &f.grant(&old), &old).await;

    let p = f.restart().await;
    let started = Pause::install(&f.hooks, HookPoint::RecoveryStarted, 1);
    let waits = Arc::new(tokio::sync::Notify::new());
    let w = Arc::clone(&waits);
    f.hooks.set(HookPoint::RecoveryWaits, move || {
        let w = Arc::clone(&w);
        async move {
            w.notify_one();
            crate::hooks::HookAction::Continue
        }
    });
    // Pass A starts and is held. Its caller goes away.
    let p1 = p.clone();
    let first = tokio::spawn(async move { p1.recover().await });
    started.reached(1).await;
    first.abort();
    assert!(join_err(first).await.is_cancelled());

    // A second call waits for pass A instead of running next to it.
    let p2 = p.clone();
    let mut second = tokio::spawn(async move { p2.recover().await });
    tokio::select! {
        biased;
        () = waits.notified() => {}
        report = &mut second => panic!("a second pass ran while the first was held: {report:?}"),
    }
    started.release(1);
    let report = join(second).await.unwrap();
    // The report of pass A.
    assert_eq!(report.reservations_dropped, 1);

    // The provider takes uploads now. A later call returns the same
    // report and leaves the new reservation alone.
    let bytes = object(94, 3000);
    let grant = f.grant(&bytes);
    let mut upload = p.start_upload(&grant, None).await.unwrap();
    assert_eq!(p.recover().await.unwrap(), report);
    assert_eq!(f.record_state(&grant).await.as_deref(), Some("reserved"));
    upload.write(&bytes).await.unwrap();
    assert!(upload.finish().await.unwrap().attached);
    assert_eq!(read(&p, ContentId::of(&bytes), None).await.unwrap(), bytes);
}

/// Awaits a task that is expected to fail, with the wait limit.
async fn join_err<T: std::fmt::Debug>(
    handle: tokio::task::JoinHandle<T>,
) -> tokio::task::JoinError {
    tokio::time::timeout(WAIT_LIMIT, handle)
        .await
        .expect("task did not finish")
        .expect_err("task succeeded")
}

/// The generation attached to `id`.
async fn attached(f: &Hooked, id: ContentId) -> GenerationId {
    let bytes: Vec<u8> =
        sqlx::query_scalar("SELECT generation FROM storage.objects WHERE content_id = $1")
            .bind(id.to_bytes().to_vec())
            .fetch_one(&f.pool)
            .await
            .unwrap();
    GenerationId::from_slice(&bytes).unwrap()
}

#[sqlx::test(migrations = false)]
async fn a_detached_generation_that_cannot_be_deleted_fails_recovery_after_the_pass(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    // An object whose upload hold ends at T0 + 21600. It is no longer
    // live from T0 + 21900.
    let ended = f.put(&object(95, 3000)).await;
    let ended_generation = attached(&f, ended).await;
    // Another upload stops after step 1. Its deadline, T0 + 22200, has
    // not passed when recovery runs.
    f.clock.set(t(T0 + 21_000));
    let good_bytes = object(96, 3000);
    let good = ContentId::of(&good_bytes);
    let good_grant = f.grant(&good_bytes);
    crash_upload(&f, HookPoint::Completed, &good_grant, &good_bytes).await;

    // The deletion decision of recovery is the first to list the ended
    // object's generation, and its bytes cannot be deleted.
    f.clock.set(t(T0 + 21_900));
    let stuck = Arc::new(Mutex::new(HashSet::from([ended_generation])));
    let p = stuck_provider(&mut f, &stuck).await;
    assert!(matches!(p.recover().await, Err(ProviderError::Storage(_))));
    // The whole pass ran: the other object is attached with its upload
    // hold, and the ended one is detached and listed.
    assert_eq!(pending(&f).await, 0);
    assert_eq!(f.retain_until(good).await, Some(T0 + 21_900 + 21_600));
    assert_eq!(f.retain_until(ended).await, None);
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        1
    );
    // The provider stays closed.
    assert!(matches!(
        p.open(good, None).await,
        Err(ProviderError::NotRecovered)
    ));

    // Once the disk deletes again, the next call runs a pass and succeeds.
    stuck.lock().unwrap().clear();
    let report = p.recover().await.unwrap();
    assert_eq!(report.generations_deleted, 1);
    assert_eq!(read(&p, good, None).await.unwrap(), good_bytes);
    assert_eq!(f.files().objects.len(), 1);
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        0
    );
}

#[sqlx::test(migrations = false)]
async fn a_failure_of_the_first_cleanup_stops_no_later_step(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    // An object that is no longer live from T0 + 21900.
    let ended = f.put(&object(97, 3000)).await;
    // A generation on the list whose bytes cannot be deleted.
    let listed = GenerationId::random().unwrap();
    sqlx::query("INSERT INTO storage.generations_to_delete (generation) VALUES ($1)")
        .bind(listed.as_bytes().to_vec())
        .execute(&f.pool)
        .await
        .unwrap();
    // A file that nothing names.
    let unnamed = GenerationId::random().unwrap();
    std::fs::write(
        f.dir.path().join("objects").join(unnamed.to_text()),
        b"left over",
    )
    .unwrap();

    f.clock.set(t(T0 + 21_900));
    let stuck = Arc::new(Mutex::new(HashSet::from([listed])));
    let p = stuck_provider(&mut f, &stuck).await;
    // The cleanup fails, and the steps after it run all the same: the file
    // nothing names is gone, and so is the object that ended, with its
    // bytes.
    assert!(matches!(p.recover().await, Err(ProviderError::Storage(_))));
    assert_eq!(f.retain_until(ended).await, None);
    assert!(f.files().objects.is_empty());
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        1
    );
    assert!(matches!(
        p.open(ended, None).await,
        Err(ProviderError::NotRecovered)
    ));

    stuck.lock().unwrap().clear();
    p.recover().await.unwrap();
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        0
    );
}
