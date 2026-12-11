//! The filesystem backend on its own: crash safety, path safety and range
//! reads.

mod common;

use common::TempDir;
use ws_storage::{FsBackend, GenerationId, StagedWriter, StorageBackend, StorageError};

async fn backend() -> (TempDir, FsBackend) {
    let dir = TempDir::new();
    let backend = FsBackend::open(dir.path()).await.unwrap();
    (dir, backend)
}

async fn store(backend: &FsBackend, bytes: &[u8]) -> GenerationId {
    let generation = GenerationId::random().unwrap();
    let mut writer = backend.create(generation).await.unwrap();
    writer.append(bytes).await.unwrap();
    writer.make_durable().await.unwrap();
    generation
}

#[tokio::test]
async fn a_crash_before_durability_leaves_only_a_temporary_file() {
    let (dir, backend) = backend().await;
    let generation = GenerationId::random().unwrap();
    let mut writer = backend.create(generation).await.unwrap();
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
    backend.delete(generation).await.unwrap();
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
    assert!(backend.create(generation).await.is_err());
    let staged = GenerationId::random().unwrap();
    let _writer = backend.create(staged).await.unwrap();
    assert!(backend.create(staged).await.is_err());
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
    backend.delete(a).await.unwrap();
    backend.delete(a).await.unwrap();
    assert!(backend.read_range(a, 0, 1).await.is_err());
    assert_eq!(backend.read_range(b, 0, 10).await.unwrap(), b"same bytes");
    backend
        .delete(GenerationId::random().unwrap())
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
    assert!(backend.create(staged).await.is_err());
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
