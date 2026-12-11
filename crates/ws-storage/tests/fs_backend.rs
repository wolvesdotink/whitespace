//! The filesystem backend on its own: crash safety, path safety and range
//! reads.

// Every test here uses the filesystem backend, which is Unix only.
#![cfg(unix)]

mod common;

use common::TempDir;
use ws_storage::{FsBackend, GenerationId, StagedWriter, StorageBackend, StorageError};

async fn backend() -> (TempDir, FsBackend) {
    let dir = TempDir::new();
    let backend = FsBackend::open(dir.path()).await.unwrap();
    (dir, backend)
}

/// Creates a staged generation under its fence.
async fn create(
    backend: &FsBackend,
    generation: GenerationId,
) -> Result<<FsBackend as StorageBackend>::Writer, StorageError> {
    let fence = backend.fence(generation).await?;
    backend.create(generation, fence).await
}

/// Deletes a generation under its fence.
async fn delete(backend: &FsBackend, generation: GenerationId) -> Result<(), StorageError> {
    let fence = backend.fence(generation).await?;
    backend.delete(generation, fence).await
}

async fn store(backend: &FsBackend, bytes: &[u8]) -> GenerationId {
    let generation = GenerationId::random().unwrap();
    let mut writer = create(backend, generation).await.unwrap();
    writer.append(bytes).await.unwrap();
    writer.make_durable().await.unwrap();
    generation
}

#[tokio::test]
async fn a_crash_before_durability_leaves_only_a_temporary_file() {
    let (dir, backend) = backend().await;
    let generation = GenerationId::random().unwrap();
    let mut writer = create(&backend, generation).await.unwrap();
    writer.append(b"partial bytes").await.unwrap();
    // The process dies here: the writer is dropped without make_durable.
    drop(writer);

    let staged = dir
        .path()
        .join("staging")
        .join(format!("{generation}.part"));
    assert!(staged.exists());
    assert!(
        !dir.path()
            .join("objects")
            .join(generation.to_text())
            .exists()
    );
    // The partial bytes are never readable under the final name.
    assert!(matches!(
        backend.read_range(generation, 0, 1).await,
        Err(StorageError::MissingGeneration(_))
    ));
    // Recovery sees the temporary file and deletes it.
    assert_eq!(backend.list().await.unwrap(), vec![generation]);
    delete(&backend, generation).await.unwrap();
    assert!(!staged.exists());
    assert!(backend.list().await.unwrap().is_empty());
}

#[tokio::test]
async fn durable_bytes_survive_reopening() {
    let (dir, backend) = backend().await;
    let generation = store(&backend, b"some object bytes").await;
    drop(backend);
    let backend = FsBackend::open(dir.path()).await.unwrap();
    assert_eq!(
        backend.read_range(generation, 0, 17).await.unwrap(),
        b"some object bytes"
    );
    assert_eq!(backend.list().await.unwrap(), vec![generation]);
    assert!(
        std::fs::read_dir(dir.path().join("staging"))
            .unwrap()
            .next()
            .is_none()
    );
}

#[tokio::test]
async fn range_reads_at_the_edges() {
    let (_dir, backend) = backend().await;
    let bytes: Vec<u8> = (0..=255u8).collect();
    let generation = store(&backend, &bytes).await;
    assert_eq!(backend.size(generation).await.unwrap(), 256);
    assert!(matches!(
        backend.size(GenerationId::random().unwrap()).await,
        Err(StorageError::MissingGeneration(_))
    ));
    assert_eq!(backend.read_range(generation, 0, 1).await.unwrap(), [0]);
    assert_eq!(backend.read_range(generation, 255, 1).await.unwrap(), [255]);
    assert_eq!(backend.read_range(generation, 0, 256).await.unwrap(), bytes);
    assert_eq!(backend.read_range(generation, 256, 0).await.unwrap(), b"");
    // Past the end is an error, never a short read.
    assert!(backend.read_range(generation, 255, 2).await.is_err());
    assert!(backend.read_range(generation, 256, 1).await.is_err());
    assert!(backend.read_range(generation, u64::MAX, 1).await.is_err());
}

