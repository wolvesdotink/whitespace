//! Inspects untrusted image bytes for the Whitespace hub and derives display
//! hints and a preview from them.
//!
//! The hub runs every image a creator uploads through
//! [`MediaProcessor::inspect`] or [`MediaProcessor::derive`] before it
//! publishes a manifest that lists it (storage protocol section 8). Inspect
//! answers whether the bytes are a well-formed image of the declared type,
//! within the [`Limits`], without metadata the hub refuses. Derive does the
//! same and also returns the display hints of posts protocol section 10.4
//! and a small preview for the feed.
//!
//! # Running it
//!
//! Everything here is synchronous, does no I/O and keeps no state between
//! calls. Decoding a 12-megapixel photo takes a few hundred milliseconds of
//! CPU time, an image at the largest allowed size several seconds, and memory
//! up to [`Limits::max_decoded_bytes`], whose documentation says what that
//! bound covers. Callers on an async runtime run it on a blocking thread,
//! for example with `tokio::task::spawn_blocking`, and bound how many run
//! at once.
//!
//! # Display hints
//!
//! - Width and height are as a viewer shows the image, after the EXIF
//!   orientation.
//! - The blurhash follows the reference algorithm with 4 components along
//!   the longer side and 3 along the shorter, 4 by 4 for a square. It is
//!   computed from the image scaled to at most 128 pixels on its longer
//!   side, over the dominant colour where the image is transparent.
//! - The dominant colour is the mean colour of the most common of 4096
//!   colour cells, as sRGB bytes. Its text form is `#rrggbb`.
//! - The luminance is the mean relative luminance (as in WCAG 2) in
//!   thousandths, 0 for black and 1000 for white.
//!
//! # Preview
//!
//! A lossy WebP of the image as shown, at most 128 pixels on its longer
//! side, with no metadata. See the crate README for the reasons.
//!
//! # Fingerprints
//!
//! The PDQ hash of the image as shown, by which a list of known pictures
//! finds it again. They leave the crate with derive and mean nothing here.
//!
//! # Smaller versions
//!
//! [`MediaProcessor::renditions`] scales a photo to 1440 and to 720
//! pixels on the longer side. A [`Picture`] of it becomes a JPEG here, or an
//! AVIF with what an AV1 encoder in another process writes.
//!
//! # Determinism
//!
//! The same input gives the same output bytes on every run and platform:
//! the decoders run without SIMD code, the JPEG decoder computes exactly what
//! libjpeg-turbo computes in integers, the hints use integers or IEEE 754
//! arithmetic in a fixed order, and both encoders are pure integer code.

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
#![forbid(unsafe_code)]

mod avif;
mod baseline;
mod edges;
mod entropy;
mod error;
mod exif;
mod hints;
mod icc;
mod info;
mod jpeg;
mod limits;
mod pdq;
mod png;
mod raster;
#[cfg(test)]
mod reference;
mod rendition;
mod srgb;
mod table;
mod types;
mod webp;
mod zlib;

pub use error::{DeriveError, PersonalMetadata, Refusal};
pub use hints::DisplayHints;
pub use info::{Colour, ColourModel, ImageInfo, Metadata, Orientation};
pub use limits::{Limit, Limits};
pub use rendition::Picture;
pub use types::ImageType;

use std::sync::Arc;

use raster::{Frame, Working};
use types::Sniff;

/// The longer side of the preview and of the image the hints come from.
pub const PREVIEW_MAX_SIDE: u32 = 128;

/// The quality of the lossy WebP preview, 0 to 100.
pub const PREVIEW_QUALITY: u8 = 60;

/// The largest preview, the size limit of role preview in storage protocol
/// section 7.2. The preview stays far below it.
pub const PREVIEW_MAX_BYTES: usize = 64 * 1024;

/// The longer sides of the smaller versions of a photo, in pixels, the largest
/// first. The app shows a photo at most 720 points tall, so these are the
/// screens of 2 pixels and of 1 pixel to a point, and the original serves 3.
pub const RENDITION_SIDES: [u32; 2] = [1440, 720];

/// The quality of a smaller version that is a JPEG, 1 to 100.
pub const RENDITION_QUALITY: u8 = 80;

