//! A reader for the few EXIF fields the hub needs: the orientation, and
//! whether the block records a location or identifies a person or device.
//!
//! EXIF is a TIFF structure: a header, then directories of 12-byte entries
//! whose values sit inline or at an offset. The reader reads the first
//! directory, the EXIF directory and the GPS directory it points to, and
//! nothing else. Every offset is checked against the block, each directory
//! is read once, and the entry count is bounded by the block size, so the
//! work is linear in the block.

use crate::{Orientation, PersonalMetadata, Refusal};

const TAG_ORIENTATION: u16 = 0x0112;
const TAG_ARTIST: u16 = 0x013B;
const TAG_EXIF_IFD: u16 = 0x8769;
const TAG_GPS_IFD: u16 = 0x8825;
const TAG_MAKER_NOTE: u16 = 0x927C;
const TAG_CAMERA_OWNER_NAME: u16 = 0xA430;
const TAG_BODY_SERIAL_NUMBER: u16 = 0xA431;
const TAG_LENS_SERIAL_NUMBER: u16 = 0xA435;
const TAG_GPS_VERSION_ID: u16 = 0x0000;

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

    /// The entries of the directory at `offset`, as (tag, type, count,
    /// position of the value field).
    fn directory(&self, offset: u32) -> Result<Vec<(u16, u16, u32, usize)>, Refusal> {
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
        Ok(entries)
    }
}

