//! The fields of a profile and the rules for each.
//!
//! Every field is parsed into a type that can only hold a valid value, so
//! the store and the routes never see raw input. Parsing normalises: the
//! value a type holds is the value stored and served, and parsing it again
//! gives the same value.
//!
//! # Handle
//!
//! ASCII only, so no two handles can look alike through Unicode. Input is
//! case-insensitive and stored in lowercase. After lowercasing, a handle
//! has 3 to 30 characters from `a` to `z`, `0` to `9`, `_` and `.`, starts
//! and ends with a letter or digit, and has no two full stops in a row.
//! The reserved list is checked by the store, because a handle that is in
//! use when it joins the list stays with its account.
//!
//! # Display name
//!
//! First the characters of the value as sent are checked, see
//! [Characters](#characters). Then plain spaces (U+0020) are trimmed at
//! both ends, and nothing else: any other character at an edge has been
//! checked like one in the middle. Then the name is normalised to NFC, and
//! has 1 to 60 grapheme clusters, at least one of them visible on its own:
//! a letter, a number, punctuation or a symbol, which covers emoji. A name
//! of only spaces, joiners, variation selectors or marks without a base is
//! too short.
//!
//! # Bio
//!
//! Optional. CR LF and lone CR become LF. Then the characters are checked
//! as for a display name, except that LF is allowed. Then plain spaces and
//! LF are trimmed at both ends, and the text is normalised to NFC. A bio
//! that is empty after that is no bio. Then at most 300 grapheme clusters
//! and at most 5 line breaks.
//!
//! # Characters
//!
//! A display name or bio may not hold:
//!
//! - a character with the Unicode property `Bidi_Control`: the
//!   bidirectional marks U+061C, U+200E and U+200F, the embeddings and
//!   overrides U+202A to U+202E and the isolates U+2066 to U+2069. They
//!   change the order in which the text around them is shown;
//! - a control character (general category `Cc`), other than LF in a bio;
//! - a `White_Space` character other than U+0020, and LF in a bio: no tab,
//!   no other line break, no no-break or ideographic space;
//! - a `Default_Ignorable_Code_Point` or another format character (general
//!   category `Cf`), outside the few contexts where a script or an emoji
//!   needs one. The function `ignorable_in_context` in the source lists
//!   them with their sources: joiners in emoji sequences and after a
//!   virama, the non-joiner of RFC 5892 that Persian needs inside words,
//!   emoji variation selectors and emoji tag sequences. The prepended concatenation marks, such as U+0600, are format
//!   characters that are shown, and are allowed;
//! - one of the characters that show as nothing or as a blank and are not
//!   covered above: U+00AD, U+115F, U+1160, U+3164, U+FFA0 and U+2800.
//!
//! So a name cannot hide text, look like another name through an invisible
//! character, or show in another order than it is stored.
//!
//! # Grapheme clusters
//!
//! Lengths count extended grapheme clusters (Unicode Standard Annex 29), so
//! an emoji sequence, a letter with its combining marks and a flag each
//! count as one, as a reader would count them. One cluster may hold at most
//! 16 code points. The longest emoji sequences have 10, and text in any
//! script stays far below. Without the limit, a single "character" could
//! stack thousands of combining marks over the lines around it.

use icu_properties::props::{
    BidiControl, DefaultIgnorableCodePoint, Emoji, EmojiModifier, ExtendedPictographic,
    GeneralCategory, GeneralCategoryGroup, JoiningType, PrependedConcatenationMark, Script,
    UnifiedIdeograph, WhiteSpace,
};
use icu_properties::{CodePointMapData, CodePointSetData};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::canonical_combining_class;
use unicode_segmentation::UnicodeSegmentation;

use crate::error::Code;

/// The fewest characters of a handle.
pub const HANDLE_MIN: usize = 3;
/// The most characters of a handle.
pub const HANDLE_MAX: usize = 30;
/// The most grapheme clusters of a display name.
pub const DISPLAY_NAME_MAX: usize = 60;
/// The most grapheme clusters of a bio.
pub const BIO_MAX: usize = 300;
/// The most line breaks of a bio.
pub const BIO_MAX_LINE_BREAKS: usize = 5;
/// The most code points in one grapheme cluster.
pub const CLUSTER_MAX: usize = 16;

