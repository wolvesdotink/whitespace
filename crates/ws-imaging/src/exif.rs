//! A reader for EXIF blocks: the orientation, and a check that the block
//! holds only fields the hub accepts and nothing else.
//!
//! EXIF is a TIFF structure: a header, then directories of 12-byte entries
//! whose values sit inline or at an offset. The reader reads the first
//! directory and every directory on its next-directory chain, and the EXIF,
//! GPS and interoperability directories that any of them points to. Every
//! tag in those directories must be on the list in [`ACCEPTED`], with a type
//! and count the list allows, and at most once in its directory; any other
//! tag is refused, as `unchecked` unless it is a refused tag the reader
//! names. A GPS directory may hold only the GPS version. Every byte of the
//! block must belong to the header, a directory or the value of an accepted
//! entry, apart from up to 3 bytes of padding after each; text holds only
//! NULs after its first NUL, the bytes an inline value leaves in its entry
//! are 0, and only the first directory and its chain may name a next
//! directory. So the block carries nothing the reader did not check.
//! Every offset is checked against the block, no directory is read twice,
//! at most [`MAX_DIRECTORIES`] are read, and the entry count is bounded by
//! the block size, so the work is linear in the block. The entries are
//! read in place: what the reader holds grows with the accepted values,
//! one range each, and not with the entry counts.

use crate::{Orientation, PersonalMetadata, Refusal};

const TAG_ORIENTATION: u16 = 0x0112;
const TAG_EXIF_IFD: u16 = 0x8769;
const TAG_GPS_IFD: u16 = 0x8825;
const TAG_INTEROP_IFD: u16 = 0xA005;
const TAG_GPS_VERSION_ID: u16 = 0x0000;

/// Tags that name a person: `Artist`, `CameraOwnerName`, `Photographer`,
/// `ImageEditor`, and `XPAuthor` and `XPComment`, which Windows Explorer
/// writes from the Authors and Comments fields of a file's properties.
const OWNER_TAGS: [u16; 6] = [0x013B, 0xA430, 0xA437, 0xA438, 0x9C9D, 0x9C9C];
/// Tags that identify a device or a picture across files: `BodySerialNumber`,
/// `LensSerialNumber`, the DNG `CameraSerialNumber` and `ImageUniqueID`.
const SERIAL_TAGS: [u16; 4] = [0xA431, 0xA435, 0xC62F, 0xA420];
const TAG_MAKER_NOTE: u16 = 0x927C;
/// Tags that locate a second image in the block: `StripOffsets`,
/// `TileOffsets`, and `JPEGInterchangeFormat` with its length.
const THUMBNAIL_TAGS: [u16; 4] = [0x0111, 0x0144, 0x0201, 0x0202];
/// An XMP packet inside EXIF (`XMLPacket`).
const TAG_XMP: u16 = 0x02BC;
/// IPTC data (`IPTC-NAA`) and Photoshop image resources, which hold IPTC.
const IPTC_TAGS: [u16; 2] = [0x83BB, 0x8649];

/// The most directories the reader reads in one block. A camera JPEG has
/// five: the first, the thumbnail's, EXIF, GPS and interoperability.
pub(crate) const MAX_DIRECTORIES: usize = 8;

const BYTE: u16 = 1;
const ASCII: u16 = 2;
const SHORT: u16 = 3;
const LONG: u16 = 4;
const RATIONAL: u16 = 5;
const UNDEFINED: u16 = 7;
const SRATIONAL: u16 = 10;
/// The TIFF type for a directory offset, which some writers use for the
/// pointer tags instead of LONG.
const IFD: u16 = 13;

/// The bytes of one value of each TIFF type, by type code.
fn type_size(kind: u16) -> Option<u64> {
    Some(match kind {
        1 | 2 | 6 | 7 => 1,
        3 | 8 => 2,
        4 | 9 | 11 | 13 => 4,
        5 | 10 | 12 => 8,
        _ => return None,
    })
}

