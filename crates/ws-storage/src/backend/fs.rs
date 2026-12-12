//! A backend on a local filesystem. Unix only.

use std::io::ErrorKind;
use std::os::fd::OwnedFd;
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use rustix::fs::{AtFlags, CWD, Dir, FileType, Mode, OFlags};
use rustix::io::Errno;
use tokio::fs::File;
use tokio::io::AsyncWriteExt;

use super::{ClaimReleased, ClaimSignal, StagedWriter, StorageBackend};
use crate::state::{BackendBinding, Inventory};
use crate::{BackendId, GenerationId, StorageError};

const STAGING_DIR: &str = "staging";
const OBJECTS_DIR: &str = "objects";
const STAGING_SUFFIX: &str = ".part";
/// The file in the root that holds the directory's [`BackendId`].
const INSTANCE_FILE: &str = "instance";
/// The file in the root that holds the binding intent: the instance id a
/// binding picked, written before the provider state records it.
const INTENT_FILE: &str = "instance.binding";
/// Where a new binding intent is written before it is renamed into place.
const INTENT_TEMP: &str = "instance.binding.part";

/// Stores each generation as one file under a root directory.
///
/// Layout: `staging/<generation>.part` while an upload writes, and
/// `objects/<generation>` once the bytes are durable. Every file name is
/// the 32-digit hex form of a [`GenerationId`] the provider picked, so no
/// path is ever built from request input.
///
/// # Directory handles
///
/// [`open`](Self::open) opens `staging` and `objects` once and keeps the
/// two directory handles. Every later operation names a file relative to
/// one of them, so a directory that is renamed or replaced by a link after
/// `open` is never followed. Files are opened with `O_NOFOLLOW`, and a
/// read checks on the opened descriptor that it is a regular file, so a
/// link or a special file in place of a generation reads as a missing
/// generation. Nothing checks a path and then opens it again.
///
/// # Crash safety
///
/// A staged file is created with `O_CREAT | O_EXCL`. Making it durable
/// syncs the file, publishes it under its final name with a hard link,
/// which fails if that name exists, checks that the final name holds the
/// inode the writer synced, and syncs `objects`; then it unlinks the
/// staged name and syncs `staging`. The writer keeps its descriptor open
/// until then. If the staging name held another file at the link, the
/// publish removes the final name again and fails. So a crash leaves the staged file,
/// the complete final file, or both names of the same complete file,
/// never a partial file under the final name, and a publish never replaces
/// a file another publish made. The filesystem must support hard links.
///
/// # Exclusive control
///
/// The provider needs exclusive control of `staging` and `objects`: no
/// other process may create, rename or delete entries in them. The checks
/// above keep a planted link from being followed and a replaced staged
/// file from being published, but they cannot make bytes that someone
/// else changes under a final name stay as published.
///
/// Only one backend object may use a root at a time, in one process.
/// [`open`](Self::open) takes an exclusive `flock` on the root directory,
/// without waiting, and keeps it for the backend's lifetime: until the
/// last clone is dropped. A second `open` of the same root, in this
/// process or another, fails while the first backend lives. Share one
/// backend by cloning it; one provider at a time can use it, see the
/// claim below.
///
/// # Fences
///
/// Because one backend object owns the root, the fences of the
/// [`StorageBackend`] contract live in this process: a fixed array of
/// Tokio mutexes, one picked by a hash of the generation id. Two
/// generations that share a mutex only wait for each other. A fence is
/// an owned guard of its mutex. [`create`](StorageBackend::create) and
/// [`delete`](StorageBackend::delete) move it into the blocking job that
/// creates or unlinks, so it stays held until that job ended, even if the
/// future that awaits the job is dropped.
/// [`try_fence`](StorageBackend::try_fence) takes the mutex only if it is
/// free. A fence names the mutex it guards, so `create` and `delete`
/// refuse a fence that another backend object issued, or that belongs to
/// another generation.
///
/// # The provider claim
///
/// The state of [`claim`](StorageBackend::claim) lives with the directory
/// handles, which every clone shares. So a provider that claimed the
/// backend keeps every other provider off it, also one built on a clone.
/// The claim and every blocking job that starts while it is held share
/// one hold of it, and the claim is released when the last of them drops
/// the hold. A blocking job keeps running after the future that awaits it
/// is dropped, even after its runtime shut down, and holds the directory
/// handles and maybe a fence, so it keeps the claim until it returns.
///
/// The root must exist when the backend opens, and making its own entry
/// in its parent durable is the operator's job. The backend creates
/// `staging` and `objects` in it if they are missing, and syncs the root
/// before it reports ready.
///
/// Blocking file operations run on Tokio's blocking pool.
#[derive(Debug, Clone)]
pub struct FsBackend {
    dirs: Arc<Dirs>,
}