/// A field of a profile, as named in the request and response bodies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    /// `handle`
    Handle,
    /// `display_name`
    DisplayName,
    /// `bio`
    Bio,
}

impl Field {
    /// The member name in JSON.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Handle => "handle",
            Self::DisplayName => "display_name",
            Self::Bio => "bio",
        }
    }

    /// The JSON Pointer to the member in a request body.
    pub const fn pointer(self) -> &'static str {
        match self {
            Self::Handle => "/handle",
            Self::DisplayName => "/display_name",
            Self::Bio => "/bio",
        }
    }
}

/// Why a field value was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FieldError {
    field: Field,
    code: Code,
    detail: &'static str,
}

impl FieldError {
    const fn new(field: Field, code: Code, detail: &'static str) -> Self {
        Self {
            field,
            code,
            detail,
        }
    }

    /// The field at fault.
    pub fn field(&self) -> Field {
        self.field
    }

    /// The error code.
    pub fn code(&self) -> Code {
        self.code
    }

    /// An explanation for a person.
    pub fn detail(&self) -> &'static str {
        self.detail
    }
}

/// A valid handle, in lowercase.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Handle(String);

impl Handle {
    /// Parses a handle in any case. See the module docs for the rules.
    pub fn parse(input: &str) -> Result<Self, FieldError> {
        use Code::{InvalidCharacters, InvalidFormat, TooLong, TooShort};
        let refuse = |code, detail| Err(FieldError::new(Field::Handle, code, detail));
        if !input.is_ascii() {
            return refuse(
                InvalidCharacters,
                "A handle uses only the letters a to z, digits, underscores and full stops.",
            );
        }
        if input.len() < HANDLE_MIN {
            return refuse(TooShort, "A handle has at least 3 characters.");
        }
        if input.len() > HANDLE_MAX {
            return refuse(TooLong, "A handle has at most 30 characters.");
        }
        let handle = input.to_ascii_lowercase();
        let bytes = handle.as_bytes();
        if !bytes
            .iter()
            .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.')
        {
            return refuse(
                InvalidCharacters,
                "A handle uses only the letters a to z, digits, underscores and full stops.",
            );
        }
        let alphanumeric = |b: Option<&u8>| b.is_some_and(u8::is_ascii_alphanumeric);
        if !alphanumeric(bytes.first()) || !alphanumeric(bytes.last()) {
            return refuse(
                InvalidFormat,
                "A handle starts and ends with a letter or a digit.",
            );
        }
        if handle.contains("..") {
            return refuse(InvalidFormat, "A handle has no two full stops in a row.");
        }
        Ok(Self(handle))
    }

    /// The handle, in lowercase.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The handle, in lowercase.
    pub fn into_string(self) -> String {
        self.0
    }
}

/// A valid display name: trimmed of spaces and in NFC.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DisplayName(String);

impl DisplayName {
    /// Parses and normalises a display name. See the module docs for the
    /// rules.
    pub fn parse(input: &str) -> Result<Self, FieldError> {
        check_characters(Field::DisplayName, input)?;
        let name: String = input.trim_matches(' ').nfc().collect();
        // NFC keeps every rule of the characters. Checking again costs
        // little and keeps that true for any later Unicode version.
        check_characters(Field::DisplayName, &name)?;
        check_text(Field::DisplayName, &name, DISPLAY_NAME_MAX, None)?;
        if !name.chars().any(is_visible) {
            return Err(FieldError::new(
                Field::DisplayName,
                Code::TooShort,
                "A display name has at least 1 visible character: a letter, a number, \
                 punctuation, a symbol or an emoji.",
            ));
        }
        Ok(Self(name))
    }

    /// The display name.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The display name.
    pub fn into_string(self) -> String {
        self.0
    }
}

/// A valid bio: line breaks as LF, trimmed, in NFC, and not empty.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Bio(String);

