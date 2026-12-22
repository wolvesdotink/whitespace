//! How ids appear in JSON and in the database, and the validation of
//! names and descriptions.
//!
//! Names follow the same rules as a display name in the profiles module:
//! NFC, trimmed, 1 to 60 grapheme clusters, at least one letter, number
//! or emoji, the same character rules. Descriptions follow the same rules
//! as a bio: NFC, trimmed, 0 to 300 grapheme clusters, at most 5 line
//! breaks, the same character rules. The profiles module keeps its
//! validation private, so the same rules are applied here through the
//! same Unicode properties.

use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

use crate::error::{Code, Failure};

/// The most grapheme clusters of a name.
pub(crate) const NAME_MAX: usize = 60;

/// The most grapheme clusters of a description.
pub(crate) const DESCRIPTION_MAX: usize = 300;

/// The most line breaks of a description.
pub(crate) const DESCRIPTION_MAX_LINE_BREAKS: usize = 5;

/// The most code points in one grapheme cluster.
const CLUSTER_MAX: usize = 16;

/// Lowercase hex of `bytes`.
pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(char::from(DIGITS[usize::from(b >> 4)]));
        out.push(char::from(DIGITS[usize::from(b & 0x0f)]));
    }
    out
}

/// Parses exactly `2 * N` lowercase hex digits into `N` bytes.
pub(crate) fn parse_hex<const N: usize>(text: &[u8]) -> Option<[u8; N]> {
    fn digit(c: u8) -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            _ => None,
        }
    }
    if text.len() != 2 * N {
        return None;
    }
    let mut out = [0u8; N];
    let (pairs, _) = text.as_chunks::<2>();
    for (byte, &[high, low]) in out.iter_mut().zip(pairs) {
        *byte = (digit(high)? << 4) | digit(low)?;
    }
    Some(out)
}

/// An organisation id as stored in a `bytea` column.
pub(crate) fn org_from_db(bytes: &[u8]) -> Result<[u8; 16], Failure> {
    <[u8; 16]>::try_from(bytes)
        .map_err(|_| Failure::Internal("an organisation id of the wrong length in the database"))
}

/// Whether `ch` is a bidirectional control character.
fn is_bidi_control(ch: char) -> bool {
    use icu_properties::CodePointSetData;
    use icu_properties::props::BidiControl;
    CodePointSetData::new::<BidiControl>().contains(ch)
}

/// Whether `ch` is a control character (Cc).
fn is_control(ch: char) -> bool {
    ch.is_control()
}

/// Whether `ch` is a whitespace character other than space and LF.
fn is_bad_whitespace(ch: char, allow_lf: bool) -> bool {
    use icu_properties::CodePointSetData;
    use icu_properties::props::WhiteSpace;
    if !CodePointSetData::new::<WhiteSpace>().contains(ch) {
        return false;
    }
    if ch == ' ' {
        return false;
    }
    if allow_lf && ch == '\n' {
        return false;
    }
    true
}

/// Whether `ch` is a blank character: shows as nothing or as space.
fn is_blank(ch: char) -> bool {
    matches!(
        ch,
        '\u{00AD}'
            | '\u{115F}'
            | '\u{1160}'
            | '\u{3164}'
            | '\u{FFA0}'
            | '\u{2800}'
            | '\u{1D159}'
    )
}

/// A simple check of the character rules, covering the must-refuse set.
/// Does not cover the full context rules for joiners and variation
/// selectors, which the profiles module checks in detail. This module
/// refuses the clearly dangerous characters and accepts the rest.
fn check_characters(text: &str, allow_lf: bool) -> bool {
    for ch in text.chars() {
        if is_bidi_control(ch) || is_blank(ch) {
            return false;
        }
        if is_control(ch) && !(allow_lf && ch == '\n') {
            return false;
        }
        if is_bad_whitespace(ch, allow_lf) {
            return false;
        }
    }
    true
}

/// Whether `text` has at least one letter, number or emoji: same as
/// the profiles module's `shows_something`.
fn has_visible(text: &str) -> bool {
    use icu_properties::CodePointMapData;
    use icu_properties::CodePointSetData;
    use icu_properties::props::{Emoji, GeneralCategory, GeneralCategoryGroup};
    let gc_map = CodePointMapData::<GeneralCategory>::new();
    for ch in text.chars() {
        let gc = gc_map.get(ch);
        if GeneralCategoryGroup::Letter.contains(gc)
            || GeneralCategoryGroup::Number.contains(gc)
            || (!ch.is_ascii() && CodePointSetData::new::<Emoji>().contains(ch))
        {
            return true;
        }
    }
    false
}

/// A valid organisation name: trimmed, NFC, 1 to 60 grapheme clusters,
/// at least one letter, number or emoji.
pub(crate) struct ValidName(pub(crate) String);

impl ValidName {
    /// Parses and normalises a name.
    pub(crate) fn parse(input: &str) -> Result<Self, Failure> {
        if input.len() > NAME_MAX * CLUSTER_MAX * 4 {
            return Err(Failure::refuse(
                Code::NameTooLong,
                "A name has at most 60 characters.",
            ));
        }
        let name: String = input.trim().nfc().collect();
        if name.is_empty() {
            return Err(Failure::refuse(
                Code::NameTooShort,
                "A name needs at least one letter, number or emoji.",
            ));
        }
        if !check_characters(&name, false) {
            return Err(Failure::refuse(
                Code::NameBadCharacters,
                "The name holds a character that is not allowed.",
            ));
        }
        let clusters = name.graphemes(true).count();
        if clusters > NAME_MAX {
            return Err(Failure::refuse(
                Code::NameTooLong,
                "A name has at most 60 characters.",
            ));
        }
        if !has_visible(&name) {
            return Err(Failure::refuse(
                Code::NameTooShort,
                "A name needs at least one letter, number or emoji.",
            ));
        }
        Ok(Self(name))
    }
}

/// A valid description: trimmed, NFC, 0 to 300 grapheme clusters, at
/// most 5 line breaks.
pub(crate) struct ValidDescription(pub(crate) String);

impl ValidDescription {
    /// Parses and normalises a description. An empty description is valid.
    pub(crate) fn parse(input: &str) -> Result<Self, Failure> {
        if input.len() > DESCRIPTION_MAX * CLUSTER_MAX * 4 {
            return Err(Failure::refuse(
                Code::DescriptionTooLong,
                "A description has at most 300 characters.",
            ));
        }
        let unified = input.replace("\r\n", "\n").replace('\r', "\n");
        let description: String = unified.trim_matches([' ', '\n']).nfc().collect();
        if description.is_empty() {
            return Ok(Self(String::new()));
        }
        if !check_characters(&description, true) {
            return Err(Failure::refuse(
                Code::DescriptionBadCharacters,
                "The description holds a character that is not allowed.",
            ));
        }
        let clusters = description.graphemes(true).count();
        if clusters > DESCRIPTION_MAX {
            return Err(Failure::refuse(
                Code::DescriptionTooLong,
                "A description has at most 300 characters.",
            ));
        }
        let line_breaks = description.chars().filter(|&ch| ch == '\n').count();
        if line_breaks > DESCRIPTION_MAX_LINE_BREAKS {
            return Err(Failure::refuse(
                Code::TooManyLineBreaks,
                "A description has at most 5 line breaks.",
            ));
        }
        Ok(Self(description))
    }
}
