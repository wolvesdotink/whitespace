//! The two rules for the text of a post: the format rule every reader
//! checks, and the publish rule the hub and the composer check.
//!
//! # Format rule
//!
//! Text is UTF-8. It holds no control character other than LF (U+000A),
//! no bidirectional control, and neither U+2028 LINE SEPARATOR nor U+2029
//! PARAGRAPH SEPARATOR, so LF is its only line break. The list of refused code points is fixed
//! here, not taken from a Unicode property, so the rule never changes with
//! a Unicode version: a reader built today accepts every text a later hub
//! accepts. See [`is_refused_code_point`].
//!
//! # Publish rule
//!
//! The hub applies it before it publishes a post, and the composer before
//! it signs one. A viewer does not apply it, because it depends on the
//! Unicode version: normalisation, grapheme clusters and the character
//! properties grow with every version. In this order:
//!
//! 1. Characters: the rule for bios of profiles, with LF, U+00A0 and
//!    U+202F allowed. Refused are other white space, blanks, default-ignorable and format
//!    characters outside the contexts that scripts and emoji need, and
//!    tag characters outside subdivision flags. See [`Scan`].
//! 2. Normalisation: the text is in NFC. The hub cannot normalise a signed
//!    text, so the composer normalises before it signs.
//! 3. Form: no U+0020, U+00A0, U+202F or LF at either end, and at most
//!    [`MAX_LINE_BREAKS_IN_A_ROW`] LF in a row.
//! 4. Clusters: no grapheme cluster has more than [`MAX_CLUSTER_CHARS`]
//!    code points.
//!
//! The length in grapheme clusters is returned, for the limits of a post.
//!
//! Every check is one pass with a fixed amount of work per character and
//! looks at most 7 characters ahead, the tags of a subdivision flag and
//! its cancel tag, and the format rule
//! has already bounded the text to [`MAX_TEXT_LEN`] bytes.
//!
//! [`MAX_TEXT_LEN`]: crate::limits::MAX_TEXT_LEN

use std::ops::RangeInclusive;

use icu_properties::props::{
    BidiControl, DefaultIgnorableCodePoint, EmojiModifier, EmojiModifierBase, ExtendedPictographic,
    GeneralCategory, JoiningType, PrependedConcatenationMark, VariationSelector, WhiteSpace,
};
use icu_properties::{CodePointMapData, CodePointSetData};
use unicode_normalization::char::canonical_combining_class;
use unicode_normalization::is_nfc;
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    Error,
    limits::{MAX_CLUSTER_CHARS, MAX_LINE_BREAKS_IN_A_ROW, MAX_TEXT_LEN},
    post::PublishCode,
};

/// Whether the format rule refuses `c` in the text of a post: a control
/// character other than LF, a bidirectional control, or one of the two
/// separators U+2028 and U+2029.
///
/// The list is fixed: U+0000 to U+0009, U+000B to U+001F, U+007F to
/// U+009F, U+061C, U+200E, U+200F, U+2028 to U+202E and U+2066 to U+2069.
/// The controls (general category `Cc`) never change by the Unicode
/// stability policy, the twelve bidirectional controls are the
/// characters with the property `Bidi_Control`, and the two separators
/// are listed by value. With these refused, LF is the only character of
/// a text that ends a bidi paragraph.
pub const fn is_refused_code_point(c: char) -> bool {
    matches!(
        c,
        '\u{0}'..='\u{9}'
            | '\u{B}'..='\u{1F}'
            | '\u{7F}'..='\u{9F}'
            | '\u{061C}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{2028}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
    )
}

/// The spaces the publish rule allows: U+0020 SPACE, U+00A0 NO-BREAK
/// SPACE and U+202F NARROW NO-BREAK SPACE. None may start or end a text.
const SPACES: [char; 3] = [' ', '\u{00A0}', '\u{202F}'];

/// Reads text by the format rule: valid UTF-8, at most [`MAX_TEXT_LEN`]
/// bytes, no refused code point. Returns [`Error::Malformed`] otherwise,
/// and [`Error::OverLimit`] for a text that is too long.
pub(crate) fn read_text(bytes: &[u8]) -> Result<Box<str>, Error> {
    if bytes.len() > MAX_TEXT_LEN {
        return Err(Error::OverLimit);
    }
    let text = core::str::from_utf8(bytes).map_err(|_| Error::Malformed)?;
    check_format(text)?;
    Ok(text.into())
}

/// Checks `text` by the format rule, for constructors.
pub(crate) fn check_format(text: &str) -> Result<(), Error> {
    if text.len() > MAX_TEXT_LEN {
        return Err(Error::OverLimit);
    }
    if text.chars().any(is_refused_code_point) {
        return Err(Error::Malformed);
    }
    Ok(())
}