impl Bio {
    /// Parses and normalises a bio. `Ok(None)` means no bio: the input
    /// was empty or only white space. See the module docs for the rules.
    pub fn parse(input: &str) -> Result<Option<Self>, FieldError> {
        let unified = input.replace("\r\n", "\n").replace('\r', "\n");
        check_characters(Field::Bio, &unified)?;
        let bio: String = unified.trim_matches([' ', '\n']).nfc().collect();
        if bio.is_empty() {
            return Ok(None);
        }
        check_characters(Field::Bio, &bio)?;
        check_text(Field::Bio, &bio, BIO_MAX, Some(BIO_MAX_LINE_BREAKS))?;
        Ok(Some(Self(bio)))
    }

    /// The bio.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The bio.
    pub fn into_string(self) -> String {
        self.0
    }
}

/// Whether `c` has the Unicode property `Bidi_Control`: U+061C, U+200E,
/// U+200F, U+202A to U+202E and U+2066 to U+2069. They change the order in
/// which the text around them is shown, so a name could show as something
/// else than it is.
pub fn is_bidi_control(c: char) -> bool {
    CodePointSetData::new::<BidiControl>().contains(c)
}

/// Characters that show as nothing or as a blank, are not
/// `Default_Ignorable_Code_Point`, `White_Space` or a control, and so
/// would pass the other rules: the soft hyphen, the Hangul fillers and the
/// blank Braille pattern. Some of them are default-ignorable too, which is
/// fine.
const BLANKS: [char; 6] = [
    '\u{00AD}', '\u{115F}', '\u{1160}', '\u{3164}', '\u{FFA0}', '\u{2800}',
];

fn general_category(c: char) -> GeneralCategory {
    CodePointMapData::<GeneralCategory>::new().get(c)
}

/// Whether `c` is visible on its own: a letter, a number, punctuation or a
/// symbol, the categories that emoji belong to. A mark counts only with a
/// base, and a base is one of these.
fn is_visible(c: char) -> bool {
    let category = general_category(c);
    !BLANKS.contains(&c)
        && [
            GeneralCategoryGroup::Letter,
            GeneralCategoryGroup::Number,
            GeneralCategoryGroup::Punctuation,
            GeneralCategoryGroup::Symbol,
        ]
        .iter()
        .any(|group| group.contains(category))
}

/// Whether the character at `chars[i]` may stand in a display name, or in
/// a bio if `line_breaks`. See the module docs.
fn allowed_at(chars: &[char], i: usize, line_breaks: bool) -> bool {
    let Some(&c) = chars.get(i) else {
        return false;
    };
    match c {
        ' ' => return true,
        '\n' => return line_breaks,
        _ => {}
    }
    if is_bidi_control(c)
        || CodePointSetData::new::<WhiteSpace>().contains(c)
        || general_category(c) == GeneralCategory::Control
        || BLANKS.contains(&c)
    {
        return false;
    }
    let ignorable = CodePointSetData::new::<DefaultIgnorableCodePoint>().contains(c);
    let format = general_category(c) == GeneralCategory::Format;
    if format && !ignorable && CodePointSetData::new::<PrependedConcatenationMark>().contains(c) {
        return true;
    }
    if ignorable || format {
        return ignorable_in_context(chars, i);
    }
    true
}

const ZWNJ: char = '\u{200C}';
const ZWJ: char = '\u{200D}';
const VS15: char = '\u{FE0E}';
const VS16: char = '\u{FE0F}';
const TAG_SPECS: std::ops::RangeInclusive<char> = '\u{E0020}'..='\u{E007E}';
const CANCEL_TAG: char = '\u{E007F}';
/// VARIATION SELECTOR-17 to -256, the selectors of ideographic variation
/// sequences.
const IDEOGRAPHIC_SELECTORS: std::ops::RangeInclusive<char> = '\u{E0100}'..='\u{E01EF}';
/// The Mongolian free variation selectors one to four.
const MONGOLIAN_SELECTORS: [char; 4] = ['\u{180B}', '\u{180C}', '\u{180D}', '\u{180F}'];
/// The canonical combining class of a virama.
const VIRAMA: u8 = 9;