/// How many mutexes the fences of a backend share.
const FENCES: usize = 64;

#[derive(Debug)]
struct Dirs {
    /// The root, locked with `flock` for the backend's lifetime. Closing
    /// the descriptor releases the lock.
    root: OwnedFd,
    staging: OwnedFd,
    objects: OwnedFd,
    fences: Box<[Arc<tokio::sync::Mutex<()>>]>,
    /// The hold of the current claim, see [`FsClaim`]. The claim is held
    /// while this upgrades.
    claim: Mutex<Weak<ClaimHold>>,
    /// Runs at the start of every blocking job of a creation. Tests only.
    #[cfg(test)]
    create_gate: Mutex<Option<CreateGate>>,
}

impl Dirs {
    /// A share of the hold of the current claim, if one is held, for a
    /// blocking job to keep until it returns.
    fn hold(&self) -> Option<Arc<ClaimHold>> {
        self.claim
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .upgrade()
    }
}

/// What keeps a claim held: the claim and every blocking job that started
/// while it was held own a share. Dropping the last share drops the
/// signal, which ends the wait of [`ClaimReleased`].
#[derive(Debug)]
struct ClaimHold {
    _signal: ClaimSignal,
}

/// A test hook run at the start of every blocking job of a creation.
#[cfg(test)]
#[derive(Clone)]
struct CreateGate(Arc<dyn Fn() + Send + Sync>);

#[cfg(test)]
impl std::fmt::Debug for CreateGate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CreateGate")
    }
}

/// The fence of one generation of an [`FsBackend`], see the
/// [`StorageBackend`] contract. Held until dropped.
#[derive(Debug)]
pub struct FsFence {
    generation: GenerationId,
    _guard: tokio::sync::OwnedMutexGuard<()>,
}

impl FsFence {
    fn new(generation: GenerationId, guard: tokio::sync::OwnedMutexGuard<()>) -> Self {
        Self {
            generation,
            _guard: guard,
        }
    }

    /// Fails unless this is the fence of `generation` that the backend of
    /// `dirs`, or a clone of it, issued: it guards that backend's mutex of
    /// the generation.
    fn check(&self, dirs: &Dirs, generation: GenerationId) -> Result<(), StorageError> {
        let mutex = tokio::sync::OwnedMutexGuard::mutex(&self._guard);
        if self.generation != generation {
            Err(StorageError::Io {
                what: "the fence belongs to another generation",
                source: ErrorKind::InvalidInput.into(),
            })
        } else if !Arc::ptr_eq(mutex, &dirs.fences[fence_slot(generation)]) {
            Err(StorageError::Io {
                what: "the fence belongs to another backend",
                source: ErrorKind::InvalidInput.into(),
            })
        } else {
            Ok(())
        }
    }
}

/// The claim of one provider on an [`FsBackend`] and its clones, see
/// [`StorageBackend::claim`]. Dropping it releases the claim once every
/// blocking job that started while it was held returned. The guard also
/// keeps the root locked, so the root cannot be opened again while the guard
/// lives, even after the last backend handle is gone.
#[derive(Debug)]
pub struct FsClaim {
    _hold: Arc<ClaimHold>,
    _dirs: Arc<Dirs>,
}

/// Which fence mutex `generation` uses.
fn fence_slot(generation: GenerationId) -> usize {
    let folded = generation.as_bytes().iter().fold(0usize, |acc, byte| {
        acc.wrapping_mul(31).wrapping_add(usize::from(*byte))
    });
    folded % FENCES
}

