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
//! First the size of the value as sent is checked, see [Size](#size).
//! Then its characters, see [Characters](#characters). Then plain spaces
//! (U+0020) are trimmed at both ends, and nothing else: any other
//! character at an edge has been checked like one in the middle. Then the
//! name is normalised to NFC, and has 1 to 60 grapheme clusters. At least
//! one character must be a letter (general category `L`), a number (`N`)
//! or an emoji (a character with the `Emoji` property outside ASCII). A
//! name of punctuation, symbols, marks or spaces alone is too short. A name
//! with a character that [`has_check_mark`] finds is refused.
//!
//! # Bio
//!
//! Optional. The size is checked first. CR LF and lone CR become LF. Then
//! the characters are checked as for a display name, except that LF is
//! allowed. Then plain spaces and LF are trimmed at both ends, and the
//! text is normalised to NFC. A bio that is empty after that is no bio.
//! Then at most 300 grapheme clusters and at most 5 line breaks. A bio
//! needs no letter: it is optional, and a bio of symbols alone is fine.
//!
//! # Legal notice
//!
//! Optional, by the rules of a description of `ws_core::text`, which are
//! those of a bio, with at most 900 grapheme clusters and 15 line breaks. It
//! needs a letter or a digit, and one with a character that
//! [`has_check_mark`] finds is refused.
//!
//! # Size
//!
//! Before any character is looked at, a display name of more than
//! [`DISPLAY_NAME_MAX_CHARS`] code points, or a bio of more than
//! [`BIO_MAX_CHARS`], is refused as too long. That is the grapheme limit
//! times the limit of 16 code points in one cluster, so no valid value is
//! longer. The size counts the value as sent, before trimming and
//! normalisation, with one exception: a CR LF pair in a bio counts as one
//! code point, because it becomes one LF. The byte length is checked
//! first, which costs nothing, and then the code points, which stops at
//! the limit.
//!
//! Every later check is a single pass with a fixed amount of work per
//! character. No check looks more than [`LOOKAHEAD_MAX`] characters ahead
//! or behind the one it checks. So the cost of a check is linear in a
//! size that is bounded before the check starts.
//!
//! # Characters
//!
//! A display name and a bio are text that people read. The rule for their
//! characters has three goals and no others:
//!
//! 1. Nothing sets the direction of text by hand: no bidirectional
//!    control characters, which could show a value as something else than
//!    it stores, or reorder text far around it.
//! 2. Nothing hides: no control characters, no invisible characters except
//!    where a script or an emoji needs one, and a display name always
//!    shows something.
//! 3. Checking is cheap: the cost is linear in the input and bounded
//!    before any scan.
//!
//! It is not a goal to keep two display names from looking alike. Display
//! names are not unique, two accounts may have the very same one, and the
//! handle is what identifies an account. So a selector or a joiner that
//! changes nothing in a given font is accepted where the rule allows it.
//! For example, `Quill` followed by U+FE0E looks like `Quill` in most
//! fonts, and is accepted.
//!
//! Names and bios in right-to-left scripts are valid, and the rule does
//! not isolate them. Like any right-to-left text, such a value changes
//! the order in which neutral characters next to it are shown, for
//! example digits and punctuation that follow it on the same line. That
//! is a matter of display. Whoever shows a display name or a bio inside
//! other text isolates it: `<bdi>` or `dir="auto"` in HTML,
//! `unicode-bidi: isolate` in CSS, or U+2068 FIRST STRONG ISOLATE before
//! it and U+2069 POP DIRECTIONAL ISOLATE after it in plain text. In plain
//! text, wrap each LF-delimited line of a bio separately with U+2068
//! before the line and U+2069 after it. A stored value never holds these
//! characters, so adding them needs no check.
//!
//! Refused everywhere:
//!
//! - a character with the property `Bidi_Control`: U+061C, U+200E,
//!   U+200F, U+202A to U+202E and U+2066 to U+2069;
//! - a control character (general category `Cc`), other than LF in a bio;
//! - a `White_Space` character other than U+0020, and LF in a bio;
//! - a blank: U+00AD, U+115F, U+1160, U+3164, U+FFA0, U+2800 and U+1D159,
//!   characters that show as nothing or as a blank space;
//! - every other `Default_Ignorable_Code_Point` or format character
//!   (general category `Cf`), outside the contexts below. The prepended
//!   concatenation marks, such as U+0600 ARABIC NUMBER SIGN, are format
//!   characters that are shown, and are allowed.
//!
//! Allowed only in these contexts:
//!
//! - **Variation selectors**, every character with the property
//!   `Variation_Selector`: U+180B to U+180D, U+180F, U+FE00 to U+FE0F and
//!   U+E0100 to U+E01EF. One selector directly after a base, at most one
//!   per base. A base is an allowed character that is not a space, a line
//!   break, a selector, a joiner, a tag character, or a nonspacing or
//!   enclosing mark (general category `Mn` or `Me`). This covers emoji
//!   presentation (U+2764 U+FE0F), keycaps (`1` U+FE0F U+20E3), the
//!   standardized variants of CJK compatibility ideographs (U+4FAE
//!   U+FE00), mathematical symbols and Mongolian letters, and ideographic
//!   variation sequences (U+845B U+E0100). A spacing mark (`Mc`) is a
//!   base, because Myanmar has a standardized variant of one: U+1031
//!   MYANMAR VOWEL SIGN E with U+FE00.
//! - **U+200D zero width joiner**, after a virama (a character with
//!   canonical combining class 9, RFC 5892 Appendix A.2), or between two
//!   emoji elements. The element before it is one `Extended_Pictographic`
//!   character, then at most one emoji modifier if that character is an
//!   `Emoji_Modifier_Base`, then at most one U+FE0F. The character after
//!   it is `Extended_Pictographic`. Whether a font draws the sequence as
//!   one emoji does not matter, see the goals.
//! - **U+200C zero width non-joiner**, after a virama, or between joining
//!   letters as RFC 5892 Appendix A.1 describes: before it a letter of
//!   `Joining_Type` L or D, after it one of `Joining_Type` R or D, with at
//!   most [`TRANSPARENT_MAX`] transparent marks between each letter and
//!   the non-joiner. Persian needs it inside words.
//! - **Tag characters**, only in the emoji tag sequence of a subdivision
//!   flag: U+1F3F4, then 1 to 6 tag digits or tag small letters (U+E0030
//!   to U+E0039, U+E0061 to U+E007A), then U+E007F CANCEL TAG. Every other
//!   tag character is refused wherever it stands.
//!
//! Everything else is allowed.
//!
//! # Grapheme clusters
//!
//! Lengths count extended grapheme clusters (Unicode Standard Annex 29), so
//! an emoji sequence, a letter with its combining marks and a flag each
//! count as one, as a reader would count them. One cluster may hold at most
//! 16 code points. The longest emoji sequences have 10, and text in any
//! script stays far below. Without the limit, a single "character" could
//! stack thousands of combining marks over the lines around it.