/// Whether the default-ignorable or format character at `chars[i]` stands
/// where a script or an emoji needs it. These are the only contexts that
/// allow such a character:
///
/// - U+200D ZERO WIDTH JOINER between two emoji of an emoji zero width
///   joiner sequence (Unicode Technical Standard 51, definition ED-16): the
///   emoji before it, after any emoji modifier or U+FE0F, and the character
///   after it are `Extended_Pictographic`.
/// - U+200D after a virama, that is a character with canonical combining
///   class 9: rule A.2 of RFC 5892, Appendix A. It asks for a conjunct form
///   in Indic scripts.
/// - U+200C ZERO WIDTH NON-JOINER after a virama, or between two letters
///   of a joining script with only transparent marks between them, the
///   first `Joining_Type` L or D and the second R or D: rule A.1 of
///   RFC 5892, Appendix A. Persian needs it inside words.
/// - U+FE0E and U+FE0F directly after a character with the `Emoji`
///   property, which are the characters they select text or emoji style
///   for (Unicode Technical Standard 51, emoji-variation-sequences.txt).
/// - The tag characters U+E0020 to U+E007E after an `Emoji` character or
///   another tag character, in a run that ends with U+E007F CANCEL TAG, and
///   U+E007F after such a run: an emoji tag sequence (Unicode Technical
///   Standard 51, definition ED-14a), as in the flags of England, Scotland
///   and Wales.
/// - U+E0100 to U+E01EF directly after a `Unified_Ideograph`: an
///   ideographic variation sequence (Unicode Technical Standard 37). Some
///   Japanese names are written with one.
/// - The Mongolian free variation selectors U+180B, U+180C, U+180D and
///   U+180F directly after a character of the Mongolian script, which is
///   where traditional Mongolian spelling puts them.
///
/// A selector picks one glyph of a character that is visible already, so it
/// cannot hide text or make an empty name.
///
/// Every other default-ignorable or format character is refused wherever
/// it stands, as is one of these anywhere else.
fn ignorable_in_context(chars: &[char], i: usize) -> bool {
    let at = |j: usize| chars.get(j).copied();
    let before = i.checked_sub(1).and_then(at);
    let after = at(i + 1);
    let emoji = |c: char| CodePointSetData::new::<Emoji>().contains(c);
    let pictographic = |c: char| CodePointSetData::new::<ExtendedPictographic>().contains(c);
    let after_virama = before.is_some_and(|c| canonical_combining_class(c) == VIRAMA);
    match chars[i] {
        ZWJ => {
            if after_virama {
                return true;
            }
            // The emoji before it: skip its modifier and presentation
            // selector.
            let modifier = |c: char| CodePointSetData::new::<EmojiModifier>().contains(c);
            let base = chars[..i]
                .iter()
                .rev()
                .find(|&&c| c != VS16 && !modifier(c));
            base.is_some_and(|&c| pictographic(c)) && after.is_some_and(pictographic)
        }
        ZWNJ => {
            if after_virama {
                return true;
            }
            let joining = |c: char| CodePointMapData::<JoiningType>::new().get(c);
            let transparent = |c: &&char| joining(**c) == JoiningType::Transparent;
            let left = chars[..i].iter().rev().find(|c| !transparent(c));
            let right = chars[i + 1..].iter().find(|c| !transparent(c));
            left.is_some_and(|&c| {
                matches!(
                    joining(c),
                    JoiningType::LeftJoining | JoiningType::DualJoining
                )
            }) && right.is_some_and(|&c| {
                matches!(
                    joining(c),
                    JoiningType::RightJoining | JoiningType::DualJoining
                )
            })
        }
        VS15 | VS16 => before.is_some_and(emoji),
        c if TAG_SPECS.contains(&c) => {
            let base = chars[..i].iter().rev().find(|&&c| !TAG_SPECS.contains(&c));
            let end = chars[i + 1..].iter().find(|&&c| !TAG_SPECS.contains(&c));
            base.is_some_and(|&c| emoji(c)) && end == Some(&CANCEL_TAG)
        }
        CANCEL_TAG => before.is_some_and(|c| TAG_SPECS.contains(&c)),
        c if IDEOGRAPHIC_SELECTORS.contains(&c) => {
            before.is_some_and(|b| CodePointSetData::new::<UnifiedIdeograph>().contains(b))
        }
        c if MONGOLIAN_SELECTORS.contains(&c) => before.is_some_and(|b| {
            !MONGOLIAN_SELECTORS.contains(&b)
                && CodePointMapData::<Script>::new().get(b) == Script::Mongolian
        }),
        _ => false,
    }
}