impl FsBackend {
    /// Opens a backend under `root`, which must be an existing directory.
    /// Creates `staging` and `objects` in it if they are missing.
    ///
    /// # Errors
    ///
    /// [`StorageError::Io`] if `root` does not exist or is not a
    /// directory, if another backend holds it (kind
    /// [`ErrorKind::WouldBlock`]), if a directory cannot be created, or if
    /// `staging` or `objects` exists and is not a directory, for example a
    /// symbolic link.
    pub async fn open(root: impl AsRef<Path>) -> Result<Self, StorageError> {
        let root = root.as_ref().to_path_buf();
        let dirs = blocking(None, move || open_dirs(&root)).await?;
        Ok(Self {
            dirs: Arc::new(dirs),
        })
    }

    /// Runs `gate` at the start of every blocking job of a creation, with
    /// the fence held and before the file exists. Tests only.
    #[cfg(test)]
    pub(crate) fn gate_creates(&self, gate: impl Fn() + Send + Sync + 'static) {
        *self
            .dirs
            .create_gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(CreateGate(Arc::new(gate)));
    }
}

impl FsBackend {
    /// The instance id of this directory, or `None` if it has none yet.
    /// [`PgStateStore::claim`](crate::PgStateStore::claim) binds it to the
    /// provider state.
    ///
    /// # Errors
    ///
    /// [`StorageError::Io`] if the file cannot be read, and
    /// [`StorageError::Corrupt`] if it does not hold exactly 16 bytes.
    pub async fn instance_id(&self) -> Result<Option<BackendId>, StorageError> {
        let dirs = Arc::clone(&self.dirs);
        blocking(None, move || read_id(&dirs, INSTANCE_FILE)).await
    }

    /// The binding intent of this directory: the instance id that a
    /// binding in progress picked, written here before the provider state
    /// records it, or `None`.
    ///
    /// # Errors
    ///
    /// As [`instance_id`](Self::instance_id).
    pub async fn binding_intent(&self) -> Result<Option<BackendId>, StorageError> {
        let dirs = Arc::clone(&self.dirs);
        blocking(None, move || read_id(&dirs, INTENT_FILE)).await
    }

    /// Writes `id` as the binding intent of this directory, durably,
    /// replacing an intent an earlier binding left. The id is written to a
    /// temporary file and synced, renamed over the intent name, and the
    /// root is synced.
    ///
    /// # Errors
    ///
    /// [`StorageError::Io`] if the directory has an instance id already or
    /// a file operation fails.
    pub async fn write_binding_intent(&self, id: BackendId) -> Result<(), StorageError> {
        let dirs = Arc::clone(&self.dirs);
        blocking(None, move || {
            if read_id(&dirs, INSTANCE_FILE)?.is_some() {
                return Err(StorageError::Io {
                    what: "the backend directory has an instance id",
                    source: ErrorKind::AlreadyExists.into(),
                });
            }
            unlink_if_present(&dirs.root, INTENT_TEMP.to_owned())?;
            let file = rustix::fs::openat(
                &dirs.root,
                INTENT_TEMP,
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::RUSR | Mode::WUSR,
            )
            .map_err(io("create backend binding intent"))?;
            let file = std::fs::File::from(file);
            file.write_all_at(id.as_bytes(), 0)
                .map_err(StorageError::io("write backend binding intent"))?;
            file.sync_all()
                .map_err(StorageError::io("sync backend binding intent"))?;
            rustix::fs::renameat(&dirs.root, INTENT_TEMP, &dirs.root, INTENT_FILE)
                .map_err(io("name backend binding intent"))?;
            rustix::fs::fsync(&dirs.root).map_err(io("sync backend root"))
        })
        .await
    }

