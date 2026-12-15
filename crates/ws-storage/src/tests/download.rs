//! Serving objects, section 11, at points only hooks reach.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use sqlx::PgPool;
use ws_protocol::ContentId;

use super::common::*;
use super::{Hooked, Pause};
use crate::hooks::{HookAction, HookPoint};

#[sqlx::test(migrations = false)]
async fn staged_bytes_are_never_served(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(3, 100);
    let id = ContentId::of(&bytes);
    let mut upload = f
        .provider
        .start_upload(&f.grant(&bytes), None)
        .await
        .unwrap();
    upload.write(&bytes).await.unwrap();
    assert_eq!(code(f.read(id).await), "not_found");

    // Not after step 1 either: only step 2 attaches.
    let p = f.provider.clone();
    let pause = Pause::install(&f.hooks, HookPoint::Completed, 1);
    let finish = tokio::spawn(async move { upload.finish().await });
    pause.reached(1).await;
    assert_eq!(code(read(&p, id, None).await), "not_found");
    pause.release(1);
    join(finish).await.unwrap();
    assert_eq!(f.read(id).await.unwrap(), bytes);
}

#[sqlx::test(migrations = false)]
async fn a_download_never_combines_a_stale_stored_clock_with_a_clock_set_back(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(4, 100);
    let id = f.put(&bytes).await;
    // The object is live until the provider clock reaches this.
    let end = T0 + 21_600 + 300;
    f.clock.set(t(end - 10));
    // Between the download's two observations of the clock, another step
    // stores a reading at the end, and then the system time goes back.
    let fired = Arc::new(AtomicBool::new(false));
    let (pool, clock) = (f.pool.clone(), f.clock.clone());
    f.hooks.set(HookPoint::ClockSampled, move || {
        let first = !fired.swap(true, Ordering::SeqCst);
        let (pool, clock) = (pool.clone(), clock.clone());
        async move {
            if first {
                sqlx::query("UPDATE storage.provider_clock SET value = $1")
                    .bind(i64::from_ne_bytes((end ^ (1 << 63)).to_ne_bytes()))
                    .execute(&pool)
                    .await
                    .unwrap();
                clock.set(t(end - 100));
            }
            HookAction::Continue
        }
    });
    // The stored end is durable before the download reads the stored
    // value, so opening the object must not serve it. The per-chunk check
    // of a download would stop it later; this checks the open itself.
    assert_eq!(code(f.provider.open(id, None).await), "not_found");
    assert_eq!(f.stored_clock().await, end);
    assert_eq!(code(f.read(id).await), "not_found");
}

/// A delisting of this process lands after a chunk's check found the
/// object served and before the download looked at its end signal again:
/// the download returns the end error and no data.
#[sqlx::test(migrations = false)]
async fn a_delisting_after_the_check_before_a_chunk_stops_the_chunk(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let id = f.put(&object(5, 100)).await;
    let mut download = f.provider.open(id, None).await.unwrap();
    let checked = Pause::install(&f.hooks, HookPoint::ChunkChecked, 1);
    let reading = tokio::spawn(async move {
        let chunk = download.next_chunk().await;
        (chunk, download)
    });
    checked.reached(1).await;
    f.provider.delist(id).await.unwrap();
    checked.release(1);
    let (chunk, download) = reading.await.unwrap();
    assert!(
        matches!(
            chunk,
            Err(crate::ProviderError::Refused(crate::Refusal::NotFound))
        ),
        "{chunk:?}"
    );
    assert!(download.has_ended());
}

/// A check before a chunk that fails sets the end signal before the
/// download returns the error, so the transport's callback has run.
#[sqlx::test(migrations = false)]
async fn a_failed_check_before_a_chunk_sets_the_end_signal(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let id = f.put(&object(6, 100)).await;
    let mut download = f.provider.open(id, None).await.unwrap();
    let called = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&called);
    download.on_end(move || flag.store(true, Ordering::SeqCst));
    super::crash_at(&f.hooks, HookPoint::ClockSampled);
    let chunk = download.next_chunk().await;
    assert!(
        matches!(chunk, Err(crate::ProviderError::Storage(_))),
        "{chunk:?}"
    );
    assert!(called.load(Ordering::SeqCst));
    assert!(download.has_ended());
    // Nothing more comes from it.
    f.hooks.clear(HookPoint::ClockSampled);
    assert!(matches!(
        download.next_chunk().await,
        Err(crate::ProviderError::Refused(crate::Refusal::NotFound))
    ));
}

/// A download whose end signal is set reads no more bytes: the next
/// chunk ends before the read, also while the bytes are still there.
#[sqlx::test(migrations = false)]
async fn a_download_whose_signal_is_set_reads_nothing_more(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let id = f.put(&object(7, 100)).await;
    let mut download = f.provider.open(id, None).await.unwrap();
    let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = Arc::clone(&reads);
    f.hooks.set(HookPoint::ChunkRead, move || {
        counted.fetch_add(1, Ordering::SeqCst);
        async { HookAction::Continue }
    });
    // The deletion of the bytes waits, so they are still there.
    let deleting = Pause::install(&f.hooks, HookPoint::Deleting, 1);
    let provider = f.provider.clone();
    let delisting = tokio::spawn(async move { provider.delist(id).await });
    deleting.reached(1).await;
    assert!(download.has_ended());
    assert!(matches!(
        download.next_chunk().await,
        Err(crate::ProviderError::Refused(crate::Refusal::NotFound))
    ));
    assert_eq!(reads.load(Ordering::SeqCst), 0);
    deleting.release(1);
    join(delisting).await.unwrap();
}

/// Opening an object whose file is gone serves nothing and detaches it,
/// so no answer can describe bytes the provider no longer has.
#[sqlx::test(migrations = false)]
async fn an_object_whose_file_is_gone_is_not_opened(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(6, 100);
    let id = f.put(&bytes).await;
    let files = f.files().objects;
    std::fs::remove_file(f.dir.path().join("objects").join(&files[0])).unwrap();
    assert_eq!(code(f.provider.open(id, None).await), "not_found");
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.objects WHERE generation IS NOT NULL")
            .await,
        0
    );
}

/// A download finds the file gone and, before it reconciles, another
/// download detaches the object and an upload repairs it. The first
/// download's reconciliation leaves the new generation alone, and it
/// serves the repaired bytes.
#[sqlx::test(migrations = false)]
async fn a_download_that_races_a_repair_serves_the_new_generation(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(7, 100);
    let id = f.put(&bytes).await;
    let files = f.files().objects;
    std::fs::remove_file(f.dir.path().join("objects").join(&files[0])).unwrap();

    let missing = Pause::install(&f.hooks, HookPoint::DownloadMissing, 1);
    let p = f.provider.clone();
    let first = tokio::spawn(async move { read(&p, id, None).await });
    missing.reached(1).await;
    // A second download passes the hook, detaches, and finds nothing.
    assert_eq!(code(f.read(id).await), "not_found");
    f.put(&bytes).await;
    assert_eq!(f.files().objects.len(), 1);
    assert_ne!(f.files().objects, files);
    missing.release(1);
    assert_eq!(join(first).await.unwrap(), bytes);
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.objects WHERE generation IS NOT NULL")
            .await,
        1
    );
}