/// Reads an EXIF block and refuses it when it records a location or
/// identifies a person or device.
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
    let first = reader.u32_at(4)?;

    let mut exif = Exif::default();
    let mut exif_ifd = None;
    let mut gps_ifd = None;
    for (tag, kind, count, value_at) in reader.directory(first)? {
        match tag {
            TAG_ORIENTATION => {
                if kind != TYPE_SHORT || count != 1 || exif.orientation.is_some() {
                    return Err(BAD);
                }
                let value = reader.u16_at(value_at)?;
                let orientation = Orientation::from_exif(value)
                    .ok_or(Refusal::Malformed("the EXIF orientation is not 1 to 8"))?;
                exif.orientation = Some(orientation);
            }
            TAG_ARTIST => return Err(Refusal::PersonalMetadata(PersonalMetadata::Owner)),
            TAG_EXIF_IFD => exif_ifd = Some(reader.u32_at(value_at)?),
            TAG_GPS_IFD => gps_ifd = Some(reader.u32_at(value_at)?),
            _ => {}
        }
    }

    if let Some(offset) = gps_ifd
        && reader
            .directory(offset)?
            .iter()
            .any(|&(tag, ..)| tag != TAG_GPS_VERSION_ID)
    {
        return Err(Refusal::LocationMetadata);
    }

    if let Some(offset) = exif_ifd {
        for (tag, ..) in reader.directory(offset)? {
            match tag {
                TAG_CAMERA_OWNER_NAME => {
                    return Err(Refusal::PersonalMetadata(PersonalMetadata::Owner));
                }
                TAG_BODY_SERIAL_NUMBER | TAG_LENS_SERIAL_NUMBER => {
                    return Err(Refusal::PersonalMetadata(PersonalMetadata::SerialNumber));
                }
                TAG_MAKER_NOTE => {
                    return Err(Refusal::PersonalMetadata(PersonalMetadata::MakerNote));
                }
                // A GPS pointer belongs in the first directory. One here is
                // read the same way, so it cannot hide a location.
                TAG_GPS_IFD => return Err(Refusal::LocationMetadata),
                _ => {}
            }
        }
    }
    Ok(exif)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Builds a little-endian EXIF block with these first-directory entries
    /// of type SHORT and these EXIF-directory and GPS-directory tags.
    pub(crate) fn block(first: &[(u16, u16)], exif_tags: &[u16], gps_tags: &[u16]) -> Vec<u8> {
        let mut entries: Vec<(u16, u16, u32)> = first
            .iter()
            .map(|&(t, v)| (t, TYPE_SHORT, u32::from(v)))
            .collect();
        let n_first =
            first.len() + usize::from(!exif_tags.is_empty()) + usize::from(!gps_tags.is_empty());
        let first_len = 2 + n_first * 12 + 4;
        let exif_at = 8 + first_len;
        let exif_len = if exif_tags.is_empty() {
            0
        } else {
            2 + exif_tags.len() * 12 + 4
        };
        let gps_at = exif_at + exif_len;
        if !exif_tags.is_empty() {
            entries.push((TAG_EXIF_IFD, 4, exif_at as u32));
        }
        if !gps_tags.is_empty() {
            entries.push((TAG_GPS_IFD, 4, gps_at as u32));
        }
        let mut out = b"II\x2a\x00\x08\x00\x00\x00".to_vec();
        let push_dir = |out: &mut Vec<u8>, entries: &[(u16, u16, u32)]| {
            out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
            for &(tag, kind, value) in entries {
                out.extend_from_slice(&tag.to_le_bytes());
                out.extend_from_slice(&kind.to_le_bytes());
                out.extend_from_slice(&1u32.to_le_bytes());
                out.extend_from_slice(&value.to_le_bytes());
            }
            out.extend_from_slice(&0u32.to_le_bytes());
        };
        push_dir(&mut out, &entries);
        let other = |tags: &[u16]| tags.iter().map(|&t| (t, 4u16, 0u32)).collect::<Vec<_>>();
        if !exif_tags.is_empty() {
            push_dir(&mut out, &other(exif_tags));
        }
        if !gps_tags.is_empty() {
            push_dir(&mut out, &other(gps_tags));
        }
        out
    }

    #[test]
    fn orientation() {
        let exif = read(&block(&[(TAG_ORIENTATION, 6)], &[], &[])).unwrap();
        assert_eq!(exif.orientation, Some(Orientation::Rotate90));
        assert_eq!(read(&block(&[], &[], &[])).unwrap().orientation, None);
        assert_eq!(
            read(&block(&[(TAG_ORIENTATION, 9)], &[], &[])),
            Err(Refusal::Malformed("the EXIF orientation is not 1 to 8"))
        );
    }

    #[test]
    fn location_and_identity() {
        assert_eq!(
            read(&block(&[], &[], &[2, 4])),
            Err(Refusal::LocationMetadata)
        );
        // A GPS directory with only the version is no location.
        assert!(read(&block(&[], &[], &[TAG_GPS_VERSION_ID])).is_ok());
        assert_eq!(
            read(&block(&[(TAG_ARTIST, 0)], &[], &[])),
            Err(Refusal::PersonalMetadata(PersonalMetadata::Owner))
        );
        for (tag, kind) in [
            (TAG_CAMERA_OWNER_NAME, PersonalMetadata::Owner),
            (TAG_BODY_SERIAL_NUMBER, PersonalMetadata::SerialNumber),
            (TAG_LENS_SERIAL_NUMBER, PersonalMetadata::SerialNumber),
            (TAG_MAKER_NOTE, PersonalMetadata::MakerNote),
        ] {
            assert_eq!(
                read(&block(&[], &[tag], &[])),
                Err(Refusal::PersonalMetadata(kind))
            );
        }
        assert!(read(&block(&[], &[0x9003], &[])).is_ok());
    }

    #[test]
    fn bad_offsets() {
        let mut b = block(&[(TAG_ORIENTATION, 1)], &[], &[]);
        b[4] = 0xF0;
        assert_eq!(read(&b), Err(BAD));
        assert_eq!(read(b"II\x2a\x00"), Err(BAD));
        assert_eq!(read(b"XX\x2a\x00\x08\0\0\0"), Err(BAD));
        // A directory count that runs past the end.
        assert_eq!(read(b"II\x2a\x00\x08\0\0\0\xff\xff"), Err(BAD));
    }
}
