//! The interface to the objects the hub derives from an original, such as
//! the segments and playlists of a video (sections 7.2 and 9.2 of
//! `docs/protocol/storage.md`), for the job in `video.rs` that
//! makes them.
//!
//! The job stores each object with [`store_derived`], in any order, and
//! then records all of them with [`attach_derivation`]. Both may run any
//! number of times: a job that was cut off starts again from the first
//! object and ends in the same state. The upload hold keeps an object that
//! no derivation names yet for six hours, and then the provider removes it.
//! The bytes count to the account that posts, first by that hold and then
//! by the lease of its manifest.

use std::fmt;
use std::io::{self, Write};

use tokio::runtime::Handle;
use tokio::sync::mpsc::{self, Sender};
use ws_core::AppState;
use ws_crypto::ContentHasher;
use ws_protocol::{AccountId, ContentId, MediaType, ObjectEntry, ObjectRole};

use crate::error::{Code, Failure};
use crate::hosted::HostedMedia;
use crate::nodes::Nodes;
use crate::store::{Attach, Hub, Made, end_made};

/// The most bytes one piece on its way to the provider holds.
const PIECE: usize = 64 * 1024;

/// Pieces that wait for the provider at once.
const WAITING_PIECES: usize = 2;

/// Why a derived object or a preview was not stored or a derivation not
/// attached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DerivationError {
    /// The hub or its hosted provider refused:
    ///
    /// - `storage_full` or `rate_limited` for an account at its limits,
    /// - `account_deleted`,
    /// - `delisted` for an object or an original on the delist list,
    /// - `manifest_not_found` for a manifest the hub does not serve,
    /// - `objects_missing` if the provider does not hold every object, or one
    ///   was not stored as derived from this original: the job stores them
    ///   again,
    /// - `over_limit` for an object larger than its role allows,
    /// - `hosted_storage_off` and `unavailable`.
    Refused(Code),
    /// Something failed. The text is for the log and names no account.
    Failed(String),
}

impl fmt::Display for DerivationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(code) => write!(f, "refused: {}", code.as_str()),
            Self::Failed(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for DerivationError {}

impl From<Failure> for DerivationError {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Refused { code, .. } => Self::Refused(code),
            Failure::Database(err) => Self::Failed(ws_core::loggable_database_error(&err)),
            Failure::Problem(_) | Failure::SignInRequired => {
                Self::Failed("another module refused".to_owned())
            }
            Failure::Storage(why) => Self::Failed(why),
            Failure::Internal(why) => Self::Failed(why.to_owned()),
        }
    }
}

/// Counts and hashes the bytes of an object, and stops the writer past
/// `most` bytes.
struct Measure {
    hasher: ContentHasher,
    size: u64,
    most: u64,
}

