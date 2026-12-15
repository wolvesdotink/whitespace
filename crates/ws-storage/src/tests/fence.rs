//! The backend fence of a generation, which keeps a staging step whose
//! database session ended from creating a file after a removal listed,
//! deleted and forgot its generation. The tests end the session of the
//! staging transaction with `pg_terminate_backend` at chosen points. And
//! the waits for a fence: which locks a step holds while it waits.

use std::sync::Arc;
use std::time::Duration;

use sqlx::PgPool;
use tokio::sync::{Notify, Semaphore};
use ws_storage::{
    FsBackend, GenerationId, HubKeys, ManualClock, PgStateStore, Provider, ProviderError,
    StateStore, StorageBackend, StorageError,
};

use super::common::*;
use super::{Hooked, Pause, crash_at, is_crash};
use crate::hooks::HookPoint;

/// No files and nothing listed for deletion.
async fn nothing_left(f: &Fixture) {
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

/// Ends the database session that holds a grant id lock, the session of
/// the staging transaction, and waits until the server has ended it. The
/// server then releases every lock of the session.
async fn end_staging_session(pool: &PgPool) {
    let pids: Vec<i32> = sqlx::query_scalar(
        "SELECT DISTINCT pid FROM pg_locks WHERE locktype = 'advisory' AND granted \
         AND database = (SELECT oid FROM pg_database WHERE datname = current_database())",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(pids.len(), 1, "one session holds a grant id lock");
    let ended: bool = sqlx::query_scalar("SELECT pg_terminate_backend($1, 30000)")
        .bind(pids[0])
        .fetch_one(pool)
        .await
        .unwrap();
    assert!(ended, "the session did not end");
}

#[sqlx::test(migrations = false)]
async fn staging_whose_session_ended_before_the_fence_creates_nothing(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(80, 300);
    let grant = f.grant(&bytes);
    // The staging step holds the grant id lock and found its record. It
    // has not waited for the fence yet.
    let locked = Pause::install(&f.hooks, HookPoint::StagingLocked, 1);
    let p = f.provider.clone();
    let g = grant.clone();
    let start = tokio::spawn(async move { p.start_upload(&g, None).await.map(drop) });
    locked.reached(1).await;

    // Its session ends, and the server releases its locks. The sweep then
    // removes the record, lists the generation, deletes the absent file
    // and forgets the generation.
    end_staging_session(&f.pool).await;
    f.clock.set(t(T0 + GRANT_LIFETIME + 300));
    let report = f.provider.sweep().await.unwrap();
    assert_eq!(report.records_removed, 1);
    nothing_left(&f).await;

    // The staging step goes on. Its read after the fence fails on the
    // ended session, so it creates nothing.
    locked.release(1);
    assert!(matches!(
        join(start).await,
        Err(ProviderError::Storage(StorageError::Database(_)))
    ));
    assert_eq!(f.record_state(&grant).await, None);
    nothing_left(&f).await;
}

/// A backend that holds every creation, with the fence taken, until the
/// test lets it go on, and says when a wait for a fence finds the fence
/// taken.
struct GateBackend {
    inner: FsBackend,
    create_reached: Arc<Semaphore>,
    create_release: Arc<Semaphore>,
    fence_waits: Arc<Notify>,
}

impl StorageBackend for GateBackend {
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
        // A timeout of zero polls the wait once: a free fence is taken at
        // once.
        if let Ok(fence) = tokio::time::timeout(Duration::ZERO, self.inner.fence(generation)).await
        {
            return fence;
        }
        self.fence_waits.notify_one();
        self.inner.fence(generation).await
    }

    async fn create(
        &self,
        generation: GenerationId,
        fence: Self::Fence,
    ) -> Result<Self::Writer, StorageError> {
        self.create_reached.add_permits(1);
        self.create_release.acquire().await.unwrap().forget();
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
        self.inner.size(generation).await
    }

    async fn delete(
        &self,
        generation: GenerationId,
        fence: Self::Fence,
    ) -> Result<(), StorageError> {
        self.inner.delete(generation, fence).await
    }

    async fn list(&self) -> Result<Vec<GenerationId>, StorageError> {
        self.inner.list().await
    }
}

#[sqlx::test(migrations = false)]
async fn a_removal_after_the_session_ended_waits_for_the_creation_and_deletes_it(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    f.close_provider().await;
    let create_reached = Arc::new(Semaphore::new(0));
    let create_release = Arc::new(Semaphore::new(0));
    let fence_waits = Arc::new(Notify::new());
    let p = Provider::with_hooks(
        f.provider_id,
        GateBackend {
            inner: f.backend.clone(),
            create_reached: Arc::clone(&create_reached),
            create_release: Arc::clone(&create_release),
            fence_waits: Arc::clone(&fence_waits),
        },
        PgStateStore::new(f.pool.clone()).with_hooks(f.hooks.clone()),
        HubKeys::new(f.hub.verifying_key().clone()),
        f.clock.clone(),
        f.hooks.clone(),
    )
    .unwrap();
    p.recover().await.unwrap();

    let bytes = object(81, 300);
    let grant = f.grant(&bytes);
    let p2 = p.clone();
    let g = grant.clone();
    let start = tokio::spawn(async move { p2.start_upload(&g, None).await.map(drop) });
    // The staging step holds the fence and confirmed its locks. The job
    // that creates the file has not run.
    tokio::time::timeout(WAIT_LIMIT, create_reached.acquire())
        .await
        .expect("the staging step did not reach the creation")
        .unwrap()
        .forget();

    // Its session ends now. The sweep's removal of the record finds the
    // fence held and changes nothing, and the sweep waits for the fence
    // outside the step before it tries again. So the listing of the
    // generation cannot come before the creation.
    end_staging_session(&f.pool).await;
    f.clock.set(t(T0 + GRANT_LIFETIME + 300));
    let p2 = p.clone();
    let mut sweep = tokio::spawn(async move { p2.sweep().await });
    tokio::select! {
        biased;
        () = fence_waits.notified() => {}
        report = &mut sweep => panic!("the sweep did not wait for the fence: {report:?}"),
    }
    assert_eq!(f.record_state(&grant).await.as_deref(), Some("reserved"));
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        0
    );

    // The creation runs. The staging step then fails to commit on the
    // ended session, and its release of the reservation is held. The
    // removal, tried again, commits, and its deletion removes the file
    // that was created before the listing.
    let releasing = Pause::install(&f.hooks, HookPoint::Releasing, 1);
    create_release.add_permits(1);
    let report = join(sweep).await.unwrap();
    assert_eq!(report.records_removed, 1);
    assert_eq!(report.generations_deleted, 1);
    assert_eq!(f.record_state(&grant).await, None);
    nothing_left(&f).await;
    // The release finds the record gone and changes nothing.
    releasing.reached(1).await;
    releasing.release(1);
    assert!(matches!(
        join(start).await,
        Err(ProviderError::Storage(StorageError::Database(_)))
    ));
    nothing_left(&f).await;
}