/// No bound on the count beyond the block size and the metadata limit.
const ANY: u32 = u32::MAX;

/// A tag the hub accepts, in every directory but the GPS one, with the
/// types its value may have and the fewest and most values it may hold.
struct Accepted {
    tag: u16,
    types: &'static [u16],
    min_count: u32,
    max_count: u32,
}

/// A tag whose value has exactly `count` values.
const fn accept(tag: u16, types: &'static [u16], count: u32) -> Accepted {
    Accepted {
        tag,
        types,
        min_count: count,
        max_count: count,
    }
}

/// A tag whose value has from `min` to `max` values.
const fn accept_up_to(tag: u16, types: &'static [u16], min: u32, max: u32) -> Accepted {
    Accepted {
        tag,
        types,
        min_count: min,
        max_count: max,
    }
}

/// The tags the hub accepts. The crate README gives the reason for each.
/// A tag with a count fixed by the EXIF standard must have exactly that
/// count; any other at least one value. Free text is bounded only by the
/// metadata limit; device names by 256 bytes.
const ACCEPTED: &[Accepted] = &[
    // The layout of the image.
    accept(0x0100, &[SHORT, LONG], 1), // ImageWidth
    accept(0x0101, &[SHORT, LONG], 1), // ImageLength
    accept(TAG_ORIENTATION, &[SHORT], 1),
    accept(0x011A, &[RATIONAL], 1),    // XResolution
    accept(0x011B, &[RATIONAL], 1),    // YResolution
    accept(0x0128, &[SHORT], 1),       // ResolutionUnit
    accept(0x0213, &[SHORT], 1),       // YCbCrPositioning
    accept(0x9000, &[UNDEFINED], 4),   // ExifVersion
    accept(0x9101, &[UNDEFINED], 4),   // ComponentsConfiguration
    accept(0xA000, &[UNDEFINED], 4),   // FlashpixVersion
    accept(0xA001, &[SHORT], 1),       // ColorSpace
    accept(0xA002, &[SHORT, LONG], 1), // PixelXDimension
    accept(0xA003, &[SHORT, LONG], 1), // PixelYDimension
    // The device and the software.
    accept_up_to(0x010F, &[ASCII], 1, 256), // Make
    accept_up_to(0x0110, &[ASCII], 1, 256), // Model
    accept_up_to(0x0131, &[ASCII], 1, 256), // Software
    accept_up_to(0xA433, &[ASCII], 1, 256), // LensMake
    accept_up_to(0xA434, &[ASCII], 1, 256), // LensModel
    // When the photo was taken.
    accept_up_to(0x0132, &[ASCII], 1, 20), // DateTime
    accept_up_to(0x9003, &[ASCII], 1, 20), // DateTimeOriginal
    accept_up_to(0x9004, &[ASCII], 1, 20), // DateTimeDigitized
    accept_up_to(0x9010, &[ASCII], 1, 7),  // OffsetTime
    accept_up_to(0x9011, &[ASCII], 1, 7),  // OffsetTimeOriginal
    accept_up_to(0x9012, &[ASCII], 1, 7),  // OffsetTimeDigitized
    accept_up_to(0x9290, &[ASCII], 1, 16), // SubSecTime
    accept_up_to(0x9291, &[ASCII], 1, 16), // SubSecTimeOriginal
    accept_up_to(0x9292, &[ASCII], 1, 16), // SubSecTimeDigitized
    // The exposure.
    accept(0x829A, &[RATIONAL], 1),       // ExposureTime
    accept(0x829D, &[RATIONAL], 1),       // FNumber
    accept(0x8822, &[SHORT], 1),          // ExposureProgram
    accept_up_to(0x8827, &[SHORT], 1, 2), // PhotographicSensitivity
    accept(0x8830, &[SHORT], 1),          // SensitivityType
    accept(0x9201, &[SRATIONAL], 1),      // ShutterSpeedValue
    accept(0x9202, &[RATIONAL], 1),       // ApertureValue
    accept(0x9203, &[SRATIONAL], 1),      // BrightnessValue
    accept(0x9204, &[SRATIONAL], 1),      // ExposureBiasValue
    accept(0x9205, &[RATIONAL], 1),       // MaxApertureValue
    accept(0x9207, &[SHORT], 1),          // MeteringMode
    accept(0x9208, &[SHORT], 1),          // LightSource
    accept(0x9209, &[SHORT], 1),          // Flash
    accept(0x920A, &[RATIONAL], 1),       // FocalLength
    // A point, a circle or a rectangle.
    accept_up_to(0x9214, &[SHORT], 2, 4), // SubjectArea
    accept(0xA217, &[SHORT], 1),          // SensingMethod
    accept(0xA301, &[UNDEFINED], 1),      // SceneType
    accept(0xA401, &[SHORT], 1),          // CustomRendered
    accept(0xA402, &[SHORT], 1),          // ExposureMode
    accept(0xA403, &[SHORT], 1),          // WhiteBalance
    accept(0xA404, &[RATIONAL], 1),       // DigitalZoomRatio
    accept(0xA405, &[SHORT], 1),          // FocalLengthIn35mmFilm
    accept(0xA406, &[SHORT], 1),          // SceneCaptureType
    accept(0xA432, &[RATIONAL], 4),       // LensSpecification
    // Free text, which the hub cannot judge.
    accept_up_to(0x010E, &[ASCII], 1, ANY), // ImageDescription
    accept_up_to(0x8298, &[ASCII], 1, ANY), // Copyright
    accept_up_to(0x9286, &[UNDEFINED], 1, ANY), // UserComment
];

