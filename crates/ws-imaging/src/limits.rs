//! Limits against decompression bombs and other inputs that cost too much.

/// Limits that every input must stay within.
///
/// The crate checks each one as soon as it has read the value the limit
/// applies to, and always before it allocates the decoded image. The crate
/// README gives the reason for each default.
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
    /// Most bytes the decoder may hold for one image: the decoded frame plus
    /// the working memory the format needs, such as the coefficients of a
    /// progressive JPEG or the canvas of an animation.
    pub max_decoded_bytes: u64,
    /// Most frames. A still image has one, so 1 refuses every animation
    /// and 0 refuses every image.
    pub max_frames: u32,
    /// Most scans in a JPEG. Each scan of a progressive JPEG touches the
    /// whole image again, so the work grows with the scan count.
    pub max_scans: u32,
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

    /// The decoded-bytes limit as a `usize`, for decoders that take one.
    pub(crate) fn decoded_bytes_usize(&self) -> usize {
        usize::try_from(self.max_decoded_bytes).unwrap_or(usize::MAX)
    }
}
