//! Dropped futures of an upload: a write dropped halfway, `start_upload`,
//! `abort` and `finish` dropped at each await point, and an upload dropped
//! on a thread without a runtime. The tests stop a future at a pause
//! point, abort the task that awaits it, and then let the work go on. They
//! wait for the cleanup by watching the state it leaves, never by
//! sleeping.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use sqlx::PgPool;
use tokio::sync::Notify;
use ws_protocol::{ContentId, GrantId};
use ws_storage::{
    FsBackend, GenerationId, HubKeys, PgStateStore, Provider, ProviderError, Refusal, Reservation,
    ReserveOutcome, StagedWriter, StateStore, StorageBackend, StorageError, UploadId,
};

use super::common::*;
use super::{Hooked, Pause};
use crate::hooks::{HookAction, HookPoint};

/// Waits until the reservation of `grant` is gone, nothing is listed for
/// deletion and the backend holds no file: what a release leaves.
async fn released(f: &Fixture, grant: &[u8]) {
    let check = async {
        loop {
            if f.record_state(grant).await.is_none()
                && f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
                    .await
                    == 0
                && f.files()
                    == (Files {
                        objects: vec![],
                        staging: vec![],
                    })
            {
                return;
            }
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(WAIT_LIMIT, check)
        .await
        .expect("the reservation was not released");
}

/// Aborts a task held at a pause point and checks that it was cancelled.
async fn cancel<T: std::fmt::Debug>(task: tokio::task::JoinHandle<T>) {
    task.abort();
    let result = tokio::time::timeout(WAIT_LIMIT, task)
        .await
        .expect("the task did not stop");
    assert!(result.unwrap_err().is_cancelled());
}

/// Drops `start_upload` while it is held at `point`, lets its task go on,
/// and checks that the task released the reservation it made: the grant
/// can be used again and no file stays.
async fn start_dropped_at(point: HookPoint, pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(60, 3000);
    let grant = f.grant(&bytes);
    let pause = Pause::install(&f.hooks, point, 1);
    let ended = Pause::install(&f.hooks, HookPoint::SetupEnded, 1);
    let p = f.provider.clone();
    let g = grant.clone();
    let task = tokio::spawn(async move { p.start_upload(&g, None).await.map(drop) });
    pause.reached(1).await;

    cancel(task).await;
    pause.release(1);
    // Before the hold ended, the reservation may not be visible yet, so
    // wait for the task to end before looking at what it left.
    ended.reached(1).await;
    ended.release(1);
    released(&f, &grant).await;
    f.upload(&grant, &bytes).await.unwrap();
    assert_eq!(f.read(ContentId::of(&bytes)).await.unwrap(), bytes);
}

#[sqlx::test(migrations = false)]
async fn a_start_dropped_while_its_reservation_commits_releases_the_grant(pool: PgPool) {
    // The caller is gone while step 4 holds the grant id lock and its
    // result is still outstanding.
    start_dropped_at(HookPoint::ReserveLocked, pool).await;
}

#[sqlx::test(migrations = false)]
async fn a_start_dropped_between_reservation_and_creation_releases_the_grant(pool: PgPool) {
    start_dropped_at(HookPoint::Reserved, pool).await;
}

#[sqlx::test(migrations = false)]
async fn a_start_dropped_while_its_file_is_created_releases_the_grant(pool: PgPool) {
    start_dropped_at(HookPoint::StagingLocked, pool).await;
}

#[sqlx::test(migrations = false)]
async fn a_release_waits_for_a_reservation_that_has_not_committed(pool: PgPool) {
    // The grant id lock exists before the record does. A release of the
    // grant id that comes while step 4 has not committed waits for it and
    // then deletes the record. Without the lock, its statement would not
    // see the insert, delete nothing, and the record would stay.
    let f = Hooked::new(pool).await;
    let store = PgStateStore::new(f.pool.clone()).with_hooks(f.hooks.clone());
    let reservation = Reservation {
        grant_id: GrantId::from_bytes([9; 16]),
        upload_id: UploadId::random().unwrap(),
        generation: GenerationId::random().unwrap(),
        grant_expires_at: t(T0 + GRANT_LIFETIME),
        account: ws_protocol::AccountId::from_bytes([1; 16]),
        content_id: ws_protocol::ContentId::of(b"x"),
        size: 1,
        limits: crate::AccountLimits::default(),
    };
    let locked = Pause::install(&f.hooks, HookPoint::ReserveLocked, 1);
    let (s, clock) = (store.clone(), f.clock.clone());
    let reserve =
        tokio::spawn(async move { s.reserve(&reservation, &|_| true, &clock).await.unwrap() });
    locked.reached(1).await;
    let s = store.clone();
    let release = tokio::spawn(async move {
        s.release_reservation(reservation.grant_id, reservation.upload_id, &|_| {
            Box::pin(std::future::ready(
                Ok(Box::new(()) as ws_storage::HeldFence),
            ))
        })
        .await
        .unwrap()
    });
    lock_waiters(&f.pool, 1).await;
    locked.release(1);
    assert_eq!(join(reserve).await, ReserveOutcome::Reserved);
    assert!(join(release).await, "the release missed the reservation");
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.grant_records")
            .await,
        0
    );
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        1
    );
}

