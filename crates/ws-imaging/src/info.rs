//! What inspection reports about an accepted image.

use crate::ImageType;

/// What the crate learned about an image it accepts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageInfo {
    /// The type, which equals the declared type.
    pub image_type: ImageType,
    /// Width in pixels, as stored.
    pub width: u32,
    /// Height in pixels, as stored.
    pub height: u32,
    /// How a viewer turns the stored pixels to show them.
    pub orientation: Orientation,
    /// Whether the image has an alpha channel or a transparent colour. It
    /// does not say whether any pixel is transparent.
    pub has_alpha: bool,
    /// Number of frames, 1 for a still image.
    pub frames: u32,
    /// How the pixels describe colour.
    pub colour: Colour,
    /// Which metadata the image carries that the hub accepts.
    pub metadata: Metadata,
}

impl ImageInfo {
    /// Width and height as a viewer shows the image, after the orientation.
    /// Use this size for the display hints and for the aspect ratio check of
    /// posts section 10.5.
    pub const fn display_size(&self) -> (u32, u32) {
        if self.orientation.swaps_axes() {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }

    /// Whether the image has more than one frame.
    pub const fn is_animated(&self) -> bool {
        self.frames > 1
    }
}

/// The EXIF orientation: how to turn the stored pixels to show them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Orientation {
    /// 1: as stored. Also the value for an image without orientation.
    #[default]
    Normal,
    /// 2: mirrored left to right.
    FlipHorizontal,
    /// 3: turned 180 degrees.
    Rotate180,
    /// 4: mirrored top to bottom.
    FlipVertical,
    /// 5: mirrored along the diagonal from top left to bottom right.
    Transpose,
    /// 6: turned 90 degrees clockwise.
    Rotate90,
    /// 7: mirrored along the other diagonal.
    Transverse,
    /// 8: turned 90 degrees counterclockwise.
    Rotate270,
}

impl Orientation {
    /// The orientation for an EXIF value, or `None` outside 1 to 8.
    pub const fn from_exif(value: u16) -> Option<Self> {
        Some(match value {
            1 => Self::Normal,
            2 => Self::FlipHorizontal,
            3 => Self::Rotate180,
            4 => Self::FlipVertical,
            5 => Self::Transpose,
            6 => Self::Rotate90,
            7 => Self::Transverse,
            8 => Self::Rotate270,
            _ => return None,
        })
    }

    /// The EXIF value, 1 to 8.
    pub const fn exif_value(self) -> u16 {
        match self {
            Self::Normal => 1,
            Self::FlipHorizontal => 2,
            Self::Rotate180 => 3,
            Self::FlipVertical => 4,
            Self::Transpose => 5,
            Self::Rotate90 => 6,
            Self::Transverse => 7,
            Self::Rotate270 => 8,
        }
    }

    /// Whether the shown image has width and height swapped.
    pub const fn swaps_axes(self) -> bool {
        matches!(
            self,
            Self::Transpose | Self::Rotate90 | Self::Transverse | Self::Rotate270
        )
    }

    /// Maps the stored pixel at `x`, `y` of an image stored as `width` by
    /// `height` to where a viewer shows it. `None` for a position outside
    /// the image, which no caller gives.
    pub(crate) const fn display_position(
        self,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    ) -> Option<(u32, u32)> {
        // The distances from the right and the bottom edge.
        let (Some(rx), Some(ry)) = (width.checked_sub(x), height.checked_sub(y)) else {
            return None;
        };
        let (Some(rx), Some(ry)) = (rx.checked_sub(1), ry.checked_sub(1)) else {
            return None;
        };
        Some(match self {
            Self::Normal => (x, y),
            Self::FlipHorizontal => (rx, y),
            Self::Rotate180 => (rx, ry),
            Self::FlipVertical => (x, ry),
            Self::Transpose => (y, x),
            Self::Rotate90 => (ry, x),
            Self::Transverse => (ry, rx),
            Self::Rotate270 => (y, rx),
        })
    }
}

/// How the pixels describe colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colour {
    /// The colour model of the stored pixels.
    pub model: ColourModel,
    /// Bits per sample as stored: 8 for JPEG and WebP, 1 to 16 for PNG.
    pub bit_depth: u8,
    /// Whether the image embeds an ICC profile. The crate reads the pixels
    /// as sRGB whether or not it does, see the crate README.
    pub icc_profile: bool,
}

/// The colour model of the stored pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ColourModel {
    /// One grey channel.
    Grey,
    /// Red, green and blue, or a JPEG's luma and chroma.
    Rgb,
    /// A PNG palette.
    Indexed,
}

/// Metadata the image carries and the hub accepts. The hub never copies any
/// of it into what it derives.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Metadata {
    /// An EXIF block whose tags are all on the accepted list.
    pub exif: bool,
    /// Free text: a JPEG comment or a PNG text chunk.
    pub text: bool,
}
