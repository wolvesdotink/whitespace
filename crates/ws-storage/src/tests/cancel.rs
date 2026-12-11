//! Dropped futures of an upload: a write dropped halfway, and
//! `start_upload`, `abort` and `finish` dropped at each await point. The
//! tests stop a future at a pause point and abort its task. They wait for
//! the cleanup by watching the state it leaves, never by sleeping.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use sqlx::PgPool;
use tokio::sync::Notify;
use ws_protocol::ContentId;
use ws_storage::{
    FsBackend, GenerationId, HubKeys, PgStateStore, Provider, ProviderError, Refusal, StagedWriter,
    StorageBackend, StorageError,
};

use super::common::*;
use super::{Hooked, Pause};
use crate::hooks::HookPoint;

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

#[sqlx::test(migrations = false)]
async fn a_start_dropped_between_reservation_and_creation_releases_the_grant(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(60, 3000);
    let grant = f.grant(&bytes);
    let reserved = Pause::install(&f.hooks, HookPoint::Reserved, 1);
    let p = f.provider.clone();
    let g = grant.clone();
    let task = tokio::spawn(async move { p.start_upload(&g, None).await.map(drop) });
    reserved.reached(1).await;
    assert_eq!(f.record_state(&grant).await.as_deref(), Some("reserved"));

    cancel(task).await;
    released(&f, &grant).await;
    f.upload(&grant, &bytes).await.unwrap();
    assert_eq!(f.read(ContentId::of(&bytes)).await.unwrap(), bytes);
}

#[sqlx::test(migrations = false)]
async fn an_abort_dropped_halfway_still_releases_the_grant(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(61, 3000);
    let grant = f.grant(&bytes);
    let mut upload = f.provider.start_upload(&grant, None).await.unwrap();
    upload.write(&bytes[..1000]).await.unwrap();

    // The abort is dropped before its release ran. Only this first release
    // is held; the one the drop starts passes.
    let releasing = Pause::install(&f.hooks, HookPoint::Releasing, 1);
    let task = tokio::spawn(upload.abort());
    releasing.reached(1).await;
    cancel(task).await;

    released(&f, &grant).await;
    f.upload(&grant, &bytes).await.unwrap();
}

/// Starts an upload of `bytes`, writes them all, and drops `finish` at
/// `point`.
async fn drop_finish_at(f: &Hooked, point: HookPoint, grant: &[u8], bytes: &[u8]) {
    let mut upload = f.provider.start_upload(grant, None).await.unwrap();
    upload.write(bytes).await.unwrap();
    let pause = Pause::install(&f.hooks, point, 1);
    let task = tokio::spawn(upload.finish());
    pause.reached(1).await;
    cancel(task).await;
    f.hooks.clear(point);
}

/// Before step 1 completed the reservation, a dropped `finish` releases
/// it: the grant can be used again and no file stays.
async fn finish_dropped_before_step_one(point: HookPoint, pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(62, 3000);
    let grant = f.grant(&bytes);
    drop_finish_at(&f, point, &grant, &bytes).await;

    released(&f, &grant).await;
    f.upload(&grant, &bytes).await.unwrap();
    assert_eq!(f.read(ContentId::of(&bytes)).await.unwrap(), bytes);
    assert_eq!(f.files().objects.len(), 1);
}

#[sqlx::test(migrations = false)]
async fn finish_dropped_after_the_bytes_verified(pool: PgPool) {
    finish_dropped_before_step_one(HookPoint::BytesVerified, pool).await;
}

#[sqlx::test(migrations = false)]
async fn finish_dropped_after_the_bytes_are_durable(pool: PgPool) {
    finish_dropped_before_step_one(HookPoint::StagedDurable, pool).await;
}

#[sqlx::test(migrations = false)]
async fn finish_dropped_inside_step_one(pool: PgPool) {
    finish_dropped_before_step_one(HookPoint::CompleteLocked, pool).await;
}

/// After step 1 completed the reservation, the completed record owns the
/// staged generation: the grant lets no second upload pass, nothing
/// deletes the bytes, and restart recovery makes them servable.
async fn finish_dropped_after_step_one(point: HookPoint, pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    let bytes = object(63, 3000);
    let id = ContentId::of(&bytes);
    let grant = f.grant(&bytes);
    drop_finish_at(&f, point, &grant, &bytes).await;

    assert_eq!(f.record_state(&grant).await.as_deref(), Some("completed"));
    assert_eq!(
        refusal(f.provider.start_upload(&grant, None).await),
        Refusal::GrantInUse
    );
    assert_eq!(f.files().objects.len(), 1);

    f.restart_and_recover().await;
    assert_eq!(f.read(id).await.unwrap(), bytes);
    assert_eq!(f.files().objects.len(), 1);
    assert!(f.files().staging.is_empty());
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.grant_records WHERE pending")
            .await,
        0
    );
}

#[sqlx::test(migrations = false)]
async fn finish_dropped_after_step_one_completed(pool: PgPool) {
    finish_dropped_after_step_one(HookPoint::Completed, pool).await;
}

#[sqlx::test(migrations = false)]
async fn finish_dropped_inside_step_two(pool: PgPool) {
    finish_dropped_after_step_one(HookPoint::ServableLocked, pool).await;
}

#[sqlx::test(migrations = false)]
async fn finish_dropped_after_step_two(pool: PgPool) {
    finish_dropped_after_step_one(HookPoint::Servable, pool).await;
}

#[sqlx::test(migrations = false)]
async fn finish_dropped_before_reporting_success(pool: PgPool) {
    finish_dropped_after_step_one(HookPoint::Settled, pool).await;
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

    async fn create(&self, generation: GenerationId) -> Result<TornWriter, StorageError> {
        Ok(TornWriter {
            inner: self.inner.create(generation).await?,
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

    async fn delete(&self, generation: GenerationId) -> Result<(), StorageError> {
        self.inner.delete(generation).await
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
    let f = Hooked::new(pool).await;
    let armed = Arc::new(AtomicBool::new(false));
    let prefix_written = Arc::new(Notify::new());
    let p = Provider::new(
        f.provider_id,
        TornBackend {
            inner: FsBackend::open(f.dir.path()).await.unwrap(),
            armed: Arc::clone(&armed),
            prefix_written: Arc::clone(&prefix_written),
        },
        PgStateStore::new(f.pool.clone()),
        HubKeys::new(f.hub.verifying_key().clone()),
        f.clock.clone(),
    );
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
    assert_eq!(code(f.read(id).await), "not_found");
    assert_eq!(f.retain_until(id).await, None);
    released(&f, &grant).await;
    f.upload(&grant, &bytes).await.unwrap();
    assert_eq!(f.read(id).await.unwrap(), bytes);
}

#[sqlx::test(migrations = false)]
async fn a_write_after_a_dropped_write_discards_the_upload(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let armed = Arc::new(AtomicBool::new(false));
    let prefix_written = Arc::new(Notify::new());
    let p = Provider::new(
        f.provider_id,
        TornBackend {
            inner: FsBackend::open(f.dir.path()).await.unwrap(),
            armed: Arc::clone(&armed),
            prefix_written: Arc::clone(&prefix_written),
        },
        PgStateStore::new(f.pool.clone()),
        HubKeys::new(f.hub.verifying_key().clone()),
        f.clock.clone(),
    );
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
