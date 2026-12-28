//! The clean copy of a video or of a file of sound, from file to file.
//!
//! `ws-ffi` writes it (`clean.rs`) and asks a host for the two files. Here
//! the host is a thread of its own, because each read and write blocks and
//! the app's JavaScript has only one. The copy is up to 1 GiB, so it lies in
//! a folder of the app, and the app reads it part by part to send it.
//!
//! Its content id is signed before the last byte is sent. So this keeps the
//! hash of every piece as it was written, and gives out no byte of a piece
//! that is another one by now.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use ws_crypto::ContentHash;
use ws_ffi::{CleanFile, CleanVideo, CopyHost, CopyRefusal, clean_sound, clean_video};

use crate::{Result, failed};

/// The names of the copies that this process still wants.
static HELD: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

fn held() -> MutexGuard<'static, BTreeSet<String>> {
    HELD.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The picked files that Android's entry handed over, by their names here.
static PICKED: Mutex<BTreeMap<String, File>> = Mutex::new(BTreeMap::new());

fn picked() -> MutexGuard<'static, BTreeMap<String, File>> {
    PICKED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Keeps an open file that a person picked until [`close_picked`], and
/// answers the name under which [`CleanCopy::start`] finds it. Android gives
/// the app no path to such a file, and may refuse to open it a second time.
/// Not in the UniFFI interface.
pub fn hold_picked(file: File) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let name = format!("picked:{}", NEXT.fetch_add(1, Ordering::Relaxed));
    picked().insert(name.clone(), file);
    name
}

/// Closes the picked file `name`. A copy that reads it goes on.
#[uniffi::export]
pub fn close_picked(name: &str) {
    picked().remove(name);
}

fn open_source(source: &str) -> std::io::Result<File> {
    match picked().get(source) {
        // Both share one position, and `read_at` uses none.
        Some(file) => file.try_clone(),
        None => File::open(source),
    }
}

/// How far a copy is.
#[derive(uniffi::Record)]
pub struct CopyState {
    /// The share of the work that is done, from 0 to 1.
    pub share: f64,
    /// The finished copy of a video.
    pub video: Option<CleanVideo>,
    /// The finished copy of a file of sound.
    pub sound: Option<CleanFile>,
    /// The code of a [`CopyRefusal`], if there is no copy.
    pub refused: Option<String>,
}

enum Made {
    Video(CleanVideo),
    Sound(CleanFile),
}

/// A clean copy, which lies on the disk from [`Self::start`] until
/// [`Self::remove`] or until this object goes. One that is refused goes at
/// once.
#[derive(uniffi::Object)]
pub struct CleanCopy(Arc<Shared>);

struct Shared {
    name: String,
    path: PathBuf,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    removed: bool,
    share: f64,
    made: Option<core::result::Result<Made, CopyRefusal>>,
    /// The copy. Whoever holds it reads this file, whatever stands at its path.
    file: Option<File>,
    /// The end of each piece, and its hash.
    pieces: Vec<(u64, ContentHash)>,
}

#[uniffi::export]
impl CleanCopy {
    /// Begins the copy of `source`, a path or the name of a picked file, in
    /// `folder`, which exists and holds nothing else. `max_duration_secs` is
    /// the longest a video may last, or `None` for the sound of the file alone.
    #[uniffi::constructor]
    pub fn start(source: &str, folder: &str, max_duration_secs: Option<u32>) -> Result<Arc<Self>> {
        let random = ws_crypto::random_bytes::<16>()?;
        let digits: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        // A player on iOS goes by the ending.
        let name = format!("{digits}.mp4");
        let shared = Arc::new(Shared {
            path: Path::new(folder).join(&name),
            name,
            state: Mutex::default(),
        });
        let source = open_source(source);
        held().insert(shared.name.clone());
        let copy = Arc::new(Self(Arc::clone(&shared)));
        thread::Builder::new()
            .spawn(move || shared.copy(source, max_duration_secs))
            .map_err(|error| {
                held().remove(&copy.0.name);
                failed(error)
            })?;
        Ok(copy)
    }

    /// How far it is.
    pub fn state(&self) -> CopyState {
        let state = self.0.state();
        let mut now = CopyState {
            share: state.share,
            video: None,
            sound: None,
            refused: None,
        };
        match &state.made {
            Some(Ok(Made::Video(video))) => now.video = Some(video.clone()),
            Some(Ok(Made::Sound(sound))) => now.sound = Some(sound.clone()),
            Some(Err(refusal)) => now.refused = Some(refusal.as_str().to_owned()),
            None => {}
        }
        now
    }

    /// Where it lies, for a player on this phone.
    pub fn path(&self) -> String {
        self.0.path.to_string_lossy().into_owned()
    }

    /// The `length` bytes of the finished copy from `offset`. `None` if it is
    /// removed, ends before that, or is not what was written any more.
    pub fn read(&self, offset: u64, length: u32) -> Option<Vec<u8>> {
        self.0.read(offset, offset.checked_add(length.into())?)
    }

    /// Stops the work and deletes the copy.
    pub fn remove(&self) {
        let mut state = self.0.state();
        state.removed = true;
        // Else its thread sees it, and deletes the file.
        if state.made.is_some() {
            self.0.delete(&mut state);
        }
    }
}

impl Drop for CleanCopy {
    fn drop(&mut self) {
        self.remove();
    }
}

/// Deletes the copies in `folder` that an earlier run of the app left there,
/// and nothing else: neither a copy that this run holds nor another file. One
/// that cannot be deleted keeps no other, and is the error at the end.
#[uniffi::export]
pub fn remove_left_copies(folder: &str) -> Result<()> {
    // Held, so that no copy begins meanwhile.
    let held = held();
    let mut ended = Ok(());
    for entry in fs::read_dir(folder).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let name = entry.file_name();
        let left = name
            .to_str()
            .is_some_and(|name| is_ours(name) && !held.contains(name));
        if left && let Err(error) = fs::remove_file(entry.path()) {
            ended = Err(failed(error));
        }
    }
    ended
}