use std::ops::RangeInclusive;

use icu_properties::props::{
    BidiControl, DefaultIgnorableCodePoint, Emoji, EmojiModifier, EmojiModifierBase,
    ExtendedPictographic, GeneralCategory, GeneralCategoryGroup, JoiningType,
    PrependedConcatenationMark, VariationSelector, WhiteSpace,
};
use icu_properties::{CodePointMapData, CodePointSetData};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::canonical_combining_class;
use unicode_segmentation::UnicodeSegmentation;
use ws_core::text::{CHECK_MARK_RULE, DescriptionError, has_check_mark, parse_text};

use crate::error::Code;

/// The fewest characters of a handle.
pub const HANDLE_MIN: usize = 3;
/// The most characters of a handle.
pub const HANDLE_MAX: usize = 30;
/// The most grapheme clusters of a display name, and of a title.
pub const DISPLAY_NAME_MAX: usize = 60;
/// The most grapheme clusters of a bio.
pub const BIO_MAX: usize = 300;
/// The most line breaks of a bio.
pub const BIO_MAX_LINE_BREAKS: usize = 5;
/// The most code points in one grapheme cluster.
pub const CLUSTER_MAX: usize = 16;
/// The most code points of a display name or a title as sent: the size of
/// the largest valid one.
pub const DISPLAY_NAME_MAX_CHARS: usize = DISPLAY_NAME_MAX * CLUSTER_MAX;
/// The most code points of a bio as sent, after CR LF became LF: the size
/// of the largest valid one.
pub const BIO_MAX_CHARS: usize = BIO_MAX * CLUSTER_MAX;
/// The most transparent marks the check of a zero width non-joiner skips
/// on each side to find the joining letter.
pub const TRANSPARENT_MAX: usize = 4;
/// The most characters any check looks ahead or behind the character it
/// checks: a tag sequence of a subdivision flag, 6 tag characters and the
/// cancel tag.
pub const LOOKAHEAD_MAX: usize = TAG_SPEC_MAX + 1;

