//! Serving objects, section 11.

// Every test here uses the filesystem backend, which is Unix only.
#![cfg(unix)]

use crate::common;

use common::*;
use sqlx::PgPool;
use ws_protocol::ContentId;
use ws_storage::{ByteRange, CHUNK_LEN, Refusal};

fn range(start: u64, end: u64) -> Option<ByteRange> {
    Some(ByteRange { start, end })
}

#[sqlx::test(migrations = false)]
async fn byte_ranges_at_the_edges(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(1, 1000);
    let id = f.put(&bytes).await;
    let p = &f.provider;
    assert_eq!(read(p, id, range(0, 1)).await.unwrap(), bytes[..1]);
    assert_eq!(read(p, id, range(999, 1000)).await.unwrap(), bytes[999..]);
    assert_eq!(read(p, id, range(0, 1000)).await.unwrap(), bytes);
    assert_eq!(read(p, id, range(10, 20)).await.unwrap(), bytes[10..20]);
    for (start, end) in [(0, 0), (5, 5), (6, 5), (0, 1001), (1000, 1001), (999, 2000)] {
        assert_eq!(
            refusal(p.open(id, range(start, end)).await),
            Refusal::RangeNotSatisfiable,
            "{start}..{end}"
        );
    }
    assert_eq!(Refusal::RangeNotSatisfiable.code(), "range_not_satisfiable");
}

#[sqlx::test(migrations = false)]
async fn large_objects_come_in_chunks(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(2, 2 * CHUNK_LEN + 17);
    let id = f.put(&bytes).await;
    let mut download = f.provider.open(id, None).await.unwrap();
    let mut sizes = Vec::new();
    let mut all = Vec::new();
    while let Some(chunk) = download.next_chunk().await.unwrap() {
        sizes.push(chunk.len());
        all.extend_from_slice(&chunk);
    }
    assert_eq!(sizes, vec![CHUNK_LEN, CHUNK_LEN, 17]);
    assert_eq!(ContentId::of(&all), id);
    let middle = read(
        &f.provider,
        id,
        range(CHUNK_LEN as u64 - 3, CHUNK_LEN as u64 + 3),
    )
    .await
    .unwrap();
    assert_eq!(middle, bytes[CHUNK_LEN - 3..CHUNK_LEN + 3]);
}

#[sqlx::test(migrations = false)]
async fn unknown_content_ids_are_not_found(pool: PgPool) {
    let f = Fixture::new(pool).await;
    assert_eq!(code(f.read(ContentId::of(b"nothing")).await), "not_found");
    // A retain until alone, from a lease, serves nothing.
    let id = ContentId::of(b"leased, never uploaded");
    f.accept(&f.lease(&[id], t(T0 + 9999))).await.unwrap();
    assert_eq!(code(f.read(id).await), "not_found");
}

#[sqlx::test(migrations = false)]
async fn an_object_past_its_retain_until_is_not_served_even_before_a_sweep(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let id = f.put(&object(4, 100)).await;
    f.clock.set(t(T0 + 21_600 + 299));
    f.read(id).await.unwrap();
    f.clock.set(t(T0 + 21_600 + 300));
    assert_eq!(code(f.read(id).await), "not_found");
    // The bytes are still on disk until the sweep, but never served.
    assert_eq!(f.files().objects.len(), 1);
}

#[sqlx::test(migrations = false)]
async fn a_download_stops_at_once_when_the_object_ends(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(5, 3 * CHUNK_LEN);
    let id = f.put(&bytes).await;
    let mut download = f.provider.open(id, None).await.unwrap();
    download.next_chunk().await.unwrap().unwrap();
    // The object stops being live between two chunks. No sweep ran.
    f.clock.set(t(T0 + 21_600 + 300));
    assert_eq!(code(download.next_chunk().await), "not_found");
    // The refusal acted on the clock reading, so it is stored.
    assert_eq!(f.stored_clock().await, T0 + 21_600 + 300);
    // And it stays stopped.
    assert_eq!(download.next_chunk().await.unwrap(), None);
}

#[sqlx::test(migrations = false)]
async fn serving_a_live_object_stores_no_clock_reading(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(7, 2 * CHUNK_LEN);
    let id = f.put(&bytes).await;
    assert_eq!(f.stored_clock().await, T0);
    // Every chunk is checked at a reading of T0 + 1000. None is stored.
    f.clock.set(t(T0 + 1000));
    assert_eq!(f.read(id).await.unwrap(), bytes);
    assert_eq!(f.stored_clock().await, T0);
}

#[sqlx::test(migrations = false)]
async fn an_object_refused_for_expiry_is_never_served_again(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let id = f.put(&object(8, 100)).await;
    let end = T0 + 21_600 + 300;
    f.clock.set(t(end));
    assert_eq!(code(f.read(id).await), "not_found");
    assert_eq!(f.stored_clock().await, end);

    // The system clock goes back. No sweep ran, the bytes are still on
    // disk, and the object stays unserved.
    f.clock.set(t(T0 + 100));
    assert_eq!(f.files().objects.len(), 1);
    assert_eq!(code(f.read(id).await), "not_found");
    // Across a restart too.
    f.restart_and_recover().await;
    assert_eq!(code(f.read(id).await), "not_found");
    assert!(f.files().objects.is_empty());
}

