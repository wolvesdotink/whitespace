//! Delistings and deletion decisions whose deletion of bytes blocks or
//! fails: every entry of a page is recorded and the cursor moves first,
//! and cleanup signals the downloads registered in the deleting provider
//! instance before deleting bytes.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::common::*;
use super::{Hooked, Pause, crash_at};
use crate::hooks::{HookAction, HookPoint, Hooks};
use crate::{ProviderOptions, WatchTimings};
use sqlx::PgPool;
use tokio::sync::Semaphore;

/// Options whose downloads notice that their object ended only when the
/// provider wakes them: they never look at the clock or the state store
/// on their own while a test runs.
fn woken_only() -> ProviderOptions {
    ProviderOptions {
        watch: WatchTimings {
            tick: Duration::from_secs(3600),
            recheck: Duration::from_secs(3600),
        },
        ..ProviderOptions::default()
    }
}

/// Registers a callback on `download`'s end signal, and returns the flag
/// it sets.
fn on_end_flag<B, S, K, C>(download: &crate::Download<B, S, K, C>) -> Arc<AtomicBool>
where
    B: crate::StorageBackend,
    S: crate::StateStore,
    K: crate::KeySource,
    C: crate::SystemClock,
{
    let called = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&called);
    download.on_end(move || flag.store(true, Ordering::SeqCst));
    called
}

/// Waits until `ended` ends. Only the provider's signal ends it with
/// [`woken_only`].
async fn woken(ended: impl std::future::Future<Output = ()>) {
    tokio::time::timeout(WAIT_LIMIT, ended)
        .await
        .expect("the download was not woken");
}

#[sqlx::test(migrations = false)]
async fn a_blocked_deletion_holds_up_no_entry_of_a_page(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let a = f.put(&object(1, 100)).await;
    let b = f.put(&object(2, 100)).await;
    let blocked = Pause::install(&f.hooks, HookPoint::Deleting, 1);
    let provider = f.provider.clone();
    let page = f.page(0, &[a, b], false);
    let applying = tokio::spawn(async move { provider.apply_delist_page(0, &page).await });
    // While the deletion of the first object's bytes is blocked, both
    // delistings are recorded and the cursor has moved.
    blocked.reached(1).await;
    assert_eq!(code(f.read(a).await), "not_found");
    assert_eq!(code(f.read(b).await), "not_found");
    assert_eq!(f.provider.delist_status().await.unwrap().cursor, 2);
    let applied = join(applying).await.unwrap();
    assert_eq!((applied.next, applied.delisted), (2, 2));
    assert!(applied.cursor_stored);
    // Once the deletion goes on, a sweep leaves no bytes behind.
    blocked.release(1);
    f.provider.sweep().await.unwrap();
    assert!(f.files().objects.is_empty());
}

/// Makes every deletion of a listed generation fail, as a backend that
/// fails would, and returns what counts the failures.
fn fail_deletions(hooks: &Hooks) -> Arc<Semaphore> {
    let failures = Arc::new(Semaphore::new(0));
    let counted = Arc::clone(&failures);
    hooks.set(HookPoint::Deleting, move || {
        let counted = Arc::clone(&counted);
        async move {
            counted.add_permits(1);
            HookAction::Crash
        }
    });
    failures
}

#[sqlx::test(migrations = false)]
async fn a_failed_deletion_holds_up_no_entry_of_a_page(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let a = f.put(&object(1, 100)).await;
    let b = f.put(&object(2, 100)).await;
    let failures = fail_deletions(&f.hooks);
    let applied = f
        .provider
        .apply_delist_page(0, &f.page(0, &[a, b], false))
        .await
        .unwrap();
    assert_eq!((applied.next, applied.delisted), (2, 2));
    assert_eq!(code(f.read(a).await), "not_found");
    assert_eq!(code(f.read(b).await), "not_found");
    assert_eq!(f.provider.delist_status().await.unwrap().cursor, 2);
    // The page's own deletion task tries both generations and fails.
    tokio::time::timeout(WAIT_LIMIT, failures.acquire_many(2))
        .await
        .expect("the page's deletions did not reach the failure")
        .unwrap()
        .forget();
    // The generations stay on the list, and the sweep deletes them once
    // the backend works again.
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        2
    );
    assert_eq!(f.files().objects.len(), 2);
    f.hooks.clear(HookPoint::Deleting);
    f.provider.sweep().await.unwrap();
    assert!(f.files().objects.is_empty());
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        0
    );
}

