//! The native library of the iOS and Android app.
//!
//! It carries the UniFFI interface of `ws-ffi` and adds what only a phone
//! has: storage under two keys that the platform protects, one for the root
//! key and one for the device key and the files. The app's Swift and Kotlin
//! code reads them from the Keychain or unwraps them with the Android
//! Keystore and hands them over through [`entry`]: the second one to
//! [`unlock`] as the app starts, together with the folder for the files, and
//! the first one to [`hand_root`] each time, for one use. No function here
//! gives JavaScript these keys, nor the stored form of a root key or a device
//! key unless it is sealed.
//!
//! The root key has a storage key of its own so that it can go alone: once
//! the platform deleted that key, no copy of the sealed root key opens, also
//! none left behind on the flash, and the device key still does.
//!
//! Every failure carries an [`ErrorCode`], so the app has one set of codes.
//! Sealed bytes that do not open are `state_corrupt`, as damaged stored
//! forms are in `ws-ffi`. A store that is not unlocked and a file that
//! cannot be read or written are `unexpected`: neither says that a stored
//! key is damaged.
//!
//! [`PieceServer`] hands the pieces of a video or a sound to the platform's
//! player, and only pieces that match their content id. [`CleanCopy`] writes
//! the clean copy of a picked video, which the app sends. [`PhotoEncoding`]
//! makes the AVIF of a photo.
//!
//! # Unsafe code
//!
//! The workspace forbids it. [`entry`] needs it, because Swift and Kotlin
//! call C symbols, and so does `libaom.rs`, which calls the encoder of photos.
//! So this crate denies it instead and lifts that in these two. The
//! code that UniFFI's macros generate here and in `ws-ffi` is unsafe too;
//! rustc does not apply the lint to what another crate's macro expands to.

// Bytes from strangers reach this crate. In code outside tests, no index,
// slice, arithmetic, cast or call in the lists of clippy.toml may panic or
// wrap: use get, checked_*, try_from and iterators. See docs/engineering.md,
// "Types that refuse wrong states".
#![cfg_attr(
    not(test),
    warn(
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::string_slice,
        clippy::disallowed_methods,
        clippy::disallowed_macros
    )
)]

mod copy;
mod entry;
mod libaom;
mod photo;
mod player;
mod rows;

use std::fmt;
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};

use ws_crypto::SymmetricKey;
use ws_ffi::{
    ClientError, ErrorCode, ExportRequest, PhraseFault, PostDraft, RootKey, Session, SignedPost,
};
use zeroize::{Zeroize, Zeroizing};

pub use copy::{
    CleanCopy, CopyState, close_picked, hold_picked, remove_left_copies, remove_picker_copy,
};
pub use photo::{PHOTO_PROFILE_MAX, PhotoEncoding};
pub use player::PieceServer;

uniffi::setup_scaffolding!();

const ROOT_KEY: &str = "root key";
const DEVICE_KEY: &str = "device key";

/// An error of this crate: the code of a [`ClientError`]. A type of its own,
/// because the TypeScript generator does not import the error of another
/// crate.
#[derive(Debug, uniffi::Object)]
#[uniffi::export(Display)]
pub struct Failure(ErrorCode);

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for Failure {}

impl<E: Into<ClientError>> From<E> for Failure {
    fn from(error: E) -> Self {
        Self(error.into().code())
    }
}

type Result<T> = core::result::Result<T, Failure>;

/// The device's storage.
struct Vault {
    device: SymmetricKey,
    /// Here from [`hand_root`] until its one use.
    root: Option<SymmetricKey>,
    folder: PathBuf,
}

static VAULT: RwLock<Option<Vault>> = RwLock::new(None);

/// Opens the storage for this process, or replaces its keys: `device` seals
/// all but the root key. The folder must exist, private to the app and left
/// out of backups. Not in the UniFFI interface.
pub fn unlock(device: &[u8; 32], folder: PathBuf) {
    let vault = Vault {
        device: SymmetricKey::from_random_bytes(device),
        root: None,
        folder,
    };
    *VAULT.write().unwrap_or_else(PoisonError::into_inner) = Some(vault);
}