#[sqlx::test(migrations = false)]
async fn a_delisted_object_stops_being_served(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(6, 2 * CHUNK_LEN);
    let id = f.put(&bytes).await;
    let mut download = f.provider.open(id, None).await.unwrap();
    download.next_chunk().await.unwrap().unwrap();
    f.provider.delist(id).await.unwrap();
    assert!(download.next_chunk().await.is_err());
    assert_eq!(code(f.read(id).await), "not_found");
    // Its bytes are deleted, whatever its leases.
    assert!(f.files().objects.is_empty());
}

/// Another process that shares the state holds the object's row and the
/// clock while it delists: until it commits, the object is served without a
/// wait, and nothing is served after.
#[sqlx::test(migrations = false)]
async fn a_download_waits_for_no_takedown_and_gets_nothing_once_it_committed(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(9, 2 * CHUNK_LEN);
    let id = f.put(&bytes).await;
    let mut begun = f.provider.open(id, None).await.unwrap();
    let mut takedown = f.pool.begin().await.unwrap();
    sqlx::raw_sql(
        "SELECT 1 FROM storage.objects FOR UPDATE; SELECT 1 FROM storage.provider_clock FOR UPDATE",
    )
    .execute(&mut *takedown)
    .await
    .unwrap();
    sqlx::query("INSERT INTO storage.delisted SELECT $1")
        .bind(id.to_bytes().to_vec())
        .execute(&mut *takedown)
        .await
        .unwrap();
    let read = tokio::time::timeout(WAIT_LIMIT, f.read(id)).await;
    assert_eq!(read.expect("the download waited").unwrap(), bytes);
    begun.next_chunk().await.unwrap().unwrap();

    takedown.commit().await.unwrap();
    assert_eq!(code(begun.next_chunk().await), "not_found");
    assert_eq!(code(f.read(id).await), "not_found");
}

