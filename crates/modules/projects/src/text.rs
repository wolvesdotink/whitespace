//! How ids appear in JSON and in the database, and the validation of
//! names and descriptions.
//!
//! Names follow the same rules as a display name in the profiles module:
//! NFC, trimmed of spaces, 1 to 60 grapheme clusters, at least one
//! letter, number or emoji, the same character scan. Descriptions follow
//! the same rules as a bio: NFC, CR LF and lone CR become LF, trimmed of
//! spaces and LF, 0 to 300 grapheme clusters, at most 5 line breaks, the
//! same character scan. See `crates/modules/profiles/src/fields.rs` for
//! the full specification.
//!
//! The character rules are the same code as `crates/modules/organisations/src/text.rs`.
//! A later change should extract them into `ws-core` so the three modules
//! that use them (profiles, organisations, projects) share one copy.

use std::ops::RangeInclusive;

use icu_properties::props::{
    BidiControl, DefaultIgnorableCodePoint, Emoji, EmojiModifier, EmojiModifierBase,
    ExtendedPictographic, GeneralCategory, GeneralCategoryGroup, JoiningType,
    PrependedConcatenationMark, VariationSelector, WhiteSpace,
};
use icu_properties::{CodePointMapData, CodePointSetData};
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
pub(crate) const CLUSTER_MAX: usize = 16;

/// The most code points of a name as sent.
const NAME_MAX_CHARS: usize = NAME_MAX * CLUSTER_MAX;

/// The most code points of a description as sent, after CR LF became LF.
const DESCRIPTION_MAX_CHARS: usize = DESCRIPTION_MAX * CLUSTER_MAX;

/// The most transparent marks the ZWNJ check skips on each side.
const TRANSPARENT_MAX: usize = 4;

const ZWNJ: char = '\u{200C}';
const ZWJ: char = '\u{200D}';
const VS16: char = '\u{FE0F}';
const TAGS: RangeInclusive<char> = '\u{E0000}'..='\u{E007F}';
const TAG_BASE: char = '\u{1F3F4}';
const TAG_DIGITS: RangeInclusive<char> = '\u{E0030}'..='\u{E0039}';
const TAG_SMALL_LETTERS: RangeInclusive<char> = '\u{E0061}'..='\u{E007A}';
const CANCEL_TAG: char = '\u{E007F}';
const TAG_SPEC_MAX: usize = 6;
const VIRAMA: u8 = 9;

/// Lowercase hex of `bytes`.
pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().saturating_mul(2));
    for &b in bytes {
        let _ = std::fmt::Write::write_fmt(&mut out, format_args!("{b:02x}"));
    }
    out
}

/// Parses exactly `2 * N` lowercase hex digits into `N` bytes.
pub(crate) fn parse_hex<const N: usize>(text: &[u8]) -> Option<[u8; N]> {
    fn digit(c: u8) -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c.checked_sub(b'0')?),
            b'a'..=b'f' => Some(c.checked_sub(b'a')?.checked_add(10)?),
            _ => None,
        }
    }
    if text.len() != 2_usize.checked_mul(N)? {
        return None;
    }
    let mut out = [0u8; N];
    let (pairs, _) = text.as_chunks::<2>();
    for (byte, &[high, low]) in out.iter_mut().zip(pairs) {
        *byte = (digit(high)? << 4) | digit(low)?;
    }
    Some(out)
}

/// A project id as stored in a `bytea` column.
pub(crate) fn project_from_db(bytes: &[u8]) -> Result<[u8; 16], Failure> {
    <[u8; 16]>::try_from(bytes)
        .map_err(|_| Failure::Internal("a project id of the wrong length in the database"))
}

// Character rules, mirroring profiles/src/fields.rs exactly.

fn general_category(c: char) -> GeneralCategory {
    CodePointMapData::<GeneralCategory>::new().get(c)
}

fn is_bidi_control(c: char) -> bool {
    CodePointSetData::new::<BidiControl>().contains(c)
}

const BLANKS: [char; 7] = [
    '\u{00AD}',
    '\u{115F}',
    '\u{1160}',
    '\u{3164}',
    '\u{FFA0}',
    '\u{2800}',
    '\u{1D159}',
];