/// A provider with the fixture's hooks on a [`GateBackend`] whose
/// creations pass at once, recovered, and the notice of its fence waits
/// that find the fence taken. Closes the fixture's provider first.
async fn gated(
    f: &mut Hooked,
) -> (
    Provider<GateBackend, PgStateStore, HubKeys, ManualClock>,
    Arc<Notify>,
) {
    f.close_provider().await;
    let fence_waits = Arc::new(Notify::new());
    let p = Provider::with_hooks(
        f.provider_id,
        GateBackend {
            inner: f.backend.clone(),
            create_reached: Arc::new(Semaphore::new(0)),
            create_release: Arc::new(Semaphore::new(Semaphore::MAX_PERMITS)),
            fence_waits: Arc::clone(&fence_waits),
        },
        PgStateStore::new(f.pool.clone()).with_hooks(f.hooks.clone()),
        HubKeys::new(f.hub.verifying_key().clone()),
        f.clock.clone(),
        f.hooks.clone(),
    )
    .unwrap();
    p.recover().await.unwrap();
    (p, fence_waits)
}

/// Another generation whose fence shares its lock with the fence of
/// `generation`.
async fn stripe_mate(backend: &FsBackend, generation: GenerationId) -> GenerationId {
    let held = backend.fence(generation).await.unwrap();
    loop {
        let other = GenerationId::random().unwrap();
        if other != generation && backend.try_fence(other).unwrap().is_none() {
            drop(held);
            return other;
        }
    }
}

/// The staged generation the record of `grant` names.
async fn generation_of(f: &Fixture, grant: &[u8]) -> GenerationId {
    let bytes: Vec<u8> =
        sqlx::query_scalar("SELECT generation FROM storage.grant_records WHERE grant_id = $1")
            .bind(grant_id_of(grant).as_bytes().to_vec())
            .fetch_one(&f.pool)
            .await
            .unwrap();
    GenerationId::from_slice(&bytes).unwrap()
}