/// The tags of the interoperability directory: its index and version.
const INTEROP_ACCEPTED: &[Accepted] = &[
    accept_up_to(0x0001, &[ASCII], 1, 4), // InteroperabilityIndex
    accept(0x0002, &[UNDEFINED], 4),      // InteroperabilityVersion
];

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

/// A directory entry.
struct Entry {
    tag: u16,
    kind: u16,
    count: u32,
    /// The position of its 4-byte value field.
    field: usize,
}

struct Reader<'a> {
    data: &'a [u8],
    order: Order,
}

const BAD: Refusal = Refusal::Malformed("the EXIF block does not parse");

impl Reader<'_> {
    /// The `N` bytes at `at`.
    fn bytes_at<const N: usize>(&self, at: usize) -> Result<[u8; N], Refusal> {
        self.data
            .get(at..)
            .and_then(<[u8]>::first_chunk::<N>)
            .copied()
            .ok_or(BAD)
    }

    fn u16_at(&self, at: usize) -> Result<u16, Refusal> {
        let b = self.bytes_at(at)?;
        Ok(match self.order {
            Order::Little => u16::from_le_bytes(b),
            Order::Big => u16::from_be_bytes(b),
        })
    }

    fn u32_at(&self, at: usize) -> Result<u32, Refusal> {
        let b = self.bytes_at(at)?;
        Ok(match self.order {
            Order::Little => u32::from_le_bytes(b),
            Order::Big => u32::from_be_bytes(b),
        })
    }

    /// The entry count of the directory at `offset`, the offset of the
    /// next directory, 0 for none, and the end of the directory. The
    /// entries are read in place with [`Reader::entry`], so nothing is
    /// allocated by the count.
    fn directory(&self, offset: u32) -> Result<(usize, u32, usize), Refusal> {
        let start = usize::try_from(offset).map_err(|_| BAD)?;
        let count = usize::from(self.u16_at(start)?);
        // Reading the count checked that `start + 2` lies within the block,
        // so the subtractions do not saturate.
        let room = self.data.len().saturating_sub(start).saturating_sub(2);
        if room / 12 < count {
            return Err(BAD);
        }
        // The entries fit in the block, so these sums do not overflow.
        let end = start
            .checked_add(2)
            .and_then(|at| at.checked_add(count.checked_mul(12)?))
            .ok_or(BAD)?;
        let next = self.u32_at(end)?;
        Ok((count, next, end.checked_add(4).ok_or(BAD)?))
    }

    /// The entry `i` of the directory at `offset`.
    fn entry(&self, offset: u32, i: usize) -> Result<Entry, Refusal> {
        let at = usize::try_from(offset)
            .ok()
            .and_then(|start| start.checked_add(i.checked_mul(12)?.checked_add(2)?))
            .ok_or(BAD)?;
        let after = |n: usize| at.checked_add(n).ok_or(BAD);
        Ok(Entry {
            tag: self.u16_at(at)?,
            kind: self.u16_at(after(2)?)?,
            count: self.u32_at(after(4)?)?,
            field: after(8)?,
        })
    }

    /// The bytes of an entry's value: in its field when they fit in 4
    /// bytes, otherwise at the offset the field holds.
    fn value(&self, entry: &Entry) -> Result<(usize, usize), Refusal> {
        // A type takes at most 8 bytes and the count fits in a u32, so the
        // product fits in a u64.
        let size = type_size(entry.kind)
            .ok_or(BAD)?
            .saturating_mul(u64::from(entry.count));
        let size = usize::try_from(size).map_err(|_| BAD)?;
        let start = if size <= 4 {
            entry.field
        } else {
            usize::try_from(self.u32_at(entry.field)?).map_err(|_| BAD)?
        };
        let end = start.checked_add(size).ok_or(BAD)?;
        if end > self.data.len() {
            return Err(BAD);
        }
        Ok((start, end))
    }
}

