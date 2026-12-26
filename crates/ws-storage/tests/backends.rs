//! What every backend does, on the filesystem and on a bucket in memory.

// The filesystem backend is Unix only.
#![cfg(unix)]

use crate::common;

use common::TempDir;
use ws_s3::testing::Double;
use ws_storage::{
    BackendBinding, BackendId, ClaimTimings, FsBackend, GenerationId, S3Backend, StagedWriter,
    StorageBackend, StorageError,
};

/// Runs each test with two backends of either kind.
macro_rules! on_every_backend {
    ($($test:ident),* $(,)?) => {
        mod fs {
            use super::*;
            $(#[tokio::test]
            async fn $test() {
                let (a, b) = (TempDir::new(), TempDir::new());
                let a = (FsBackend::open(a.path()).await.unwrap(), a);
                let b = (FsBackend::open(b.path()).await.unwrap(), b);
                super::$test(&a.0, &b.0).await;
            })*
        }
        mod s3 {
            use super::*;
            $(#[tokio::test]
            async fn $test() {
                let (a, b) = (Double::start().await.unwrap(), Double::start().await.unwrap());
                let open = async |double: &Double| {
                    let bucket = double.bucket().unwrap();
                    S3Backend::open(bucket, ClaimTimings::default()).await.unwrap()
                };
                super::$test(&open(&a).await, &open(&b).await).await;
            })*
        }
    };
}

on_every_backend!(
    range_reads_at_the_edges,
    sizes_come_in_the_order_asked,
    a_generation_cannot_be_created_twice,
    delete_is_by_generation_and_idempotent,
    a_deleted_generation_is_never_published,
    a_fence_excludes_every_other_holder_of_its_generation,
    a_fence_works_only_on_the_backend_that_issued_it,
    one_provider_at_a_time_holds_the_claim,
    an_instance_id_needs_its_intent_and_stays,
);

fn random() -> GenerationId {
    GenerationId::random().unwrap()
}

async fn create<B: StorageBackend>(
    backend: &B,
    generation: GenerationId,
) -> Result<B::Writer, StorageError> {
    let fence = backend.fence(generation).await?;
    backend.create(generation, fence).await
}

async fn delete<B: StorageBackend>(backend: &B, generation: GenerationId) {
    let fence = backend.fence(generation).await.unwrap();
    backend.delete(generation, fence).await.unwrap();
}

async fn store<B: StorageBackend>(backend: &B, bytes: &[u8]) -> GenerationId {
    let generation = random();
    let mut writer = create(backend, generation).await.unwrap();
    writer.append(bytes).await.unwrap();
    writer.make_durable().await.unwrap();
    generation
}

fn is_missing<T>(result: Result<T, StorageError>) -> bool {
    matches!(result, Err(StorageError::MissingGeneration(_)))
}

async fn range_reads_at_the_edges<B: StorageBackend>(backend: &B, _: &B) {
    let bytes: Vec<u8> = (0..=255u8).collect();
    let generation = store(backend, &bytes).await;
    assert_eq!(backend.size(generation).await.unwrap(), 256);
    assert!(is_missing(backend.size(random()).await));
    assert_eq!(backend.read_range(generation, 0, 1).await.unwrap(), [0]);
    assert_eq!(backend.read_range(generation, 255, 1).await.unwrap(), [255]);
    assert_eq!(backend.read_range(generation, 0, 256).await.unwrap(), bytes);
    assert_eq!(backend.read_range(generation, 256, 0).await.unwrap(), b"");
    assert!(is_missing(backend.read_range(random(), 0, 0).await));
    // Past the end is an error, never a short read, and no missing bytes.
    for (offset, len) in [(255, 2), (256, 1), (u64::MAX, 1)] {
        let read = backend.read_range(generation, offset, len).await;
        assert!(matches!(read, Err(StorageError::Io { .. })), "{offset}");
    }
}

/// More of them than a backend asks for at once.
async fn sizes_come_in_the_order_asked<B: StorageBackend>(backend: &B, _: &B) {
    let mut asked = Vec::new();
    let mut expected = Vec::new();
    for len in 0..40u8 {
        let missing = len % 7 == 3;
        asked.push(if missing {
            random()
        } else {
            store(backend, &vec![len; usize::from(len)]).await
        });
        expected.push((!missing).then_some(u64::from(len)));
    }
    assert_eq!(backend.sizes(&asked).await.unwrap(), expected);
}