/// Checks `text`, which passed the format rule, by the publish rule, and
/// returns its length in grapheme clusters.
pub(crate) fn check_publishable(text: &str) -> Result<usize, PublishCode> {
    let chars: Vec<char> = text.chars().collect();
    if !Scan::new(&chars).allows_all() {
        return Err(PublishCode::InvalidCharacters);
    }
    if !is_nfc(text) {
        return Err(PublishCode::NotNormalized);
    }
    let at_an_end = |c: char| c == '\n' || SPACES.contains(&c);
    if text.starts_with(at_an_end) || text.ends_with(at_an_end) {
        return Err(PublishCode::InvalidFormat);
    }
    let mut run = 0usize;
    for c in &chars {
        run = if *c == '\n' { run.saturating_add(1) } else { 0 };
        if run > MAX_LINE_BREAKS_IN_A_ROW {
            return Err(PublishCode::InvalidFormat);
        }
    }
    let mut clusters = 0usize;
    for cluster in text.graphemes(true) {
        if cluster.chars().nth(MAX_CLUSTER_CHARS).is_some() {
            return Err(PublishCode::ClusterTooLong);
        }
        clusters = clusters.saturating_add(1);
    }
    Ok(clusters)
}

/// Characters that show as nothing or as a blank space and would pass the
/// other rules: the soft hyphen, the Hangul fillers, the blank Braille
/// pattern and the musical null notehead.
const BLANKS: [char; 7] = [
    '\u{00AD}',
    '\u{115F}',
    '\u{1160}',
    '\u{3164}',
    '\u{FFA0}',
    '\u{2800}',
    '\u{1D159}',
];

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
/// The most transparent marks the check of a zero width non-joiner skips
/// on each side to find the joining letter.
const TRANSPARENT_MAX: usize = 4;

fn general_category(c: char) -> GeneralCategory {
    CodePointMapData::<GeneralCategory>::new().get(c)
}

fn joining(c: char) -> JoiningType {
    CodePointMapData::<JoiningType>::new().get(c)
}

/// Whether `c` is refused wherever it stands. The characters allowed in
/// some contexts never reach this.
fn refused_everywhere(c: char) -> bool {
    if CodePointSetData::new::<BidiControl>().contains(c)
        || CodePointSetData::new::<WhiteSpace>().contains(c)
        || general_category(c) == GeneralCategory::Control
        || BLANKS.contains(&c)
        || CodePointSetData::new::<DefaultIgnorableCodePoint>().contains(c)
    {
        return true;
    }
    general_category(c) == GeneralCategory::Format
        && !CodePointSetData::new::<PrependedConcatenationMark>().contains(c)
}

/// Where a zero width joiner between two emoji may follow.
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

/// One pass over the characters of a text by the character rule of the
/// publish rule. It keeps what it needs of the characters before the
/// current one, and looks at most 7 characters ahead.
///
/// Allowed only in context:
///
/// - Variation selectors: one directly after a base. A base is an allowed
///   character that is not a space, a line break, a selector, a joiner, a
///   tag character, or a nonspacing or enclosing mark.
/// - U+200D zero width joiner: after a virama, or between two emoji
///   elements.
/// - U+200C zero width non-joiner: after a virama, or between joining
///   letters (RFC 5892, A.1) with at most [`TRANSPARENT_MAX`] transparent
///   marks on each side.
/// - Tag characters: only in a subdivision flag, U+1F3F4, 1 to 6 tag
///   digits or small letters, U+E007F.
struct Scan<'a> {
    chars: &'a [char],
    previous: Option<char>,
    selectable: bool,
    element: Element,
    left_joining: JoiningType,
    transparent_run: usize,
    tags_left: usize,
}

impl<'a> Scan<'a> {
    fn new(chars: &'a [char]) -> Self {
        Self {
            chars,
            previous: None,
            selectable: false,
            element: Element::None,
            left_joining: JoiningType::NonJoining,
            transparent_run: 0,
            tags_left: 0,
        }
    }

    fn look(&self, i: usize) -> Option<char> {
        self.chars.get(i).copied()
    }