/// Gives the key that seals the root key, for the next [`seal_root_key`] or
/// [`open_root_key`] alone, which drops it. Returns whether the storage was
/// open to take it. Not in the UniFFI interface.
#[must_use]
pub fn hand_root(root: &[u8; 32]) -> bool {
    let mut vault = VAULT.write().unwrap_or_else(PoisonError::into_inner);
    let Some(vault) = vault.as_mut() else {
        return false;
    };
    vault.root = Some(SymmetricKey::from_random_bytes(root));
    true
}

/// The key of [`hand_root`], which is gone from the storage with this, also
/// if what follows fails.
fn take_root() -> Result<SymmetricKey> {
    let mut vault = VAULT.write().unwrap_or_else(PoisonError::into_inner);
    let root = vault.as_mut().and_then(|vault| vault.root.take());
    Ok(root.ok_or(ErrorCode::Unexpected)?)
}

/// Drops the storage keys. Until [`unlock`] nothing is sealed or opened, so
/// while the platform replaces a key nothing is sealed under the old one.
#[uniffi::export]
pub fn lock() {
    *VAULT.write().unwrap_or_else(PoisonError::into_inner) = None;
}

fn with_vault<T>(run: impl FnOnce(&Vault) -> Result<T>) -> Result<T> {
    let vault = VAULT.read().unwrap_or_else(PoisonError::into_inner);
    run(vault.as_ref().ok_or(ErrorCode::Unexpected)?)
}

fn failed(_: std::io::Error) -> Failure {
    Failure(ErrorCode::Unexpected)
}

/// Seals `plain`. The purpose is authenticated, so bytes sealed for one do
/// not open as another.
fn seal(key: &SymmetricKey, purpose: &str, plain: &[u8]) -> Result<Vec<u8>> {
    Ok(key.seal(plain, purpose.as_bytes())?)
}

fn open(key: &SymmetricKey, purpose: &str, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let opened = key.open(sealed, purpose.as_bytes());
    Ok(Zeroizing::new(opened.map_err(|_| ErrorCode::StateCorrupt)?))
}

impl Vault {
    /// Names that start with a dot are the platform code's (`VaultModule.kt`).
    fn path(&self, name: &str) -> Result<PathBuf> {
        let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '.';
        if name.is_empty() || name.starts_with('.') || !name.chars().all(plain) {
            return Err(ErrorCode::InvalidInput.into());
        }
        Ok(self.folder.join(name))
    }
}

/// Makes a rename or a removal in `folder` last through a power loss.
fn sync_folder(folder: &Path) -> Result<()> {
    File::open(folder)
        .and_then(|folder| folder.sync_all())
        .map_err(failed)
}