/// A field of a profile, as named in the request and response bodies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    /// `handle`
    Handle,
    /// `display_name`
    DisplayName,
    /// `bio`
    Bio,
    /// `links`, whose rules are in [`ws_core::text::parse_links`]
    Links,
    /// `title`
    Title,
    /// `legal_notice`
    LegalNotice,
}

impl Field {
    /// The member name in JSON.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Handle => "handle",
            Self::DisplayName => "display_name",
            Self::Bio => "bio",
            Self::Links => "links",
            Self::Title => "title",
            Self::LegalNotice => "legal_notice",
        }
    }

    /// The JSON Pointer to the member in a request body.
    pub const fn pointer(self) -> &'static str {
        match self {
            Self::Handle => "/handle",
            Self::DisplayName => "/display_name",
            Self::Bio => "/bio",
            Self::Links => "/links",
            Self::Title => "/title",
            Self::LegalNotice => "/legal_notice",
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

/// The most grapheme clusters of a legal notice.
const LEGAL_NOTICE_MAX: usize = 900;

/// The most line breaks of a legal notice.
const LEGAL_NOTICE_MAX_LINE_BREAKS: usize = 15;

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
        parse_name(Field::DisplayName, input).map(Self)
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

/// Parses and normalises a title by the rules of a display name. `Ok(None)`
/// means no title: the input was empty or only spaces.
pub fn parse_title(input: &str) -> Result<Option<String>, FieldError> {
    if input.trim_matches(' ').is_empty() {
        return Ok(None);
    }
    parse_name(Field::Title, input).map(Some)
}

/// Parses and normalises a legal notice by the rules of a description, with
/// room for the three texts of an organisation's notice. `Ok(None)` means no
/// notice: the input was empty or only white space.
pub fn parse_legal_notice(input: &str) -> Result<Option<String>, FieldError> {
    let refuse = |code| {
        let rule = "A legal notice has at most 900 characters and 15 line breaks, at least 1 \
                    letter or digit, and no control or invisible characters.";
        FieldError::new(Field::LegalNotice, code, rule)
    };
    let notice = parse_text(input, LEGAL_NOTICE_MAX, LEGAL_NOTICE_MAX_LINE_BREAKS);
    let notice = notice.map_err(|error| {
        refuse(match error {
            DescriptionError::TooLong => Code::TooLong,
            DescriptionError::BadCharacters => Code::InvalidCharacters,
            DescriptionError::TooManyLineBreaks => Code::TooManyLineBreaks,
        })
    })?;
    if notice.is_empty() {
        return Ok(None);
    }
    if has_check_mark(&notice) {
        return Err(FieldError::new(
            Field::LegalNotice,
            Code::CheckMark,
            CHECK_MARK_RULE,
        ));
    }
    if !notice.contains(char::is_alphanumeric) {
        return Err(refuse(Code::TooShort));
    }
    Ok(Some(notice))
}

fn parse_name(field: Field, input: &str) -> Result<String, FieldError> {
    check_size(field, input, DISPLAY_NAME_MAX_CHARS, false)?;
    check_characters(field, input)?;
    let name: String = input.trim_matches(' ').nfc().collect();
    // NFC keeps every rule of the characters. Checking again costs
    // little and keeps that true for any later Unicode version.
    check_characters(field, &name)?;
    check_text(field, &name, DISPLAY_NAME_MAX, None)?;
    if has_check_mark(&name) {
        return Err(FieldError::new(field, Code::CheckMark, CHECK_MARK_RULE));
    }
    if !name.chars().any(shows_something) {
        return Err(FieldError::new(
            field,
            Code::TooShort,
            match field {
                Field::Title => "A title has at least 1 letter, number or emoji.",
                _ => "A display name has at least 1 letter, number or emoji.",
            },
        ));
    }
    Ok(name)
}

/// A valid bio: line breaks as LF, trimmed, in NFC, and not empty.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Bio(String);

impl Bio {
    /// Parses and normalises a bio. `Ok(None)` means no bio: the input
    /// was empty or only white space. See the module docs for the rules.
    pub fn parse(input: &str) -> Result<Option<Self>, FieldError> {
        check_size(Field::Bio, input, BIO_MAX_CHARS, true)?;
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

fn too_long(field: Field) -> FieldError {
    FieldError::new(
        field,
        Code::TooLong,
        match field {
            Field::Bio => "A bio has at most 300 characters.",
            Field::Title => "A title has at most 60 characters.",
            _ => "A display name has at most 60 characters.",
        },
    )
}

/// Refuses `text` if it has more than `max_chars` code points, before any
/// character is looked at: first by its length in bytes, which costs
/// nothing, then by its code points, which stops at the limit. With
/// `pairs`, a CR LF pair counts as one code point, as it does once a bio's
/// line breaks are LF. A pair has 2 bytes, so the byte limit holds for it
/// too, and the count reads at most 2 code points for each one it counts.
fn check_size(field: Field, text: &str, max_chars: usize, pairs: bool) -> Result<(), FieldError> {
    if text.len() > max_chars.saturating_mul(4) {
        return Err(too_long(field));
    }
    let mut after_cr = false;
    let mut counted = text.chars().filter(|&c| {
        let ends_pair = pairs && after_cr && c == '\n';
        after_cr = c == '\r';
        !ends_pair
    });
    if counted.nth(max_chars).is_some() {
        return Err(too_long(field));
    }
    Ok(())
}

/// Whether `c` has the Unicode property `Bidi_Control`: U+061C, U+200E,
/// U+200F, U+202A to U+202E and U+2066 to U+2069. They change the order in
/// which the text around them is shown, so a name could show as something
/// else than it is.
pub fn is_bidi_control(c: char) -> bool {
    CodePointSetData::new::<BidiControl>().contains(c)
}

/// Characters that show as nothing or as a blank space and would pass the
/// other rules: the soft hyphen, the Hangul fillers, the blank Braille
/// pattern and the musical null notehead. Some of them are
/// default-ignorable too, which is fine.
const BLANKS: [char; 7] = [
    '\u{00AD}',
    '\u{115F}',
    '\u{1160}',
    '\u{3164}',
    '\u{FFA0}',
    '\u{2800}',
    '\u{1D159}',
];

fn general_category(c: char) -> GeneralCategory {
    CodePointMapData::<GeneralCategory>::new().get(c)
}

/// Whether `c` shows that a display name is there: a letter, a number, or
/// an emoji outside ASCII. ASCII digits, `#` and `*` have the `Emoji`
/// property for keycaps, and the digits are numbers anyway. The blanks
/// among the letters are refused before this check.
fn shows_something(c: char) -> bool {
    let category = general_category(c);
    GeneralCategoryGroup::Letter.contains(category)
        || GeneralCategoryGroup::Number.contains(category)
        || (!c.is_ascii() && CodePointSetData::new::<Emoji>().contains(c))
}

/// Whether `c` is refused wherever it stands. The characters allowed in
/// some contexts, see [`Scan`], never reach this.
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

const ZWNJ: char = '\u{200C}';
const ZWJ: char = '\u{200D}';
const VS16: char = '\u{FE0F}';
/// Every tag character: the language tag U+E0001 and U+E0020 to U+E007F.
const TAGS: RangeInclusive<char> = '\u{E0000}'..='\u{E007F}';
/// The base of an emoji tag sequence: WAVING BLACK FLAG.
const TAG_BASE: char = '\u{1F3F4}';
const TAG_DIGITS: RangeInclusive<char> = '\u{E0030}'..='\u{E0039}';
const TAG_SMALL_LETTERS: RangeInclusive<char> = '\u{E0061}'..='\u{E007A}';
const CANCEL_TAG: char = '\u{E007F}';
/// The most tag characters between the base and the cancel tag of a
/// subdivision flag.
const TAG_SPEC_MAX: usize = 6;
/// The canonical combining class of a virama.
const VIRAMA: u8 = 9;

#[cfg(test)]
thread_local! {
    /// How many times the character checks looked at a character, on this
    /// thread. Tests read it to show that the checks are linear.
    static INSPECTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The number of character inspections on this thread so far.
#[cfg(test)]
fn inspected() -> usize {
    INSPECTED.with(std::cell::Cell::get)
}

/// The character at `chars[i]`. Every character check reads through this,
/// so the tests can count the reads.
fn look(chars: &[char], i: usize) -> Option<char> {
    #[cfg(test)]
    INSPECTED.with(|n| n.set(n.get() + 1));
    chars.get(i).copied()
}

/// Where a zero width joiner between two emoji may follow, see the module
/// docs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Element {
    /// No emoji element ends here.
    None,
    /// An `Extended_Pictographic` character. `modifiable` if it is an
    /// `Emoji_Modifier_Base`.
    Pictograph { modifiable: bool },
    /// A pictograph and its emoji modifier.
    Modified,
    /// A pictograph, maybe its modifier, and U+FE0F.
    Presented,
}

impl Element {
    /// The element that ends after `c`, if this one ended before it.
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

fn joining(c: char) -> JoiningType {
    CodePointMapData::<JoiningType>::new().get(c)
}

/// One pass over the characters of a display name or a bio. It keeps what
/// it needs of the characters before the current one, so it never looks
/// back, and it looks at most [`LOOKAHEAD_MAX`] characters ahead.
struct Scan<'a> {
    chars: &'a [char],
    line_breaks: bool,
    /// The character before the current one.
    previous: Option<char>,
    /// Whether a variation selector may come next: the character before
    /// is a base and no selector followed it yet.
    selectable: bool,
    /// The emoji element that ends before the current character.
    element: Element,
    /// The `Joining_Type` of the last character before the current one
    /// that is not transparent, and how many transparent characters came
    /// after it.
    left_joining: JoiningType,
    transparent_run: usize,
    /// How many characters of a subdivision flag's tags are still to come.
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

    /// Whether every character is allowed where it stands.
    fn allows_all(mut self) -> bool {
        let mut i = 0;
        while let Some(c) = look(self.chars, i) {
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
            i += 1;
        }
        true
    }

    /// Whether `c`, at `i`, is allowed: `None` if not, else whether it is a
    /// base for a variation selector.
    fn allowed(&mut self, c: char, i: usize) -> Option<bool> {
        let after_virama = self
            .previous
            .is_some_and(|p| canonical_combining_class(p) == VIRAMA);
        let allowed = |ok: bool, base: bool| ok.then_some(base);
        if self.tags_left > 0 {
            // Inside a subdivision flag that was parsed at its base.
            self.tags_left -= 1;
            return Some(false);
        }
        match c {
            ' ' => Some(false),
            '\n' => allowed(self.line_breaks, false),
            ZWJ => allowed(
                after_virama
                    || (self.element != Element::None
                        && look(self.chars, i + 1).is_some_and(|next| {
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
                        && self.joins_right(i + 1)),
                false,
            ),
            c if CodePointSetData::new::<VariationSelector>().contains(c) => {
                allowed(self.selectable, false)
            }
            c if TAGS.contains(&c) => None,
            TAG_BASE => {
                self.tags_left = self.subdivision_tags(i + 1);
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

    /// Whether a letter of `Joining_Type` R or D starts at `i`, after at
    /// most [`TRANSPARENT_MAX`] transparent characters.
    fn joins_right(&self, i: usize) -> bool {
        (i..=i + TRANSPARENT_MAX)
            .map_while(|j| look(self.chars, j))
            .find(|&c| joining(c) != JoiningType::Transparent)
            .is_some_and(|c| {
                matches!(
                    joining(c),
                    JoiningType::RightJoining | JoiningType::DualJoining
                )
            })
    }

    /// The number of characters after a [`TAG_BASE`] at `i - 1` that form
    /// the tags of a subdivision flag: 1 to 6 tag digits or small letters
    /// and the cancel tag. 0 if they do not.
    fn subdivision_tags(&self, i: usize) -> usize {
        let mut spec = 0;
        while let Some(c) = look(self.chars, i + spec) {
            if c == CANCEL_TAG && spec > 0 {
                return spec + 1;
            }
            if spec == TAG_SPEC_MAX || !(TAG_DIGITS.contains(&c) || TAG_SMALL_LETTERS.contains(&c))
            {
                return 0;
            }
            spec += 1;
        }
        0
    }
}

/// Checks every character of `text`, see the module docs. LF is allowed
/// in a bio only.
fn check_characters(field: Field, text: &str) -> Result<(), FieldError> {
    let chars: Vec<char> = text.chars().collect();
    if Scan::new(&chars, field == Field::Bio).allows_all() {
        return Ok(());
    }
    Err(FieldError::new(
        field,
        Code::InvalidCharacters,
        match field {
            Field::Bio => {
                "A bio has no control characters, no white space other than spaces and line \
                 breaks, no bidirectional controls, and no invisible characters outside \
                 emoji sequences, variation sequences and the joiners some scripts need."
            }
            _ => {
                "A display name has no control characters, no white space other than \
                 spaces, no bidirectional controls, and no invisible characters outside \
                 emoji sequences, variation sequences and the joiners some scripts need."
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
    use Code::{ClusterTooLong, TooManyLineBreaks, TooShort};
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
            return Err(too_long(field));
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
    fn the_unicode_properties_cover_the_sequences_in_use() {
        let pictographic = |c| CodePointSetData::new::<ExtendedPictographic>().contains(c);
        let modifier_base = |c| CodePointSetData::new::<EmojiModifierBase>().contains(c);
        let selector = |c| CodePointSetData::new::<VariationSelector>().contains(c);
        // Parts of zero width joiner sequences.
        for c in [
            '\u{1F469}',
            '\u{2764}',
            '\u{1F9B0}',
            '\u{26A7}',
            '\u{1F3F3}',
            '\u{1F525}',
            TAG_BASE,
        ] {
            assert!(pictographic(c), "{c:?}");
        }
        assert!(!pictographic('\u{1F3FB}'));
        assert!(modifier_base('\u{1F469}'));
        assert!(!modifier_base('\u{2764}'));
        assert!(CodePointSetData::new::<EmojiModifier>().contains('\u{1F3FB}'));
        // The variation selectors are exactly these 260 characters, and
        // each is a nonspacing mark, so a selector is never a base.
        let all: Vec<char> = ('\0'..=char::MAX).filter(|&c| selector(c)).collect();
        let expected: Vec<char> = ('\u{180B}'..='\u{180D}')
            .chain(['\u{180F}'])
            .chain('\u{FE00}'..='\u{FE0F}')
            .chain('\u{E0100}'..='\u{E01EF}')
            .collect();
        assert_eq!(all, expected);
        assert!(
            all.iter()
                .all(|&c| general_category(c) == GeneralCategory::NonspacingMark)
        );
        assert_eq!(canonical_combining_class('\u{094D}'), VIRAMA);
        assert_eq!(general_category('\u{1031}'), GeneralCategory::SpacingMark);
    }

    /// The most character inspections one parse may make per code point
    /// of input: two passes of the character check, each reading every
    /// character once and at most [`LOOKAHEAD_MAX`] characters ahead.
    const INSPECTIONS_PER_CHAR: usize = 2 * (1 + LOOKAHEAD_MAX);

    /// How many characters `parse` inspected.
    fn inspections(parse: impl FnOnce() -> bool) -> (bool, usize) {
        let before = inspected();
        let ok = parse();
        (ok, inspected() - before)
    }

    fn repeat_to(unit: &str, chars: usize) -> String {
        unit.chars().cycle().take(chars).collect()
    }

    #[test]
    fn input_beyond_the_size_limit_is_refused_before_any_character_is_inspected() {
        let body_limit = crate::BODY_LIMIT_BYTES;
        // A black flag, a tag run that fills the body, and a cancel tag:
        // the shape that made the old check quadratic.
        let tag_run: String = std::iter::once(TAG_BASE)
            .chain(std::iter::repeat_n('\u{E0061}', body_limit / 4))
            .chain([CANCEL_TAG])
            .collect();
        let latin = "a".repeat(body_limit);
        let spaces = " ".repeat(body_limit);
        let at_limit = |max| "a".repeat(max + 1);
        for input in [
            tag_run.clone(),
            latin.clone(),
            spaces.clone(),
            at_limit(DISPLAY_NAME_MAX_CHARS),
        ] {
            let (ok, seen) = inspections(|| DisplayName::parse(&input).is_ok());
            assert!(!ok);
            assert_eq!(seen, 0, "{} bytes", input.len());
            assert_eq!(
                DisplayName::parse(&input).map_err(|e| e.code()),
                Err(Code::TooLong)
            );
        }
        for input in [tag_run, latin, spaces, at_limit(BIO_MAX_CHARS)] {
            let (ok, seen) = inspections(|| Bio::parse(&input).is_ok());
            assert!(!ok);
            assert_eq!(seen, 0, "{} bytes", input.len());
            assert_eq!(Bio::parse(&input).map_err(|e| e.code()), Err(Code::TooLong));
        }
    }

    #[test]
    fn the_character_check_is_linear_in_the_input() {
        // The worst shapes for each lookahead, at the size limit of each
        // field, and refused or accepted.
        let units = [
            // A subdivision flag: the base looks 7 ahead.
            "\u{1F3F4}\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}",
            // Six tags without the cancel tag, over and over.
            "\u{1F3F4}\u{E0061}\u{E0061}\u{E0061}\u{E0061}\u{E0061}\u{E0061}",
            // A long tag run after one base.
            "\u{1F3F4}\u{E0061}\u{E0061}\u{E0061}\u{E0061}\u{E0061}\u{E0061}\u{E0061}",
            // Non-joiners with transparent marks on each side.
            "\u{0628}\u{064B}\u{064B}\u{064B}\u{064B}\u{200C}\u{064B}\u{064B}\u{064B}\u{064B}",
            "\u{0628}\u{200C}\u{064B}\u{064B}\u{064B}\u{064B}\u{064B}\u{064B}",
            // Emoji joined, with modifiers and selectors.
            "\u{1F469}\u{1F3FD}\u{FE0F}\u{200D}",
            "\u{200D}",
            "a\u{FE00}",
        ];
        for unit in units {
            for (max, bio) in [(DISPLAY_NAME_MAX_CHARS, false), (BIO_MAX_CHARS, true)] {
                let input = repeat_to(unit, max);
                let (_, seen) = inspections(|| {
                    if bio {
                        Bio::parse(&input).is_ok()
                    } else {
                        DisplayName::parse(&input).is_ok()
                    }
                });
                assert!(
                    seen <= INSPECTIONS_PER_CHAR * (max + 1),
                    "{seen} inspections for {max} code points of {unit:?}"
                );
            }
        }
        // A single long tag run, refused at its seventh tag.
        let run: String = std::iter::once(TAG_BASE)
            .chain(std::iter::repeat_n('\u{E0061}', DISPLAY_NAME_MAX_CHARS - 2))
            .chain([CANCEL_TAG])
            .collect();
        let (ok, seen) = inspections(|| DisplayName::parse(&run).is_ok());
        assert!(!ok);
        assert!(seen <= 2 * LOOKAHEAD_MAX, "{seen}");
    }
}