    /// Whether every character is allowed where it stands.
    fn allows_all(mut self) -> bool {
        let mut i = 0;
        while let Some(c) = self.look(i) {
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

    /// Whether `c`, at `i`, is allowed: `None` if not, else whether it is a
    /// base for a variation selector.
    fn allowed(&mut self, c: char, i: usize) -> Option<bool> {
        let after_virama = self
            .previous
            .is_some_and(|p| canonical_combining_class(p) == VIRAMA);
        let allowed = |ok: bool, base: bool| ok.then_some(base);
        if let Some(left) = self.tags_left.checked_sub(1) {
            self.tags_left = left;
            return Some(false);
        }
        match c {
            '\n' => Some(false),
            c if SPACES.contains(&c) => Some(false),
            ZWJ => allowed(
                after_virama
                    || (self.element != Element::None
                        && self.look(i.saturating_add(1)).is_some_and(|next| {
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

    /// Whether a letter of `Joining_Type` R or D starts at `i`, after at
    /// most [`TRANSPARENT_MAX`] transparent characters.
    fn joins_right(&self, i: usize) -> bool {
        (i..=i.saturating_add(TRANSPARENT_MAX))
            .map_while(|j| self.look(j))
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
        while let Some(c) = self.look(i.saturating_add(spec)) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refused_code_points_are_the_controls_and_the_bidi_controls() {
        let refused: Vec<char> = ('\0'..=char::MAX)
            .filter(|&c| is_refused_code_point(c))
            .collect();
        let expected: Vec<char> = ('\0'..='\u{10FFFF}')
            .filter(|&c| {
                (general_category(c) == GeneralCategory::Control && c != '\n')
                    || CodePointSetData::new::<BidiControl>().contains(c)
                    || c == '\u{2028}'
                    || c == '\u{2029}'
            })
            .collect();
        assert_eq!(refused, expected);
        assert_eq!(refused.len(), 65 - 1 + 12 + 2);
    }

    #[test]
    fn format_rule() {
        assert_eq!(read_text(b"plain words"), Ok("plain words".into()));
        assert_eq!(read_text("two\nlines".as_bytes()), Ok("two\nlines".into()));
        assert_eq!(read_text(b"cr\r\nlf"), Err(Error::Malformed));
        assert_eq!(read_text(b"tab\there"), Err(Error::Malformed));
        assert_eq!(read_text("\u{202E}abc".as_bytes()), Err(Error::Malformed));
        assert_eq!(read_text("x\u{85}".as_bytes()), Err(Error::Malformed));
        assert_eq!(read_text("a\u{2028}b".as_bytes()), Err(Error::Malformed));
        assert_eq!(read_text("a\u{2029}b".as_bytes()), Err(Error::Malformed));
        assert_eq!(read_text(&[0xff]), Err(Error::Malformed));
        // An encoded surrogate and an overlong form are not UTF-8.
        assert_eq!(read_text(&[0xed, 0xa0, 0x80]), Err(Error::Malformed));
        assert_eq!(read_text(&[0xc0, 0xaf]), Err(Error::Malformed));
        assert_eq!(
            read_text(&vec![b'a'; MAX_TEXT_LEN + 1]),
            Err(Error::OverLimit)
        );
        assert!(read_text(&vec![b'a'; MAX_TEXT_LEN]).is_ok());
        // Characters the publish rule refuses pass the format rule.
        assert!(read_text("zero\u{200B}width".as_bytes()).is_ok());
        assert!(read_text(" edges ".as_bytes()).is_ok());
    }

    #[test]
    fn publish_rule_accepts_ordinary_text_and_counts_clusters() {
        for (text, clusters) in [
            ("Morning light on the lake.", 26),
            ("Two paragraphs.\n\nThe second one.", 32),
            ("\u{1F469}\u{1F3FD}\u{200D}\u{1F680} launch", 8),
            ("\u{0645}\u{0631}\u{062D}\u{0628}\u{0627}", 5),
            ("\u{0915}\u{093F}\u{0924}\u{093E}\u{092C}", 3),
            (
                "\u{0645}\u{06CC}\u{200C}\u{062E}\u{0648}\u{0627}\u{0647}\u{0645}",
                7,
            ),
            (
                "\u{1F3F4}\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}",
                1,
            ),
            ("1\u{FE0F}\u{20E3}", 1),
            // French spacing: no-break spaces inside the guillemets and a
            // narrow no-break space before the exclamation mark.
            ("\u{AB}\u{A0}Bonjour\u{202F}!\u{A0}\u{BB}", 13),
        ] {
            assert_eq!(check_publishable(text), Ok(clusters), "{text:?}");
        }
    }

    #[test]
    fn publish_rule_refusals_in_order() {
        use PublishCode::*;
        for (text, code) in [
            ("zero\u{200B}width", InvalidCharacters),
            ("tab\u{3000}space", InvalidCharacters),
            ("thin\u{2009}space", InvalidCharacters),
            ("figure\u{2007}space", InvalidCharacters),
            ("soft\u{00AD}hyphen", InvalidCharacters),
            ("lone\u{200D}joiner", InvalidCharacters),
            ("tag\u{E0061}", InvalidCharacters),
            ("\u{FE0F}first", InvalidCharacters),
            // U+00E9 decomposed: e and a combining acute accent.
            ("cafe\u{0301}", NotNormalized),
            (" leading", InvalidFormat),
            ("\u{A0}leading", InvalidFormat),
            ("trailing\u{202F}", InvalidFormat),
            ("trailing\n", InvalidFormat),
            ("one\n\n\nempty line too many", InvalidFormat),
        ] {
            assert_eq!(check_publishable(text), Err(code), "{text:?}");
        }
        let stacked = format!("x{}", "\u{0301}".repeat(MAX_CLUSTER_CHARS));
        assert_eq!(check_publishable(&stacked), Err(ClusterTooLong));
        let at_limit = format!("a{}", "\u{0301}".repeat(MAX_CLUSTER_CHARS - 1));
        // NFC composes the first mark with the letter, so this one is not
        // normalised. A stack of marks that do not compose shows the limit.
        assert_eq!(check_publishable(&at_limit), Err(NotNormalized));
        let at_limit = format!("x{}", "\u{0301}".repeat(MAX_CLUSTER_CHARS - 1));
        assert_eq!(check_publishable(&at_limit), Ok(1));
    }
}
