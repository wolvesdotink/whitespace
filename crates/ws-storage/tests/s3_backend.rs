//! The bucket backend on its own: multipart uploads, outages and memory.
//! What every backend does is in `backends.rs`.

use ws_s3::MIN_PART_LEN;
use ws_s3::Operation::{
    AbortMultipartUpload, CompleteMultipartUpload, DeleteObject, GetObject, ListMultipartUploads,
    ListObjectsV2, PutObject, UploadPart,
};
use ws_s3::testing::{Double, Fault};
use ws_storage::{GenerationId, S3Backend, S3Writer, StagedWriter, StorageBackend, StorageError};

async fn start() -> (Double, S3Backend) {
    let double = Double::start().await.unwrap();
    let backend = S3Backend::new(double.bucket().unwrap());
    (double, backend)
}

async fn create(backend: &S3Backend) -> Result<(GenerationId, S3Writer), StorageError> {
    let generation = GenerationId::random()?;
    let fence = backend.fence(generation).await?;
    Ok((generation, backend.create(generation, fence).await?))
}

async fn delete(backend: &S3Backend, generation: GenerationId) -> Result<(), StorageError> {
    let fence = backend.fence(generation).await?;
    backend.delete(generation, fence).await
}

fn key(generation: GenerationId) -> String {
    format!("generations/{generation}")
}

fn is_unavailable<T>(result: &Result<T, StorageError>) -> bool {
    matches!(result, Err(StorageError::Unavailable(_)))
}

/// Bytes that differ from part to part, over the bounds of the parts.
fn long() -> Vec<u8> {
    let bytes = (0..2 * MIN_PART_LEN + 3).map(|i| (i % 251) as u8);
    bytes.collect()
}

#[tokio::test]
async fn an_object_of_any_length_shows_only_as_a_whole() {
    let (double, backend) = start().await;
    let long = long();
    for (len, uploads) in [
        (0, 0),
        (MIN_PART_LEN, 0),
        (MIN_PART_LEN + 1, 1),
        (long.len(), 1),
    ] {
        let (generation, mut writer) = create(&backend).await.unwrap();
        // Pieces that do not end where the parts do.
        for piece in long[..len].chunks(1_000_000) {
            writer.append(piece).await.unwrap();
        }
        assert_eq!(double.uploads().len(), uploads, "{len}");
        assert!(!double.objects().contains_key(&key(generation)), "{len}");
        writer.make_durable().await.unwrap();
        assert!(double.objects()[&key(generation)] == long[..len], "{len}");
        assert!(double.uploads().is_empty(), "{len}");
    }
}

/// A stop in the middle leaves an upload that restart recovery finds and
/// deletes.
#[tokio::test]
async fn what_a_stop_leaves_is_listed_and_deleted() {
    let (double, backend) = start().await;
    let (generation, mut writer) = create(&backend).await.unwrap();
    writer.append(&long()).await.unwrap();
    drop(writer);
    double.insert("generations/README", "foreign".into());

    let backend = S3Backend::new(double.bucket().unwrap());
    assert_eq!(backend.list().await.unwrap(), [generation]);
    delete(&backend, generation).await.unwrap();
    assert!(backend.list().await.unwrap().is_empty());
    assert!(double.uploads().is_empty());
}

#[tokio::test]
async fn a_deletion_ends_a_running_multipart_upload() {
    let (double, backend) = start().await;
    let long = long();
    let mut writers = Vec::new();
    for _ in 0..2 {
        let (generation, mut writer) = create(&backend).await.unwrap();
        writer.append(&long).await.unwrap();
        delete(&backend, generation).await.unwrap();
        writers.push(writer);
    }
    assert!(double.uploads().is_empty());
    let asked = double.requests().len();
    let missing = |result| matches!(result, Err(StorageError::MissingGeneration(_)));
    assert!(missing(writers.pop().unwrap().make_durable().await));
    assert!(missing(writers.pop().unwrap().append(&long).await));
    // The writers asked the bucket for nothing more.
    assert_eq!(double.requests().len(), asked);
    assert!(double.objects().is_empty());
}

/// The provider detaches a generation that is missing. So only the bucket's
/// word that it has no such object may say that.
#[tokio::test]
async fn an_outage_makes_nothing_missing() {
    let (double, backend) = start().await;
    let (generation, mut writer) = create(&backend).await.unwrap();
    writer.append(b"some bytes").await.unwrap();
    writer.make_durable().await.unwrap();
    for fault in [
        Fault::Error(404, "NoSuchBucket"),
        Fault::Error(403, "AccessDenied"),
    ] {
        for operation in [
            GetObject,
            PutObject,
            UploadPart,
            CompleteMultipartUpload,
            AbortMultipartUpload,
            DeleteObject,
            ListObjectsV2,
            ListMultipartUploads,
        ] {
            double.fail(operation, fault, 99);
        }
        assert!(is_unavailable(&backend.size(generation).await));
        assert!(is_unavailable(&backend.sizes(&[generation]).await));
        assert!(is_unavailable(&backend.read_range(generation, 0, 1).await));
        assert!(is_unavailable(&backend.list().await));
        assert!(is_unavailable(&delete(&backend, generation).await));
        assert!(is_unavailable(&create(&backend).await));
        double.heal();
        assert_eq!(backend.size(generation).await.unwrap(), 10);

        for bytes in [b"short".to_vec(), long()] {
            let (_, mut writer) = create(&backend).await.unwrap();
            writer.append(&bytes).await.unwrap();
            double.fail(PutObject, fault, 1);
            double.fail(CompleteMultipartUpload, fault, 1);
            assert!(is_unavailable(&writer.make_durable().await));
            double.heal();
        }
    }
}

/// Each writer holds up to a part in memory, so their number is bounded.
#[tokio::test]
async fn a_writer_too_many_is_refused_until_another_ends() {
    let (_double, backend) = start().await;
    let mut writers = Vec::new();
    for _ in 0..64 {
        writers.push(create(&backend).await.unwrap());
    }
    assert!(is_unavailable(&create(&backend).await));
    writers.pop();
    assert!(create(&backend).await.is_ok());
}