/// Checks every character of `text`, see the module docs. LF is allowed
/// in a bio only.
fn check_characters(field: Field, text: &str) -> Result<(), FieldError> {
    let chars: Vec<char> = text.chars().collect();
    let line_breaks = field == Field::Bio;
    if (0..chars.len()).all(|i| allowed_at(&chars, i, line_breaks)) {
        return Ok(());
    }
    Err(FieldError::new(
        field,
        Code::InvalidCharacters,
        match field {
            Field::Bio => {
                "A bio has no control characters, no white space other than spaces and line \
                 breaks, no bidirectional controls, and no invisible characters outside \
                 emoji sequences and the joiners some scripts need."
            }
            _ => {
                "A display name has no control characters, no white space other than \
                 spaces, no bidirectional controls, and no invisible characters outside \
                 emoji sequences and the joiners some scripts need."
            }
        },
    ))
}

/// Checks normalised text whose characters passed: its length in grapheme
/// clusters up to `max`, the length of each cluster, and, when
/// `max_line_breaks` is set, that it has at most that many LF.
fn check_text(
    field: Field,
    text: &str,
    max: usize,
    max_line_breaks: Option<usize>,
) -> Result<(), FieldError> {
    use Code::{ClusterTooLong, TooLong, TooManyLineBreaks, TooShort};
    let refuse = |code, detail| Err(FieldError::new(field, code, detail));
    if let Some(limit) = max_line_breaks
        && text.matches('\n').nth(limit).is_some()
    {
        return refuse(TooManyLineBreaks, "A bio has at most 5 line breaks.");
    }
    let mut len = 0usize;
    for cluster in text.graphemes(true) {
        if cluster.chars().nth(CLUSTER_MAX).is_some() {
            return refuse(
                ClusterTooLong,
                "One character, with its marks and joiners, has at most 16 code points.",
            );
        }
        len += 1;
        if len > max {
            return refuse(
                TooLong,
                match field {
                    Field::Bio => "A bio has at most 300 characters.",
                    _ => "A display name has at most 60 characters.",
                },
            );
        }
    }
    if len == 0 {
        return refuse(TooShort, "A display name has at least 1 character.");
    }
    Ok(())
}

/// The length of `text` in grapheme clusters, as the rules measure it.
pub fn grapheme_len(text: &str) -> usize {
    text.graphemes(true).fold(0, |len, _| len + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_lowercase_and_keep_their_characters() {
        for (input, stored) in [
            ("Quill.Fern_7", "quill.fern_7"),
            ("abc", "abc"),
            ("a.b", "a.b"),
            ("0x0", "0x0"),
        ] {
            assert_eq!(
                Handle::parse(input).map(Handle::into_string),
                Ok(stored.to_owned())
            );
        }
    }

    #[test]
    fn bidi_controls_are_exactly_the_twelve_of_the_unicode_property() {
        let all: Vec<char> = ('\0'..=char::MAX).filter(|&c| is_bidi_control(c)).collect();
        assert_eq!(
            all,
            [
                '\u{061C}', '\u{200E}', '\u{200F}', '\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}',
                '\u{202E}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}'
            ]
        );
    }

    #[test]
    fn the_emoji_properties_cover_the_sequences_in_use() {
        let pictographic = |c| CodePointSetData::new::<ExtendedPictographic>().contains(c);
        let emoji = |c| CodePointSetData::new::<Emoji>().contains(c);
        // Parts of zero width joiner sequences.
        for c in [
            '\u{1F469}',
            '\u{2764}',
            '\u{1F9B0}',
            '\u{26A7}',
            '\u{1F3F3}',
            '\u{1F525}',
        ] {
            assert!(pictographic(c), "{c:?}");
        }
        // Bases of variation and tag sequences.
        for c in ['\u{2764}', '1', '#', '\u{1F3F4}', '\u{263A}'] {
            assert!(emoji(c), "{c:?}");
        }
        assert!(!pictographic('\u{1F3FB}'));
        assert_eq!(canonical_combining_class('\u{094D}'), VIRAMA);
    }
}
