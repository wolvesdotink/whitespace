//! A reader for the few EXIF fields the hub needs: the orientation, and
//! whether the block records a location, identifies a person or device, or
//! holds a thumbnail.
//!
//! EXIF is a TIFF structure: a header, then directories of 12-byte entries
//! whose values sit inline or at an offset. The reader reads the first
//! directory and every directory on its next-directory chain, and the EXIF,
//! GPS and interoperability directories that any of them points to. It
//! checks every tag it refuses in every directory it reads. Every offset is
//! checked against the block, no directory is read twice, at most
//! [`MAX_DIRECTORIES`] are read, and the entry count is bounded by the block
//! size, so the work is linear in the block.

use crate::{Orientation, PersonalMetadata, Refusal};

const TAG_ORIENTATION: u16 = 0x0112;
const TAG_EXIF_IFD: u16 = 0x8769;
const TAG_GPS_IFD: u16 = 0x8825;
const TAG_INTEROP_IFD: u16 = 0xA005;
const TAG_GPS_VERSION_ID: u16 = 0x0000;

/// Tags that name a person: `Artist`, `CameraOwnerName`, and `XPAuthor` and
/// `XPComment`, which Windows Explorer writes from the Authors and Comments
/// fields of a file's properties.
const OWNER_TAGS: [u16; 4] = [0x013B, 0xA430, 0x9C9D, 0x9C9C];
/// Tags that identify a device or a picture across files: `BodySerialNumber`,
/// `LensSerialNumber`, the DNG `CameraSerialNumber` and `ImageUniqueID`.
const SERIAL_TAGS: [u16; 4] = [0xA431, 0xA435, 0xC62F, 0xA420];
const TAG_MAKER_NOTE: u16 = 0x927C;
/// Tags that locate a second image in the block: `StripOffsets`,
/// `TileOffsets`, and `JPEGInterchangeFormat` with its length.
const THUMBNAIL_TAGS: [u16; 4] = [0x0111, 0x0144, 0x0201, 0x0202];

/// The most directories the reader reads in one block. A camera JPEG has
/// five: the first, the thumbnail's, EXIF, GPS and interoperability.
pub(crate) const MAX_DIRECTORIES: usize = 8;

const TYPE_SHORT: u16 = 3;

/// What the hub reads from an EXIF block.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Exif {
    /// The orientation, `None` when the block has no orientation entry.
    pub(crate) orientation: Option<Orientation>,
}

#[derive(Clone, Copy)]
enum Order {
    Little,
    Big,
}

/// The kinds of directory the reader reads.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Directory {
    /// The first directory, describing the main image.
    First,
    /// A later directory on the next-directory chain, such as the
    /// thumbnail's.
    Next,
    Exif,
    Gps,
    Interop,
}

/// A directory entry: tag, type, count, and the position of its value field.
type Entry = (u16, u16, u32, usize);

struct Reader<'a> {
    data: &'a [u8],
    order: Order,
}

const BAD: Refusal = Refusal::Malformed("the EXIF block does not parse");

impl Reader<'_> {
    fn u16_at(&self, at: usize) -> Result<u16, Refusal> {
        let b = self
            .data
            .get(at..at.checked_add(2).ok_or(BAD)?)
            .ok_or(BAD)?;
        Ok(match self.order {
            Order::Little => u16::from_le_bytes([b[0], b[1]]),
            Order::Big => u16::from_be_bytes([b[0], b[1]]),
        })
    }

    fn u32_at(&self, at: usize) -> Result<u32, Refusal> {
        let b = self
            .data
            .get(at..at.checked_add(4).ok_or(BAD)?)
            .ok_or(BAD)?;
        Ok(match self.order {
            Order::Little => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            Order::Big => u32::from_be_bytes([b[0], b[1], b[2], b[3]]),
        })
    }

    /// The entries of the directory at `offset`, and the offset of the next
    /// directory, 0 for none.
    fn directory(&self, offset: u32) -> Result<(Vec<Entry>, u32), Refusal> {
        let start = usize::try_from(offset).map_err(|_| BAD)?;
        let count = usize::from(self.u16_at(start)?);
        // Reading the count checked that `start + 2` lies within the block.
        if (self.data.len() - start - 2) / 12 < count {
            return Err(BAD);
        }
        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            let at = start + 2 + i * 12;
            let tag = self.u16_at(at)?;
            let kind = self.u16_at(at + 2)?;
            let n = self.u32_at(at + 4)?;
            entries.push((tag, kind, n, at + 8));
        }
        let next = self.u32_at(start + 2 + count * 12)?;
        Ok((entries, next))
    }
}

