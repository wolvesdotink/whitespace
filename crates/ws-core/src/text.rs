//! Validation of names and descriptions shared by modules that let a
//! person name something: organisations, projects, and anything that
//! follows the same character rules as the profiles module.
//!
//! Names follow the rules of a display name in the profiles module:
//! NFC, trimmed of spaces, 1 to 60 grapheme clusters, at least one
//! letter, number or emoji, the same character scan. Descriptions
//! follow the rules of a bio: NFC, CR LF and lone CR become LF,
//! trimmed of spaces and LF, 0 to 300 grapheme clusters, at most 5
//! line breaks, the same character scan. See
//! `crates/modules/profiles/src/fields.rs` for the full specification.
//!
//! The links of a page follow [`parse_links`], for a person's profile too.

use std::ops::RangeInclusive;

use icu_properties::props::{
    BidiControl, DefaultIgnorableCodePoint, Emoji, EmojiModifier, EmojiModifierBase,
    ExtendedPictographic, GeneralCategory, GeneralCategoryGroup, JoiningType,
    PrependedConcatenationMark, VariationSelector, WhiteSpace,
};
use icu_properties::{CodePointMapData, CodePointSetData};
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;
use url::{Host, Url};

/// The most grapheme clusters of a name.
const NAME_MAX: usize = 60;

/// The most grapheme clusters of a description.
const DESCRIPTION_MAX: usize = 300;

/// The most line breaks of a description.
const DESCRIPTION_MAX_LINE_BREAKS: usize = 5;

/// The most links of a page.
const LINKS_MAX: usize = 5;

/// The most characters of a link.
const LINK_MAX: usize = 200;

/// The rule of [`parse_links`], suitable as the detail of a problem response.
pub const LINKS_RULE: &str = "A page has at most 5 links, each an https:// address of at most 200 \
                              characters with a host name and no user name or password.";

/// The check marks, and the symbols that look like one or like a seal, in a
/// list that a person wrote: no property of Unicode holds these and no others.
/// Letters stay out of it, whatever they look like.
const CHECK_MARKS: [char; 12] = [
    '\u{2713}',  // check mark
    '\u{2714}',  // heavy check mark
    '\u{2611}',  // ballot box with check
    '\u{2705}',  // white heavy check mark
    '\u{1F5F8}', // light check mark
    '\u{1F5F9}', // ballot box with bold check
    '\u{1FBB1}', // inverse check mark
    '\u{237B}',  // not check mark
    '\u{221A}',  // square root
    '\u{23B7}',  // radical symbol bottom
    '\u{1F3F5}', // rosette
    '\u{329E}',  // circled ideograph seal
];

/// The rule of [`has_check_mark`], suitable as the detail of a problem response.
pub const CHECK_MARK_RULE: &str = "A name or a title has no check mark and no symbol that looks \
                                   like a seal: readers could take it for a verification.";

/// The most code points in one grapheme cluster.
const CLUSTER_MAX: usize = 16;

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

/// Whether `text` holds a check mark or a symbol that looks like a seal.
pub fn has_check_mark(text: &str) -> bool {
    text.contains(CHECK_MARKS)
}

/// Which rule a name broke.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameError {
    /// The name has no visible character (letter, number or emoji).
    TooShort,
    /// The name has more than 60 grapheme clusters.
    TooLong,
    /// The name holds a refused character or an overlong cluster.
    BadCharacters,
    /// The name breaks [`CHECK_MARK_RULE`].
    CheckMark,
}

impl NameError {
    /// A short explanation, suitable as the detail of a problem response.
    pub const fn detail(self) -> &'static str {
        match self {
            Self::TooShort => "A name needs at least one letter, number or emoji.",
            Self::TooLong => "A name has at most 60 characters.",
            Self::BadCharacters => "The name holds a character that is not allowed.",
            Self::CheckMark => CHECK_MARK_RULE,
        }
    }
}

/// Which rule a description broke.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DescriptionError {
    /// The description has more than 300 grapheme clusters.
    TooLong,
    /// The description holds a refused character or an overlong cluster.
    BadCharacters,
    /// The description has more than 5 line breaks.
    TooManyLineBreaks,
}

impl DescriptionError {
    /// A short explanation, suitable as the detail of a problem response.
    pub const fn detail(self) -> &'static str {
        match self {
            Self::TooLong => "A description has at most 300 characters.",
            Self::BadCharacters => "The description holds a character that is not allowed.",
            Self::TooManyLineBreaks => "A description has at most 5 line breaks.",
        }
    }
}