/// Waits until a fence wait finds the fence taken, and fails if `task`
/// ends first.
async fn fence_waited<T: std::fmt::Debug>(
    fence_waits: &Notify,
    task: &mut tokio::task::JoinHandle<T>,
) {
    tokio::time::timeout(WAIT_LIMIT, async {
        tokio::select! {
            biased;
            () = fence_waits.notified() => {}
            result = task => panic!("the task ended without a fence wait: {result:?}"),
        }
    })
    .await
    .expect("no fence wait");
}

/// Reads the provider clock with a step that takes the clock row.
async fn clock_row_is_free(f: &Fixture) {
    tokio::time::timeout(
        WAIT_LIMIT,
        PgStateStore::new(f.pool.clone()).clock(&f.clock),
    )
    .await
    .expect("the clock row stayed held")
    .unwrap();
}

#[sqlx::test(migrations = false)]
async fn a_record_removal_never_waits_for_a_fence_inside_its_step(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    let (p, fence_waits) = gated(&mut f).await;
    // A reserved record with a staged file, of an upload that stopped
    // before its bytes were durable.
    let busy_bytes = object(82, 3000);
    let busy_grant = f.grant(&busy_bytes);
    crash_at(&f.hooks, HookPoint::BytesVerified);
    assert!(is_crash(&upload(&p, &busy_grant, &busy_bytes).await));
    f.hooks.clear(HookPoint::BytesVerified);
    // A completed record, whose removal takes no fence.
    let done_bytes = object(83, 300);
    let done_grant = f.grant(&done_bytes);
    upload(&p, &done_grant, &done_bytes).await.unwrap();
    // The unlink of another generation of the same stripe holds the fence
    // of the reserved record's generation.
    let generation = generation_of(&f, &busy_grant).await;
    let mate = stripe_mate(&f.backend, generation).await;
    let held = f.backend.fence(mate).await.unwrap();

    let retries = Pause::install(&f.hooks, HookPoint::RemovalRetries, 1);
    f.clock.set(t(T0 + GRANT_LIFETIME + 300));
    let p2 = p.clone();
    let mut sweep = tokio::spawn(async move { p2.sweep().await });
    // The removal of the reserved record found the fence held, changed
    // nothing and returned. The sweep removed the other record and now
    // waits for the fence, outside any step: the clock row is free.
    fence_waited(&fence_waits, &mut sweep).await;
    assert_eq!(f.record_state(&done_grant).await, None);
    assert_eq!(
        f.record_state(&busy_grant).await.as_deref(),
        Some("reserved")
    );
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        0
    );
    clock_row_is_free(&f).await;

    // The fence comes free and the sweep takes and releases it. Before it
    // tries again, another unlink holds the fence.
    drop(held);
    retries.reached(1).await;
    let held = f.backend.fence(mate).await.unwrap();
    retries.release(1);
    // The record is busy again. The sweep leaves it for the next one.
    let report = join(sweep).await.unwrap();
    assert_eq!(report.records_removed, 1);
    assert_eq!(
        f.record_state(&busy_grant).await.as_deref(),
        Some("reserved")
    );

    // The next sweep removes it and deletes its staged file.
    drop(held);
    let report = p.sweep().await.unwrap();
    assert_eq!(report.records_removed, 1);
    assert_eq!(report.generations_deleted, 1);
    assert_eq!(f.record_state(&busy_grant).await, None);
    assert!(f.files().staging.is_empty());
    assert_eq!(f.files().objects.len(), 1);
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        0
    );
}

#[sqlx::test(migrations = false)]
async fn a_release_waits_for_the_fence_before_it_lists_without_the_clock_row(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    let (p, fence_waits) = gated(&mut f).await;
    let bytes = object(84, 3000);
    let grant = f.grant(&bytes);
    let mut upload = p.start_upload(&grant, None).await.unwrap();
    upload.write(&bytes[..1000]).await.unwrap();
    // The unlink of another generation of the same stripe holds the fence
    // of the upload's generation.
    let generation = generation_of(&f, &grant).await;
    let mate = stripe_mate(&f.backend, generation).await;
    let held = f.backend.fence(mate).await.unwrap();

    // The upload fails. Its release waits for the fence before it commits
    // the listing: nothing of it is visible yet. It holds the grant id
    // lock and the record's row, but not the clock row.
    let mut abort = tokio::spawn(async move { upload.abort().await });
    fence_waited(&fence_waits, &mut abort).await;
    assert_eq!(f.record_state(&grant).await.as_deref(), Some("reserved"));
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        0
    );
    clock_row_is_free(&f).await;

    // The fence comes free. The release commits and deletes the file.
    drop(held);
    join(abort).await;
    assert_eq!(f.record_state(&grant).await, None);
    nothing_left(&f).await;
}
