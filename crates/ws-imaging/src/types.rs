//! The image media types of the protocol and how the crate recognises them
//! in bytes.

use std::fmt;

/// An image media type of storage protocol section 7.1.
///
/// The posts protocol (section 10.2) counts exactly these five as image
/// types. The codes are the protocol's media type codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ImageType {
    /// `image/jpeg`, code 1.
    Jpeg,
    /// `image/png`, code 2.
    Png,
    /// `image/webp`, code 3.
    Webp,
    /// `image/avif`, code 4.
    Avif,
    /// `image/heic`, code 5.
    Heic,
}

impl ImageType {
    /// Every image type, in code order.
    pub const ALL: [ImageType; 5] = [
        ImageType::Jpeg,
        ImageType::Png,
        ImageType::Webp,
        ImageType::Avif,
        ImageType::Heic,
    ];

    /// The media type code of storage protocol section 7.1.
    pub const fn code(self) -> u16 {
        match self {
            Self::Jpeg => 1,
            Self::Png => 2,
            Self::Webp => 3,
            Self::Avif => 4,
            Self::Heic => 5,
        }
    }

    /// The image type for a media type code, or `None` for a code that is
    /// not an image type, such as a video type or an unknown code.
    pub const fn from_code(code: u16) -> Option<Self> {
        match code {
            1 => Some(Self::Jpeg),
            2 => Some(Self::Png),
            3 => Some(Self::Webp),
            4 => Some(Self::Avif),
            5 => Some(Self::Heic),
            _ => None,
        }
    }

    /// The media type string, such as `image/jpeg`.
    pub const fn mime(self) -> &'static str {
        match self {
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
            Self::Webp => "image/webp",
            Self::Avif => "image/avif",
            Self::Heic => "image/heic",
        }
    }
}

impl fmt::Display for ImageType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.mime())
    }
}

const JPEG_MAGIC: &[u8] = &[0xFF, 0xD8, 0xFF];
const PNG_MAGIC: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// What the first bytes say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sniff {
    /// The bytes start like this type.
    Is(ImageType),
    /// The bytes are a proper prefix of the signature of the declared type:
    /// the file was cut off before its signature ended.
    PrefixOfDeclared,
    /// The bytes start like no image type this crate recognises.
    Unknown,
}

/// Recognises the image type from the signature at the start of `bytes`.
pub(crate) fn sniff(bytes: &[u8], declared: ImageType) -> Sniff {
    if bytes.starts_with(JPEG_MAGIC) {
        return Sniff::Is(ImageType::Jpeg);
    }
    if bytes.starts_with(PNG_MAGIC) {
        return Sniff::Is(ImageType::Png);
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP".as_slice()) {
        return Sniff::Is(ImageType::Webp);
    }
    if let Some(kind) = sniff_ftyp(bytes) {
        return Sniff::Is(kind);
    }
    let signature_prefix = match declared {
        ImageType::Jpeg => JPEG_MAGIC.starts_with(bytes),
        ImageType::Png => PNG_MAGIC.starts_with(bytes),
        ImageType::Webp => webp_prefix(bytes),
        // An ISO base media file starts with a box size, so no fixed prefix
        // tells a cut-off AVIF or HEIC file apart from other bytes.
        ImageType::Avif | ImageType::Heic => false,
    };
    if signature_prefix {
        Sniff::PrefixOfDeclared
    } else {
        Sniff::Unknown
    }
}

fn webp_prefix(bytes: &[u8]) -> bool {
    // The RIFF tag, the size, then the WEBP tag: each part of `bytes` that
    // falls on a tag must be the start of that tag.
    let riff = bytes.get(..4).unwrap_or(bytes);
    let form = bytes.get(8..).unwrap_or(&[]);
    b"RIFF".starts_with(riff) && b"WEBP".starts_with(form)
}

/// Reads the `ftyp` box of an ISO base media file and returns AVIF or HEIC
/// by its brands.
fn sniff_ftyp(bytes: &[u8]) -> Option<ImageType> {
    let [size, kind, major, _minor] = bytes.first_chunk::<16>()?.as_chunks::<4>().0 else {
        return None;
    };
    let size = usize::try_from(u32::from_be_bytes(*size)).ok()?;
    if kind != b"ftyp" || size < 16 || !size.is_multiple_of(4) {
        return None;
    }
    // The major brand, then the compatible brands after the minor version.
    let (compatible, _) = bytes.get(16..size)?.as_chunks::<4>();
    let mut found = None;
    for brand in std::iter::once(major).chain(compatible) {
        match brand {
            b"avif" | b"avis" => return Some(ImageType::Avif),
            b"heic" | b"heix" | b"heim" | b"heis" | b"hevc" | b"hevx" | b"hevm" | b"hevs" => {
                found = Some(ImageType::Heic);
            }
            _ => {}
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip() {
        for kind in ImageType::ALL {
            assert_eq!(ImageType::from_code(kind.code()), Some(kind));
        }
        for code in [0, 6, 16, 17, 18, 19, u16::MAX] {
            assert_eq!(ImageType::from_code(code), None);
        }
    }

    #[test]
    fn prefixes_of_signatures() {
        assert_eq!(sniff(&[], ImageType::Png), Sniff::PrefixOfDeclared);
        assert_eq!(
            sniff(&[0xFF, 0xD8], ImageType::Jpeg),
            Sniff::PrefixOfDeclared
        );
        assert_eq!(sniff(&[0xFF, 0xD8], ImageType::Png), Sniff::Unknown);
        assert_eq!(
            sniff(b"RIFF\x10\0\0\0WE", ImageType::Webp),
            Sniff::PrefixOfDeclared
        );
        assert_eq!(
            sniff(b"RIFF\x10\0\0\0WAVE", ImageType::Webp),
            Sniff::Unknown
        );
    }

    #[test]
    fn ftyp_brands() {
        let mut avif = b"\0\0\0\x18ftypmif1\0\0\0\0mif1avif".to_vec();
        assert_eq!(sniff(&avif, ImageType::Avif), Sniff::Is(ImageType::Avif));
        avif[20..24].copy_from_slice(b"heic");
        assert_eq!(sniff(&avif, ImageType::Avif), Sniff::Is(ImageType::Heic));
        avif[20..24].copy_from_slice(b"isom");
        assert_eq!(sniff(&avif, ImageType::Avif), Sniff::Unknown);
    }
}