#[sqlx::test(migrations = false)]
async fn an_upload_dropped_outside_a_runtime_is_released_by_the_next_start(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(67, 3000);
    let grant = f.grant(&bytes);
    let mut upload = f.provider.start_upload(&grant, None).await.unwrap();
    upload.write(&bytes[..1000]).await.unwrap();
    // A thread with no runtime drops the upload. Nothing can run the
    // release there, so the reservation waits on the provider's queue.
    std::thread::spawn(move || drop(upload)).join().unwrap();
    assert_eq!(f.record_state(&grant).await.as_deref(), Some("reserved"));
    assert_eq!(f.files().staging.len(), 1);

    // The provider stays live. Its next upload drains the queue before it
    // reserves, so the same grant can be used again.
    f.upload(&grant, &bytes).await.unwrap();
    assert_eq!(f.read(ContentId::of(&bytes)).await.unwrap(), bytes);
    assert_eq!(f.files().objects.len(), 1);
    assert!(f.files().staging.is_empty());
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        0
    );
}

#[sqlx::test(migrations = false)]
async fn an_upload_dropped_outside_a_runtime_is_released_by_the_next_sweep(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(68, 3000);
    let grant = f.grant(&bytes);
    let upload = f.provider.start_upload(&grant, None).await.unwrap();
    std::thread::spawn(move || drop(upload)).join().unwrap();
    assert_eq!(f.record_state(&grant).await.as_deref(), Some("reserved"));
    f.provider.sweep().await.unwrap();
    released(&f, &grant).await;
}

#[sqlx::test(migrations = false)]
async fn an_abort_dropped_halfway_still_releases_the_grant(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(61, 3000);
    let grant = f.grant(&bytes);
    let mut upload = f.provider.start_upload(&grant, None).await.unwrap();
    upload.write(&bytes[..1000]).await.unwrap();

    // The abort is dropped while its release is held. The release goes on
    // once the hold ends.
    let releasing = Pause::install(&f.hooks, HookPoint::Releasing, 1);
    let task = tokio::spawn(upload.abort());
    releasing.reached(1).await;
    cancel(task).await;
    releasing.release(1);

    released(&f, &grant).await;
    f.upload(&grant, &bytes).await.unwrap();
}

/// Starts an upload of `bytes`, writes them all, drops `finish` while it
/// is held at `point`, and lets its task go on.
async fn drop_finish_at(f: &Hooked, point: HookPoint, grant: &[u8], bytes: &[u8]) {
    let mut upload = f.provider.start_upload(grant, None).await.unwrap();
    upload.write(bytes).await.unwrap();
    let pause = Pause::install(&f.hooks, point, 1);
    let task = tokio::spawn(upload.finish());
    pause.reached(1).await;
    cancel(task).await;
    pause.release(1);
}