    /// Makes `id` the instance id of this directory, durably. If the
    /// directory has no instance id, its binding intent must be `id`: a
    /// hard link from the intent name installs the instance name, which
    /// fails if that name exists. If it has the instance id `id` already,
    /// for example after a crash between the link and the sync, nothing is
    /// linked. Either way the root is synced while the intent still
    /// exists, then the intent is removed and the root synced again, so a
    /// successful return means the instance id is durable.
    ///
    /// # Errors
    ///
    /// [`StorageError::Io`] if the directory has another instance id, has
    /// neither the instance id nor the intent `id`, or a file operation
    /// fails.
    pub async fn install_instance_id(&self, id: BackendId) -> Result<(), StorageError> {
        let dirs = Arc::clone(&self.dirs);
        blocking(None, move || {
            match read_id(&dirs, INSTANCE_FILE)? {
                Some(found) if found == id => {}
                Some(_) => {
                    return Err(StorageError::Io {
                        what: "the backend directory has another instance id",
                        source: ErrorKind::AlreadyExists.into(),
                    });
                }
                None => {
                    if read_id(&dirs, INTENT_FILE)? != Some(id) {
                        return Err(StorageError::Io {
                            what: "the backend directory holds no binding intent for this id",
                            source: ErrorKind::NotFound.into(),
                        });
                    }
                    rustix::fs::linkat(
                        &dirs.root,
                        INTENT_FILE,
                        &dirs.root,
                        INSTANCE_FILE,
                        AtFlags::empty(),
                    )
                    .map_err(io("name backend instance id"))?;
                }
            }
            rustix::fs::fsync(&dirs.root).map_err(io("sync backend root"))?;
            unlink_if_present(&dirs.root, INTENT_FILE.to_owned())?;
            rustix::fs::fsync(&dirs.root).map_err(io("sync backend root"))
        })
        .await
    }

    /// Writes `id` as this directory's instance id, durably: the binding
    /// intent first, then the instance id.
    ///
    /// # Errors
    ///
    /// [`StorageError::Io`] if the directory has an instance id already or
    /// a file operation fails.
    pub async fn write_instance_id(&self, id: BackendId) -> Result<(), StorageError> {
        self.write_binding_intent(id).await?;
        self.install_instance_id(id).await
    }

    /// Gives this directory a new random instance id, durably, and
    /// returns it.
    ///
    /// # Errors
    ///
    /// As [`write_instance_id`](Self::write_instance_id), and
    /// [`StorageError::Randomness`] if the random source fails.
    pub async fn create_instance_id(&self) -> Result<BackendId, StorageError> {
        let id = BackendId::random()?;
        self.write_instance_id(id).await?;
        Ok(id)
    }

    /// The generations this directory holds: those published under their
    /// final name in `objects`, and those that only have a staged copy in
    /// `staging`. Names only: [`published_len`](Self::published_len)
    /// checks what a name holds.
    ///
    /// # Errors
    ///
    /// [`StorageError::Io`] if a directory cannot be read.
    pub async fn inventory(&self) -> Result<Inventory, StorageError> {
        let dirs = Arc::clone(&self.dirs);
        blocking(None, move || {
            let read = |dir: &OwnedFd, suffix: &str| -> Result<Vec<GenerationId>, StorageError> {
                let mut out = Vec::new();
                let entries = Dir::read_from(dir).map_err(io("list generations"))?;
                for entry in entries {
                    let entry = entry.map_err(io("list generations"))?;
                    let Ok(name) = entry.file_name().to_str() else {
                        continue;
                    };
                    if let Some(generation) =
                        name.strip_suffix(suffix).and_then(GenerationId::from_text)
                    {
                        out.push(generation);
                    }
                }
                out.sort_unstable();
                Ok(out)
            };
            let published = read(&dirs.objects, "")?;
            let staged = read(&dirs.staging, STAGING_SUFFIX)?
                .into_iter()
                .filter(|g| published.binary_search(g).is_err())
                .collect();
            Ok(Inventory { published, staged })
        })
        .await
    }

    /// The length of the published file of `generation`, or `None` if the
    /// final name holds no regular file: it is missing, a link, a
    /// directory or another special file. The same check as a download's,
    /// without following a link.
    ///
    /// # Errors
    ///
    /// [`StorageError::Io`] if the file cannot be inspected.
    pub async fn published_len(
        &self,
        generation: GenerationId,
    ) -> Result<Option<u64>, StorageError> {
        let dirs = Arc::clone(&self.dirs);
        blocking(None, move || match open_object(&dirs, generation) {
            Ok(file) => file
                .metadata()
                .map(|meta| Some(meta.len()))
                .map_err(StorageError::io("inspect generation")),
            Err(StorageError::MissingGeneration(_)) => Ok(None),
            Err(error) => Err(error),
        })
        .await
    }
}