mod requests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use super::*;
    use ws_storage::{
        FsBackend, HubKeys, ManualClock, PgStateStore, Provider, ProviderOptions, RangeRequest,
        StateStore, WatchTimings,
    };

    #[sqlx::test(migrations = false)]
    async fn open_ended_and_suffix_ranges_open_once(pool: PgPool) {
        let f = Fixture::new(pool).await;
        let bytes = object(5, 1000);
        let id = f.put(&bytes).await;
        let p = &f.provider;
        let read_request = |request| async move {
            let mut download = p.open_range(id, Some(request)).await?;
            let range = download.range();
            let mut out = Vec::new();
            while let Some(chunk) = download.next_chunk().await? {
                out.extend_from_slice(&chunk);
            }
            Ok::<_, ws_storage::ProviderError>((range, out))
        };
        let (range, out) = read_request(RangeRequest::From(990)).await.unwrap();
        assert_eq!((range.start, range.end), (990, 1000));
        assert_eq!(out, bytes[990..]);
        let (range, out) = read_request(RangeRequest::Suffix(10)).await.unwrap();
        assert_eq!((range.start, range.end), (990, 1000));
        assert_eq!(out, bytes[990..]);
        // A suffix longer than the object is the whole object.
        let (_, out) = read_request(RangeRequest::Suffix(5000)).await.unwrap();
        assert_eq!(out, bytes);
        // A last byte past the end is shortened to the end.
        let (range, out) = read_request(RangeRequest::Bounded {
            first: 500,
            last: 5000,
        })
        .await
        .unwrap();
        assert_eq!((range.start, range.end), (500, 1000));
        assert_eq!(out, bytes[500..]);
        let (_, out) = read_request(RangeRequest::Bounded { first: 0, last: 0 })
            .await
            .unwrap();
        assert_eq!(out, bytes[..1]);
        for request in [
            RangeRequest::From(1000),
            RangeRequest::Suffix(0),
            RangeRequest::Bounded {
                first: 1000,
                last: 2000,
            },
            RangeRequest::Bounded { first: 5, last: 4 },
        ] {
            assert_eq!(
                refusal(p.open_range(id, Some(request)).await),
                Refusal::RangeNotSatisfiable,
                "{request:?}"
            );
        }
        // An object the provider does not serve is not found, whatever
        // the range.
        let absent = ContentId::of(b"absent");
        assert_eq!(
            code(p.open_range(absent, Some(RangeRequest::From(5000))).await),
            "not_found"
        );
        let mut whole = p.open_range(id, None).await.unwrap();
        assert!(!whole.is_partial());
        assert_eq!(whole.remaining(), 1000);
        // Narrowed after the open, as a transport does after it checked
        // request preconditions.
        assert_eq!(
            refusal(whole.narrow(RangeRequest::From(1000))),
            Refusal::RangeNotSatisfiable
        );
        assert_eq!(whole.remaining(), 1000);
        whole.narrow(RangeRequest::Suffix(3)).unwrap();
        assert!(whole.is_partial());
        assert_eq!(whole.next_chunk().await.unwrap().unwrap(), bytes[997..]);
        assert_eq!(
            refusal(whole.narrow(RangeRequest::From(0))),
            Refusal::RangeNotSatisfiable
        );
    }

    /// Restarts the fixture with a provider whose downloads look again
    /// often.
    async fn quick_watch(f: &mut Fixture) -> TestProvider {
        restart_with(
            f,
            WatchTimings {
                tick: Duration::from_millis(5),
                recheck: Duration::from_millis(20),
            },
        )
        .await
    }

    /// Restarts the fixture with a provider whose downloads never look on
    /// their own while a test runs: only a wake-up of the provider ends
    /// them.
    async fn woken_only(f: &mut Fixture) -> TestProvider {
        restart_with(
            f,
            WatchTimings {
                tick: Duration::from_secs(3600),
                recheck: Duration::from_secs(3600),
            },
        )
        .await
    }

    async fn restart_with(f: &mut Fixture, watch: WatchTimings) -> TestProvider {
        f.close_provider().await;
        let p = Provider::with_options(
            f.provider_id,
            f.backend.clone(),
            PgStateStore::new(f.pool.clone()),
            HubKeys::new(f.hub.verifying_key().clone()),
            f.clock.clone(),
            ProviderOptions {
                watch,
                ..ProviderOptions::default()
            },
        )
        .unwrap();
        p.recover().await.unwrap();
        p
    }

    async fn ends(download: &ws_storage::Download<FsBackend, PgStateStore, HubKeys, ManualClock>) {
        tokio::time::timeout(WAIT_LIMIT, download.ended())
            .await
            .expect("the download did not notice that its object ended");
    }

    #[sqlx::test(migrations = false)]
    async fn a_delisting_ends_an_open_download_at_once(pool: PgPool) {
        let mut f = Fixture::new(pool).await;
        let id = f.put(&object(1, 1000)).await;
        // The download never looks on its own while the test runs; the
        // delisting wakes it.
        let p = woken_only(&mut f).await;
        let download = p.open(id, None).await.unwrap();
        p.apply_delist_page(0, &f.page(0, &[id], false))
            .await
            .unwrap();
        ends(&download).await;
    }

    #[sqlx::test(migrations = false)]
    async fn an_object_that_expires_ends_its_download(pool: PgPool) {
        let mut f = Fixture::new(pool).await;
        let p = quick_watch(&mut f).await;
        let bytes = object(2, 1000);
        let id = upload(&p, &f.grant(&bytes), &bytes)
            .await
            .unwrap()
            .content_id;
        let download = p.open(id, None).await.unwrap();
        let called = on_end_flag(&download);
        f.clock.set(t(T0 + 21_600 + 300));
        ends(&download).await;
        // The watch that saw the expiry set the signal, whose callback had
        // run when the future ended.
        assert!(called.load(Ordering::SeqCst));
        assert_eq!(code(read(&p, id, None).await), "not_found");
    }

    #[sqlx::test(migrations = false)]
    async fn a_delisting_by_another_process_ends_a_download(pool: PgPool) {
        let mut f = Fixture::new(pool).await;
        let p = quick_watch(&mut f).await;
        let bytes = object(3, 1000);
        let id = upload(&p, &f.grant(&bytes), &bytes)
            .await
            .unwrap()
            .content_id;
        let download = p.open(id, None).await.unwrap();
        let called = on_end_flag(&download);
        // Another process records the delisting in the shared state store.
        PgStateStore::new(f.pool.clone()).delist(id).await.unwrap();
        ends(&download).await;
        assert!(called.load(Ordering::SeqCst));
    }

    /// Registers a callback on `download`'s end signal, and returns the
    /// flag it sets.
    fn on_end_flag(
        download: &ws_storage::Download<FsBackend, PgStateStore, HubKeys, ManualClock>,
    ) -> Arc<AtomicBool> {
        let called = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&called);
        download.on_end(move || flag.store(true, Ordering::SeqCst));
        called
    }

    #[sqlx::test(migrations = false)]
    async fn the_check_before_a_chunk_sets_the_end_signal(pool: PgPool) {
        let mut f = Fixture::new(pool).await;
        let p = woken_only(&mut f).await;
        let bytes = object(4, 1000);
        let id = upload(&p, &f.grant(&bytes), &bytes)
            .await
            .unwrap()
            .content_id;
        let mut download = p.open(id, None).await.unwrap();
        let called = on_end_flag(&download);
        // Another process delists it: nothing in this one sets the signal
        // until a check of the download sees it.
        PgStateStore::new(f.pool.clone()).delist(id).await.unwrap();
        assert!(!download.has_ended());
        assert_eq!(refusal(download.next_chunk().await), Refusal::NotFound);
        assert!(download.has_ended());
        assert!(called.load(Ordering::SeqCst));
        // A callback registered after the signal runs at once.
        let late = on_end_flag(&download);
        assert!(late.load(Ordering::SeqCst));
    }
}