/// The refusal for a tag the hub does not accept: the named kind for a
/// refused tag it recognises, `unchecked` for any other.
fn refused_kind(tag: u16) -> PersonalMetadata {
    match tag {
        t if OWNER_TAGS.contains(&t) => PersonalMetadata::Owner,
        t if SERIAL_TAGS.contains(&t) => PersonalMetadata::SerialNumber,
        TAG_MAKER_NOTE => PersonalMetadata::MakerNote,
        t if THUMBNAIL_TAGS.contains(&t) => PersonalMetadata::Thumbnail,
        TAG_XMP => PersonalMetadata::Xmp,
        t if IPTC_TAGS.contains(&t) => PersonalMetadata::Iptc,
        _ => PersonalMetadata::Unchecked,
    }
}

/// Padding the reader allows after the header, a directory or a value, so
/// that the next one starts on a word or double-word boundary.
const MAX_PADDING: usize = 3;

/// Reads an EXIF block and refuses it when it records a location, holds a
/// tag outside the accepted list, or holds bytes that no directory or
/// accepted value refers to.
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
    // The byte ranges the reader has accounted for: the header, each
    // directory and each accepted value.
    let mut used: Vec<(usize, usize)> = vec![(0, 8)];
    // A tag outside the list. The reader reads on, so that a tag it names
    // elsewhere in the block gives its own kind.
    let mut unchecked = false;
    let mut pending = vec![(reader.u32_at(4)?, Directory::First)];
    // Which of the EXIF, GPS and interoperability pointers were seen. Each
    // may occur once in the whole block, so no reader can take another
    // directory than the one checked here.
    let (mut exif_pointer, mut gps_pointer, mut interop_pointer) = (false, false, false);
    while let Some((offset, kind)) = pending.pop() {
        if read.contains(&offset) {
            return Err(Refusal::Malformed("an EXIF directory is reached twice"));
        }
        if read.len() == MAX_DIRECTORIES {
            return Err(Refusal::Malformed("too many EXIF directories"));
        }
        read.push(offset);
        let (count, next, end) = reader.directory(offset)?;
        used.push((offset as usize, end));
        if next != 0 {
            // Only the first directory starts a chain. Readers do not
            // follow the field in the others, so it must be 0.
            if !matches!(kind, Directory::First | Directory::Next) {
                return Err(Refusal::Malformed(
                    "an EXIF, GPS or interoperability directory with a next directory",
                ));
            }
            pending.push((next, Directory::Next));
        }
        // Readers differ on which of two entries with one tag they take.
        // One bit for each tag value.
        let mut seen = [0u64; 1024];
        for i in 0..count {
            let tag = reader.entry(offset, i)?.tag;
            let word = seen.get_mut(usize::from(tag / 64)).ok_or(BAD)?;
            let bit = 1u64 << (tag % 64);
            if *word & bit != 0 {
                return Err(Refusal::Malformed(
                    "an EXIF tag occurs twice in a directory",
                ));
            }
            *word |= bit;
        }
        for i in 0..count {
            let entry = reader.entry(offset, i)?;
            if kind == Directory::Gps {
                // A GPS directory with only the version is no location.
                if entry.tag != TAG_GPS_VERSION_ID {
                    return Err(Refusal::LocationMetadata);
                }
                if entry.kind != BYTE || entry.count != 4 {
                    return Err(Refusal::Malformed(
                        "an EXIF field of the wrong type or count",
                    ));
                }
                continue;
            }
            let pointer = match entry.tag {
                TAG_EXIF_IFD => Some((&mut exif_pointer, Directory::Exif)),
                TAG_GPS_IFD => Some((&mut gps_pointer, Directory::Gps)),
                TAG_INTEROP_IFD => Some((&mut interop_pointer, Directory::Interop)),
                _ => None,
            };
            if let Some((seen, target)) = pointer {
                if entry.count != 1 || !matches!(entry.kind, LONG | IFD) {
                    return Err(Refusal::Malformed(
                        "an EXIF directory pointer that is not one offset",
                    ));
                }
                if *seen {
                    return Err(Refusal::Malformed("a repeated EXIF directory pointer"));
                }
                *seen = true;
                pending.push((reader.u32_at(entry.field)?, target));
                continue;
            }
            let list = if kind == Directory::Interop {
                INTEROP_ACCEPTED
            } else {
                ACCEPTED
            };
            let Some(accepted) = list.iter().find(|a| a.tag == entry.tag) else {
                match refused_kind(entry.tag) {
                    PersonalMetadata::Unchecked => unchecked = true,
                    named => return Err(Refusal::PersonalMetadata(named)),
                }
                continue;
            };
            if !accepted.types.contains(&entry.kind)
                || !(accepted.min_count..=accepted.max_count).contains(&entry.count)
            {
                return Err(Refusal::Malformed(
                    "an EXIF field of the wrong type or count",
                ));
            }
            let (start, end) = reader.value(&entry)?;
            // `value` gives `start` at or below `end`.
            if end.saturating_sub(start) > 4 {
                used.push((start, end));
            } else if data
                .get(end..entry.field.saturating_add(4))
                .is_none_or(|unused| unused.iter().any(|&b| b != 0))
            {
                // The bytes of the field that an inline value leaves.
                return Err(Refusal::Malformed(
                    "unused bytes of an EXIF field are not 0",
                ));
            }
            if entry.kind == ASCII {
                // Text ends at its first NUL. Only NULs may follow, up to
                // the count, so nothing hides behind the text.
                let text = data.get(start..end).ok_or(BAD)?;
                if text.iter().skip_while(|&&b| b != 0).any(|&b| b != 0) {
                    return Err(Refusal::Malformed("bytes after the end of an EXIF text"));
                }
            }
            // The orientation of the main image. One in another directory
            // describes something else, and viewers ignore it.
            if entry.tag == TAG_ORIENTATION && kind == Directory::First {
                if exif.orientation.is_some() {
                    return Err(BAD);
                }
                let value = reader.u16_at(entry.field)?;
                let orientation = Orientation::from_exif(value)
                    .ok_or(Refusal::Malformed("the EXIF orientation is not 1 to 8"))?;
                exif.orientation = Some(orientation);
            }
        }
    }
    if unchecked {
        return Err(Refusal::PersonalMetadata(PersonalMetadata::Unchecked));
    }
    check_coverage(used, data.len())?;
    Ok(exif)
}

