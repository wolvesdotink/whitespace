//! The bucket backend on its own: multipart uploads, outages, memory and the
//! claim on the bucket.
//! What every backend does is in `backends.rs`.

use std::time::Duration;

use ws_s3::MIN_PART_LEN;
use ws_s3::Operation::{
    AbortMultipartUpload, CompleteMultipartUpload, DeleteObject, GetBucketVersioning, GetObject,
    ListMultipartUploads, ListObjectsV2, PutObject, UploadPart,
};
use ws_s3::testing::{Behaviour, Double, Fault};
use ws_storage::{
    BackendBinding, BackendId, ClaimTimings, GenerationId, S3Backend, S3Writer, StagedWriter,
    StorageBackend, StorageError,
};

const HOUR: Duration = Duration::from_secs(3600);

/// The holder renews nothing during a test, and the next process does not
/// wait.
const STILL: ClaimTimings = ClaimTimings {
    renew: HOUR,
    hold: HOUR,
    take_over: Duration::ZERO,
};

/// Upper bound for any wait. Tests that pass never wait this long.
const WAIT_LIMIT: Duration = Duration::from_secs(30);

async fn start() -> (Double, S3Backend) {
    let double = Double::start().await.unwrap();
    let backend = open(&double, STILL).await.unwrap();
    (double, backend)
}

async fn open(double: &Double, timings: ClaimTimings) -> Result<S3Backend, StorageError> {
    let opened = S3Backend::open(double.bucket().unwrap(), timings);
    tokio::time::timeout(WAIT_LIMIT, opened).await.unwrap()
}

async fn store(backend: &S3Backend) -> Result<GenerationId, StorageError> {
    let (generation, mut writer) = create(backend).await?;
    writer.append(b"some bytes").await?;
    writer.make_durable().await?;
    Ok(generation)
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

    let backend = open(&double, STILL).await.unwrap();
    assert_eq!(backend.list().await.unwrap(), [generation]);
    let found = backend.inventory().await.unwrap();
    assert_eq!((found.published, found.staged), (vec![], vec![generation]));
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
    assert!(backend.list().await.unwrap().is_empty());
}