/// What derive returns for an accepted image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Derived {
    /// What inspection found.
    pub info: ImageInfo,
    /// The display hints of posts section 10.4.
    pub hints: DisplayHints,
    /// The small preview for the feed.
    pub preview: Preview,
    /// What a list of known pictures is asked with, see "Fingerprints" in the
    /// crate README: at most four, and none for a picture too flat or too narrow
    /// to compare. Each is a PDQ hash, its first byte the first two digits of
    /// the hash as PDQ writes it.
    pub fingerprints: Vec<[u8; 32]>,
}

/// A small preview of the image, as shown, with no metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    /// Its media type, always WebP.
    pub image_type: ImageType,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// The encoded image.
    pub bytes: Vec<u8>,
}

/// A smaller version of a photo: the photo as shown, with its ICC profile and
/// no other metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rendition {
    /// Its media type, AVIF or JPEG.
    pub image_type: ImageType,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// The encoded image.
    pub bytes: Vec<u8>,
}

/// Inspects and processes images for the hub.
///
/// The plan puts image work behind this trait so that the library under it
/// can be replaced. [`RustProcessor`] is the implementation, see
/// `docs/decisions/0003-image-library.md`.
pub trait MediaProcessor: Send + Sync {
    /// Checks that `bytes` are a well-formed image of type `declared`,
    /// within the limits, and without metadata the hub refuses. Decodes
    /// every frame to do so.
    fn inspect(&self, bytes: &[u8], declared: ImageType) -> Result<ImageInfo, Refusal>;

    /// Does what [`inspect`](MediaProcessor::inspect) does and derives the
    /// display hints, the preview and the fingerprints from the first frame.
    fn derive(&self, bytes: &[u8], declared: ImageType) -> Result<Derived, DeriveError>;

    /// Does what [`inspect`](MediaProcessor::inspect) does with a JPEG or an
    /// AVIF and scales it for its smaller versions, the largest first: one for
    /// each of [`RENDITION_SIDES`] that the photo exceeds.
    fn renditions(&self, photo: &[u8], declared: ImageType) -> Result<Vec<Picture>, DeriveError>;
}

/// What decodes AV1. This crate holds no such decoder: one in C belongs into a
/// process of its own.
pub trait Av1Decoder: std::fmt::Debug + Send + Sync {
    /// The three planes of the one picture in `stream`, 8 bits at 4:2:0, one
    /// after the other without padding: at most `most` bytes, which is what the
    /// stream says that it holds. Synchronous.
    ///
    /// # Errors
    ///
    /// Whatever kept it from an answer. An answer of another length counts as
    /// none.
    fn decode(&self, stream: &[u8], most: usize) -> std::io::Result<Vec<u8>>;
}

/// The [`MediaProcessor`] on pure Rust decoders: our own baseline JPEG
/// decoder, png and image-webp. It decodes JPEG, PNG and WebP, and AVIF with an
/// [`Av1Decoder`]. HEIC, and AVIF without one, it refuses with
/// [`Refusal::UnsupportedType`].
#[derive(Clone, Debug, Default)]
pub struct RustProcessor {
    limits: Limits,
    av1: Option<Arc<dyn Av1Decoder>>,
}

impl RustProcessor {
    /// A processor with these limits.
    pub const fn new(limits: Limits) -> Self {
        Self { limits, av1: None }
    }

    /// The same processor, which also takes AVIF, in the one form that this
    /// crate writes, and has `decoder` decode it.
    #[must_use]
    pub fn with_av1(mut self, decoder: Arc<dyn Av1Decoder>) -> Self {
        self.av1 = Some(decoder);
        self
    }

    /// The limits of this processor.
    pub const fn limits(&self) -> &Limits {
        &self.limits
    }