/// Validates and normalises a name: trimmed of spaces, NFC, 1 to 60
/// grapheme clusters, at least one letter, number or emoji, and no
/// character that [`has_check_mark`] finds. The same rules as the profiles module's display name.
pub fn parse_name(input: &str) -> Result<String, NameError> {
    parse_line(input, NAME_MAX)
}

/// As [`parse_name`] for a line of up to `max` grapheme clusters. The detail
/// of the error speaks of a name.
pub fn parse_line(input: &str, max: usize) -> Result<String, NameError> {
    if !check_size(input, max.saturating_mul(CLUSTER_MAX), false) {
        return Err(NameError::TooLong);
    }
    if !check_characters(input, false) {
        return Err(NameError::BadCharacters);
    }
    let name: String = input.trim_matches(' ').nfc().collect();
    if name.is_empty() {
        return Err(NameError::TooShort);
    }
    if !check_characters(&name, false) || has_overlong_cluster(&name) {
        return Err(NameError::BadCharacters);
    }
    if !check_text_len(&name, max) {
        return Err(NameError::TooLong);
    }
    if has_check_mark(&name) {
        return Err(NameError::CheckMark);
    }
    if !name.chars().any(shows_something) {
        return Err(NameError::TooShort);
    }
    Ok(name)
}

/// Validates and normalises a description: trimmed, NFC, 0 to 300
/// grapheme clusters, at most 5 line breaks. The same rules as the
/// profiles module's bio. An empty description is valid.
pub fn parse_description(input: &str) -> Result<String, DescriptionError> {
    parse_text(input, DESCRIPTION_MAX, DESCRIPTION_MAX_LINE_BREAKS)
}

/// As [`parse_description`] for a text of up to `max` grapheme clusters and
/// `max_line_breaks` line breaks. The detail of the error speaks of a
/// description.
pub fn parse_text(
    input: &str,
    max: usize,
    max_line_breaks: usize,
) -> Result<String, DescriptionError> {
    if !check_size(input, max.saturating_mul(CLUSTER_MAX), true) {
        return Err(DescriptionError::TooLong);
    }
    let unified = input.replace("\r\n", "\n").replace('\r', "\n");
    if !check_characters(&unified, true) {
        return Err(DescriptionError::BadCharacters);
    }
    let description: String = unified.trim_matches([' ', '\n']).nfc().collect();
    if description.is_empty() {
        return Ok(String::new());
    }
    if !check_characters(&description, true) || has_overlong_cluster(&description) {
        return Err(DescriptionError::BadCharacters);
    }
    let clusters = description.graphemes(true).count();
    if clusters > max {
        return Err(DescriptionError::TooLong);
    }
    let line_breaks = description.chars().filter(|&ch| ch == '\n').count();
    if line_breaks > max_line_breaks {
        return Err(DescriptionError::TooManyLineBreaks);
    }
    Ok(description)
}

/// Whether `host` can be the name of a website: labels of letters, digits, `-`
/// and `_` with a full stop between them. A URL parser takes more, which no
/// website has and the app does not draw.
fn names_a_site(host: &str) -> bool {
    let host = host.strip_suffix('.').unwrap_or(host);
    let label = |label: &str| {
        let taken = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
        !label.is_empty() && label.chars().all(taken)
    };
    host.contains('.') && host.split('.').all(label)
}

