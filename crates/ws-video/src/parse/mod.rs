//! Box tree reader: cursor, box walker with schemas, and top-level scan.

use crate::error::{Limit, Refusal};
use crate::{MAX_MOOV_BYTES, VideoDesc, VideoInput};

mod aac;
mod avc;
mod tables;
mod track;

pub(crate) const MAX_NON_ALLOWLIST: usize = 64;
const MAX_TOP_BOXES: usize = 256;

// -- cursor over a byte slice ------------------------------------------------

/// Checked reader over `&[u8]`. Every read returns `Refusal` on underflow
/// so the caller never indexes.
pub(crate) struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    pub fn advance(&mut self, n: usize) -> Result<(), Refusal> {
        self.pos = self
            .pos
            .checked_add(n)
            .filter(|&p| p <= self.data.len())
            .ok_or(Refusal::Truncated)?;
        Ok(())
    }

    pub fn read_array<const N: usize>(&mut self) -> Result<[u8; N], Refusal> {
        let chunk = self
            .data
            .get(self.pos..)
            .and_then(|d| d.first_chunk::<N>())
            .ok_or(Refusal::Truncated)?;
        self.pos = self.pos.checked_add(N).ok_or(Refusal::Truncated)?;
        Ok(*chunk)
    }

    pub fn read_u8(&mut self) -> Result<u8, Refusal> {
        Ok(self.read_array::<1>()?[0])
    }

    pub fn read_u16(&mut self) -> Result<u16, Refusal> {
        Ok(u16::from_be_bytes(self.read_array()?))
    }

    pub fn read_u32(&mut self) -> Result<u32, Refusal> {
        Ok(u32::from_be_bytes(self.read_array()?))
    }

    pub fn read_u64(&mut self) -> Result<u64, Refusal> {
        Ok(u64::from_be_bytes(self.read_array()?))
    }

    pub fn read_i32(&mut self) -> Result<i32, Refusal> {
        Ok(i32::from_be_bytes(self.read_array()?))
    }

    pub fn read_i64(&mut self) -> Result<i64, Refusal> {
        Ok(i64::from_be_bytes(self.read_array()?))
    }

    pub fn read_4cc(&mut self) -> Result<[u8; 4], Refusal> {
        self.read_array()
    }

    /// Return the remaining bytes without consuming them.
    pub fn rest(&self) -> &'a [u8] {
        self.data.get(self.pos..).unwrap_or(&[])
    }

    /// Return `n` bytes and advance.
    pub fn read_exact(&mut self, n: usize) -> Result<&'a [u8], Refusal> {
        let end = self.pos.checked_add(n).ok_or(Refusal::Truncated)?;
        let slice = self.data.get(self.pos..end).ok_or(Refusal::Truncated)?;
        self.pos = end;
        Ok(slice)
    }

    /// Refuse if any bytes remain in the cursor.
    pub fn finish(&self) -> Result<(), Refusal> {
        if self.remaining() > 0 {
            Err(Refusal::Malformed("left-over bytes in box"))
        } else {
            Ok(())
        }
    }
}

// -- box entry and iterator --------------------------------------------------

pub(crate) struct BoxEntry<'a> {
    pub box_type: [u8; 4],
    pub body: &'a [u8],
}

struct BoxIter<'a> {
    data: &'a [u8],
    offset: usize,
}

impl<'a> BoxIter<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, offset: 0 }
    }
}

impl<'a> Iterator for BoxIter<'a> {
    type Item = Result<BoxEntry<'a>, Refusal>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.offset >= self.data.len() {
            return None;
        }
        let rest = self.data.get(self.offset..)?;
        if rest.len() < 8 {
            return Some(Err(Refusal::Truncated));
        }
        let mut c = Cursor::new(rest);
        let size_field = match c.read_u32() {
            Ok(v) => v,
            Err(e) => return Some(Err(e)),
        };
        let box_type = match c.read_4cc() {
            Ok(v) => v,
            Err(e) => return Some(Err(e)),
        };

        let (box_size, header_len): (usize, usize) = if size_field == 1 {
            if rest.len() < 16 {
                return Some(Err(Refusal::Truncated));
            }
            let ext = match c.read_u64() {
                Ok(v) => v,
                Err(e) => return Some(Err(e)),
            };
            match usize::try_from(ext) {
                Ok(s) if s >= 16 => (s, 16),
                _ => return Some(Err(Refusal::Malformed("64-bit box size too small"))),
            }
        } else if size_field == 0 {
            (rest.len(), 8)
        } else {
            let s = size_field as usize;
            if s < 8 {
                return Some(Err(Refusal::Malformed("box size smaller than header")));
            }
            (s, 8)
        };

        if box_size > rest.len() {
            return Some(Err(Refusal::Malformed("box size exceeds parent")));
        }
        let body = match rest.get(header_len..box_size) {
            Some(b) => b,
            None => return Some(Err(Refusal::Truncated)),
        };
        self.offset = match self.offset.checked_add(box_size) {
            Some(o) => o,
            None => return Some(Err(Refusal::Truncated)),
        };
        Some(Ok(BoxEntry { box_type, body }))
    }
}

