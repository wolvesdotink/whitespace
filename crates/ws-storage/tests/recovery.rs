//! Restart recovery without crashes. The crash tests, which need test
//! hooks, are in `src/tests/recovery.rs`.

// Every test here uses the filesystem backend, which is Unix only.
#![cfg(unix)]

use crate::common;

use common::*;
use sqlx::PgPool;
use ws_storage::{ProviderError, StorageError};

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

#[sqlx::test(migrations = false)]
async fn an_attached_generation_on_the_deletion_list_fails_recovery_after_the_pass(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    // A live object whose attached generation is also on the deletion
    // list: state the schema permits but no step makes.
    let bytes = object(15, 100);
    let kept = f.put(&bytes).await;
    f.accept(&f.lease(&[kept], t(T0 + 100_000))).await.unwrap();
    sqlx::query(
        "INSERT INTO storage.generations_to_delete (generation) \
         SELECT generation FROM storage.objects WHERE content_id = $1",
    )
    .bind(kept.to_bytes().to_vec())
    .execute(&f.pool)
    .await
    .unwrap();
    // Other work for the pass: an object that ended and a file that
    // nothing names.
    let ended = f.put(&object(16, 100)).await;
    let unnamed = "00112233445566778899aabbccddeeff";
    std::fs::write(f.dir.path().join("objects").join(unnamed), b"orphan").unwrap();

    f.clock.set(t(T0 + 21_600 + 300));
    let p = f.restart().await;
    let result = p.recover().await;
    assert!(
        matches!(
            result,
            Err(ProviderError::Storage(StorageError::Corrupt(_)))
        ),
        "{result:?}"
    );
    // The listed generation keeps its bytes and stays on the list, and the
    // rest of the pass ran.
    assert_eq!(f.retain_until(ended).await, None);
    let files = f.files();
    assert_eq!(files.objects.len(), 1);
    assert!(!files.objects.contains(&unnamed.to_owned()));
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        1
    );
    // Nothing was cached: the provider stays closed, and the next call
    // runs a new pass, which fails the same way.
    assert!(matches!(
        p.open(kept, None).await,
        Err(ProviderError::NotRecovered)
    ));
    assert!(matches!(
        p.recover().await,
        Err(ProviderError::Storage(StorageError::Corrupt(_)))
    ));
}
