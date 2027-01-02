//! Why the crate refuses an input.

use crate::{ImageType, Limit};

/// Why an input is not an image the hub accepts.
///
/// [`Refusal::code`] gives a stable code for each variant. Callers may show
/// it to the creator and match on it. The text of `Display` and the detail
/// of [`Refusal::Malformed`] and [`Refusal::Defect`] are for people and
/// logs, and may change. Every variant but [`Refusal::Defect`] and
/// [`Refusal::NotDecoded`] is a verdict on the image.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Refusal {
    /// The bytes are not of the declared type. `found` is the type they
    /// start like, if any.
    #[error("the bytes are not {declared}")]
    TypeMismatch {
        /// The type the caller declared.
        declared: ImageType,
        /// The type the bytes start like, or `None` for no image type.
        found: Option<ImageType>,
    },
    /// A type this crate cannot decode: HEIC, and AVIF without an
    /// [`Av1Decoder`](crate::Av1Decoder).
    #[error("{0} cannot be decoded yet")]
    UnsupportedType(ImageType),
    /// An input above one of the [`Limits`](crate::Limits).
    #[error("the image is above the {} limit", .0.name())]
    OverLimit(Limit),
    /// The bytes end before the image does, or a JPEG holds less
    /// entropy-coded data than any complete scan sequence needs.
    #[error("the image is cut off")]
    Truncated,
    /// Bytes follow the end of the image.
    #[error("bytes follow the end of the image")]
    TrailingData,
    /// The bytes do not form a valid image of their type.
    #[error("the image is malformed: {0}")]
    Malformed(&'static str),
    /// An EXIF orientation that this crate does not apply for the type.
    #[error("the image carries an orientation the hub does not accept for its type")]
    UnsupportedOrientation,
    /// Metadata that records where the image was made.
    #[error("the image carries location metadata")]
    LocationMetadata,
    /// Metadata that can identify a person or a device, or a metadata block
    /// the hub does not read.
    #[error("the image carries personal metadata: {}", .0.name())]
    PersonalMetadata(PersonalMetadata),
    /// The [`Av1Decoder`](crate::Av1Decoder) gave no picture of the size that
    /// the file states. No verdict: a broken stream ends so, and so does a
    /// decoder that somebody stopped or that had no room. A caller should keep
    /// nothing and say that another try may go through.
    #[error("the image was not decoded")]
    NotDecoded,
    /// A state no input should reach, such as a JPEG the decoder cannot
    /// finish after its walk accepted it. This is a defect of this crate,
    /// not a fault of the image, and no verdict on it: a caller should
    /// answer with an internal error, log the detail and keep no verdict
    /// for the image, as it would for a panic.
    #[error("a defect of the image crate, not of the image: {0}")]
    Defect(&'static str),
}

impl Refusal {
    /// The stable code of the refusal.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::TypeMismatch { .. } => "type_mismatch",
            Self::UnsupportedType(_) => "unsupported_type",
            Self::OverLimit(_) => "over_limit",
            Self::Truncated => "truncated",
            Self::TrailingData => "trailing_data",
            Self::Malformed(_) => "malformed",
            Self::UnsupportedOrientation => "unsupported_orientation",
            Self::LocationMetadata => "location_metadata",
            Self::PersonalMetadata(_) => "personal_metadata",
            Self::NotDecoded => "not_decoded",
            Self::Defect(_) => "defect",
        }
    }
}

/// Which personal metadata the image carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PersonalMetadata {
    /// An EXIF or PNG text field that names a person: EXIF `Artist`,
    /// `CameraOwnerName`, `Photographer`, `ImageEditor`, `XPAuthor` or
    /// `XPComment`, or a PNG `Author` text chunk.
    Owner,
    /// An EXIF field that identifies a device or a picture across files:
    /// the serial number of the camera body or the lens, or the image's
    /// unique ID.
    SerialNumber,
    /// An EXIF maker note: a block in the camera maker's own format, which
    /// often holds serial numbers and sometimes a location.
    MakerNote,
    /// An XMP packet, in its own block or inside EXIF: open-ended XML that
    /// often holds a location, names and an edit history.
    Xmp,
    /// IPTC data or another Photoshop resource block, in its own block or
    /// inside EXIF, which hold names, places and contact details.
    Iptc,
    /// A second, smaller image inside the metadata: an EXIF thumbnail or a
    /// JFIF thumbnail. The hub does not decode it, and for a cropped photo
    /// it can still show the whole original.
    Thumbnail,
    /// A block or field the hub does not read, such as an EXIF block
    /// written as hex text into a PNG text chunk, a C2PA manifest, an EXIF
    /// tag, an ICC tag, or any segment or chunk outside the lists the crate
    /// README gives. The hub cannot tell whether
    /// it holds a location or a name, so it refuses it.
    Unchecked,
}

impl PersonalMetadata {
    /// A stable name, for logs and error details.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::SerialNumber => "serial_number",
            Self::MakerNote => "maker_note",
            Self::Xmp => "xmp",
            Self::Iptc => "iptc",
            Self::Thumbnail => "thumbnail",
            Self::Unchecked => "unchecked",
        }
    }
}

/// Why [`MediaProcessor::derive`](crate::MediaProcessor::derive) failed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum DeriveError {
    /// The input is refused.
    #[error(transparent)]
    Refused(#[from] Refusal),
    /// Encoding the preview failed, or scaling the image or computing the
    /// hints met a state no image reaches. For derive this is what
    /// [`Refusal::Defect`] is for inspect: a defect of this crate, not a
    /// fault of the image, and no verdict on it. A caller should answer
    /// with an internal error and keep no verdict for the image.
    #[error("the preview could not be encoded: {0}")]
    Preview(String),
    /// Scaling or encoding a smaller version met a state no photo reaches: a
    /// defect of this crate, as above.
    #[error("a smaller version could not be made: {0}")]
    Rendition(String),
}