impl Write for Measure {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.hasher.update(bytes);
        self.size = self
            .size
            .saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
        if self.size > self.most {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Hands the bytes of an object to the provider, piece by piece, and waits
/// while the provider is behind.
struct Pieces(Sender<Vec<u8>>);

impl Write for Pieces {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let piece = bytes.get(..PIECE).unwrap_or(bytes);
        // A closed channel means the provider stopped, and its answer says
        // why.
        self.0
            .blocking_send(piece.to_vec())
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
        Ok(piece.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Stores an object that the hub derived from the original `source`, for a
/// manifest of `account`, at the hosted provider, and returns the entry that
/// names it in a derivation.
///
/// `write` writes the bytes of the object, the same each time: it runs
/// twice, first for the size and content id, which the provider checks the
/// upload against, and then for the upload. No more than a few pieces of
/// 64 KiB are in memory at once. The upload takes one of the uploads the
/// account may have at once. Storing an object again changes nothing but
/// the end of its upload hold, which is that of the original at the latest.
///
/// Blocks the thread: call it on one that may block, such as one of
/// [`tokio::task::spawn_blocking`], inside a Tokio runtime.
///
/// # Errors
///
/// [`DerivationError`]. Nothing is stored then.
pub fn store_derived(
    state: &AppState,
    account: AccountId,
    source: &ContentId,
    role: ObjectRole,
    media_type: MediaType,
    write: &dyn Fn(&mut dyn Write) -> io::Result<()>,
) -> Result<ObjectEntry, DerivationError> {
    let entry = measure(role, media_type, write)?;
    upload(state, account, source, &entry, write)?;
    Ok(entry)
}

fn unwritten(err: io::Error) -> DerivationError {
    DerivationError::Failed(format!("a derived object: {err}"))
}

/// The entry of the object that `write` writes, as [`store_derived`] says.
pub(crate) fn measure(
    role: ObjectRole,
    media_type: MediaType,
    write: &dyn Fn(&mut dyn Write) -> io::Result<()>,
) -> Result<ObjectEntry, DerivationError> {
    if role == ObjectRole::Original {
        return Err(Failure::Internal("an original is not a derived object").into());
    }
    let mut measure = Measure {
        hasher: ContentHasher::default(),
        size: 0,
        most: role.max_size(),
    };
    let measured = write(&mut measure);
    if measure.size > measure.most {
        return Err(DerivationError::Refused(Code::OverLimit));
    }
    measured.map_err(unwritten)?;
    let id = ContentId::from_hash(measure.hasher.finalize());
    Ok(
        ObjectEntry::new(id, measure.size, media_type, role, Vec::new())
            .map_err(Failure::protocol)?,
    )
}

/// Stores the object of `entry`, as [`store_derived`] says.
pub(crate) fn upload(
    state: &AppState,
    account: AccountId,
    source: &ContentId,
    entry: &ObjectEntry,
    write: &dyn Fn(&mut dyn Write) -> io::Result<()>,
) -> Result<(), DerivationError> {
    let hub = hub(state)?;
    let runtime = Handle::try_current()
        .map_err(|_| Failure::Internal("a derived object is stored outside a runtime"))?;
    let grant = runtime.block_on(hub.grant_derived(account, source, entry))?;
    let (sender, pieces) = mpsc::channel(WAITING_PIECES);
    let hosted = hub.hosted.clone();
    let upload = runtime.spawn(async move { hosted.storage.store_object(grant, pieces).await });
    let mut out = Pieces(sender);
    let written = write(&mut out);
    // The end of the object, for the provider.
    drop(out);
    let stored = runtime
        .block_on(upload)
        .map_err(|_| Failure::Internal("the upload of a derived object did not end"))?;
    match written {
        Err(err) if err.kind() != io::ErrorKind::BrokenPipe => return Err(unwritten(err)),
        _ => {}
    }
    match stored.map_err(crate::store::storage)? {
        Ok(()) => {
            let ends = end_made(hub.pool, account, *source, entry.id(), Made::Late);
            Ok(runtime.block_on(ends)?)
        }
        Err(code) => Err(refused_upload(code)),
    }
}

/// The error for an upload of the hub's own that the hosted provider refused
/// with `code`.
fn refused_upload(code: &'static str) -> DerivationError {
    match code {
        "delisted" => DerivationError::Refused(Code::Delisted),
        "account_not_served" => DerivationError::Refused(Code::AccountDeleted),
        "rate_limited" => DerivationError::Refused(Code::RateLimited),
        "storage_full" => DerivationError::Refused(Code::StorageFull),
        other => DerivationError::Failed(format!("the provider refused an upload: {other}")),
    }
}

/// Records that the hub derived `objects`, in this order, from the
/// original `source` of the manifest `manifest_id`, in a derivation the hub
/// media key signs, and leases them with the manifest. From then on the
/// objects end with the manifest, unless another manifest names them.
///
/// Takes the place of an earlier derivation of the same original on this
/// manifest, whose objects that nothing else names go once their last
/// lease ends. A manifest without an earlier derivation gets its first one
/// the same way, whenever that is.
///
/// # Errors
///
/// [`DerivationError`]. The manifest keeps the derivation it had.
pub async fn attach_derivation(
    state: &AppState,
    manifest_id: &ContentId,
    source: &ContentId,
    objects: Vec<ObjectEntry>,
) -> Result<(), DerivationError> {
    let signer = state
        .derivation_signer()
        .ok_or(Failure::Internal("the app has no signer of derivations"))?;
    Ok(hub(state)?
        .attach(signer, manifest_id, source, objects, Attach::Always)
        .await?)
}

pub(crate) fn hub(state: &AppState) -> Result<Hub<'_>, Failure> {
    Ok(Hub {
        pool: state.pool(),
        directory: state
            .key_directory()
            .ok_or(Failure::Internal("the app has no key directory"))?,
        accounts: state
            .account_standing()
            .ok_or(Failure::Internal("the app has no account standing"))?,
        nodes: state.extension::<Nodes>(),
        hosted: state.extension::<HostedMedia>().ok_or(Failure::refuse(
            Code::HostedStorageOff,
            "This hub runs without hosted storage.",
        ))?,
    })
}