async fn a_generation_cannot_be_created_twice<B: StorageBackend>(backend: &B, _: &B) {
    let generation = store(backend, b"first").await;
    assert!(create(backend, generation).await.is_err());
    let staged = random();
    let _writer = create(backend, staged).await.unwrap();
    assert!(create(backend, staged).await.is_err());
    let read = backend.read_range(generation, 0, 5).await.unwrap();
    assert_eq!(read, b"first");
}

async fn delete_is_by_generation_and_idempotent<B: StorageBackend>(backend: &B, _: &B) {
    let a = store(backend, b"same bytes").await;
    let b = store(backend, b"same bytes").await;
    assert_eq!(backend.list().await.unwrap().len(), 2);
    delete(backend, a).await;
    delete(backend, a).await;
    assert!(is_missing(backend.read_range(a, 0, 1).await));
    let read = backend.read_range(b, 0, 10).await.unwrap();
    assert_eq!(read, b"same bytes");
    assert_eq!(backend.list().await.unwrap(), [b]);
    delete(backend, random()).await;
}

async fn a_deleted_generation_is_never_published<B: StorageBackend>(backend: &B, _: &B) {
    let generation = random();
    let mut writer = create(backend, generation).await.unwrap();
    writer.append(b"some bytes").await.unwrap();
    assert!(is_missing(backend.size(generation).await), "still staged");
    delete(backend, generation).await;
    assert!(is_missing(writer.make_durable().await));
    assert!(backend.list().await.unwrap().is_empty());
}

async fn a_fence_excludes_every_other_holder_of_its_generation<B: StorageBackend>(
    backend: &B,
    _: &B,
) {
    let generation = random();
    let held = backend.fence(generation).await.unwrap();
    // A timeout of zero polls the wait once: it would take a free fence.
    let again = tokio::time::timeout(std::time::Duration::ZERO, backend.fence(generation));
    assert!(again.await.is_err(), "the fence was taken twice");
    assert!(backend.try_fence(generation).unwrap().is_none());
    drop(held);
    let fence = backend.fence(generation).await.unwrap();
    // A fence works only for its own generation.
    assert!(backend.create(random(), fence).await.is_err());
    assert!(backend.list().await.unwrap().is_empty());
}

async fn a_fence_works_only_on_the_backend_that_issued_it<B: StorageBackend>(a: &B, b: &B) {
    let generation = random();
    let in_b = store(b, b"bytes of b").await;
    // A fence of A is refused by B, for a creation and for a deletion, and
    // changes nothing there.
    let fence = a.fence(generation).await.unwrap();
    assert!(b.create(generation, fence).await.is_err());
    let fence = a.fence(in_b).await.unwrap();
    assert!(b.delete(in_b, fence).await.is_err());
    assert_eq!(b.read_range(in_b, 0, 4).await.unwrap(), b"byte");
    assert_eq!(b.list().await.unwrap(), [in_b]);
}

async fn one_provider_at_a_time_holds_the_claim<B: StorageBackend>(backend: &B, _: &B) {
    let (claim, released) = backend.claim().unwrap();
    assert!(matches!(backend.claim(), Err(StorageError::BackendClaimed)));
    drop(claim);
    released.wait().await;
    assert!(backend.claim().is_ok());
}

async fn an_instance_id_needs_its_intent_and_stays<B: StorageBackend + BackendBinding>(
    backend: &B,
    _: &B,
) {
    let [stale, id, other] = [1, 2, 3].map(|n| BackendId::from_bytes([n; 16]));
    assert_eq!(backend.instance_id().await.unwrap(), None);
    assert!(backend.install_instance_id(id).await.is_err());
    backend.write_binding_intent(stale).await.unwrap();
    backend.write_binding_intent(id).await.unwrap();
    assert_eq!(backend.binding_intent().await.unwrap(), Some(id));
    assert!(backend.install_instance_id(stale).await.is_err());
    // The second call finds the id, as after a crash.
    for _ in 0..2 {
        backend.install_instance_id(id).await.unwrap();
        assert_eq!(backend.instance_id().await.unwrap(), Some(id));
        assert_eq!(backend.binding_intent().await.unwrap(), None);
    }
    assert!(backend.write_binding_intent(other).await.is_err());
    assert!(backend.install_instance_id(other).await.is_err());

    let generation = store(backend, b"bytes").await;
    let found = backend.inventory().await.unwrap();
    assert_eq!((found.published, found.staged), (vec![generation], vec![]));
    let len = backend.published_len(generation).await.unwrap();
    assert_eq!(len, Some(5));
    assert_eq!(backend.published_len(random()).await.unwrap(), None);
}