// -- container walking with schemas ------------------------------------------

/// A child rule for a container's schema. Each rule lists one or more box
/// types that count as a single slot (stco/co64 count as one).
pub(crate) struct ChildRule {
    pub types: &'static [[u8; 4]],
    pub required: bool,
    pub allow_multiple: bool,
}

/// Walk a container to its end, noting non-allowlist boxes and refusing
/// duplicates or missing required children.
pub(crate) fn walk_container<'a>(
    body: &'a [u8],
    rules: &[ChildRule],
    non_allowlist: &mut Vec<[u8; 4]>,
) -> Result<Vec<BoxEntry<'a>>, Refusal> {
    let mut seen = vec![false; rules.len()];
    let mut entries = Vec::new();

    for result in BoxIter::new(body) {
        let entry = result?;
        let mut matched = false;
        for (i, rule) in rules.iter().enumerate() {
            if rule.types.contains(&entry.box_type) {
                let already = seen.get(i).copied().unwrap_or(false);
                if already && !rule.allow_multiple {
                    return Err(Refusal::Malformed("duplicate box"));
                }
                if let Some(s) = seen.get_mut(i) {
                    *s = true;
                }
                matched = true;
                break;
            }
        }
        if !matched {
            note(non_allowlist, entry.box_type);
        }
        entries.push(entry);
    }

    for (i, rule) in rules.iter().enumerate() {
        if rule.required && !seen.get(i).copied().unwrap_or(false) {
            return Err(Refusal::Malformed("missing required box"));
        }
    }

    Ok(entries)
}

/// Record a non-allowlist box type, up to the limit.
pub(crate) fn note(list: &mut Vec<[u8; 4]>, t: [u8; 4]) {
    if list.len() < MAX_NON_ALLOWLIST && !list.contains(&t) {
        list.push(t);
    }
}

/// Read a full box header (version + 3 flags bytes). Refuses version > 1.
pub(crate) fn full_box_header(body: &[u8]) -> Result<(u8, &[u8]), Refusal> {
    if body.len() < 4 {
        return Err(Refusal::Truncated);
    }
    let version = body.first().copied().ok_or(Refusal::Truncated)?;
    if version > 1 {
        return Err(Refusal::Malformed("box version above 1"));
    }
    Ok((version, body.get(4..).ok_or(Refusal::Truncated)?))
}

/// Check that `count` entries of `entry_size` bytes exactly fill the
/// remaining cursor. Returns count as usize. Prevents unbounded allocation
/// because the cursor's data is bounded by the moov size.
pub(crate) fn check_table(c: &Cursor<'_>, count: u32, entry_size: usize) -> Result<usize, Refusal> {
    let n = count as usize;
    let needed = n
        .checked_mul(entry_size)
        .ok_or(Refusal::Malformed("table overflow"))?;
    if needed != c.remaining() {
        return Err(Refusal::Malformed("table does not fill box exactly"));
    }
    Ok(n)
}

// -- top-level scan ----------------------------------------------------------

/// Everything parse_file returns for describe and inspect.
pub(crate) struct ParseResult {
    pub desc: VideoDesc,
    /// (ticks, timescale) pairs to check against the duration limit.
    pub duration_entries: Vec<(u64, u32)>,
}