#[sqlx::test(migrations = false)]
async fn a_delisting_wakes_downloads_before_it_deletes(pool: PgPool) {
    let f = Hooked::with_options(pool, woken_only()).await;
    let id = f.put(&object(1, 100)).await;
    let download = f.provider.open(id, None).await.unwrap();
    let called = on_end_flag(&download);
    let blocked = Pause::install(&f.hooks, HookPoint::Deleting, 1);
    let provider = f.provider.clone();
    let delisting = tokio::spawn(async move { provider.delist(id).await });
    blocked.reached(1).await;
    // The delisting's own task ran the callback before it went on to the
    // deletion.
    assert!(called.load(Ordering::SeqCst));
    woken(download.ended()).await;
    blocked.release(1);
    join(delisting).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn a_delisting_whose_deletion_fails_still_wakes_downloads(pool: PgPool) {
    let f = Hooked::with_options(pool, woken_only()).await;
    let id = f.put(&object(1, 100)).await;
    let download = f.provider.open(id, None).await.unwrap();
    let called = on_end_flag(&download);
    crash_at(&f.hooks, HookPoint::Deleting);
    assert!(f.provider.delist(id).await.is_err());
    assert!(called.load(Ordering::SeqCst));
    woken(download.ended()).await;
    assert_eq!(code(f.read(id).await), "not_found");
}

#[sqlx::test(migrations = false)]
async fn a_page_wakes_downloads_before_it_deletes(pool: PgPool) {
    let f = Hooked::with_options(pool, woken_only()).await;
    let id = f.put(&object(1, 100)).await;
    let download = f.provider.open(id, None).await.unwrap();
    let called = on_end_flag(&download);
    let blocked = Pause::install(&f.hooks, HookPoint::Deleting, 1);
    let provider = f.provider.clone();
    let page = f.page(0, &[id], false);
    let caller = tokio::spawn(async move { provider.apply_delist_page(0, &page).await });
    blocked.reached(1).await;
    assert!(called.load(Ordering::SeqCst));
    // The caller goes away after the page was recorded. Nothing it would
    // still have done is needed to wake the download.
    caller.abort();
    woken(download.ended()).await;
    blocked.release(1);
}

#[sqlx::test(migrations = false)]
async fn a_sweep_wakes_downloads_before_it_deletes(pool: PgPool) {
    let f = Hooked::with_options(pool, woken_only()).await;
    let id = f.put(&object(1, 100)).await;
    let download = f.provider.open(id, None).await.unwrap();
    let called = on_end_flag(&download);
    let held = f.retain_until(id).await.unwrap();
    f.clock.set(crate::rules::live_until(t(held)));
    let blocked = Pause::install(&f.hooks, HookPoint::Deleting, 1);
    let provider = f.provider.clone();
    let sweep = tokio::spawn(async move { provider.sweep().await });
    blocked.reached(1).await;
    assert!(called.load(Ordering::SeqCst));
    woken(download.ended()).await;
    blocked.release(1);
    assert_eq!(join(sweep).await.unwrap().objects_deleted, 1);
}

/// A delisting whose signal comes after an open's serving check and
/// before the open registered the download: the open sees it and refuses,
/// so no download is left whose signal the delisting missed.
#[sqlx::test(migrations = false)]
async fn a_delisting_between_the_serving_check_and_the_registration_refuses_the_open(pool: PgPool) {
    let f = Hooked::with_options(pool, woken_only()).await;
    let id = f.put(&object(1, 100)).await;
    let served = Pause::install(&f.hooks, HookPoint::DownloadServed, 1);
    let provider = f.provider.clone();
    let opening = tokio::spawn(async move { provider.open(id, None).await });
    served.reached(1).await;
    f.provider.delist(id).await.unwrap();
    served.release(1);
    assert_eq!(code(join(opening).await), "not_found");
}

/// A delisting is durable, and its task waits before it sets the end
/// signal, as it would while it waits for its commit result. A sweep runs
/// meanwhile, finds the generation on the list and deletes its bytes: the
/// download's callback has run before the deletion starts.
#[sqlx::test(migrations = false)]
async fn a_cleanup_signals_downloads_before_it_deletes_a_generation_whose_step_has_not(
    pool: PgPool,
) {
    let f = Hooked::with_options(pool, woken_only()).await;
    let id = f.put(&object(1, 100)).await;
    let download = f.provider.open(id, None).await.unwrap();
    let called = on_end_flag(&download);
    let detached = Pause::install(&f.hooks, HookPoint::Detached, 1);
    // What the callback's flag said at each deletion of bytes.
    let at_deletion = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = Arc::clone(&at_deletion);
    let flag = Arc::clone(&called);
    f.hooks.set(HookPoint::Deleting, move || {
        seen.lock().unwrap().push(flag.load(Ordering::SeqCst));
        async { HookAction::Continue }
    });
    let provider = f.provider.clone();
    let delisting = tokio::spawn(async move { provider.delist(id).await });
    detached.reached(1).await;
    assert!(!called.load(Ordering::SeqCst));
    let report = f.provider.sweep().await.unwrap();
    assert_eq!(report.generations_deleted, 1);
    assert_eq!(*at_deletion.lock().unwrap(), [true]);
    assert!(f.files().objects.is_empty());
    detached.release(1);
    join(delisting).await.unwrap();
    woken(download.ended()).await;
}

/// A signal that the provider sets reaches a download only through its
/// own generation: a delisting of another object leaves it alone.
#[sqlx::test(migrations = false)]
async fn a_delisting_signals_only_the_downloads_of_its_object(pool: PgPool) {
    let f = Hooked::with_options(pool, woken_only()).await;
    let a = f.put(&object(1, 100)).await;
    let b = f.put(&object(2, 100)).await;
    let download_a = f.provider.open(a, None).await.unwrap();
    let download_b = f.provider.open(b, None).await.unwrap();
    f.provider.delist(a).await.unwrap();
    assert!(download_a.has_ended());
    assert!(!download_b.has_ended());
}

/// An upload whose step 2 finds the old object of its content id no
/// longer live deletes it first, and sets the end signal of the old
/// object's open downloads in that step.
#[sqlx::test(migrations = false)]
async fn an_upload_that_ends_an_expired_object_signals_its_downloads(pool: PgPool) {
    let f = Hooked::with_options(pool, woken_only()).await;
    let bytes = object(1, 100);
    let id = f.put(&bytes).await;
    let download = f.provider.open(id, None).await.unwrap();
    let called = on_end_flag(&download);
    let held = f.retain_until(id).await.unwrap();
    f.clock.set(crate::rules::live_until(t(held)));
    assert!(!called.load(Ordering::SeqCst));
    assert_eq!(f.put(&bytes).await, id);
    assert!(called.load(Ordering::SeqCst));
}

/// A lease that finds a listed object no longer live deletes it first,
/// and sets the end signal of its open downloads in that step.
#[sqlx::test(migrations = false)]
async fn a_lease_that_ends_an_expired_object_signals_its_downloads(pool: PgPool) {
    let f = Hooked::with_options(pool, woken_only()).await;
    let id = f.put(&object(1, 100)).await;
    let download = f.provider.open(id, None).await.unwrap();
    let called = on_end_flag(&download);
    let held = f.retain_until(id).await.unwrap();
    let ended = crate::rules::live_until(t(held));
    f.clock.set(ended);
    assert!(!called.load(Ordering::SeqCst));
    let lease = f.lease(&[id], t(ended.as_secs() + 100_000));
    f.provider.accept_lease(&lease).await.unwrap();
    assert!(called.load(Ordering::SeqCst));
}