/// Reads the 16-byte id in the root file `name`, or `None` if it is
/// missing.
fn read_id(dirs: &Dirs, name: &'static str) -> Result<Option<BackendId>, StorageError> {
    let file = match rustix::fs::openat(
        &dirs.root,
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(file) => std::fs::File::from(file),
        Err(Errno::NOENT) => return Ok(None),
        Err(e) => return Err(io("open backend instance id")(e)),
    };
    let mut bytes = [0u8; 17];
    let mut len = 0;
    loop {
        let read = file
            .read_at(&mut bytes[len..], len as u64)
            .map_err(StorageError::io("read backend instance id"))?;
        if read == 0 || len + read == bytes.len() {
            len += read;
            break;
        }
        len += read;
    }
    BackendId::from_slice(&bytes[..len]).map(Some)
}

impl BackendBinding for FsBackend {
    async fn instance_id(&self) -> Result<Option<BackendId>, StorageError> {
        FsBackend::instance_id(self).await
    }

    async fn binding_intent(&self) -> Result<Option<BackendId>, StorageError> {
        FsBackend::binding_intent(self).await
    }

    async fn write_binding_intent(&self, id: BackendId) -> Result<(), StorageError> {
        FsBackend::write_binding_intent(self, id).await
    }

    async fn install_instance_id(&self, id: BackendId) -> Result<(), StorageError> {
        FsBackend::install_instance_id(self, id).await
    }

    async fn inventory(&self) -> Result<Inventory, StorageError> {
        FsBackend::inventory(self).await
    }

    async fn published_len(&self, generation: GenerationId) -> Result<Option<u64>, StorageError> {
        FsBackend::published_len(self, generation).await
    }
}