#[tokio::test]
async fn a_generation_cannot_be_created_twice() {
    let (_dir, backend) = backend().await;
    let generation = store(&backend, b"first").await;
    assert!(create(&backend, generation).await.is_err());
    let staged = GenerationId::random().unwrap();
    let _writer = create(&backend, staged).await.unwrap();
    assert!(create(&backend, staged).await.is_err());
    assert_eq!(
        backend.read_range(generation, 0, 5).await.unwrap(),
        b"first"
    );
}

#[tokio::test]
async fn delete_is_by_generation_and_idempotent() {
    let (_dir, backend) = backend().await;
    let a = store(&backend, b"same bytes").await;
    let b = store(&backend, b"same bytes").await;
    delete(&backend, a).await.unwrap();
    delete(&backend, a).await.unwrap();
    assert!(backend.read_range(a, 0, 1).await.is_err());
    assert_eq!(backend.read_range(b, 0, 10).await.unwrap(), b"same bytes");
    delete(&backend, GenerationId::random().unwrap())
        .await
        .unwrap();
}

#[tokio::test]
async fn list_ignores_files_the_provider_did_not_write() {
    let (dir, backend) = backend().await;
    let generation = store(&backend, b"x").await;
    let objects = dir.path().join("objects");
    for name in [
        "README",
        "00112233445566778899AABBCCDDEEFF",
        "00112233445566778899aabbccddeeff.part",
        "..",
    ] {
        let _ = std::fs::write(objects.join(name), b"foreign");
    }
    std::fs::write(dir.path().join("staging").join("abc.part"), b"foreign").unwrap();
    assert_eq!(backend.list().await.unwrap(), vec![generation]);
}

#[cfg(unix)]
#[tokio::test]
async fn reads_never_follow_a_symbolic_link() {
    let (dir, backend) = backend().await;
    let secret = dir.path().join("outside");
    std::fs::write(&secret, b"not an object").unwrap();
    let generation = GenerationId::random().unwrap();
    std::os::unix::fs::symlink(
        &secret,
        dir.path().join("objects").join(generation.to_text()),
    )
    .unwrap();
    assert!(matches!(
        backend.read_range(generation, 0, 3).await,
        Err(StorageError::MissingGeneration(_))
    ));
    // Creating a staged file never follows a planted link either.
    let staged = GenerationId::random().unwrap();
    std::os::unix::fs::symlink(
        &secret,
        dir.path().join("staging").join(format!("{staged}.part")),
    )
    .unwrap();
    assert!(create(&backend, staged).await.is_err());
    assert_eq!(std::fs::read(&secret).unwrap(), b"not an object");
}

#[cfg(unix)]
#[tokio::test]
async fn a_backend_directory_that_is_a_link_is_refused() {
    let dir = TempDir::new();
    let elsewhere = TempDir::new();
    std::os::unix::fs::symlink(elsewhere.path(), dir.path().join("objects")).unwrap();
    assert!(FsBackend::open(dir.path()).await.is_err());
}

#[test]
fn generation_ids_are_the_only_path_input() {
    for hostile in ["../../etc/passwd", "/etc/passwd", "a/b", "", "."] {
        assert!(GenerationId::from_text(hostile).is_none());
    }
    let id = GenerationId::random().unwrap();
    assert!(
        id.to_text()
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    );
}

#[tokio::test]
async fn the_root_must_exist() {
    let dir = TempDir::new();
    let missing = dir.path().join("missing");
    assert!(FsBackend::open(&missing).await.is_err());
    assert!(!missing.exists());
    // In an existing root, the backend makes its two directories.
    FsBackend::open(dir.path()).await.unwrap();
    assert!(dir.path().join("staging").is_dir());
    assert!(dir.path().join("objects").is_dir());
}

#[tokio::test]
async fn a_directory_swapped_for_a_link_after_open_is_never_followed() {
    let (dir, backend) = backend().await;
    let generation = store(&backend, b"stored bytes").await;
    // Someone with write access to the root moves `objects` away and puts
    // a link to a directory of their own in its place.
    let planted = TempDir::new();
    std::fs::write(planted.path().join(generation.to_text()), b"planted").unwrap();
    std::fs::rename(dir.path().join("objects"), dir.path().join("moved")).unwrap();
    std::os::unix::fs::symlink(planted.path(), dir.path().join("objects")).unwrap();

    // The backend still reads from the directory it opened.
    assert_eq!(
        backend.read_range(generation, 0, 12).await.unwrap(),
        b"stored bytes"
    );
    let other = store(&backend, b"new bytes").await;
    assert!(dir.path().join("moved").join(other.to_text()).exists());
    assert!(!planted.path().join(other.to_text()).exists());
    assert_eq!(backend.list().await.unwrap().len(), 2);
}