/// Deletes the file at `path` if it lies in one of `folders` once every link
/// is followed, as the copy does that a picker made for the app. Any other
/// file may be the person's own and stays.
#[uniffi::export]
pub fn remove_picker_copy(path: &str, folders: &[String]) {
    let Ok(path) = fs::canonicalize(path) else {
        return;
    };
    let within = |folder| fs::canonicalize(folder).is_ok_and(|folder| path.starts_with(folder));
    if folders.iter().any(within) {
        let _ = fs::remove_file(path);
    }
}

fn is_ours(name: &str) -> bool {
    let hexadecimal = |byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    name.strip_suffix(".mp4")
        .is_some_and(|digits| digits.len() == 32 && digits.bytes().all(hexadecimal))
}

fn read_at(file: &File, offset: u64, length: usize) -> Option<Vec<u8>> {
    let mut bytes = vec![0; length];
    file.read_exact_at(&mut bytes, offset).ok()?;
    Some(bytes)
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Deletes the file. Nothing gives it out any more.
    fn delete(&self, state: &mut State) {
        state.file = None;
        state.pieces.clear();
        let _ = fs::remove_file(&self.path);
        held().remove(&self.name);
    }

    fn copy(&self, source: std::io::Result<File>, max_duration_secs: Option<u32>) {
        let target = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&self.path);
        self.write(source, target, max_duration_secs);
    }

    fn write(
        &self,
        source: std::io::Result<File>,
        target: std::io::Result<File>,
        max_duration_secs: Option<u32>,
    ) {
        let work = || {
            let source = source.map_err(|_| CopyRefusal::Unreadable)?;
            // How every MP4, MOV and M4A file starts. Another file is not a damaged one.
            if read_at(&source, 4, 4).is_some_and(|kind| kind != b"ftyp") {
                return Err(CopyRefusal::NoVideoTrack);
            }
            let files = Files {
                shared: self,
                length: source
                    .metadata()
                    .map_err(|_| CopyRefusal::Unreadable)?
                    .len(),
                source,
                target: target.map_err(|_| CopyRefusal::NotWritten)?,
            };
            let made = match max_duration_secs {
                Some(most) => Made::Video(clean_video(&files, most)?),
                None => Made::Sound(clean_sound(&files)?),
            };
            Ok((made, files.target))
        };
        // The app waits for an end, also after a mistake here.
        let ended = catch_unwind(AssertUnwindSafe(work)).unwrap_or(Err(CopyRefusal::Unexpected));
        let mut state = self.state();
        let made = ended.map(|(made, file)| {
            state.file = Some(file);
            state.share = 1.0;
            made
        });
        if made.is_err() || state.removed {
            self.delete(&mut state);
        }
        state.made = Some(made);
    }

    fn read(&self, from: u64, to: u64) -> Option<Vec<u8>> {
        let state = self.state();
        let file = state.file.as_ref()?;
        let mut read = Vec::new();
        let mut start = 0;
        for &(end, hash) in &state.pieces {
            if end > from && start < to {
                let piece = read_at(file, start, usize::try_from(end.checked_sub(start)?).ok()?)?;
                if ContentHash::of(&piece) != hash {
                    return None;
                }
                let place =
                    |at: u64| usize::try_from(at.clamp(start, end).checked_sub(start)?).ok();
                read.extend_from_slice(piece.get(place(from)?..place(to)?)?);
            }
            start = end;
        }
        (u64::try_from(read.len()).ok()? == to.checked_sub(from)?).then_some(read)
    }
}

/// The two files of a copy on its way.
struct Files<'a> {
    shared: &'a Shared,
    source: File,
    length: u64,
    target: File,
}

impl CopyHost for Files<'_> {
    fn source_len(&self) -> u64 {
        self.length
    }

    fn read_source(&self, offset: u64, length: u32) -> Option<Vec<u8>> {
        let mut state = self.shared.state();
        if state.removed {
            return None;
        }
        // The parser goes through the source twice and writes the second time.
        let before = if state.pieces.is_empty() { 0.0 } else { 0.5 };
        let share = before + offset as f64 / self.length.max(1) as f64 / 2.0;
        state.share = state.share.max(share);
        drop(state);
        read_at(&self.source, offset, usize::try_from(length).ok()?)
    }

    fn write_copy(&self, piece: &[u8]) -> bool {
        let hash = ContentHash::of(piece);
        if (&self.target).write_all(piece).is_err() {
            return false;
        }
        let mut state = self.shared.state();
        let start = state.pieces.last().map_or(0, |(end, _)| *end);
        let Some(end) = u64::try_from(piece.len())
            .ok()
            .and_then(|length| start.checked_add(length))
        else {
            return false;
        };
        state.pieces.push((end, hash));
        !state.removed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disk_that_is_full_ends_the_copy_and_deletes_it() {
        let path = std::env::temp_dir().join(format!("ws-native-full-{}", std::process::id()));
        // It has bytes already, and the next ones find no room.
        fs::write(&path, b"a part").unwrap();
        let shared = Shared {
            name: "full".to_owned(),
            path: path.clone(),
            state: Mutex::default(),
        };
        let source = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../ws-video/tests/fixtures/good.mp4"
        );
        let full = OpenOptions::new().write(true).open("/dev/full");
        shared.write(File::open(source), full, Some(600));
        let made = shared.state().made.take();
        assert!(matches!(made, Some(Err(CopyRefusal::NotWritten))));
        assert!(!path.exists());
    }
}
