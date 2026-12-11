//! Restart recovery without crashes. The crash tests, which need test
//! hooks, are in `src/tests/recovery.rs`.

// Every test here uses the filesystem backend, which is Unix only.
#![cfg(unix)]

mod common;

use common::*;
use sqlx::PgPool;

#[sqlx::test(migrations = false)]
async fn restart_decides_objects_that_expired_while_down(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let gone = f.put(&object(12, 100)).await;
    let kept = f.put(&object(13, 100)).await;
    f.accept(&f.lease(&[kept], t(T0 + 100_000))).await.unwrap();
    f.clock.set(t(T0 + 21_600 + 300));
    let report = f.restart_and_recover().await;
    assert_eq!(report.objects_deleted, 1);
    assert_eq!(code(f.read(gone).await), "not_found");
    f.read(kept).await.unwrap();
    assert_eq!(f.files().objects.len(), 1);
}

#[sqlx::test(migrations = false)]
async fn restart_deletes_generations_nothing_names(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let kept = f.put(&object(14, 100)).await;
    let objects = f.dir.path().join("objects");
    let staging = f.dir.path().join("staging");
    std::fs::write(objects.join("00112233445566778899aabbccddeeff"), b"orphan").unwrap();
    std::fs::write(
        staging.join("ffeeddccbbaa99887766554433221100.part"),
        b"orphan",
    )
    .unwrap();
    // A file the provider did not write is left alone.
    std::fs::write(objects.join("README"), b"not ours").unwrap();

    let report = f.restart_and_recover().await;
    assert_eq!(report.generations_deleted, 2);
    let files = f.files();
    assert_eq!(files.objects.len(), 2);
    assert!(files.objects.contains(&"README".to_owned()));
    assert!(files.staging.is_empty());
    f.read(kept).await.unwrap();
}