/// Checks that the ranges do not overlap and leave no more than
/// [`MAX_PADDING`] bytes between them or at the end of the block.
fn check_coverage(mut used: Vec<(usize, usize)>, len: usize) -> Result<(), Refusal> {
    used.sort_unstable();
    let mut covered = 0;
    for (start, end) in used {
        match start.checked_sub(covered) {
            None => return Err(Refusal::Malformed("EXIF values overlap")),
            Some(gap) if gap > MAX_PADDING => {
                return Err(Refusal::Malformed(
                    "an EXIF block holds bytes nothing refers to",
                ));
            }
            Some(_) => {}
        }
        covered = end;
    }
    // Every range ends inside the block.
    if len.checked_sub(covered).ok_or(BAD)? > MAX_PADDING {
        return Err(Refusal::Malformed(
            "an EXIF block holds bytes nothing refers to",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A little-endian block whose first and second directories hold these
    /// SHORT entries, each followed by the next-directory offset. Without
    /// entries for the second, there is no second directory.
    fn block(first: &[(u16, u16)], second: &[u16]) -> Vec<u8> {
        let mut out = b"II\x2a\x00\x08\x00\x00\x00".to_vec();
        let second_at = 8 + 2 + first.len() * 12 + 4;
        let entries = |out: &mut Vec<u8>, entries: &[(u16, u16)]| {
            out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
            for &(tag, value) in entries {
                out.extend_from_slice(&tag.to_le_bytes());
                out.extend_from_slice(&SHORT.to_le_bytes());
                out.extend_from_slice(&1u32.to_le_bytes());
                out.extend_from_slice(&u32::from(value).to_le_bytes());
            }
        };
        entries(&mut out, first);
        let next = if second.is_empty() {
            0
        } else {
            second_at as u32
        };
        out.extend_from_slice(&next.to_le_bytes());
        if !second.is_empty() {
            let second: Vec<(u16, u16)> = second.iter().map(|&t| (t, 1)).collect();
            entries(&mut out, &second);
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
            Err(Refusal::Malformed(
                "an EXIF tag occurs twice in a directory"
            ))
        );
        // An orientation entry with no value is no orientation; it is
        // refused, not read from its field.
        let mut empty = block(&[(TAG_ORIENTATION, 6)], &[]);
        empty[14..18].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(
            read(&empty),
            Err(Refusal::Malformed(
                "an EXIF field of the wrong type or count"
            ))
        );
        // An orientation in a later directory is not the main image's.
        let exif = read(&block(&[], &[TAG_ORIENTATION])).unwrap();
        assert_eq!(exif.orientation, None);
    }

    #[test]
    fn refused_tags_in_the_first_and_a_later_directory() {
        let cases = [
            (OWNER_TAGS[0], PersonalMetadata::Owner),
            (OWNER_TAGS[5], PersonalMetadata::Owner),
            (SERIAL_TAGS[2], PersonalMetadata::SerialNumber),
            (TAG_MAKER_NOTE, PersonalMetadata::MakerNote),
            (THUMBNAIL_TAGS[2], PersonalMetadata::Thumbnail),
            (TAG_XMP, PersonalMetadata::Xmp),
            (IPTC_TAGS[1], PersonalMetadata::Iptc),
            (0xFDE8, PersonalMetadata::Unchecked),
        ];
        for (tag, kind) in cases {
            let refusal = Err(Refusal::PersonalMetadata(kind));
            assert_eq!(read(&block(&[(tag, 0)], &[])), refusal, "{tag:#x}");
            assert_eq!(read(&block(&[], &[tag])), refusal, "{tag:#x}");
        }
        // A tag the reader names wins over an unknown one before it.
        assert_eq!(
            read(&block(&[(0xFDE8, 0)], &[OWNER_TAGS[0]])),
            Err(Refusal::PersonalMetadata(PersonalMetadata::Owner))
        );
        // An accepted tag passes in either directory.
        assert!(read(&block(&[(0x0128, 2)], &[0x0128])).is_ok());
    }

    #[test]
    fn accepted_tags_need_their_type_and_count() {
        // Copyright is ASCII, not SHORT.
        assert_eq!(
            read(&block(&[(0x8298, 0)], &[])),
            Err(Refusal::Malformed(
                "an EXIF field of the wrong type or count"
            ))
        );
        // The interoperability tags count only in their own directory: in
        // the first, tag 1 is no tag the hub reads.
        assert_eq!(
            read(&block(&[(0x0001, 0)], &[])),
            Err(Refusal::PersonalMetadata(PersonalMetadata::Unchecked))
        );
    }

    #[test]
    fn pointers_are_single_offsets_seen_once() {
        // Two EXIF pointers to one empty directory, in one directory and in
        // the first and the second.
        let mut twice = block(&[(TAG_EXIF_IFD, 0), (TAG_EXIF_IFD, 0)], &[]);
        for (kind, value) in [(12, 18), (24, 30)] {
            twice[kind..kind + 2].copy_from_slice(&LONG.to_le_bytes());
            twice[value..value + 4].copy_from_slice(&38u32.to_le_bytes());
        }
        twice.extend_from_slice(&[0; 6]);
        assert_eq!(
            read(&twice),
            Err(Refusal::Malformed(
                "an EXIF tag occurs twice in a directory"
            ))
        );
        let mut chained = block(&[(TAG_EXIF_IFD, 0)], &[TAG_EXIF_IFD]);
        for (kind, value) in [(12, 18), (30, 36)] {
            chained[kind..kind + 2].copy_from_slice(&LONG.to_le_bytes());
            chained[value..value + 4].copy_from_slice(&44u32.to_le_bytes());
        }
        chained.extend_from_slice(&[0; 6]);
        assert_eq!(
            read(&chained),
            Err(Refusal::Malformed("a repeated EXIF directory pointer"))
        );
        // A GPS pointer with a count of 2.
        let mut counted = block(&[(TAG_GPS_IFD, 0)], &[]);
        counted[12..14].copy_from_slice(&LONG.to_le_bytes());
        counted[14..18].copy_from_slice(&2u32.to_le_bytes());
        assert_eq!(
            read(&counted),
            Err(Refusal::Malformed(
                "an EXIF directory pointer that is not one offset"
            ))
        );
    }

    #[test]
    fn every_byte_is_accounted_for() {
        let mut b = block(&[(TAG_ORIENTATION, 1)], &[]);
        // Padding to a double-word boundary passes.
        b.extend_from_slice(&[0; 3]);
        assert!(read(&b).is_ok());
        b.push(0);
        assert_eq!(
            read(&b),
            Err(Refusal::Malformed(
                "an EXIF block holds bytes nothing refers to"
            ))
        );
        // Up to 3 bytes between the header and the first directory pass,
        // and 4 do not.
        let after = |gap: u8| {
            let mut b = b"II\x2a\x00".to_vec();
            b.extend_from_slice(&(8 + u32::from(gap)).to_le_bytes());
            b.extend_from_slice(&vec![0; usize::from(gap)]);
            // An empty directory without a next one.
            b.extend_from_slice(&[0; 6]);
            read(&b)
        };
        assert!(after(3).is_ok());
        assert_eq!(
            after(4),
            Err(Refusal::Malformed(
                "an EXIF block holds bytes nothing refers to"
            ))
        );
        // Bytes between the header and the first directory.
        let mut gap = b"II\x2a\x00\x10\x00\x00\x00".to_vec();
        gap.extend_from_slice(&[0x89, b'P', b'N', b'G', 0, 0, 0, 0]);
        gap.extend_from_slice(&[0; 6]);
        assert_eq!(
            read(&gap),
            Err(Refusal::Malformed(
                "an EXIF block holds bytes nothing refers to"
            ))
        );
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
