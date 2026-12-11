//! A backend on a local filesystem.

use std::io::{ErrorKind, SeekFrom};
use std::path::{Path, PathBuf};

use tokio::fs::{self, File, OpenOptions};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

use super::{StagedWriter, StorageBackend};
use crate::{GenerationId, StorageError};

const STAGING_DIR: &str = "staging";
const OBJECTS_DIR: &str = "objects";
const STAGING_SUFFIX: &str = ".part";

/// Stores each generation as one file under a root directory.
///
/// Layout: `staging/<generation>.part` while an upload writes, and
/// `objects/<generation>` once the bytes are durable. Every file name is
/// the 32-digit hex form of a [`GenerationId`] the provider picked, so no
/// path is ever built from request input.
///
/// Crash safety: a staged file is created with `O_CREAT | O_EXCL`, which
/// never follows a symbolic link. Making it durable fsyncs the file, renames
/// it into `objects/` and fsyncs both directories, so a crash leaves
/// either the temporary file or the complete final file, never a partial
/// file under the final name. Reads open only regular files under
/// `objects/` and refuse a symbolic link.
#[derive(Debug, Clone)]
pub struct FsBackend {
    staging: PathBuf,
    objects: PathBuf,
}

impl FsBackend {
    /// Opens or creates a backend under `root`.
    ///
    /// # Errors
    ///
    /// [`StorageError::Io`] if a directory cannot be created, or if
    /// `staging` or `objects` under `root` exists and is not a directory,
    /// for example a symbolic link.
    pub async fn open(root: impl AsRef<Path>) -> Result<Self, StorageError> {
        let root = root.as_ref();
        let staging = root.join(STAGING_DIR);
        let objects = root.join(OBJECTS_DIR);
        for dir in [&staging, &objects] {
            fs::create_dir_all(dir)
                .await
                .map_err(StorageError::io("create backend directory"))?;
            let meta = fs::symlink_metadata(dir)
                .await
                .map_err(StorageError::io("inspect backend directory"))?;
            if !meta.is_dir() {
                return Err(StorageError::Io {
                    what: "backend directory is not a directory",
                    source: ErrorKind::InvalidInput.into(),
                });
            }
        }
        sync_dir(root).await?;
        Ok(Self { staging, objects })
    }

    fn staging_path(&self, generation: GenerationId) -> PathBuf {
        self.staging
            .join(format!("{}{STAGING_SUFFIX}", generation.to_text()))
    }

    fn object_path(&self, generation: GenerationId) -> PathBuf {
        self.objects.join(generation.to_text())
    }
}

/// Writes one staged generation of an [`FsBackend`].
#[derive(Debug)]
pub struct FsWriter {
    generation: GenerationId,
    file: File,
    staging_path: PathBuf,
    object_path: PathBuf,
    staging_dir: PathBuf,
    objects_dir: PathBuf,
}

impl StorageBackend for FsBackend {
    type Writer = FsWriter;

    async fn create(&self, generation: GenerationId) -> Result<FsWriter, StorageError> {
        let object_path = self.object_path(generation);
        if fs::symlink_metadata(&object_path).await.is_ok() {
            return Err(StorageError::Io {
                what: "generation exists",
                source: ErrorKind::AlreadyExists.into(),
            });
        }
        let staging_path = self.staging_path(generation);
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staging_path)
            .await
            .map_err(StorageError::io("create staged generation"))?;
        Ok(FsWriter {
            generation,
            file,
            staging_path,
            object_path,
            staging_dir: self.staging.clone(),
            objects_dir: self.objects.clone(),
        })
    }

    async fn read_range(
        &self,
        generation: GenerationId,
        offset: u64,
        len: usize,
    ) -> Result<Vec<u8>, StorageError> {
        let path = self.object_path(generation);
        match fs::symlink_metadata(&path).await {
            Ok(meta) if meta.is_file() => {}
            Ok(_) => return Err(StorageError::MissingGeneration(generation)),
            Err(e) if e.kind() == ErrorKind::NotFound => {
                return Err(StorageError::MissingGeneration(generation));
            }
            Err(e) => return Err(StorageError::io("inspect generation")(e)),
        }
        let mut file = match File::open(&path).await {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                return Err(StorageError::MissingGeneration(generation));
            }
            Err(e) => return Err(StorageError::io("open generation")(e)),
        };
        file.seek(SeekFrom::Start(offset))
            .await
            .map_err(StorageError::io("seek generation"))?;
        let mut out = vec![0u8; len];
        file.read_exact(&mut out)
            .await
            .map_err(StorageError::io("read generation"))?;
        Ok(out)
    }

    async fn delete(&self, generation: GenerationId) -> Result<(), StorageError> {
        remove_if_present(&self.object_path(generation)).await?;
        remove_if_present(&self.staging_path(generation)).await?;
        sync_dir(&self.objects).await?;
        sync_dir(&self.staging).await
    }

    async fn list(&self) -> Result<Vec<GenerationId>, StorageError> {
        let mut out = Vec::new();
        for (dir, suffix) in [(&self.objects, ""), (&self.staging, STAGING_SUFFIX)] {
            let mut entries = fs::read_dir(dir)
                .await
                .map_err(StorageError::io("list generations"))?;
            while let Some(entry) = entries
                .next_entry()
                .await
                .map_err(StorageError::io("list generations"))?
            {
                let name = entry.file_name();
                let Some(name) = name.to_str() else { continue };
                let Some(stem) = name.strip_suffix(suffix) else {
                    continue;
                };
                if let Some(generation) = GenerationId::from_text(stem) {
                    out.push(generation);
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        Ok(out)
    }
}

impl StagedWriter for FsWriter {
    async fn append(&mut self, bytes: &[u8]) -> Result<(), StorageError> {
        self.file
            .write_all(bytes)
            .await
            .map_err(StorageError::io("write staged generation"))
    }

    async fn make_durable(mut self) -> Result<(), StorageError> {
        self.file
            .flush()
            .await
            .map_err(StorageError::io("flush staged generation"))?;
        self.file
            .sync_all()
            .await
            .map_err(StorageError::io("sync staged generation"))?;
        drop(self.file);
        match fs::rename(&self.staging_path, &self.object_path).await {
            Ok(()) => {}
            // Record removal or restart recovery deleted the staged file
            // while this upload still wrote to it.
            Err(e) if e.kind() == ErrorKind::NotFound => {
                return Err(StorageError::MissingGeneration(self.generation));
            }
            Err(e) => return Err(StorageError::io("rename staged generation")(e)),
        }
        sync_dir(&self.objects_dir).await?;
        sync_dir(&self.staging_dir).await
    }
}

async fn remove_if_present(path: &Path) -> Result<(), StorageError> {
    match fs::remove_file(path).await {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(StorageError::io("delete generation")(e)),
    }
}

/// Makes the directory entries of `dir` durable.
async fn sync_dir(dir: &Path) -> Result<(), StorageError> {
    File::open(dir)
        .await
        .map_err(StorageError::io("open directory"))?
        .sync_all()
        .await
        .map_err(StorageError::io("sync directory"))
}
