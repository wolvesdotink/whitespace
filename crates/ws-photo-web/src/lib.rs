//! A photo as AVIF in the browser. `packages/crypto/scripts/build-photo-wasm.sh`
//! builds this crate to a WebAssembly module for WASI, which
//! `packages/crypto/src/webPhoto.worker.ts` runs, one instance for each photo.
//!
//! It is the encoder of the phone apps (`ws-native`) with the settings for the
//! web, and the file is the one of `ws-avif`. The module keeps one buffer: the
//! worker writes pixels into it, and finds the file there afterwards. It gets no
//! function of the browser. A fault in the encoder ends the instance with a trap,
//! and the JPEG goes out. See `docs/decisions/0017-modern-photo-formats.md`.
//!
//! # Unsafe code
//!
//! The workspace forbids it. JavaScript finds the three functions by their plain
//! names, which Rust counts as unsafe, and `libaom.rs` calls C. No code here reads
//! through a pointer.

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
#![expect(
    unsafe_code,
    reason = "JavaScript calls unmangled symbols, and this crate reads no pointer"
)]

// The one call into libaom, shared as a source. A crate of its own for it would
// move the build of the phones' encoder and its tests for 60 lines.
#[path = "../../ws-native/src/libaom.rs"]
mod libaom;

use std::mem;
use std::ptr;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The pixels of the photo, and after [`ws_photo_encode_rgba`] its file.
static BUFFER: Mutex<Vec<u8>> = Mutex::new(Vec::new());

fn buffer() -> MutexGuard<'static, Vec<u8>> {
    BUFFER.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The bytes of the pixels of a photo, four each, unless a side is 0 or above 2160.
fn bytes(width: u32, height: u32) -> Option<usize> {
    let side = |side: u32| {
        usize::try_from(side)
            .ok()
            .filter(|_| (1..=ws_avif::MAX_SIDE).contains(&side))
    };
    side(width)?.checked_mul(side(height)?)?.checked_mul(4)
}

/// Makes room for the pixels of a photo, four bytes each, and answers where it
/// is, or null for a side of 0 or above 2160.
#[unsafe(no_mangle)]
pub extern "C" fn ws_photo_room(width: u32, height: u32) -> *mut u8 {
    let Some(bytes) = bytes(width, height) else {
        return ptr::null_mut();
    };
    let mut buffer = buffer();
    *buffer = vec![0; bytes];
    buffer.as_mut_ptr()
}

/// Encodes the pixels in the room: red, green, blue and a fourth byte that
/// nothing reads, row by row. Answers the length of the file, or 0 if there is none.
#[unsafe(no_mangle)]
pub extern "C" fn ws_photo_encode_rgba(width: u32, height: u32) -> usize {
    let mut buffer = buffer();
    *buffer = encode(mem::take(&mut buffer), width, height).unwrap_or_default();
    buffer.len()
}

/// Where the file is.
#[unsafe(no_mangle)]
pub extern "C" fn ws_photo_file() -> *const u8 {
    buffer().as_ptr()
}

fn encode(rgba: Vec<u8>, width: u32, height: u32) -> Option<Vec<u8>> {
    if bytes(width, height) != Some(rgba.len()) {
        return None;
    }
    let (pixels, _) = rgba.as_chunks::<4>();
    let pixels: Vec<[u8; 3]> = pixels
        .iter()
        .map(|&[red, green, blue, _]| [red, green, blue])
        .collect();
    drop(rgba);
    let planes = ws_avif::planes(width, height, &pixels);
    drop(pixels);
    let stream = libaom::encode(&planes, width, height, 1)?;
    ws_avif::file(&stream, width, height, &[])
}