/// The content of the file `name`, or `None` if there is none.
#[uniffi::export]
pub fn read_file(name: &str) -> Result<Option<Vec<u8>>> {
    with_vault(|vault| match fs::read(vault.path(name)?) {
        Ok(sealed) => Ok(Some(open(&vault.device, name, &sealed)?.to_vec())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(failed(error)),
    })
}

/// Replaces the content of the file `name`, or removes it for `None`. A crash
/// leaves the old content or the new one.
#[uniffi::export]
pub fn write_file(name: &str, content: Option<Vec<u8>>) -> Result<()> {
    let content = content.map(Zeroizing::new);
    with_vault(|vault| {
        let path = vault.path(name)?;
        if let Some(content) = content {
            // No name passed in holds a tilde, so this is no other file.
            let next = vault.folder.join(format!("~{name}"));
            let sealed = seal(&vault.device, name, &content)?;
            File::create(&next)
                .and_then(|mut file| file.write_all(&sealed).and_then(|()| file.sync_all()))
                .and_then(|()| fs::rename(&next, &path))
                .map_err(failed)?;
        } else {
            match fs::remove_file(&path) {
                Err(error) if error.kind() != ErrorKind::NotFound => return Err(failed(error)),
                _ => {}
            }
        }
        sync_folder(&vault.folder)
    })
}

/// The stored form of a root key, sealed for this device.
#[uniffi::export]
pub fn seal_root_key(key: &RootKey) -> Result<Vec<u8>> {
    let stored = Zeroizing::new(key.export_for_device_storage());
    seal(&take_root()?, ROOT_KEY, &stored)
}

/// Loads a root key from what [`seal_root_key`] returned.
#[uniffi::export]
pub fn open_root_key(sealed: &[u8]) -> Result<Arc<RootKey>> {
    let stored = open(&take_root()?, ROOT_KEY, sealed)?;
    Ok(Arc::new(RootKey::restore(&stored)?))
}

/// What a text is as a recovery phrase: exactly one of the two is set. Not a
/// `Result`, for the reason [`Failure`] gives.
#[derive(uniffi::Record)]
pub struct PhraseReading {
    /// The root key of the phrase.
    pub key: Option<Arc<RootKey>>,
    /// Why the text is no phrase.
    pub fault: Option<PhraseFault>,
}

/// [`RootKey::from_phrase`]. The buffer that held the phrase is wiped.
#[uniffi::export]
pub fn read_phrase(mut phrase: String) -> PhraseReading {
    let reading = RootKey::from_phrase(&phrase);
    phrase.zeroize();
    PhraseReading {
        fault: reading.as_ref().err().copied(),
        key: reading.ok().map(Arc::new),
    }
}

/// [`RootKey::phrase`] in ASCII. Bytes, so that JavaScript can wipe its copy;
/// UniFFI frees the buffer they cross in without a wipe.
#[uniffi::export]
pub fn write_phrase(key: &RootKey) -> Vec<u8> {
    key.phrase().as_bytes().to_vec()
}

/// The stored form of a session, sealed for this device.
#[uniffi::export]
pub fn seal_session(session: &Session) -> Result<Vec<u8>> {
    let stored = Zeroizing::new(session.export_for_device_storage()?);
    with_vault(|vault| seal(&vault.device, DEVICE_KEY, &stored))
}

/// Loads a session from what [`seal_session`] returned.
#[uniffi::export]
pub fn open_session(sealed: &[u8], hub_root_key: &[u8]) -> Result<Arc<Session>> {
    let stored = with_vault(|vault| open(&vault.device, DEVICE_KEY, sealed))?;
    Ok(Arc::new(Session::restore(&stored, hub_root_key)?))
}

/// [`Session::sign_post`] with an owned manifest: UniFFI has no optional
/// slice.
#[uniffi::export]
pub fn sign_post(
    session: &Session,
    draft: &PostDraft,
    manifest: Option<Vec<u8>>,
    created_at: u64,
) -> Result<SignedPost> {
    Ok(session.sign_post(draft, manifest.as_deref(), created_at)?)
}

/// Every error code, so the TypeScript side can check its list.
#[uniffi::export]
pub fn error_codes() -> Vec<String> {
    ErrorCode::ALL.iter().map(ToString::to_string).collect()
}

/// The media type codes the hub accepts for originals.
#[uniffi::export]
pub fn hub_image_types() -> Vec<u16> {
    ws_ffi::HUB_IMAGE_TYPES.to_vec()
}

/// The largest original, in bytes, the hub accepts.
#[uniffi::export]
pub fn hub_image_max_bytes() -> u64 {
    ws_ffi::HUB_IMAGE_MAX_BYTES
}

/// 32 bytes from the platform's secure random source, which Hermes does not
/// offer to JavaScript.
#[uniffi::export]
pub fn random_bytes() -> Result<Vec<u8>> {
    Ok(ws_crypto::random_bytes::<32>()?.to_vec())
}

/// [`ExportRequest::open`], whose wiped buffer UniFFI cannot return: the
/// bundle leaves in one that is freed without a wipe.
#[uniffi::export]
pub fn open_export(
    request: &ExportRequest,
    signature: &str,
    sealed: Vec<u8>,
    verification_time: u64,
) -> Result<Vec<u8>> {
    let sealed = Zeroizing::new(sealed);
    let bundle = request.open(signature, &sealed, verification_time)?;
    Ok(bundle.to_vec())
}
