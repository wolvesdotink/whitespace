//! A check of ICC profiles: the header and the tag table, not the tags.
//!
//! An ICC profile is a 128-byte header, a table of tags and the tags' data.
//! The check refuses a profile whose size field disagrees with its length,
//! whose tag table or tags run past the end, whose tags overlap other than
//! by sharing the same data, or that holds bytes no tag refers to beyond 3
//! bytes of padding after each. It accepts only the tags of the ICC
//! specification (ICC.1:2022 and the version 2 tags of ICC.1:2001-04),
//! refuses the `meta` tag, a dictionary of free keys and values, and
//! bounds each tag that holds text. It does not parse the tags' data.
//!
//! The hub reads pixels as sRGB and browsers apply the profile, so a
//! profile can make viewers see another picture than the hub. The check
//! accepts only display profiles without lookup tables: a matrix and tone
//! curves, or a grey tone curve. A lookup table, which browsers apply in
//! preference to the matrix, can map every colour anywhere. The matrix and
//! the curves are not checked; see the crate README.

use crate::{PersonalMetadata, Refusal};

/// The most bytes of a tag that holds text, such as the description and
/// the copyright. The text of an ordinary profile takes a few hundred.
pub(crate) const MAX_TEXT_TAG: usize = 4096;

/// Padding allowed after the tag table and after each tag, so the next one
/// starts on a 4-byte boundary as the specification requires.
const MAX_PADDING: usize = 3;

/// The tags of the specification, version 4 and version 2.
const TAGS: [&[u8; 4]; 63] = [
    b"A2B0", b"A2B1", b"A2B2", b"B2A0", b"B2A1", b"B2A2", b"B2D0", b"B2D1", b"B2D2", b"B2D3",
    b"D2B0", b"D2B1", b"D2B2", b"D2B3", b"bXYZ", b"bTRC", b"calt", b"targ", b"chad", b"chrm",
    b"cicp", b"clro", b"clrt", b"clot", b"ciis", b"cprt", b"desc", b"dmnd", b"dmdd", b"gamt",
    b"kTRC", b"gXYZ", b"gTRC", b"lumi", b"meas", b"wtpt", b"ncl2", b"resp", b"rig0", b"pre0",
    b"pre1", b"pre2", b"pseq", b"psid", b"rXYZ", b"rTRC", b"rig2", b"tech", b"vued", b"view",
    // Version 2 only.
    b"bkpt", b"bfd ", b"crdi", b"devs", b"ncol", b"psd0", b"psd1", b"psd2", b"psd3", b"ps2s",
    b"ps2i", b"scrd", b"scrn",
];

/// Tags that transform colours through a lookup table, or by code points
/// that browsers apply (`cicp`, which can name the PQ and HLG transfer
/// functions), rather than through a matrix and tone curves.
const TRANSFORM_TAGS: [&[u8; 4]; 19] = [
    b"A2B0", b"A2B1", b"A2B2", b"B2A0", b"B2A1", b"B2A2", b"B2D0", b"B2D1", b"B2D2", b"B2D3",
    b"D2B0", b"D2B1", b"D2B2", b"D2B3", b"gamt", b"pre0", b"pre1", b"pre2", b"cicp",
];

/// Tags whose data is text, or holds descriptions as text: each is bounded
/// by [`MAX_TEXT_TAG`].
const TEXT_TAGS: [&[u8; 4]; 10] = [
    b"desc", b"cprt", b"dmnd", b"dmdd", b"vued", b"scrd", b"targ", b"pseq", b"psid", b"crdi",
];

const BAD: Refusal = Refusal::Malformed("the ICC profile does not parse");

/// The 4 bytes at `at`.
fn bytes_at(data: &[u8], at: usize) -> Result<&[u8; 4], Refusal> {
    data.get(at..).and_then(<[u8]>::first_chunk).ok_or(BAD)
}

