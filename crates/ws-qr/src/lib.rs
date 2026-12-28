//! Draws the QR code of an approval, and finds it in the picture of a camera.
//! See `docs/protocol/identity.md`, section 22.1.
//!
//! Every such code has the same shape: version 6, so 41 modules a side, error
//! correction M, and one segment of alphanumeric characters. [`read`] knows
//! this shape and no other.
//!
//! It takes any picture and never panics. Its work is bounded by the number of
//! pixels, whatever they show.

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

mod correct;
mod find;
mod image;
mod modules;

use qrcodegen::{QrCode, QrCodeEcc, QrSegment, Version};

/// The modules on a side of the code.
pub const SIDE: usize = modules::END as usize;

/// The most characters that a code holds.
pub const MAX_TEXT_LEN: usize = 154;

/// The most pixels of a picture that [`read`] looks at.
pub const MAX_PIXELS: usize = 1 << 22;

/// The characters of a QR code's alphanumeric mode, by their values.
const ALPHABET: &str = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:";

/// The modules of the code for `text`, row by row, `true` for a dark one.
/// Whoever shows it leaves four light modules around it.
///
/// `None` for a text that is too long or has other characters than the
/// alphanumeric mode.
pub fn draw(text: &str) -> Option<Vec<bool>> {
    if text.len() > MAX_TEXT_LEN || !text.chars().all(|c| ALPHABET.contains(c)) {
        return None;
    }
    let segment = QrSegment::make_alphanumeric(text);
    let version = Version::new(6);
    let code = QrCode::encode_segments_advanced(
        &[segment],
        QrCodeEcc::Medium,
        version,
        version,
        None,
        false,
    )
    .ok()?;
    let side = 0..code.size();
    Some(
        side.clone()
            .flat_map(|y| side.clone().map(move |x| (x, y)))
            .map(|(x, y)| code.get_module(x, y))
            .collect(),
    )
}

/// The text of a code of [`draw`] in a picture, dark on light, at any angle.
///
/// `luma` holds the brightness of each pixel, row by row without a gap. `None`
/// if there is no code that can be read, and for a picture whose size does not
/// fit `luma`, is over [`MAX_PIXELS`] or is under [`SIDE`] on a side.
pub fn read(luma: &[u8], width: usize, height: usize) -> Option<String> {
    let fits = width.checked_mul(height) == Some(luma.len());
    if !fits || luma.len() > MAX_PIXELS || width.min(height) < SIDE {
        return None;
    }
    let image = image::Image::new(luma, width, height)?;
    find::codes(&image).find_map(|modules| modules.text())
}