fn refused_everywhere(c: char) -> bool {
    if is_bidi_control(c)
        || CodePointSetData::new::<WhiteSpace>().contains(c)
        || general_category(c) == GeneralCategory::Control
        || BLANKS.contains(&c)
    {
        return true;
    }
    if CodePointSetData::new::<DefaultIgnorableCodePoint>().contains(c) {
        return true;
    }
    general_category(c) == GeneralCategory::Format
        && !CodePointSetData::new::<PrependedConcatenationMark>().contains(c)
}

fn shows_something(c: char) -> bool {
    let category = general_category(c);
    GeneralCategoryGroup::Letter.contains(category)
        || GeneralCategoryGroup::Number.contains(category)
        || (!c.is_ascii() && CodePointSetData::new::<Emoji>().contains(c))
}

fn joining(c: char) -> JoiningType {
    CodePointMapData::<JoiningType>::new().get(c)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Element {
    None,
    Pictograph { modifiable: bool },
    Modified,
    Presented,
}

impl Element {
    fn then(self, c: char) -> Self {
        if CodePointSetData::new::<ExtendedPictographic>().contains(c) {
            return Self::Pictograph {
                modifiable: CodePointSetData::new::<EmojiModifierBase>().contains(c),
            };
        }
        match (self, c) {
            (Self::Pictograph { modifiable: true }, c)
                if CodePointSetData::new::<EmojiModifier>().contains(c) =>
            {
                Self::Modified
            }
            (Self::Pictograph { .. } | Self::Modified, VS16) => Self::Presented,
            _ => Self::None,
        }
    }
}

struct Scan<'a> {
    chars: &'a [char],
    line_breaks: bool,
    previous: Option<char>,
    selectable: bool,
    element: Element,
    left_joining: JoiningType,
    transparent_run: usize,
    tags_left: usize,
}

impl<'a> Scan<'a> {
    fn new(chars: &'a [char], line_breaks: bool) -> Self {
        Self {
            chars,
            line_breaks,
            previous: None,
            selectable: false,
            element: Element::None,
            left_joining: JoiningType::NonJoining,
            transparent_run: 0,
            tags_left: 0,
        }
    }

    fn allows_all(mut self) -> bool {
        let mut i = 0;
        while let Some(&c) = self.chars.get(i) {
            let Some(base) = self.allowed(c, i) else {
                return false;
            };
            self.selectable = base;
            self.element = self.element.then(c);
            if joining(c) == JoiningType::Transparent {
                self.transparent_run = self.transparent_run.saturating_add(1);
            } else {
                self.left_joining = joining(c);
                self.transparent_run = 0;
            }
            self.previous = Some(c);
            i = i.saturating_add(1);
        }
        true
    }

    fn allowed(&mut self, c: char, i: usize) -> Option<bool> {
        let after_virama = self
            .previous
            .is_some_and(|p| unicode_normalization::char::canonical_combining_class(p) == VIRAMA);
        let allowed = |ok: bool, base: bool| ok.then_some(base);
        if self.tags_left > 0 {
            self.tags_left = self.tags_left.saturating_sub(1);
            return Some(false);
        }
        match c {
            ' ' => Some(false),
            '\n' => allowed(self.line_breaks, false),
            ZWJ => allowed(
                after_virama
                    || (self.element != Element::None
                        && self.chars.get(i.saturating_add(1)).is_some_and(|&next| {
                            CodePointSetData::new::<ExtendedPictographic>().contains(next)
                        })),
                false,
            ),
            ZWNJ => allowed(
                after_virama
                    || (matches!(
                        self.left_joining,
                        JoiningType::LeftJoining | JoiningType::DualJoining
                    ) && self.transparent_run <= TRANSPARENT_MAX
                        && self.joins_right(i.saturating_add(1))),
                false,
            ),
            c if CodePointSetData::new::<VariationSelector>().contains(c) => {
                allowed(self.selectable, false)
            }
            c if TAGS.contains(&c) => None,
            TAG_BASE => {
                self.tags_left = self.subdivision_tags(i.saturating_add(1));
                Some(true)
            }
            c if refused_everywhere(c) => None,
            c => {
                let category = general_category(c);
                Some(
                    category != GeneralCategory::NonspacingMark
                        && category != GeneralCategory::EnclosingMark,
                )
            }
        }
    }