fn u32_at(data: &[u8], at: usize) -> Result<u32, Refusal> {
    bytes_at(data, at).map(|b| u32::from_be_bytes(*b))
}

/// Checks a whole profile, as the bytes of all its pieces together.
pub(crate) fn check(profile: &[u8]) -> Result<(), Refusal> {
    let len = profile.len();
    // The header and the tag count.
    let Some(header) = profile.first_chunk::<132>() else {
        return Err(BAD);
    };
    if u32_at(header, 0)? as usize != len || &header[36..40] != b"acsp" {
        return Err(BAD);
    }
    // Reserved, zero in every version.
    if header[100..128].iter().any(|&b| b != 0) {
        return Err(Refusal::Malformed("the ICC header has reserved bytes set"));
    }
    // The device class: a display. Input, output, link, colour space and
    // abstract profiles describe something other than the image's pixels.
    if &header[12..16] != b"mntr" {
        return Err(Refusal::Malformed(
            "an ICC profile other than a display profile",
        ));
    }
    let count = u32_at(header, 128)? as usize;
    // The header is 132 bytes, so the subtraction does not saturate.
    if count > len.saturating_sub(132) / 12 {
        return Err(BAD);
    }
    // The table fits in the profile, so these do not overflow.
    let entry = |i: usize| i.checked_mul(12)?.checked_add(132);
    let table_end = entry(count).ok_or(BAD)?;
    // A table of more tags than the specification has repeats one or holds
    // one outside it, and is refused either way after the checks of each
    // tag. The lists are kept only for a table that can pass, so they stay
    // short however large the count.
    let listed = count <= TAGS.len();
    let mut used: Vec<(usize, usize)> = Vec::with_capacity(if listed { count } else { 0 });
    let mut signatures: Vec<&[u8; 4]> = Vec::with_capacity(if listed { count } else { 0 });
    let mut unchecked = false;
    for i in 0..count {
        let at = entry(i).ok_or(BAD)?;
        let field = |n: usize| at.checked_add(n).ok_or(BAD);
        let signature = bytes_at(profile, at)?;
        if listed {
            signatures.push(signature);
        }
        let offset = u32_at(profile, field(4)?)? as usize;
        let size = u32_at(profile, field(8)?)? as usize;
        let end = offset.checked_add(size).ok_or(BAD)?;
        if offset < table_end || end > len {
            return Err(BAD);
        }
        if !TAGS.contains(&signature) {
            // Includes `meta`.
            unchecked = true;
            continue;
        }
        if TRANSFORM_TAGS.contains(&signature) {
            return Err(Refusal::Malformed("an ICC profile with a lookup table"));
        }
        if TEXT_TAGS.contains(&signature) && size > MAX_TEXT_TAG {
            return Err(Refusal::Malformed("an ICC text tag above 4096 bytes"));
        }
        if listed {
            used.push((offset, end));
        }
    }
    if !listed {
        // With every tag known, one of them repeats.
        return Err(if unchecked {
            Refusal::PersonalMetadata(PersonalMetadata::Unchecked)
        } else {
            Refusal::Malformed("an ICC tag occurs twice")
        });
    }
    // A reader takes one of two copies of a tag, and the check of the
    // other would not cover what it shows. The 52 system profiles of a
    // Linux desktop repeat no signature.
    signatures.sort_unstable();
    if signatures
        .iter()
        .zip(signatures.iter().skip(1))
        .any(|(a, b)| a == b)
    {
        return Err(Refusal::Malformed("an ICC tag occurs twice"));
    }
    if unchecked {
        return Err(Refusal::PersonalMetadata(PersonalMetadata::Unchecked));
    }
    // Tags may share data, as the three tone curves of an RGB profile
    // often do, but not overlap otherwise.
    used.sort_unstable();
    used.dedup();
    let mut covered = table_end;
    for (start, end) in used {
        match start.checked_sub(covered) {
            None => return Err(Refusal::Malformed("ICC tags overlap")),
            Some(gap) if gap > MAX_PADDING => {
                return Err(Refusal::Malformed(
                    "an ICC profile holds bytes no tag refers to",
                ));
            }
            Some(_) => {}
        }
        covered = end;
    }
    // Every tag ends inside the profile, and so does the table.
    if len.checked_sub(covered).ok_or(BAD)? > MAX_PADDING {
        return Err(Refusal::Malformed(
            "an ICC profile holds bytes no tag refers to",
        ));
    }
    Ok(())
}