pub(crate) fn parse_file(input: &(impl VideoInput + ?Sized)) -> Result<ParseResult, Refusal> {
    let file_len = input.len();
    let mut offset: u64 = 0;
    let mut moov_data: Option<Vec<u8>> = None;
    let mut mdat_start: Option<u64> = None;
    let mut mdat_end: Option<u64> = None;
    let mut has_ftyp = false;
    let mut non_allowlist: Vec<[u8; 4]> = Vec::new();
    let mut box_count: usize = 0;

    while offset < file_len {
        if box_count >= MAX_TOP_BOXES {
            return Err(Refusal::Malformed("too many top-level boxes"));
        }
        box_count = box_count
            .checked_add(1)
            .ok_or(Refusal::Malformed("overflow"))?;

        let hdr_end = offset.checked_add(8).ok_or(Refusal::Truncated)?;
        if hdr_end > file_len {
            return Err(Refusal::Truncated);
        }
        let mut hdr = [0u8; 8];
        read_at(input, offset, &mut hdr)?;
        let size_field = u32::from_be_bytes(*hdr.first_chunk::<4>().ok_or(Refusal::Truncated)?);
        let box_type: [u8; 4] = *hdr
            .get(4..8)
            .and_then(|s| <&[u8; 4]>::try_from(s).ok())
            .ok_or(Refusal::Truncated)?;

        let (box_size, header_len): (u64, u64) = if size_field == 1 {
            let ext_end = offset.checked_add(16).ok_or(Refusal::Truncated)?;
            if ext_end > file_len {
                return Err(Refusal::Truncated);
            }
            let mut ext = [0u8; 8];
            read_at(
                input,
                offset.checked_add(8).ok_or(Refusal::Truncated)?,
                &mut ext,
            )?;
            let s = u64::from_be_bytes(ext);
            if s < 16 {
                return Err(Refusal::Malformed("64-bit box size too small"));
            }
            (s, 16)
        } else if size_field == 0 {
            (file_len.checked_sub(offset).ok_or(Refusal::Truncated)?, 8)
        } else {
            let s = u64::from(size_field);
            if s < 8 {
                return Err(Refusal::Malformed("box size smaller than header"));
            }
            (s, 8)
        };

        let end = offset.checked_add(box_size).ok_or(Refusal::Truncated)?;
        if end > file_len {
            return Err(Refusal::Truncated);
        }

        match &box_type {
            b"ftyp" => {
                if has_ftyp {
                    return Err(Refusal::Malformed("more than one ftyp"));
                }
                has_ftyp = true;
            }
            b"moov" => {
                if moov_data.is_some() {
                    return Err(Refusal::Malformed("more than one moov"));
                }
                let body_len = box_size
                    .checked_sub(header_len)
                    .ok_or(Refusal::Malformed("header overflows size"))?;
                if body_len > MAX_MOOV_BYTES as u64 {
                    return Err(Refusal::OverLimit(Limit::MoovSize));
                }
                let len =
                    usize::try_from(body_len).map_err(|_| Refusal::OverLimit(Limit::MoovSize))?;
                let mut buf = Vec::new();
                buf.try_reserve_exact(len)
                    .map_err(|_| Refusal::OverLimit(Limit::MoovSize))?;
                buf.resize(len, 0);
                read_at(
                    input,
                    offset.checked_add(header_len).ok_or(Refusal::Truncated)?,
                    &mut buf,
                )?;
                moov_data = Some(buf);
            }
            b"mdat" => {
                if mdat_start.is_some() {
                    return Err(Refusal::Malformed("more than one mdat"));
                }
                mdat_start = Some(offset.checked_add(header_len).ok_or(Refusal::Truncated)?);
                mdat_end = Some(end);
            }
            b"moof" => return Err(Refusal::Fragmented),
            _ => {
                note(&mut non_allowlist, box_type);
            }
        }
        offset = end;
    }

    if !has_ftyp {
        return Err(Refusal::Malformed("no ftyp"));
    }
    let moov = moov_data.ok_or(Refusal::Malformed("no moov"))?;
    let ms = mdat_start.ok_or(Refusal::Malformed("no mdat"))?;
    let me = mdat_end.ok_or(Refusal::Malformed("no mdat"))?;

    track::parse_moov(&moov, file_len, ms, me, non_allowlist)
}

fn read_at(input: &(impl VideoInput + ?Sized), offset: u64, buf: &mut [u8]) -> Result<(), Refusal> {
    input
        .read_at(offset, buf)
        .map_err(|e| Refusal::Io(e.to_string()))
}
