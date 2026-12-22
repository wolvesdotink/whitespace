//! Reading boxes inside `moov`: a checked cursor, the walk over a
//! container's children, and the row count of a table.

use crate::error::Refusal;

/// A box type.
pub(crate) type Kind = [u8; 4];

/// The bytes of a box that are not read yet. A read past the end is
/// [`Refusal::Truncated`].
#[derive(Clone, Copy)]
pub(crate) struct Cursor<'a>(pub &'a [u8]);

impl<'a> Cursor<'a> {
    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8], Refusal> {
        let (head, tail) = self.0.split_at_checked(n).ok_or(Refusal::Truncated)?;
        self.0 = tail;
        Ok(head)
    }

    pub fn array<const N: usize>(&mut self) -> Result<[u8; N], Refusal> {
        let (head, tail) = self.0.split_first_chunk().ok_or(Refusal::Truncated)?;
        self.0 = tail;
        Ok(*head)
    }

    pub fn u8(&mut self) -> Result<u8, Refusal> {
        self.array().map(u8::from_be_bytes)
    }

    pub fn u16(&mut self) -> Result<u16, Refusal> {
        self.array().map(u16::from_be_bytes)
    }

    pub fn u32(&mut self) -> Result<u32, Refusal> {
        self.array().map(u32::from_be_bytes)
    }

    /// A field that has 32 bits in version 0 of its box and 64 in version 1.
    pub fn long(&mut self, version: u8) -> Result<u64, Refusal> {
        if version == 0 {
            self.u32().map(u64::from)
        } else {
            self.array().map(u64::from_be_bytes)
        }
    }

    /// The version of a full box, whose flags are not looked at. Refuses one
    /// above `highest`, because its layout is not known.
    pub fn version(&mut self, highest: u8) -> Result<u8, Refusal> {
        let [version, _, _, _] = self.array()?;
        if version > highest {
            return Err(Refusal::Malformed("unknown box version"));
        }
        Ok(version)
    }

    /// Every leaf ends with this call: the box holds its fields and no more.
    pub fn finish(self) -> Result<(), Refusal> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(Refusal::Malformed("bytes left over in a box"))
        }
    }

    /// The next box. Inside `moov` a box states its size in 32 bits: the
    /// sizes 0 ("to the end") and 1 ("64 bits follow") are refused.
    fn next_box(&mut self) -> Result<(Kind, &'a [u8]), Refusal> {
        let size = usize::try_from(self.u32()?).ok();
        let kind = self.array()?;
        let body = size
            .and_then(|size| size.checked_sub(8))
            .ok_or(Refusal::Malformed("box size smaller than its header"))?;
        let body = self
            .bytes(body)
            .map_err(|_| Refusal::Malformed("box larger than its parent"))?;
        Ok((kind, body))
    }
}

/// The rows of a sample table, `N` big-endian 32-bit words each.
pub(crate) type Rows<'a, const N: usize> = &'a [[[u8; 4]; N]];

/// Reads a row count and the rows, which fill the rest of the box exactly.
/// The rows are borrowed from the box: a count allocates nothing.
pub(crate) fn rows<const N: usize>(mut c: Cursor<'_>) -> Result<Rows<'_, N>, Refusal> {
    let count = c.u32()?;
    let (words, odd_bytes) = c.0.as_chunks();
    let (rows, odd_words) = words.as_chunks();
    if u32::try_from(rows.len()) != Ok(count) || !odd_bytes.is_empty() || !odd_words.is_empty() {
        return Err(Refusal::Malformed("a table does not fill its box"));
    }
    Ok(rows)
}

/// The one box a `stsd` or a `dref` holds. Version 0 only: players read the
/// audio entry of a version 1 `stsd` in another layout.
pub(crate) fn only_entry(body: &[u8]) -> Result<(Kind, &[u8]), Refusal> {
    let mut c = Cursor(body);
    c.version(0)?;
    if c.u32()? != 1 {
        return Err(Refusal::Malformed("not exactly one entry"));
    }
    let entry = c.next_box()?;
    c.finish()?;
    Ok(entry)
}

/// The box types found outside the allowlist, without repeats.
#[derive(Default)]
pub(crate) struct Noted(pub Vec<Kind>);

impl Noted {
    const MOST: usize = 64;

    pub fn add(&mut self, kind: Kind) {
        if self.0.len() < Self::MOST && !self.0.contains(&kind) {
            self.0.push(kind);
        }
    }
}

/// The bodies of a container's required children and of its optional ones, in
/// the order the caller named them.
type Children<'a, const R: usize, const O: usize> = ([&'a [u8]; R], [Option<&'a [u8]>; O]);

/// Reads a container to its end. A child named in neither list is noted; a
/// second one of a named type and a missing required one are refused.
pub(crate) fn walk<'a, const R: usize, const O: usize>(
    body: &'a [u8],
    required: [&Kind; R],
    optional: [&Kind; O],
    noted: &mut Noted,
) -> Result<Children<'a, R, O>, Refusal> {
    walk_with(body, required, optional, |kind, _| noted.add(kind))
}

/// [`walk`] with the caller's own use of the children named in neither list.
pub(crate) fn walk_with<'a, const R: usize, const O: usize>(
    body: &'a [u8],
    required: [&Kind; R],
    optional: [&Kind; O],
    mut unlisted: impl FnMut(Kind, &'a [u8]),
) -> Result<Children<'a, R, O>, Refusal> {
    let mut must = [None; R];
    let mut may = [None; O];
    let mut c = Cursor(body);
    while !c.0.is_empty() {
        let (kind, body) = c.next_box()?;
        let slot = required
            .iter()
            .zip(must.iter_mut())
            .chain(optional.iter().zip(may.iter_mut()))
            .find(|(name, _)| ***name == kind);
        match slot {
            None => unlisted(kind, body),
            Some((_, slot)) if slot.is_none() => *slot = Some(body),
            Some(_) => return Err(Refusal::Malformed("duplicate box")),
        }
    }
    let mut found: [&[u8]; R] = [&[]; R];
    for (found, body) in found.iter_mut().zip(must) {
        *found = body.ok_or(Refusal::Malformed("missing required box"))?;
    }
    Ok((found, may))
}
