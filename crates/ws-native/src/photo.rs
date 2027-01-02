//! A photo as AVIF, from its pixels: the file that the hub takes, with about a
//! quarter fewer bytes than the JPEG at the same look.
//!
//! libaom encodes it, which is C and built into this library by
//! `libaom/build.sh`. It sees the pixels of the person's own photo and never a
//! file. `ws-avif` writes the file around what it answers, and refuses an
//! answer in another form. Why this encoder and these settings:
//! `docs/decisions/0017-modern-photo-formats.md`, section 5.

use std::mem;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use ws_ffi::ErrorCode;

use crate::{Result, failed};

/// The most bytes of an ICC profile: `Limits::DEFAULT` of `ws-imaging`, by
/// which the hub refuses a photo with a larger one.
pub const PHOTO_PROFILE_MAX: usize = 64 << 10;

/// One photo at a time. Each takes up to four threads and 100 MB.
static ENCODER: Mutex<()> = Mutex::new(());

type Ended = core::result::Result<Vec<u8>, ErrorCode>;

/// A photo on its way to an AVIF, on threads of its own at low priority.
#[derive(uniffi::Object)]
pub struct PhotoEncoding(Arc<Shared>);

/// Where a photo is, shared with the thread that encodes it.
struct Shared(Mutex<Step>);

enum Step {
    /// It has its pixels until its turn comes.
    Waits(Vec<u8>),
    Runs,
    Ended(Ended),
    /// It was stopped, or its end was taken.
    Over,
}

#[uniffi::export]
impl PhotoEncoding {
    /// Begins with `pixels`, three bytes for red, green and blue each, row by
    /// row, and their ICC profile, empty for sRGB. It waits for the photos that
    /// began before.
    ///
    /// The codes of a refusal: `over_limit` for a side above 2160 pixels or a
    /// profile above 64 KiB, `invalid_input` for pixels that do not fit the
    /// sides, and `media_type_not_supported` from a library that was built
    /// without the encoder, as on a developer's computer.
    #[uniffi::constructor]
    pub fn start(pixels: Vec<u8>, width: u32, height: u32, profile: Vec<u8>) -> Result<Arc<Self>> {
        if width.max(height) > ws_avif::MAX_SIDE || profile.len() > PHOTO_PROFILE_MAX {
            return Err(ErrorCode::OverLimit.into());
        }
        let count = u64::from(width).saturating_mul(height.into());
        let (whole, rest) = pixels.as_chunks::<3>();
        if count == 0 || !rest.is_empty() || u64::try_from(whole.len()) != Ok(count) {
            return Err(ErrorCode::InvalidInput.into());
        }
        if !cfg!(ws_libaom) {
            return Err(ErrorCode::MediaTypeNotSupported.into());
        }
        let shared = Arc::new(Shared(Mutex::new(Step::Waits(pixels))));
        let encoding = Arc::new(Self(Arc::clone(&shared)));
        let work = move || {
            let _turn = ENCODER.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(pixels) = shared.begin() else { return };
            let work = || encode(pixels, width, height, &profile);
            // The app waits for an end, also after a mistake here.
            let ended = catch_unwind(AssertUnwindSafe(work)).unwrap_or(Err(ErrorCode::Unexpected));
            shared.end(ended);
        };
        let named = thread::Builder::new().name("ws-photo".into());
        named.spawn(work).map_err(failed)?;
        Ok(encoding)
    }

    /// The file, once it is done, and `None` until then. It gives the file away,
    /// so after that it is `None` again, as after a stop. `unexpected` if the
    /// encoder failed.
    pub fn take(&self) -> Result<Option<Vec<u8>>> {
        let mut step = self.0.step();
        match mem::replace(&mut *step, Step::Over) {
            Step::Ended(ended) => Ok(Some(ended?)),
            other => {
                *step = other;
                Ok(None)
            }
        }
    }

    /// Frees its pixels, if it has not begun, and then it never does, or its
    /// file. One in the encoder goes on to its end, as libaom has no way to
    /// break it off, and is then dropped.
    pub fn stop(&self) {
        *self.0.step() = Step::Over;
    }
}

impl Drop for PhotoEncoding {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Shared {
    fn step(&self) -> MutexGuard<'_, Step> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The pixels, unless it was stopped.
    fn begin(&self) -> Option<Vec<u8>> {
        let mut step = self.step();
        let Step::Waits(pixels) = &mut *step else {
            return None;
        };
        let pixels = mem::take(pixels);
        *step = Step::Runs;
        Some(pixels)
    }

    fn end(&self, ended: Ended) {
        let mut step = self.step();
        if matches!(*step, Step::Runs) {
            *step = Step::Ended(ended);
        }
    }
}

fn encode(pixels: Vec<u8>, width: u32, height: u32, profile: &[u8]) -> Ended {
    let planes = ws_avif::planes(width, height, pixels.as_chunks().0);
    drop(pixels);
    let threads = thread::available_parallelism().map_or(1, |cores| cores.get().min(4));
    let stream = crate::libaom::encode(&planes, width, height, threads);
    let file = stream.and_then(|stream| ws_avif::file(&stream, width, height, profile));
    file.ok_or(ErrorCode::Unexpected)
}