    fn joins_right(&self, i: usize) -> bool {
        let end = i.saturating_add(TRANSPARENT_MAX);
        (i..=end)
            .map_while(|j| self.chars.get(j).copied())
            .find(|&c| joining(c) != JoiningType::Transparent)
            .is_some_and(|c| {
                matches!(
                    joining(c),
                    JoiningType::RightJoining | JoiningType::DualJoining
                )
            })
    }

    fn subdivision_tags(&self, i: usize) -> usize {
        let mut spec = 0;
        while let Some(&c) = self.chars.get(i.saturating_add(spec)) {
            if c == CANCEL_TAG && spec > 0 {
                return spec.saturating_add(1);
            }
            if spec == TAG_SPEC_MAX || !(TAG_DIGITS.contains(&c) || TAG_SMALL_LETTERS.contains(&c))
            {
                return 0;
            }
            spec = spec.saturating_add(1);
        }
        0
    }
}

fn check_characters(text: &str, allow_lf: bool) -> bool {
    let chars: Vec<char> = text.chars().collect();
    Scan::new(&chars, allow_lf).allows_all()
}

fn check_size(text: &str, max_chars: usize, pairs: bool) -> bool {
    if text.len() > max_chars.saturating_mul(4) {
        return false;
    }
    let mut after_cr = false;
    let mut counted = text.chars().filter(|&c| {
        let ends_pair = pairs && after_cr && c == '\n';
        after_cr = c == '\r';
        !ends_pair
    });
    counted.nth(max_chars).is_none()
}

/// Whether any grapheme cluster has more than [`CLUSTER_MAX`] code
/// points.
fn has_overlong_cluster(text: &str) -> bool {
    text.graphemes(true)
        .any(|cluster| cluster.chars().nth(CLUSTER_MAX).is_some())
}

fn check_text_len(text: &str, max: usize) -> bool {
    let len = text.graphemes(true).count();
    len > 0 && len <= max
}

/// A valid project name: trimmed of spaces, NFC, 1 to 60 grapheme
/// clusters, at least one letter, number or emoji. The same rules as the
/// profiles module's display name.
pub(crate) struct ValidName(pub(crate) String);

impl ValidName {
    /// Parses and normalises a name.
    pub(crate) fn parse(input: &str) -> Result<Self, Failure> {
        if !check_size(input, NAME_MAX_CHARS, false) {
            return Err(Failure::refuse(
                Code::NameTooLong,
                "A name has at most 60 characters.",
            ));
        }
        if !check_characters(input, false) {
            return Err(Failure::refuse(
                Code::NameBadCharacters,
                "The name holds a character that is not allowed.",
            ));
        }
        let name: String = input.trim_matches(' ').nfc().collect();
        if name.is_empty() {
            return Err(Failure::refuse(
                Code::NameTooShort,
                "A name needs at least one letter, number or emoji.",
            ));
        }
        if !check_characters(&name, false) || has_overlong_cluster(&name) {
            return Err(Failure::refuse(
                Code::NameBadCharacters,
                "The name holds a character that is not allowed.",
            ));
        }
        if !check_text_len(&name, NAME_MAX) {
            return Err(Failure::refuse(
                Code::NameTooLong,
                "A name has at most 60 characters.",
            ));
        }
        if !name.chars().any(shows_something) {
            return Err(Failure::refuse(
                Code::NameTooShort,
                "A name needs at least one letter, number or emoji.",
            ));
        }
        Ok(Self(name))
    }
}

/// A valid description: trimmed, NFC, 0 to 300 grapheme clusters, at
/// most 5 line breaks. The same rules as the profiles module's bio.
pub(crate) struct ValidDescription(pub(crate) String);

impl ValidDescription {
    /// Parses and normalises a description. An empty description is valid.
    pub(crate) fn parse(input: &str) -> Result<Self, Failure> {
        if !check_size(input, DESCRIPTION_MAX_CHARS, true) {
            return Err(Failure::refuse(
                Code::DescriptionTooLong,
                "A description has at most 300 characters.",
            ));
        }
        let unified = input.replace("\r\n", "\n").replace('\r', "\n");
        if !check_characters(&unified, true) {
            return Err(Failure::refuse(
                Code::DescriptionBadCharacters,
                "The description holds a character that is not allowed.",
            ));
        }
        let description: String = unified.trim_matches([' ', '\n']).nfc().collect();
        if description.is_empty() {
            return Ok(Self(String::new()));
        }
        if !check_characters(&description, true) || has_overlong_cluster(&description) {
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