    fn run(
        &self,
        bytes: &[u8],
        declared: ImageType,
        sink: &mut dyn FnMut(&Frame<'_>, Orientation),
    ) -> Result<ImageInfo, Refusal> {
        if bytes.len() > self.limits.max_input_bytes {
            return Err(Refusal::OverLimit(Limit::InputBytes));
        }
        match types::sniff(bytes, declared) {
            Sniff::Is(found) if found == declared => {}
            Sniff::Is(found) => {
                return Err(Refusal::TypeMismatch {
                    declared,
                    found: Some(found),
                });
            }
            Sniff::PrefixOfDeclared => return Err(Refusal::Truncated),
            Sniff::Unknown => {
                return Err(Refusal::TypeMismatch {
                    declared,
                    found: None,
                });
            }
        }
        match declared {
            ImageType::Jpeg => jpeg::decode(bytes, &self.limits, sink),
            ImageType::Png => png::decode(bytes, &self.limits, sink),
            ImageType::Webp => webp::decode(bytes, &self.limits, sink),
            ImageType::Avif => match &self.av1 {
                Some(av1) => avif::decode(bytes, &self.limits, &**av1, sink),
                None => Err(Refusal::UnsupportedType(declared)),
            },
            ImageType::Heic => Err(Refusal::UnsupportedType(declared)),
        }
    }
}

/// The first frame, small and with its fingerprints.
type Seen = (Working, Vec<[u8; 32]>);

impl MediaProcessor for RustProcessor {
    fn inspect(&self, bytes: &[u8], declared: ImageType) -> Result<ImageInfo, Refusal> {
        self.run(bytes, declared, &mut |_, _| {})
    }

    fn derive(&self, bytes: &[u8], declared: ImageType) -> Result<Derived, DeriveError> {
        let mut seen: Option<Result<Seen, DeriveError>> = None;
        let info = self.run(bytes, declared, &mut |frame, orientation| {
            let small = raster::downscale(frame, orientation, PREVIEW_MAX_SIDE);
            seen =
                Some(small.and_then(|small| Ok((small, pdq::fingerprints(frame, orientation)?))));
        })?;
        let (working, fingerprints) =
            seen.ok_or_else(|| DeriveError::Preview("no frame was decoded".into()))??;
        let (width, height) = info.display_size();
        let (dominant_colour, luminance) = hints::colour_and_luminance(&working)?;
        let flat = raster::flatten(&working, dominant_colour);
        let (cx, cy) = hints::components(width, height);
        let blurhash = hints::blurhash(&flat, working.width, working.height, cx, cy)?;
        let preview = encode_preview(&flat, working.width, working.height)?;
        Ok(Derived {
            info,
            hints: DisplayHints {
                width,
                height,
                blurhash,
                dominant_colour,
                luminance,
            },
            preview,
            fingerprints,
        })
    }

    fn renditions(&self, photo: &[u8], declared: ImageType) -> Result<Vec<Picture>, DeriveError> {
        let mut made = Ok(Vec::new());
        self.run(photo, declared, &mut |frame, orientation| {
            made = rendition::all(frame, orientation);
        })?;
        made
    }
}

fn encode_preview(pixels: &[[u8; 3]], width: u32, height: u32) -> Result<Preview, DeriveError> {
    let data: Vec<u8> = pixels.iter().flatten().copied().collect();
    let mut bytes = Vec::new();
    let mut encoder = image_webp::WebPEncoder::new(&mut bytes);
    let mut params = image_webp::EncoderParams::default();
    params.use_lossy = true;
    params.lossy_quality = PREVIEW_QUALITY;
    encoder.set_params(params);
    encoder
        .encode(&data, width, height, image_webp::ColorType::Rgb8)
        .map_err(|e| DeriveError::Preview(e.to_string()))?;
    if bytes.len() > PREVIEW_MAX_BYTES {
        return Err(DeriveError::Preview(format!("{} bytes", bytes.len())));
    }
    Ok(Preview {
        image_type: ImageType::Webp,
        width,
        height,
        bytes,
    })
}

/// A zeroed output buffer of `size` bytes, or a refusal if the allocator
/// cannot give it, so a failed allocation of the largest buffer does not
/// abort the process. The decoders allocate their own buffers without this
/// check, which is why the estimate must cover them.
pub(crate) fn allocate(size: usize) -> Result<Vec<u8>, Refusal> {
    let mut buffer = Vec::new();
    buffer
        .try_reserve_exact(size)
        .map_err(|_| Refusal::OverLimit(Limit::DecodedBytes))?;
    buffer.resize(size, 0);
    Ok(buffer)
}