fn open_dirs(root: &Path) -> Result<Dirs, StorageError> {
    let root = rustix::fs::openat(
        CWD,
        root,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(io("open backend root"))?;
    // One backend object per root: the fences live in that object.
    rustix::fs::flock(&root, rustix::fs::FlockOperation::NonBlockingLockExclusive).map_err(
        |e| match e {
            Errno::WOULDBLOCK => StorageError::Io {
                what: "another backend holds the backend root",
                source: ErrorKind::WouldBlock.into(),
            },
            e => io("lock backend root")(e),
        },
    )?;
    let open_child = |name: &str| -> Result<OwnedFd, StorageError> {
        match rustix::fs::mkdirat(&root, name, Mode::RWXU) {
            Ok(()) | Err(Errno::EXIST) => {}
            Err(e) => return Err(io("create backend directory")(e)),
        }
        rustix::fs::openat(
            &root,
            name,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|e| match e {
            // A link, or anything else that is not a directory.
            Errno::LOOP | Errno::NOTDIR | Errno::MLINK => StorageError::Io {
                what: "backend directory is not a directory",
                source: ErrorKind::InvalidInput.into(),
            },
            e => io("open backend directory")(e),
        })
    };
    let staging = open_child(STAGING_DIR)?;
    let objects = open_child(OBJECTS_DIR)?;
    // Makes the entries of `staging` and `objects` durable.
    rustix::fs::fsync(&root).map_err(io("sync backend root"))?;
    Ok(Dirs {
        root,
        staging,
        objects,
        fences: (0..FENCES)
            .map(|_| Arc::new(tokio::sync::Mutex::new(())))
            .collect(),
        claim: Mutex::new(Weak::new()),
        #[cfg(test)]
        create_gate: Mutex::new(None),
    })
}

/// Writes one staged generation of an [`FsBackend`].
#[derive(Debug)]
pub struct FsWriter {
    generation: GenerationId,
    file: File,
    dirs: Arc<Dirs>,
}

impl StorageBackend for FsBackend {
    type Writer = FsWriter;
    type Fence = FsFence;
    type Claim = FsClaim;

    fn claim(&self) -> Result<(FsClaim, ClaimReleased), StorageError> {
        let mut claim = self
            .dirs
            .claim
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if claim.upgrade().is_some() {
            return Err(StorageError::BackendClaimed);
        }
        let signal = ClaimSignal::new();
        let released = signal.released();
        let hold = Arc::new(ClaimHold { _signal: signal });
        *claim = Arc::downgrade(&hold);
        Ok((
            FsClaim {
                _hold: hold,
                _dirs: Arc::clone(&self.dirs),
            },
            released,
        ))
    }

    async fn fence(&self, generation: GenerationId) -> Result<FsFence, StorageError> {
        let mutex = Arc::clone(&self.dirs.fences[fence_slot(generation)]);
        Ok(FsFence::new(generation, mutex.lock_owned().await))
    }

    fn try_fence(&self, generation: GenerationId) -> Result<Option<FsFence>, StorageError> {
        let mutex = Arc::clone(&self.dirs.fences[fence_slot(generation)]);
        Ok(mutex
            .try_lock_owned()
            .ok()
            .map(|guard| FsFence::new(generation, guard)))
    }

    async fn create(
        &self,
        generation: GenerationId,
        fence: FsFence,
    ) -> Result<FsWriter, StorageError> {
        fence.check(&self.dirs, generation)?;
        let dirs = Arc::clone(&self.dirs);
        #[cfg(test)]
        let gate = self
            .dirs
            .create_gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let file = blocking(self.dirs.hold(), move || {
            // Held until the file exists or the creation failed, even if
            // nobody awaits this job any more.
            let _fence = fence;
            #[cfg(test)]
            if let Some(gate) = gate {
                (gate.0)();
            }
            match rustix::fs::statat(
                &dirs.objects,
                object_name(generation),
                AtFlags::SYMLINK_NOFOLLOW,
            ) {
                Ok(_) => {
                    return Err(StorageError::Io {
                        what: "generation exists",
                        source: ErrorKind::AlreadyExists.into(),
                    });
                }
                Err(Errno::NOENT) => {}
                Err(e) => return Err(io("inspect generation")(e)),
            }
            let fd = rustix::fs::openat(
                &dirs.staging,
                staging_name(generation),
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::RUSR | Mode::WUSR,
            )
            .map_err(io("create staged generation"))?;
            Ok(std::fs::File::from(fd))
        })
        .await?;
        Ok(FsWriter {
            generation,
            file: File::from_std(file),
            dirs: Arc::clone(&self.dirs),
        })
    }

    async fn read_range(
        &self,
        generation: GenerationId,
        offset: u64,
        len: usize,
    ) -> Result<Vec<u8>, StorageError> {
        let dirs = Arc::clone(&self.dirs);
        blocking(dirs.hold(), move || {
            let file = open_object(&dirs, generation)?;
            let mut out = vec![0u8; len];
            file.read_exact_at(&mut out, offset)
                .map_err(StorageError::io("read generation"))?;
            Ok(out)
        })
        .await
    }

    async fn size(&self, generation: GenerationId) -> Result<u64, StorageError> {
        let dirs = Arc::clone(&self.dirs);
        blocking(dirs.hold(), move || {
            let file = open_object(&dirs, generation)?;
            let meta = file
                .metadata()
                .map_err(StorageError::io("inspect generation"))?;
            Ok(meta.len())
        })
        .await
    }

    async fn delete(&self, generation: GenerationId, fence: FsFence) -> Result<(), StorageError> {
        fence.check(&self.dirs, generation)?;
        let dirs = Arc::clone(&self.dirs);
        blocking(dirs.hold(), move || {
            // Held until the unlinks ended, even if nobody awaits this job
            // any more.
            let _fence = fence;
            // The staged name goes first. A publish that still runs links
            // the staged name to the final one: once the staged name is
            // gone it fails, and a final name it made before is removed
            // next.
            unlink_if_present(&dirs.staging, staging_name(generation))?;
            unlink_if_present(&dirs.objects, object_name(generation))?;
            rustix::fs::fsync(&dirs.staging).map_err(io("sync directory"))?;
            rustix::fs::fsync(&dirs.objects).map_err(io("sync directory"))
        })
        .await
    }

    async fn list(&self) -> Result<Vec<GenerationId>, StorageError> {
        let dirs = Arc::clone(&self.dirs);
        blocking(dirs.hold(), move || {
            let mut out = Vec::new();
            for (dir, suffix) in [(&dirs.objects, ""), (&dirs.staging, STAGING_SUFFIX)] {
                let entries = Dir::read_from(dir).map_err(io("list generations"))?;
                for entry in entries {
                    let entry = entry.map_err(io("list generations"))?;
                    let Ok(name) = entry.file_name().to_str() else {
                        continue;
                    };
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
        })
        .await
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
        // The descriptor stays open through the publish, so that the
        // published file can be checked to be the one this writer synced.
        let file = self.file.into_std().await;
        let (generation, dirs) = (self.generation, self.dirs);
        blocking(dirs.hold(), move || {
            match rustix::fs::linkat(
                &dirs.staging,
                staging_name(generation),
                &dirs.objects,
                object_name(generation),
                AtFlags::empty(),
            ) {
                Ok(()) => {}
                // Record removal or restart recovery deleted the staged
                // file while this upload still wrote to it.
                Err(Errno::NOENT) => return Err(StorageError::MissingGeneration(generation)),
                // Never replace a final file another publish made.
                Err(e) => return Err(io("publish staged generation")(e)),
            }
            // The link published whatever the staging name held at that
            // moment. If that is not this writer's file, the name was
            // replaced after `create`: take the publish back.
            if !published_is(&dirs, generation, &file)? {
                unlink_if_present(&dirs.objects, object_name(generation))?;
                rustix::fs::fsync(&dirs.objects).map_err(io("sync directory"))?;
                return Err(StorageError::Io {
                    what: "the staged file was replaced before it was published",
                    source: ErrorKind::InvalidData.into(),
                });
            }
            rustix::fs::fsync(&dirs.objects).map_err(io("sync directory"))?;
            unlink_if_present(&dirs.staging, staging_name(generation))?;
            rustix::fs::fsync(&dirs.staging).map_err(io("sync directory"))
        })
        .await
    }
}

fn staging_name(generation: GenerationId) -> String {
    format!("{}{STAGING_SUFFIX}", generation.to_text())
}

fn object_name(generation: GenerationId) -> String {
    generation.to_text()
}

/// Opens the final file of a generation for reading, without following a
/// link, and checks on the descriptor that it is a regular file.
fn open_object(dirs: &Dirs, generation: GenerationId) -> Result<std::fs::File, StorageError> {
    // O_NONBLOCK keeps a FIFO planted at the name from blocking the open.
    // It changes nothing for a regular file.
    let fd = match rustix::fs::openat(
        &dirs.objects,
        object_name(generation),
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        // Missing, or a symbolic link (ELOOP on Linux, EMLINK on some
        // BSDs).
        Err(Errno::NOENT | Errno::LOOP | Errno::MLINK) => {
            return Err(StorageError::MissingGeneration(generation));
        }
        Err(e) => return Err(io("open generation")(e)),
    };
    let stat = rustix::fs::fstat(&fd).map_err(io("inspect generation"))?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return Err(StorageError::MissingGeneration(generation));
    }
    Ok(std::fs::File::from(fd))
}

/// Whether the file published under the final name of `generation` is
/// `file`: the same device and inode. Opens the final name relative to the
/// objects directory handle, without following a link.
fn published_is(
    dirs: &Dirs,
    generation: GenerationId,
    file: &std::fs::File,
) -> Result<bool, StorageError> {
    let published = match rustix::fs::openat(
        &dirs.objects,
        object_name(generation),
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        // A cleanup deleted the generation right after the link.
        Err(Errno::NOENT) => return Err(StorageError::MissingGeneration(generation)),
        Err(Errno::LOOP | Errno::MLINK) => return Ok(false),
        Err(e) => return Err(io("open published generation")(e)),
    };
    let published = rustix::fs::fstat(&published).map_err(io("inspect generation"))?;
    let written = rustix::fs::fstat(file).map_err(io("inspect generation"))?;
    Ok(published.st_dev == written.st_dev && published.st_ino == written.st_ino)
}

fn unlink_if_present(dir: &OwnedFd, name: String) -> Result<(), StorageError> {
    match rustix::fs::unlinkat(dir, name, AtFlags::empty()) {
        Ok(()) | Err(Errno::NOENT) => Ok(()),
        Err(e) => Err(io("delete generation")(e)),
    }
}

fn io(what: &'static str) -> impl FnOnce(Errno) -> StorageError {
    move |errno| StorageError::Io {
        what,
        source: errno.into(),
    }
}

/// Runs blocking file operations on Tokio's blocking pool. The job keeps
/// `hold`, a share of the hold of the claim, until it returns, also when
/// nobody awaits it any more.
async fn blocking<T, F>(hold: Option<Arc<ClaimHold>>, f: F) -> Result<T, StorageError>
where
    F: FnOnce() -> Result<T, StorageError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(move || {
        // Dropped after `f` and everything it owns, such as a fence.
        let _hold = hold;
        f()
    })
    .await
    .map_err(|_| StorageError::Task)?
}
