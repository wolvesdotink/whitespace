//! Limits against decompression bombs and other inputs that cost too much.

/// Limits that every input must stay within.
///
/// The structure walk checks width, height, the frames of an animation and
/// the scans as it reads them; for WebP, whose width and height sit inside
/// the image data, they are checked once image-webp has read its headers.
/// Pixels, total pixels, decoded bytes and the single frame of a still
/// image are checked after that, before any pixel is decoded.
/// The crate README gives the reason for each default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Most bytes of input.
    pub max_input_bytes: usize,
    /// Widest image in pixels, as stored.
    pub max_width: u32,
    /// Tallest image in pixels, as stored.
    pub max_height: u32,
    /// Most pixels in one frame, width times height.
    pub max_pixels: u64,
    /// Most pixels in all frames together: the sum of width times height
    /// over the frames the decoder decodes. Raise it with `max_frames`.
    pub max_total_pixels: u64,
    /// Most bytes the decoder may hold for one image, as the crate estimates
    /// them before decoding: the output buffer, the decoder's buffers that
    /// grow with the image, such as JPEG coefficients, WebP planes and the
    /// canvas of an animation, and a bound on the Huffman tables of a
    /// lossless WebP. The estimate is read from the source of the pinned
    /// decoder versions and checked against measured peaks at 8192 by 8192
    /// pixels: it was at or above every peak, within 1% for JPEG and PNG
    /// and within 30% for WebP. The Huffman bound can be many times the
    /// real tables, which are small in ordinary files. The estimate leaves
    /// out the input, buffers of fixed size and the small image that derive
    /// scales to. The crate README lists its terms.
    pub max_decoded_bytes: u64,
    /// Most frames. A still image has one, so 1 refuses every animation
    /// and 0 refuses every image.
    pub max_frames: u32,
    /// Most scans in a JPEG. Each scan of a progressive JPEG touches the
    /// whole image again, so the work grows with the scan count.
    pub max_scans: u32,
    /// Most bytes of accepted metadata, as stored in the file: the EXIF
    /// block, the ICC profile, JPEG comments and PNG text chunks together.
    /// The hub does not decode these bytes, so this bounds what they can
    /// carry.
    pub max_metadata_bytes: u64,
}

impl Limits {
    /// The defaults for the hub, see the crate README for the reasons.
    pub const DEFAULT: Limits = Limits {
        max_input_bytes: 64 << 20,
        max_width: 16384,
        max_height: 16384,
        max_pixels: 1 << 26,
        max_total_pixels: 1 << 26,
        max_decoded_bytes: 512 << 20,
        max_frames: 1,
        max_scans: 64,
        max_metadata_bytes: 64 << 10,
    };
}

impl Default for Limits {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// The limit an input broke.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Limit {
    /// [`Limits::max_input_bytes`].
    InputBytes,
    /// [`Limits::max_width`].
    Width,
    /// [`Limits::max_height`].
    Height,
    /// [`Limits::max_pixels`].
    Pixels,
    /// [`Limits::max_total_pixels`].
    TotalPixels,
    /// [`Limits::max_decoded_bytes`].
    DecodedBytes,
    /// [`Limits::max_frames`].
    Frames,
    /// [`Limits::max_scans`].
    Scans,
    /// [`Limits::max_metadata_bytes`].
    MetadataBytes,
}

impl Limit {
    /// A stable name for the limit, for logs and error details.
    pub const fn name(self) -> &'static str {
        match self {
            Self::InputBytes => "input_bytes",
            Self::Width => "width",
            Self::Height => "height",
            Self::Pixels => "pixels",
            Self::TotalPixels => "total_pixels",
            Self::DecodedBytes => "decoded_bytes",
            Self::Frames => "frames",
            Self::Scans => "scans",
            Self::MetadataBytes => "metadata_bytes",
        }
    }
}

impl Limits {
    /// Checks the size of one frame and the memory its decoding needs.
    pub(crate) fn check_frame(
        &self,
        width: u32,
        height: u32,
        decoded_bytes: u64,
    ) -> Result<(), Limit> {
        if width > self.max_width {
            return Err(Limit::Width);
        }
        if height > self.max_height {
            return Err(Limit::Height);
        }
        if u64::from(width) * u64::from(height) > self.max_pixels {
            return Err(Limit::Pixels);
        }
        if decoded_bytes > self.max_decoded_bytes {
            return Err(Limit::DecodedBytes);
        }
        Ok(())
    }

    /// Checks the frame count and the pixels of all frames together.
    pub(crate) fn check_frames(&self, frames: u32, total_pixels: u64) -> Result<(), Limit> {
        if frames > self.max_frames {
            return Err(Limit::Frames);
        }
        if total_pixels > self.max_total_pixels {
            return Err(Limit::TotalPixels);
        }
        Ok(())
    }

    /// Checks the bytes of accepted metadata.
    pub(crate) fn check_metadata(&self, bytes: u64) -> Result<(), crate::Refusal> {
        if bytes > self.max_metadata_bytes {
            return Err(crate::Refusal::OverLimit(Limit::MetadataBytes));
        }
        Ok(())
    }

    /// The decoded-bytes limit as a `usize`, for decoders that take one.
    pub(crate) fn decoded_bytes_usize(&self) -> usize {
        usize::try_from(self.max_decoded_bytes).unwrap_or(usize::MAX)
    }
}