/// The provider detaches a generation that is missing. So only the bucket's
/// word that it has no such object may say that.
#[tokio::test]
async fn an_outage_makes_nothing_missing() {
    let (double, backend) = start().await;
    let generation = store(&backend).await.unwrap();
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

/// The claims in the bucket.
fn claims(double: &Double) -> Vec<String> {
    let keys = double.objects().into_keys();
    keys.filter(|key| key.starts_with("claims/")).collect()
}

const FIRST: &str = "claims/00000000000000000001";
const SECOND: &str = "claims/00000000000000000002";

fn is_claimed<T>(result: &Result<T, StorageError>) -> bool {
    matches!(result, Err(StorageError::BackendClaimed))
}

/// Whether the claim refused it, and not the bucket.
fn is_unrenewed<T>(result: &Result<T, StorageError>) -> bool {
    matches!(result, Err(StorageError::Unavailable(text)) if text.contains("claim"))
}

/// Only a release lets the next process in without the hour of
/// `take_over`.
#[tokio::test]
async fn a_bucket_takes_the_next_process_after_a_release() {
    let double = Double::start().await.unwrap();
    let timings = ClaimTimings {
        renew: Duration::from_millis(200),
        hold: HOUR,
        take_over: HOUR,
    };
    let first = open(&double, timings).await.unwrap();
    assert!(is_claimed(&open(&double, timings).await));
    let generation = store(&first).await.unwrap();

    first.release().await.unwrap();
    first.lost().await;
    assert!(is_claimed(&store(&first).await));
    assert!(is_claimed(&delete(&first, generation).await));
    let second = open(&double, timings).await.unwrap();
    assert_eq!(second.list().await.unwrap(), [generation]);
    assert_eq!(claims(&double), [SECOND]);
}

/// A write that a release drops could still take effect at the service,
/// after the next process has read the bucket.
#[tokio::test]
async fn a_release_waits_for_the_writes_under_way() {
    let (double, backend) = start().await;
    let generation = store(&backend).await.unwrap();
    // The second try comes after a pause, in which the release asks.
    double.fail(DeleteObject, Fault::Dropped, 1);
    let (deleted, released) = tokio::join!(delete(&backend, generation), backend.release());
    deleted.unwrap();
    released.unwrap();
    assert_eq!(double.objects()[FIRST], "released");
}

/// A write that ended with the time to hold may still take effect, so the
/// next process must wait.
#[tokio::test]
async fn a_claim_that_ran_out_is_not_called_released() {
    let double = Double::start().await.unwrap();
    let timings = ClaimTimings {
        renew: Duration::from_millis(500),
        hold: Duration::from_secs(2),
        take_over: HOUR,
    };
    let backend = open(&double, timings).await.unwrap();
    double.fail(ListObjectsV2, Fault::Error(503, "SlowDown"), 999);
    let ran_out = async { while !is_unrenewed(&store(&backend).await) {} };
    tokio::time::timeout(WAIT_LIMIT, ran_out).await.unwrap();
    backend.release().await.unwrap();
    assert_ne!(double.objects()[FIRST], "released");
}

#[tokio::test]
async fn a_claim_without_a_release_is_taken_over_after_a_wait() {
    let (double, first) = start().await;
    drop(first);
    let asked = double.requests().len();
    let timings = ClaimTimings {
        renew: Duration::from_millis(200),
        hold: HOUR,
        take_over: Duration::from_millis(500),
    };
    let second = open(&double, timings).await.unwrap();
    // It read the claim more than once before it wrote its own.
    let requests = double.requests().split_off(asked);
    let before = requests.iter().take_while(|asked| **asked != PutObject);
    let reads = before.filter(|asked| **asked == GetObject).count();
    assert!(reads > 1, "{requests:?}");
    store(&second).await.unwrap();
}

/// Whoever cannot renew stops before another process may take over. A
/// deletion under way ends too.
#[tokio::test]
async fn who_cannot_renew_the_claim_changes_nothing_until_it_can() {
    let double = Double::start().await.unwrap();
    let timings = ClaimTimings {
        renew: Duration::from_millis(500),
        hold: Duration::from_secs(2),
        take_over: HOUR,
    };
    let backend = open(&double, timings).await.unwrap();
    let generation = store(&backend).await.unwrap();
    // The second half of each renewal fails.
    double.fail(ListObjectsV2, Fault::Error(503, "SlowDown"), 999);
    double.fail(DeleteObject, Fault::Silent, 1);
    assert!(is_unrenewed(&delete(&backend, generation).await));
    assert!(is_unrenewed(&store(&backend).await));
    assert!(is_unrenewed(&delete(&backend, generation).await));
    let id = BackendId::from_bytes([1; 16]);
    assert!(is_unrenewed(&backend.write_binding_intent(id).await));
    assert_eq!(backend.size(generation).await.unwrap(), 10);

    double.heal();
    let renewed = async { while is_unrenewed(&delete(&backend, generation).await) {} };
    tokio::time::timeout(WAIT_LIMIT, renewed).await.unwrap();
    assert!(backend.list().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_claim_that_another_process_took_is_lost_for_good() {
    let double = Double::start().await.unwrap();
    let timings = ClaimTimings {
        renew: Duration::from_millis(200),
        hold: HOUR,
        take_over: HOUR,
    };
    let backend = open(&double, timings).await.unwrap();
    double.insert(SECOND, "held by another".into());
    let lost = tokio::time::timeout(WAIT_LIMIT, backend.lost());
    lost.await.unwrap();
    assert!(is_claimed(&store(&backend).await));
}

/// The holder writes its claim just when another process creates the next.
#[tokio::test]
async fn a_holder_that_comes_back_at_the_last_moment_keeps_the_bucket() {
    let double = Double::start().await.unwrap();
    double.insert(FIRST, "held 1".into());
    double.fail(PutObject, Fault::Meanwhile(FIRST, "held 2"), 1);
    assert!(is_claimed(&open(&double, STILL).await));
    assert_eq!(claims(&double), [FIRST]);
}

/// The text tells the operator what is wrong, and the bucket stays as it
/// was.
#[tokio::test]
async fn a_bucket_that_cannot_keep_the_promises_is_refused() {
    let double = Double::start().await.unwrap();
    let versioning = |status| Behaviour {
        versioning: Some(status),
        ..Behaviour::default()
    };
    let unconditional = Behaviour {
        conditions: false,
        ..Behaviour::default()
    };
    let unknown = Some(Fault::Error(501, "NotImplemented"));
    for (behaviour, fault, reason) in [
        (versioning("Enabled"), None, "keeps old versions"),
        (versioning("Suspended"), None, "keeps old versions"),
        (Behaviour::default(), unknown, "does not say"),
        (unconditional, None, "If-None-Match"),
    ] {
        double.behave(behaviour);
        if let Some(fault) = fault {
            double.fail(GetBucketVersioning, fault, 1);
        }
        match open(&double, STILL).await {
            Err(StorageError::Unfit(text)) => assert!(text.contains(reason), "{text}"),
            other => panic!("{reason}: {other:?}"),
        }
        assert!(double.objects().is_empty(), "{reason}");
    }
}