#[tokio::test]
async fn a_file_swapped_after_open_for_something_else_is_refused() {
    let (dir, backend) = backend().await;
    let outside = dir.path().join("outside");
    std::fs::write(&outside, b"not an object").unwrap();
    let objects = dir.path().join("objects");

    // A link in place of a stored file.
    let linked = store(&backend, b"stored").await;
    std::fs::remove_file(objects.join(linked.to_text())).unwrap();
    std::os::unix::fs::symlink(&outside, objects.join(linked.to_text())).unwrap();
    assert!(matches!(
        backend.read_range(linked, 0, 3).await,
        Err(StorageError::MissingGeneration(_))
    ));

    // A directory in place of a stored file.
    let replaced = store(&backend, b"stored").await;
    std::fs::remove_file(objects.join(replaced.to_text())).unwrap();
    std::fs::create_dir(objects.join(replaced.to_text())).unwrap();
    assert!(matches!(
        backend.read_range(replaced, 0, 3).await,
        Err(StorageError::MissingGeneration(_))
    ));
}

#[tokio::test]
async fn a_publish_never_replaces_a_published_generation() {
    let (dir, backend) = backend().await;
    let generation = GenerationId::random().unwrap();
    let staging = dir.path().join("staging");
    let staged = staging.join(format!("{generation}.part"));

    // Two creates of one id both pass: the first staged file is out of
    // the way while the second create checks.
    let mut first = create(&backend, generation).await.unwrap();
    first.append(b"first").await.unwrap();
    std::fs::rename(&staged, staging.join("aside")).unwrap();
    let mut second = create(&backend, generation).await.unwrap();
    second.append(b"second").await.unwrap();
    second.make_durable().await.unwrap();

    // The first publish finds the final name taken and fails.
    std::fs::rename(staging.join("aside"), &staged).unwrap();
    assert!(first.make_durable().await.is_err());
    assert_eq!(
        backend.read_range(generation, 0, 6).await.unwrap(),
        b"second"
    );
    delete(&backend, generation).await.unwrap();
    assert!(backend.list().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_staged_file_replaced_after_create_is_never_published() {
    let (dir, backend) = backend().await;
    let generation = GenerationId::random().unwrap();
    let staged = dir
        .path()
        .join("staging")
        .join(format!("{generation}.part"));
    let mut writer = create(&backend, generation).await.unwrap();
    writer.append(b"the bytes the upload wrote").await.unwrap();
    // Another regular file takes the staging name while the writer still
    // holds its own file open.
    std::fs::remove_file(&staged).unwrap();
    std::fs::write(&staged, b"other bytes").unwrap();

    assert!(writer.make_durable().await.is_err());
    // Nothing is left under the final name, and nothing is readable.
    assert!(
        !dir.path()
            .join("objects")
            .join(generation.to_text())
            .exists()
    );
    assert!(matches!(
        backend.size(generation).await,
        Err(StorageError::MissingGeneration(_))
    ));
    // The replacement stays staged, where a delete by generation id
    // removes it.
    delete(&backend, generation).await.unwrap();
    assert!(backend.list().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_root_takes_one_backend_at_a_time() {
    let (dir, backend) = backend().await;
    let clone = backend.clone();
    // A second backend on the same root fails while the first lives, in
    // this process as in any other: its fences would not see the first.
    match FsBackend::open(dir.path()).await {
        Err(StorageError::Io { source, .. }) => {
            assert_eq!(source.kind(), std::io::ErrorKind::WouldBlock);
        }
        other => panic!("a second backend opened the root: {other:?}"),
    }
    // A clone shares the first one and keeps the root.
    drop(backend);
    assert!(FsBackend::open(dir.path()).await.is_err());
    // Once every clone is gone, the root opens again, as after a restart.
    drop(clone);
    FsBackend::open(dir.path()).await.unwrap();
}

#[tokio::test]
async fn a_claim_keeps_the_root_after_the_last_backend_handle_is_gone() {
    let (dir, backend) = backend().await;
    let (claim, _released) = backend.claim().unwrap();
    drop(backend);
    // The guard of the claim still holds the root.
    match FsBackend::open(dir.path()).await {
        Err(StorageError::Io { source, .. }) => {
            assert_eq!(source.kind(), std::io::ErrorKind::WouldBlock);
        }
        other => panic!("the root opened while a claim on it was held: {other:?}"),
    }
    drop(claim);
    let reopened = FsBackend::open(dir.path()).await.unwrap();
    reopened.claim().unwrap();
}

#[tokio::test]
async fn a_fence_excludes_every_other_holder_of_its_generation() {
    let (_dir, backend) = backend().await;
    let generation = GenerationId::random().unwrap();
    let held = backend.fence(generation).await.unwrap();
    // A timeout of zero polls the wait once: it would take a free fence.
    let again = tokio::time::timeout(std::time::Duration::ZERO, backend.fence(generation));
    assert!(again.await.is_err(), "the fence was taken twice");
    drop(held);
    let fence = backend.fence(generation).await.unwrap();
    // A fence works only for its own generation.
    let other = GenerationId::random().unwrap();
    assert!(backend.create(other, fence).await.is_err());
    assert!(backend.list().await.unwrap().is_empty());
}

#[test]
fn a_fence_stays_held_until_a_dropped_creation_ran() {
    // One blocking thread, which the test keeps busy, so the job of the
    // creation waits in the queue while its future is dropped.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let (dir, backend) = backend().await;
        let (busy_tx, busy_rx) = std::sync::mpsc::channel::<()>();
        let busy = tokio::task::spawn_blocking(move || busy_rx.recv().unwrap());

        let generation = GenerationId::random().unwrap();
        let fence = backend.fence(generation).await.unwrap();
        // A timeout of zero polls the creation once, which queues its job,
        // and then drops the future.
        let dropped =
            tokio::time::timeout(std::time::Duration::ZERO, backend.create(generation, fence));
        assert!(dropped.await.is_err(), "the creation ran at once");
        // The queued job owns the fence.
        let again = tokio::time::timeout(std::time::Duration::ZERO, backend.fence(generation));
        assert!(
            again.await.is_err(),
            "the fence was free before the job ran"
        );

        busy_tx.send(()).unwrap();
        busy.await.unwrap();
        // Once the job ran, the fence is free and the file exists, for a
        // deletion under the fence to remove.
        let fence = backend.fence(generation).await.unwrap();
        let staged = dir
            .path()
            .join("staging")
            .join(format!("{generation}.part"));
        assert!(staged.exists());
        backend.delete(generation, fence).await.unwrap();
        assert!(!staged.exists());
    });
}

#[tokio::test]
async fn a_fence_works_only_on_the_backend_that_issued_it() {
    let (dir_a, a) = backend().await;
    let (dir_b, b) = backend().await;
    let generation = GenerationId::random().unwrap();
    // The same generation id in both roots: a staged file in A, a
    // published one in B.
    drop(create(&a, generation).await.unwrap());
    let in_b = store(&b, b"bytes of root b").await;

    // A fence of A is refused by B, for a creation and for a deletion,
    // and changes nothing there.
    let fence = a.fence(generation).await.unwrap();
    assert!(b.create(generation, fence).await.is_err());
    let fence = a.fence(in_b).await.unwrap();
    assert!(b.delete(in_b, fence).await.is_err());
    assert_eq!(b.read_range(in_b, 0, 4).await.unwrap(), b"byte");
    assert_eq!(b.list().await.unwrap(), vec![in_b]);
    // A clone of A takes the fences of A.
    let fence = a.fence(generation).await.unwrap();
    a.clone().delete(generation, fence).await.unwrap();
    assert!(a.list().await.unwrap().is_empty());
    assert!(common::files(dir_a.path()).staging.is_empty());
    assert!(dir_b.path().join("objects").join(in_b.to_text()).exists());
}