/// Reads an EXIF block and refuses it when it records a location,
/// identifies a person or device, or holds a thumbnail.
///
/// `block` starts with the TIFF header. A leading `Exif\0\0`, which some
/// writers put into a PNG `eXIf` or a WebP `EXIF` chunk, is skipped.
pub(crate) fn read(block: &[u8]) -> Result<Exif, Refusal> {
    let data = block.strip_prefix(b"Exif\0\0").unwrap_or(block);
    let order = match data.get(0..4) {
        Some([b'I', b'I', 42, 0]) => Order::Little,
        Some([b'M', b'M', 0, 42]) => Order::Big,
        _ => return Err(BAD),
    };
    let reader = Reader { data, order };

    let mut exif = Exif::default();
    let mut read: Vec<u32> = Vec::new();
    let mut pending = vec![(reader.u32_at(4)?, Directory::First)];
    // Which of the EXIF, GPS and interoperability pointers were seen. Each
    // may occur once in the whole block, so no reader can take another
    // directory than the one checked here.
    let mut pointers = [false; 3];
    while let Some((offset, kind)) = pending.pop() {
        if read.contains(&offset) {
            return Err(Refusal::Malformed("an EXIF directory is reached twice"));
        }
        if read.len() == MAX_DIRECTORIES {
            return Err(Refusal::Malformed("too many EXIF directories"));
        }
        read.push(offset);
        let (entries, next) = reader.directory(offset)?;
        if matches!(kind, Directory::First | Directory::Next) && next != 0 {
            pending.push((next, Directory::Next));
        }
        for (tag, value_type, count, value_at) in entries {
            if kind == Directory::Gps {
                // A GPS directory with only the version is no location.
                if tag != TAG_GPS_VERSION_ID {
                    return Err(Refusal::LocationMetadata);
                }
                continue;
            }
            let refused = match tag {
                t if OWNER_TAGS.contains(&t) => Some(PersonalMetadata::Owner),
                t if SERIAL_TAGS.contains(&t) => Some(PersonalMetadata::SerialNumber),
                TAG_MAKER_NOTE => Some(PersonalMetadata::MakerNote),
                t if THUMBNAIL_TAGS.contains(&t) => Some(PersonalMetadata::Thumbnail),
                _ => None,
            };
            if let Some(refused) = refused {
                return Err(Refusal::PersonalMetadata(refused));
            }
            let pointer = match tag {
                TAG_EXIF_IFD => Some((0, Directory::Exif)),
                TAG_GPS_IFD => Some((1, Directory::Gps)),
                TAG_INTEROP_IFD => Some((2, Directory::Interop)),
                _ => None,
            };
            if let Some((index, target)) = pointer {
                if pointers[index] || count != 1 {
                    return Err(Refusal::Malformed("a repeated EXIF directory pointer"));
                }
                pointers[index] = true;
                pending.push((reader.u32_at(value_at)?, target));
            }
            // The orientation of the main image. One in another directory
            // describes something else, and viewers ignore it.
            if tag == TAG_ORIENTATION && kind == Directory::First {
                if value_type != TYPE_SHORT || count != 1 || exif.orientation.is_some() {
                    return Err(BAD);
                }
                let value = reader.u16_at(value_at)?;
                let orientation = Orientation::from_exif(value)
                    .ok_or(Refusal::Malformed("the EXIF orientation is not 1 to 8"))?;
                exif.orientation = Some(orientation);
            }
        }
    }
    Ok(exif)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A little-endian block whose first directory holds these SHORT
    /// entries and whose second, if any, these tags, both followed by the
    /// next-directory offset.
    fn block(first: &[(u16, u16)], second: &[u16]) -> Vec<u8> {
        let mut out = b"II\x2a\x00\x08\x00\x00\x00".to_vec();
        let second_at = 8 + 2 + first.len() * 12 + 4;
        out.extend_from_slice(&(first.len() as u16).to_le_bytes());
        for &(tag, value) in first {
            out.extend_from_slice(&tag.to_le_bytes());
            out.extend_from_slice(&TYPE_SHORT.to_le_bytes());
            out.extend_from_slice(&1u32.to_le_bytes());
            out.extend_from_slice(&u32::from(value).to_le_bytes());
        }
        let next = if second.is_empty() {
            0
        } else {
            second_at as u32
        };
        out.extend_from_slice(&next.to_le_bytes());
        if !second.is_empty() {
            out.extend_from_slice(&(second.len() as u16).to_le_bytes());
            for &tag in second {
                out.extend_from_slice(&tag.to_le_bytes());
                out.extend_from_slice(&4u16.to_le_bytes());
                out.extend_from_slice(&1u32.to_le_bytes());
                out.extend_from_slice(&0u32.to_le_bytes());
            }
            out.extend_from_slice(&0u32.to_le_bytes());
        }
        out
    }

    #[test]
    fn orientation() {
        let exif = read(&block(&[(TAG_ORIENTATION, 6)], &[])).unwrap();
        assert_eq!(exif.orientation, Some(Orientation::Rotate90));
        assert_eq!(read(&block(&[], &[])).unwrap().orientation, None);
        assert_eq!(
            read(&block(&[(TAG_ORIENTATION, 9)], &[])),
            Err(Refusal::Malformed("the EXIF orientation is not 1 to 8"))
        );
        assert_eq!(
            read(&block(&[(TAG_ORIENTATION, 1), (TAG_ORIENTATION, 6)], &[])),
            Err(BAD)
        );
        // An orientation in a later directory is not the main image's.
        let exif = read(&block(&[], &[TAG_ORIENTATION])).unwrap();
        assert_eq!(exif.orientation, None);
    }

    #[test]
    fn refused_tags_in_the_first_and_a_later_directory() {
        let cases = [
            (OWNER_TAGS[0], PersonalMetadata::Owner),
            (OWNER_TAGS[3], PersonalMetadata::Owner),
            (SERIAL_TAGS[2], PersonalMetadata::SerialNumber),
            (TAG_MAKER_NOTE, PersonalMetadata::MakerNote),
            (THUMBNAIL_TAGS[2], PersonalMetadata::Thumbnail),
        ];
        for (tag, kind) in cases {
            let refusal = Err(Refusal::PersonalMetadata(kind));
            assert_eq!(read(&block(&[(tag, 0)], &[])), refusal, "{tag:#x}");
            assert_eq!(read(&block(&[], &[tag])), refusal, "{tag:#x}");
        }
        // Copyright is the owner's choice and passes.
        assert!(read(&block(&[(0x8298, 0)], &[0x8298])).is_ok());
    }

    #[test]
    fn bad_offsets() {
        let mut b = block(&[(TAG_ORIENTATION, 1)], &[]);
        b[4] = 0xF0;
        assert_eq!(read(&b), Err(BAD));
        assert_eq!(read(b"II\x2a\x00"), Err(BAD));
        assert_eq!(read(b"XX\x2a\x00\x08\0\0\0"), Err(BAD));
        // A directory count that runs past the end.
        assert_eq!(read(b"II\x2a\x00\x08\0\0\0\xff\xff"), Err(BAD));
        // A directory without its next-directory offset.
        assert_eq!(read(b"II\x2a\x00\x08\0\0\0\0\0"), Err(BAD));
        // A next-directory chain that loops back to the first.
        let mut looped = block(&[], &[]);
        looped[10..14].copy_from_slice(&8u32.to_le_bytes());
        assert_eq!(
            read(&looped),
            Err(Refusal::Malformed("an EXIF directory is reached twice"))
        );
    }

    #[test]
    fn the_directory_count_is_bounded() {
        // A chain of empty directories, each pointing to the next.
        let chain = |n: usize| {
            let mut out = b"II\x2a\x00\x08\x00\x00\x00".to_vec();
            for i in 0..n {
                out.extend_from_slice(&0u16.to_le_bytes());
                let next = if i + 1 == n { 0 } else { 8 + (i + 1) * 6 };
                out.extend_from_slice(&(next as u32).to_le_bytes());
            }
            out
        };
        assert!(read(&chain(MAX_DIRECTORIES)).is_ok());
        assert_eq!(
            read(&chain(MAX_DIRECTORIES + 1)),
            Err(Refusal::Malformed("too many EXIF directories"))
        );
    }
}