/// The most pieces a JPEG profile has: their count is one byte.
pub(crate) const MAX_PIECES: usize = 255;

/// Collects the pieces of a profile split over JPEG APP2 segments, each
/// after `ICC_PROFILE\0` with its number, from 1, and the count of pieces.
#[derive(Default)]
pub(crate) struct Pieces<'a> {
    pieces: Vec<(u8, u8, &'a [u8])>,
}

impl<'a> Pieces<'a> {
    /// Adds a segment's body after the identifier.
    pub(crate) fn add(&mut self, body: &'a [u8]) -> Result<(), Refusal> {
        let [number, count, data @ ..] = body else {
            return Err(BAD);
        };
        // The count is a byte, so a profile has at most 255 pieces. Refused
        // here rather than in `assemble`, the list stays small however many
        // segments a file holds (`baseline::FIXED_BYTES`).
        if self.pieces.len() == MAX_PIECES {
            return Err(Refusal::Malformed(
                "the pieces of an ICC profile do not fit",
            ));
        }
        self.pieces.push((*number, *count, data));
        Ok(())
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.pieces.is_empty()
    }

    /// The whole profile: every piece from 1 to the count exactly once, all
    /// with the same count.
    pub(crate) fn assemble(mut self) -> Result<Vec<u8>, Refusal> {
        let count = self.pieces.first().map_or(0, |p| p.1);
        self.pieces.sort_unstable_by_key(|p| p.0);
        let in_order = self
            .pieces
            .iter()
            .zip(1usize..)
            .all(|(p, number)| usize::from(p.0) == number && p.1 == count);
        if !in_order || self.pieces.len() != usize::from(count) {
            return Err(Refusal::Malformed(
                "the pieces of an ICC profile do not fit",
            ));
        }
        Ok(self
            .pieces
            .iter()
            .flat_map(|p| p.2.iter().copied())
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A profile with these tags, each tag's data padded to 4 bytes.
    fn profile(tags: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut header = vec![0u8; 128];
        header[12..16].copy_from_slice(b"mntr");
        header[36..40].copy_from_slice(b"acsp");
        let mut out = header;
        out.extend_from_slice(&(tags.len() as u32).to_be_bytes());
        let mut at = 132 + tags.len() * 12;
        let mut data = Vec::new();
        for (signature, bytes) in tags {
            out.extend_from_slice(*signature);
            out.extend_from_slice(&(at as u32).to_be_bytes());
            out.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
            data.extend_from_slice(bytes);
            while data.len() % 4 != 0 {
                data.push(0);
            }
            at = 132 + tags.len() * 12 + data.len();
        }
        out.extend_from_slice(&data);
        let len = out.len() as u32;
        out[0..4].copy_from_slice(&len.to_be_bytes());
        out
    }

    #[test]
    fn plain_profiles_pass() {
        let p = profile(&[
            (b"desc", b"desc\0\0\0\0sRGB!"),
            (b"cprt", b"text\0\0\0\0CC0"),
        ]);
        assert_eq!(check(&p), Ok(()));
        // Three tags sharing one curve.
        let mut shared = vec![0u8; 128];
        shared[12..16].copy_from_slice(b"mntr");
        shared[36..40].copy_from_slice(b"acsp");
        shared.extend_from_slice(&3u32.to_be_bytes());
        for name in [b"rTRC", b"gTRC", b"bTRC"] {
            shared.extend_from_slice(name);
            shared.extend_from_slice(&(132u32 + 36).to_be_bytes());
            shared.extend_from_slice(&12u32.to_be_bytes());
        }
        shared.extend_from_slice(b"curv\0\0\0\0\0\0\0\0");
        let len = shared.len() as u32;
        shared[0..4].copy_from_slice(&len.to_be_bytes());
        assert_eq!(check(&shared), Ok(()));
        // Two tags whose data overlaps without being the same.
        shared[132 + 12 + 4..132 + 12 + 8].copy_from_slice(&(132u32 + 40).to_be_bytes());
        shared[132 + 12 + 8..132 + 12 + 12].copy_from_slice(&8u32.to_be_bytes());
        assert_eq!(check(&shared), Err(Refusal::Malformed("ICC tags overlap")));
    }

    #[test]
    fn hidden_and_unknown_data_is_refused() {
        let unchecked = Err(Refusal::PersonalMetadata(PersonalMetadata::Unchecked));
        assert_eq!(check(&profile(&[(b"meta", b"dict\0\0\0\0")])), unchecked);
        assert_eq!(check(&profile(&[(b"mmod", b"mmod\0\0\0\0")])), unchecked);
        assert!(check(&profile(&[(b"desc", &[b'x'; MAX_TEXT_TAG])])).is_ok());
        assert_eq!(
            check(&profile(&[(b"desc", &[b'x'; MAX_TEXT_TAG + 1])])),
            Err(Refusal::Malformed("an ICC text tag above 4096 bytes"))
        );
        // Bytes after the last tag.
        let mut p = profile(&[(b"wtpt", b"XYZ \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0")]);
        p.extend_from_slice(b"\x89PNG");
        let len = p.len() as u32;
        p[0..4].copy_from_slice(&len.to_be_bytes());
        assert_eq!(
            check(&p),
            Err(Refusal::Malformed(
                "an ICC profile holds bytes no tag refers to"
            ))
        );
        // Up to 3 bytes between tags or after the last pad a tag to 4
        // bytes; 4 bytes could hold data.
        let wtpt: &[u8] = b"XYZ \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";
        let gap = |between: usize, after: usize| {
            let mut p = profile(&[(b"wtpt", wtpt), (b"bkpt", wtpt)]);
            let second = 132 + 12 + 4;
            let offset = u32::from_be_bytes(p[second..second + 4].try_into().unwrap());
            p[second..second + 4].copy_from_slice(&(offset + between as u32).to_be_bytes());
            let at = offset as usize;
            p.splice(at..at, std::iter::repeat_n(0, between));
            p.extend(std::iter::repeat_n(0, after));
            let len = p.len() as u32;
            p[0..4].copy_from_slice(&len.to_be_bytes());
            check(&p)
        };
        let hidden = Err(Refusal::Malformed(
            "an ICC profile holds bytes no tag refers to",
        ));
        assert_eq!(gap(0, 0), Ok(()));
        assert_eq!(gap(3, 3), Ok(()));
        assert_eq!(gap(4, 0), hidden);
        assert_eq!(gap(0, 4), hidden);
        // A size field that disagrees with the length.
        p.truncate(p.len() - 4);
        assert_eq!(check(&p), Err(BAD));
        // Reserved bytes set.
        let mut p = profile(&[]);
        p[127] = 1;
        assert!(check(&p).is_err());
    }

    /// A signature twice, with the same data or not.
    #[test]
    fn repeated_tags_are_refused() {
        let twice = Err(Refusal::Malformed("an ICC tag occurs twice"));
        let xyz: &[u8] = b"XYZ \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";
        assert_eq!(check(&profile(&[(b"wtpt", xyz), (b"bkpt", xyz)])), Ok(()));
        assert_eq!(check(&profile(&[(b"wtpt", xyz), (b"wtpt", xyz)])), twice);
        let desc: &[u8] = b"desc\0\0\0\0sRGB";
        let other: &[u8] = b"desc\0\0\0\0hide";
        assert_eq!(
            check(&profile(&[
                (b"desc", desc),
                (b"rTRC", b"curv\0\0\0\0"),
                (b"desc", other)
            ])),
            twice
        );
        // Shared data under different signatures stays allowed.
        let mut p = profile(&[(b"rTRC", b"curv\0\0\0\0"), (b"gTRC", b"curv\0\0\0\0")]);
        p.truncate(p.len() - 8);
        p[132 + 12 + 4..132 + 12 + 8].copy_from_slice(&(132u32 + 24).to_be_bytes());
        let len = p.len() as u32;
        p[0..4].copy_from_slice(&len.to_be_bytes());
        assert_eq!(check(&p), Ok(()));
        p[132 + 12..132 + 12 + 4].copy_from_slice(b"rTRC");
        assert_eq!(check(&p), twice);
    }

    /// A tag table longer than the list of tags is refused for what it
    /// holds, without a list as long as the table: with every tag known,
    /// one repeats; with an unknown one, as unchecked, also when one
    /// repeats besides.
    #[test]
    fn long_tag_tables_are_refused_for_what_they_hold() {
        let xyz: &[u8] = b"XYZ \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";
        let known: Vec<(&[u8; 4], &[u8])> = TAGS
            .iter()
            .filter(|t| !TRANSFORM_TAGS.contains(t))
            .map(|&t| (t, xyz))
            .collect();
        let twice = Err(Refusal::Malformed("an ICC tag occurs twice"));
        let unchecked = Err(Refusal::PersonalMetadata(PersonalMetadata::Unchecked));
        assert_eq!(check(&profile(&known)), Ok(()));
        let mut long = known.clone();
        while long.len() <= TAGS.len() {
            long.push((b"wtpt", xyz));
        }
        assert_eq!(check(&profile(&long)), twice);
        long.push((b"mmod", xyz));
        assert_eq!(check(&profile(&long)), unchecked);
        // The checks of each tag still come first.
        long.push((b"A2B0", xyz));
        assert_eq!(
            check(&profile(&long)),
            Err(Refusal::Malformed("an ICC profile with a lookup table"))
        );
    }

    /// A lookup table can map any colour to any other, so only matrix
    /// display profiles pass.
    #[test]
    fn lookup_tables_and_other_classes_are_refused() {
        let lut = Err(Refusal::Malformed("an ICC profile with a lookup table"));
        for tag in TRANSFORM_TAGS {
            assert_eq!(check(&profile(&[(tag, b"mAB \0\0\0\0")])), lut, "{tag:?}");
        }
        for tag in [
            b"rXYZ", b"rTRC", b"kTRC", b"chad", b"wtpt", b"bkpt", b"lumi",
        ] {
            assert_eq!(check(&profile(&[(tag, b"XYZ \0\0\0\0")])), Ok(()));
        }
        let class = Err(Refusal::Malformed(
            "an ICC profile other than a display profile",
        ));
        for other in [b"scnr", b"prtr", b"link", b"spac", b"abst", b"nmcl"] {
            let mut p = profile(&[(b"rTRC", b"curv\0\0\0\0")]);
            p[12..16].copy_from_slice(other);
            assert_eq!(check(&p), class, "{other:?}");
        }
    }

    #[test]
    fn pieces_assemble_in_order() {
        let mut pieces = Pieces::default();
        pieces.add(b"\x02\x02cd").unwrap();
        pieces.add(b"\x01\x02ab").unwrap();
        assert_eq!(pieces.assemble().unwrap(), b"abcd");
        let mut pieces = Pieces::default();
        pieces.add(b"\x01\x02ab").unwrap();
        assert!(pieces.assemble().is_err());
        let mut pieces = Pieces::default();
        pieces.add(b"\x01\x01ab").unwrap();
        pieces.add(b"\x01\x01ab").unwrap();
        assert!(pieces.assemble().is_err());
    }
}