/// The links of a page, or `None` when they break [`LINKS_RULE`]. Each becomes
/// the ASCII form a browser asks for, with an international host name in
/// punycode, so that what a reader sees is where it leads. One that repeats
/// counts once.
pub fn parse_links(input: &[String]) -> Option<Vec<String>> {
    if input.len() > LINKS_MAX || input.iter().any(|link| link.len() > LINK_MAX) {
        return None;
    }
    let mut links = Vec::new();
    for link in input {
        let link = Url::parse(link).ok()?;
        let named = matches!(link.host(), Some(Host::Domain(name)) if names_a_site(name));
        let bare = link.username().is_empty() && link.password().is_none();
        let link = String::from(link);
        if !named || !bare || !link.starts_with("https://") || link.len() > LINK_MAX {
            return None;
        }
        if !links.contains(&link) {
            links.push(link);
        }
    }
    Some(links)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_name_passes() {
        assert!(parse_name("Alpha").is_ok());
        assert_eq!(parse_name("Alpha").unwrap(), "Alpha");
    }

    #[test]
    fn a_name_is_trimmed_and_normalised() {
        assert_eq!(parse_name("  hello  ").unwrap(), "hello");
        assert_eq!(parse_name("A\u{0301}").unwrap(), "\u{00C1}");
    }

    #[test]
    fn a_name_needs_a_visible_character() {
        assert_eq!(parse_name("   ").unwrap_err(), NameError::TooShort);
        assert_eq!(parse_name("").unwrap_err(), NameError::TooShort);
    }

    #[test]
    fn a_name_refuses_control_characters() {
        assert_eq!(parse_name("a\x00b").unwrap_err(), NameError::BadCharacters);
        assert_eq!(parse_name("a\tb").unwrap_err(), NameError::BadCharacters);
    }

    #[test]
    fn a_name_refuses_more_than_60_clusters() {
        let long = "a".repeat(61);
        assert_eq!(parse_name(&long).unwrap_err(), NameError::TooLong);
        let at_limit = "a".repeat(60);
        assert!(parse_name(&at_limit).is_ok());
    }

    #[test]
    fn an_emoji_name_passes() {
        assert!(parse_name("\u{1F600}").is_ok());
    }

    #[test]
    fn a_name_refuses_check_marks_and_seals_and_no_other_symbol() {
        for mark in "✓✔☑✅🗸🗹🮱⍻√⎷🏵㊞".chars() {
            let name = format!("Moss {mark}\u{FE0F}");
            assert_eq!(parse_name(&name), Err(NameError::CheckMark), "{mark}");
        }
        assert!(parse_name("Moss ★ ♥ 🌱 ✗ © Ⓥ").is_ok());
    }

    #[test]
    fn a_plain_description_passes() {
        assert!(parse_description("A short bio.").is_ok());
    }

    #[test]
    fn an_empty_description_passes() {
        assert!(parse_description("").is_ok());
        assert!(parse_description("   ").is_ok());
    }

    #[test]
    fn a_description_allows_line_breaks() {
        assert!(parse_description("line1\nline2").is_ok());
    }

    #[test]
    fn a_description_refuses_more_than_5_line_breaks() {
        let text = "a\nb\nc\nd\ne\nf\ng";
        assert_eq!(
            parse_description(text).unwrap_err(),
            DescriptionError::TooManyLineBreaks
        );
    }

    #[test]
    fn a_description_refuses_control_characters() {
        assert_eq!(
            parse_description("a\x00b").unwrap_err(),
            DescriptionError::BadCharacters
        );
    }

    #[test]
    fn a_description_normalises_cr_lf() {
        assert_eq!(parse_description("a\r\nb").unwrap(), "a\nb");
        assert_eq!(parse_description("a\rb").unwrap(), "a\nb");
    }

    #[test]
    fn a_description_refuses_more_than_300_clusters() {
        let long = "a".repeat(301);
        assert_eq!(
            parse_description(&long).unwrap_err(),
            DescriptionError::TooLong
        );
        let at_limit = "a".repeat(300);
        assert!(parse_description(&at_limit).is_ok());
    }

    #[test]
    fn a_link_is_an_https_address_of_a_named_host_in_ascii() {
        let parsed = |links: &[&str]| {
            let links: Vec<String> = links.iter().map(|link| (*link).to_owned()).collect();
            parse_links(&links)
        };
        let at_limit = format!("https://example.org/{}", "a".repeat(180));
        for (typed, stored) in [
            ("https://example.org", "https://example.org/"),
            (
                " HTTPS://Example.ORG:443/@Moss?a=1#b",
                "https://example.org/@Moss?a=1#b",
            ),
            // A browser reads both of these as other addresses than they look.
            ("https:\\\\example.org\\a", "https://example.org/a"),
            (
                "https://b\u{fc}cher.example/\u{fc}",
                "https://xn--bcher-kva.example/%C3%BC",
            ),
            ("https://example.org/a\nb", "https://example.org/ab"),
            ("https://a_b.example.", "https://a_b.example./"),
            (&at_limit, &at_limit),
        ] {
            assert_eq!(parsed(&[typed]), Some(vec![stored.to_owned()]), "{typed}");
        }
        for refused in [
            "",
            "example.org",
            "http://example.org",
            "javascript:alert(1)",
            "mailto:moss@example.org",
            "https://bank.example@example.org",
            &format!("https://{}@example.org", ":word"),
            "https://192.0.2.1",
            "https://[2001:db8::1]",
            "https://localhost",
            "https://localhost./",
            "https://.a/",
            "https://a..example/",
            "https://a!b.example/",
            &format!("{at_limit}a"),
            // Short as sent, too long as stored.
            &format!("https://example.org/{}", "\u{fc}".repeat(60)),
        ] {
            assert_eq!(parsed(&[refused]), None, "{refused}");
        }
        let five = [
            "https://a.example/",
            "https://b.example/",
            "https://c.example/",
            "https://d.example/",
            "https://a.example",
        ];
        assert_eq!(parsed(&five).map(|links| links.len()), Some(4));
        assert_eq!(parsed(&[&five[..], &five[..1]].concat()), None);
    }
}