/// A `finish` dropped at any point after the bytes verified still runs
/// its steps to the end: the object becomes servable, the record is
/// completed and settled, and no file is left over.
async fn finish_dropped_completes_anyway(point: HookPoint, pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(62, 3000);
    let id = ContentId::of(&bytes);
    let grant = f.grant(&bytes);
    drop_finish_at(&f, point, &grant, &bytes).await;

    let done = async {
        loop {
            if f.record_state(&grant).await.as_deref() == Some("completed")
                && f.sql_count("SELECT count(*) FROM storage.grant_records WHERE pending")
                    .await
                    == 0
            {
                return;
            }
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(WAIT_LIMIT, done)
        .await
        .expect("the dropped finish did not run to its end");
    assert_eq!(f.read(id).await.unwrap(), bytes);
    assert_eq!(f.retain_until(id).await, Some(T0 + 21_600));
    assert_eq!(f.files().objects.len(), 1);
    assert!(f.files().staging.is_empty());
    assert_eq!(
        refusal(f.provider.start_upload(&grant, None).await),
        Refusal::GrantInUse
    );
}

#[sqlx::test(migrations = false)]
async fn finish_dropped_after_the_bytes_verified(pool: PgPool) {
    finish_dropped_completes_anyway(HookPoint::BytesVerified, pool).await;
}

#[sqlx::test(migrations = false)]
async fn finish_dropped_after_the_bytes_are_durable(pool: PgPool) {
    finish_dropped_completes_anyway(HookPoint::StagedDurable, pool).await;
}

#[sqlx::test(migrations = false)]
async fn finish_dropped_inside_step_one(pool: PgPool) {
    finish_dropped_completes_anyway(HookPoint::CompleteLocked, pool).await;
}

#[sqlx::test(migrations = false)]
async fn finish_dropped_after_step_one_completed(pool: PgPool) {
    finish_dropped_completes_anyway(HookPoint::Completed, pool).await;
}

#[sqlx::test(migrations = false)]
async fn finish_dropped_inside_step_two(pool: PgPool) {
    finish_dropped_completes_anyway(HookPoint::ServableLocked, pool).await;
}

#[sqlx::test(migrations = false)]
async fn finish_dropped_after_step_two(pool: PgPool) {
    finish_dropped_completes_anyway(HookPoint::Servable, pool).await;
}

#[sqlx::test(migrations = false)]
async fn finish_dropped_before_reporting_success(pool: PgPool) {
    finish_dropped_completes_anyway(HookPoint::Settled, pool).await;
}

/// A backend whose writer, once armed, writes the first half of the next
/// piece, says so, and then never finishes the append.
struct TornBackend {
    inner: FsBackend,
    armed: Arc<AtomicBool>,
    prefix_written: Arc<Notify>,
}

struct TornWriter {
    inner: <FsBackend as StorageBackend>::Writer,
    armed: Arc<AtomicBool>,
    prefix_written: Arc<Notify>,
}

impl StorageBackend for TornBackend {
    type Writer = TornWriter;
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
    ) -> Result<TornWriter, StorageError> {
        Ok(TornWriter {
            inner: self.inner.create(generation, fence).await?,
            armed: Arc::clone(&self.armed),
            prefix_written: Arc::clone(&self.prefix_written),
        })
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

impl StagedWriter for TornWriter {
    async fn append(&mut self, bytes: &[u8]) -> Result<(), StorageError> {
        if self.armed.swap(false, Ordering::SeqCst) {
            self.inner.append(&bytes[..bytes.len() / 2]).await?;
            self.prefix_written.notify_one();
            std::future::pending::<()>().await;
        }
        self.inner.append(bytes).await
    }

    async fn make_durable(self) -> Result<(), StorageError> {
        self.inner.make_durable().await
    }
}

#[sqlx::test(migrations = false)]
async fn a_write_dropped_halfway_never_completes(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    f.close_provider().await;
    let armed = Arc::new(AtomicBool::new(false));
    let prefix_written = Arc::new(Notify::new());
    let p = Provider::new(
        f.provider_id,
        TornBackend {
            inner: f.backend.clone(),
            armed: Arc::clone(&armed),
            prefix_written: Arc::clone(&prefix_written),
        },
        PgStateStore::new(f.pool.clone()),
        HubKeys::new(f.hub.verifying_key().clone()),
        f.clock.clone(),
    )
    .unwrap();
    p.recover().await.unwrap();

    let bytes = object(64, 3000);
    let id = ContentId::of(&bytes);
    let grant = f.grant(&bytes);
    let mut upload = p.start_upload(&grant, None).await.unwrap();
    upload.write(&bytes[..1000]).await.unwrap();

    // The caller drops the write once the backend has staged half of the
    // piece. The verifier has counted the whole piece.
    armed.store(true, Ordering::SeqCst);
    tokio::select! {
        biased;
        () = prefix_written.notified() => {}
        result = upload.write(&bytes[1000..]) => panic!("the write finished: {result:?}"),
    }
    assert_eq!(upload.received(), 3000);

    let result = upload.finish().await;
    assert!(
        matches!(
            result,
            Err(ProviderError::Storage(StorageError::Interrupted))
        ),
        "{result:?}"
    );
    // Nothing became servable, the grant is free again, and no file stays.
    assert_eq!(code(read(&p, id, None).await), "not_found");
    assert_eq!(f.retain_until(id).await, None);
    released(&f, &grant).await;
    super::common::upload(&p, &grant, &bytes).await.unwrap();
    assert_eq!(read(&p, id, None).await.unwrap(), bytes);
}

#[sqlx::test(migrations = false)]
async fn a_write_after_a_dropped_write_discards_the_upload(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    f.close_provider().await;
    let armed = Arc::new(AtomicBool::new(false));
    let prefix_written = Arc::new(Notify::new());
    let p = Provider::new(
        f.provider_id,
        TornBackend {
            inner: f.backend.clone(),
            armed: Arc::clone(&armed),
            prefix_written: Arc::clone(&prefix_written),
        },
        PgStateStore::new(f.pool.clone()),
        HubKeys::new(f.hub.verifying_key().clone()),
        f.clock.clone(),
    )
    .unwrap();
    p.recover().await.unwrap();

    let bytes = object(65, 3000);
    let grant = f.grant(&bytes);
    let mut upload = p.start_upload(&grant, None).await.unwrap();
    armed.store(true, Ordering::SeqCst);
    tokio::select! {
        biased;
        () = prefix_written.notified() => {}
        result = upload.write(&bytes[..1000]) => panic!("the write finished: {result:?}"),
    }
    let result = upload.write(&bytes[1000..]).await;
    assert!(
        matches!(
            result,
            Err(ProviderError::Storage(StorageError::Interrupted))
        ),
        "{result:?}"
    );
    released(&f, &grant).await;
    assert_eq!(refusal(upload.finish().await), Refusal::ReservationLost);
}

/// A hook that panics, as a bug in the provider would.
fn panic_now() -> HookAction {
    panic!("a bug in the provider")
}

/// Makes the first arrival at `point` panic. Later arrivals pass.
fn panic_on_first(hooks: &crate::hooks::Hooks, point: HookPoint) {
    let first = Arc::new(AtomicBool::new(true));
    hooks.set(point, move || {
        let first = first.swap(false, Ordering::SeqCst);
        async move {
            if first {
                panic_now()
            } else {
                HookAction::Continue
            }
        }
    });
}

/// Waits until `n` reservations wait on the provider's cleanup queue.
async fn queued(p: &TestProvider, n: usize) {
    let check = async {
        while p.queued() != n {
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(WAIT_LIMIT, check)
        .await
        .expect("the reservation did not reach the cleanup queue");
}

#[sqlx::test(migrations = false)]
async fn a_completion_that_panics_before_step_one_queues_its_reservation(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(70, 3000);
    let id = ContentId::of(&bytes);
    let grant = f.grant(&bytes);
    let mut upload = f.provider.start_upload(&grant, None).await.unwrap();
    upload.write(&bytes).await.unwrap();

    // The completion runs in its task. Its caller goes away, and the task
    // then panics before step 1.
    let verified = Pause::install(&f.hooks, HookPoint::BytesVerified, 1);
    let task = tokio::spawn(upload.finish());
    verified.reached(1).await;
    cancel(task).await;
    panic_on_first(&f.hooks, HookPoint::StagedDurable);
    verified.release(1);

    // The task's guard put the reservation on the queue.
    queued(&f.provider, 1).await;
    assert_eq!(f.record_state(&grant).await.as_deref(), Some("reserved"));
    // The next start for the same grant releases it first, and succeeds.
    f.upload(&grant, &bytes).await.unwrap();
    assert_eq!(f.read(id).await.unwrap(), bytes);
    assert_eq!(f.provider.queued(), 0);
    assert_eq!(f.files().objects.len(), 1);
    assert!(f.files().staging.is_empty());
}

/// Two uploads dropped on a thread without a runtime, so both wait on the
/// cleanup queue.
async fn two_queued(f: &Hooked) -> [(Vec<u8>, Vec<u8>); 2] {
    // Both start before either is dropped: a start drains the queue.
    let mut out = Vec::new();
    let mut uploads = Vec::new();
    for seed in [71, 72] {
        let bytes = object(seed, 3000);
        let grant = f.grant(&bytes);
        uploads.push(f.provider.start_upload(&grant, None).await.unwrap());
        out.push((grant, bytes));
    }
    std::thread::spawn(move || drop(uploads)).join().unwrap();
    assert_eq!(f.provider.queued(), 2);
    out.try_into().unwrap()
}

/// Both queued reservations are still there, and the next uploads of
/// their grants release them and succeed.
async fn both_still_queued(f: &Hooked, queued: &[(Vec<u8>, Vec<u8>); 2]) {
    assert_eq!(f.provider.queued(), 2);
    for (grant, _) in queued {
        assert_eq!(f.record_state(grant).await.as_deref(), Some("reserved"));
    }
    for (grant, bytes) in queued {
        f.upload(grant, bytes).await.unwrap();
    }
    assert_eq!(f.provider.queued(), 0);
    assert_eq!(f.files().objects.len(), 2);
    assert!(f.files().staging.is_empty());
}

#[sqlx::test(migrations = false)]
async fn a_drain_dropped_midway_keeps_what_it_did_not_release(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let queued = two_queued(&f).await;
    // The drain is dropped while it holds the first entry, before its
    // release step.
    let releasing = Pause::install(&f.hooks, HookPoint::Releasing, 1);
    let p = f.provider.clone();
    let task = tokio::spawn(async move { p.drain().await });
    releasing.reached(1).await;
    cancel(task).await;
    f.hooks.clear(HookPoint::Releasing);
    both_still_queued(&f, &queued).await;
}

#[sqlx::test(migrations = false)]
async fn a_drain_that_panics_midway_keeps_what_it_did_not_release(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let queued = two_queued(&f).await;
    panic_on_first(&f.hooks, HookPoint::Releasing);
    let p = f.provider.clone();
    let result = tokio::time::timeout(WAIT_LIMIT, tokio::spawn(async move { p.drain().await }))
        .await
        .expect("the drain did not end");
    assert!(result.unwrap_err().is_panic());
    both_still_queued(&f, &queued).await;
}

#[sqlx::test(migrations = false)]
async fn a_completion_stopped_with_its_runtime_queues_its_reservation(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    f.close_provider().await;
    let bytes = object(73, 3000);
    let id = ContentId::of(&bytes);
    let grant = f.grant(&bytes);
    let verified = Pause::install(&f.hooks, HookPoint::BytesVerified, 1);

    // A first runtime runs the provider, with a pool of its own. A finish
    // is polled until its task is held before step 1, then dropped, and
    // the runtime shuts down with the task still held.
    let options = f.pool.connect_options();
    let (hooks, backend, clock) = (f.hooks.clone(), f.backend.clone(), f.clock.clone());
    let keys = HubKeys::new(f.hub.verifying_key().clone());
    let (id_of_provider, g, b) = (f.provider_id, grant.clone(), bytes.clone());
    let p = tokio::task::spawn_blocking(move || {
        let first = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let p = first.block_on(async {
            // The pool keeps no idle connection: one opened on this
            // runtime cannot serve the second one after this one ended.
            let pool = sqlx::postgres::PgPoolOptions::new()
                .after_release(|_, _| Box::pin(async { Ok(false) }))
                .connect_with((*options).clone())
                .await
                .unwrap();
            let p = Provider::with_hooks(
                id_of_provider,
                backend,
                PgStateStore::new(pool).with_hooks(hooks.clone()),
                keys,
                clock,
                hooks,
            )
            .unwrap();
            p.recover().await.unwrap();
            let mut upload = p.start_upload(&g, None).await.unwrap();
            upload.write(&b).await.unwrap();
            let finish = upload.finish();
            tokio::pin!(finish);
            tokio::select! {
                biased;
                result = &mut finish => panic!("the finish ended: {result:?}"),
                () = verified.reached(1) => {}
            }
            p
        });
        drop(first);
        p
    })
    .await
    .unwrap();

    // A clone on this test's runtime, the second one, finds the
    // reservation on the queue and can use the grant again.
    let p2 = p.clone();
    assert_eq!(p2.queued(), 1);
    assert_eq!(f.record_state(&grant).await.as_deref(), Some("reserved"));
    upload(&p2, &grant, &bytes).await.unwrap();
    assert_eq!(read(&p2, id, None).await.unwrap(), bytes);
    assert_eq!(p2.queued(), 0);
    assert_eq!(f.files().objects.len(), 1);
    assert!(f.files().staging.is_empty());
    p2.state().pool().close().await;
}

#[sqlx::test(migrations = false)]
async fn a_drain_whose_releases_keep_failing_ends(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let queued = two_queued(&f).await;
    // Every release step fails while the table is away.
    sqlx::query("ALTER TABLE storage.grant_records RENAME TO grant_records_away")
        .execute(&f.pool)
        .await
        .unwrap();
    // The drain tries each entry once, puts it back, and ends.
    tokio::time::timeout(WAIT_LIMIT, f.provider.drain())
        .await
        .expect("the drain did not end");
    assert_eq!(f.provider.queued(), 2);
    sqlx::query("ALTER TABLE storage.grant_records_away RENAME TO grant_records")
        .execute(&f.pool)
        .await
        .unwrap();
    both_still_queued(&f, &queued).await;
}
