//! Serving objects, section 11.

// Every test here uses the filesystem backend, which is Unix only.
#![cfg(unix)]

mod common;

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
