//! The rules for handles, display names and bios: tables of the worst
//! cases, and properties checked against a reference written apart from
//! the code.

use icu_properties::props::{
    BidiControl, DefaultIgnorableCodePoint, Emoji, GeneralCategory, GeneralCategoryGroup,
    VariationSelector, WhiteSpace,
};
use icu_properties::{CodePointMapData, CodePointSetData};
use proptest::prelude::*;
use unicode_normalization::is_nfc;
use ws_profiles::Code;
use ws_profiles::fields::{
    BIO_MAX, BIO_MAX_CHARS, BIO_MAX_LINE_BREAKS, Bio, CLUSTER_MAX, DISPLAY_NAME_MAX,
    DISPLAY_NAME_MAX_CHARS, DisplayName, Field, FieldError, HANDLE_MAX, HANDLE_MIN, Handle,
    grapheme_len, is_bidi_control, parse_legal_notice, parse_title,
};

fn code<T>(result: Result<T, FieldError>) -> Option<(Field, Code)> {
    result.err().map(|err| (err.field(), err.code()))
}

// Handles.

/// The handle rules, written apart from `Handle::parse`, in the order of
/// its checks.
fn reference_handle(input: &str) -> Result<String, Code> {
    if !input.is_ascii() {
        return Err(Code::InvalidCharacters);
    }
    if input.len() < HANDLE_MIN {
        return Err(Code::TooShort);
    }
    if input.len() > HANDLE_MAX {
        return Err(Code::TooLong);
    }
    let lower = input.to_lowercase();
    let allowed = "abcdefghijklmnopqrstuvwxyz0123456789_.";
    if !lower.chars().all(|c| allowed.contains(c)) {
        return Err(Code::InvalidCharacters);
    }
    let edge = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
    if !edge(lower.chars().next()) || !edge(lower.chars().last()) || lower.contains("..") {
        return Err(Code::InvalidFormat);
    }
    Ok(lower)
}

#[test]
fn handle_table() {
    let ok = [
        ("abc", "abc"),
        ("ABC", "abc"),
        ("Quill.Fern", "quill.fern"),
        ("quill_fern_2", "quill_fern_2"),
        ("a.b", "a.b"),
        ("a_b", "a_b"),
        ("a__b", "a__b"),
        ("a._b", "a._b"),
        ("007", "007"),
        (
            "abcdefghijklmnopqrstuvwxyz0123",
            "abcdefghijklmnopqrstuvwxyz0123",
        ),
    ];
    for (input, stored) in ok {
        let handle = Handle::parse(input).unwrap_or_else(|err| panic!("{input}: {err:?}"));
        assert_eq!(handle.as_str(), stored);
        // Parsing the stored form gives the stored form.
        assert_eq!(
            Handle::parse(stored).map(Handle::into_string),
            Ok(stored.to_owned())
        );
    }
    let bad = [
        ("", Code::TooShort),
        ("ab", Code::TooShort),
        ("quill fern", Code::InvalidCharacters),
        ("quill-fern", Code::InvalidCharacters),
        ("quill@fern", Code::InvalidCharacters),
        ("@quillfern", Code::InvalidCharacters),
        ("qu\u{0131}llfern", Code::InvalidCharacters),
        ("quıll", Code::InvalidCharacters),
        ("ｑｕｉｌｌ", Code::InvalidCharacters),
        ("quill\u{200B}fern", Code::InvalidCharacters),
        ("quill\u{0301}", Code::InvalidCharacters),
        ("q\nfern", Code::InvalidCharacters),
        ("_quill", Code::InvalidFormat),
        ("quill_", Code::InvalidFormat),
        (".quill", Code::InvalidFormat),
        ("quill.", Code::InvalidFormat),
        ("quill..fern", Code::InvalidFormat),
        ("...", Code::InvalidFormat),
        ("_._", Code::InvalidFormat),
    ];
    for (input, expected) in bad {
        assert_eq!(
            code(Handle::parse(input)),
            Some((Field::Handle, expected)),
            "{input:?}"
        );
        assert_eq!(reference_handle(input), Err(expected), "{input:?}");
    }
}

#[test]
fn handle_lengths_at_the_edges() {
    assert!(Handle::parse(&"a".repeat(HANDLE_MIN)).is_ok());
    assert!(Handle::parse(&"a".repeat(HANDLE_MAX)).is_ok());
    assert_eq!(
        code(Handle::parse(&"a".repeat(HANDLE_MIN - 1))),
        Some((Field::Handle, Code::TooShort))
    );
    assert_eq!(
        code(Handle::parse(&"a".repeat(HANDLE_MAX + 1))),
        Some((Field::Handle, Code::TooLong))
    );
}

/// Strings close to handles: mostly handle characters, sometimes others.
fn handle_like() -> impl Strategy<Value = String> {
    let c = prop_oneof![
        8 => proptest::char::ranges(vec!['a'..='z', 'A'..='Z', '0'..='9'].into()),
        2 => Just('.'),
        2 => Just('_'),
        1 => Just('-'),
        1 => Just(' '),
        1 => Just('\u{0130}'),
        1 => Just('\u{212A}'),
        1 => any::<char>(),
    ];
    proptest::collection::vec(c, 0..36).prop_map(|chars| chars.into_iter().collect())
}

fn valid_handle() -> impl Strategy<Value = String> {
    "[a-zA-Z0-9][a-zA-Z0-9_.]{1,28}[a-zA-Z0-9]"
        .prop_filter("no two full stops", |s| !s.contains(".."))
}

proptest! {
    #[test]
    fn handles_follow_the_reference(input in handle_like()) {
        let parsed = Handle::parse(&input);
        prop_assert_eq!(
            parsed.as_ref().map(|h| h.as_str().to_owned()).map_err(|e| e.code()),
            reference_handle(&input)
        );
        if let Err(err) = parsed {
            prop_assert_eq!(err.field(), Field::Handle);
            prop_assert_eq!(err.field().pointer(), "/handle");
        }
    }

    #[test]
    fn valid_handles_round_trip_in_lowercase(input in valid_handle()) {
        let handle = Handle::parse(&input).map_err(|e| TestCaseError::fail(format!("{e:?}")))?;
        prop_assert_eq!(handle.as_str(), input.to_ascii_lowercase());
        let again = Handle::parse(handle.as_str()).map_err(|e| TestCaseError::fail(format!("{e:?}")))?;
        prop_assert_eq!(again, handle);
    }
}

// Display names.

/// A family emoji: four people joined by three zero width joiners, one
/// grapheme cluster of 7 code points.
const FAMILY: &str = "\u{1F469}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}";
/// A kiss with skin tones: 10 code points, the longest emoji sequences.
const KISS: &str =
    "\u{1F469}\u{1F3FD}\u{200D}\u{2764}\u{FE0F}\u{200D}\u{1F48B}\u{200D}\u{1F468}\u{1F3FB}";
/// A subdivision flag: a black flag and six tag characters, 7 code points.
const SUBDIVISION_FLAG: &str = "\u{1F3F4}\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}";
/// A country flag: two regional indicators.
const FLAG: &str = "\u{1F1E9}\u{1F1EA}";
/// An Arabic word, right to left.
const ARABIC: &str = "\u{0645}\u{0631}\u{062D}\u{0628}\u{0627}";
/// A Hebrew word, right to left.
const HEBREW: &str = "\u{05E9}\u{05DC}\u{05D5}\u{05DD}";
/// A Persian word with a zero width non-joiner inside: the joining letter
/// U+06CC before it, the dual-joining U+062E after it.
const PERSIAN: &str = "\u{0645}\u{06CC}\u{200C}\u{062E}\u{0648}\u{0627}\u{0647}\u{0645}";
/// A Devanagari conjunct with a zero width joiner after the virama.
const DEVANAGARI_ZWJ: &str = "\u{0915}\u{094D}\u{200D}\u{0937}";
/// A Devanagari conjunct with a zero width non-joiner after the virama.
const DEVANAGARI_ZWNJ: &str = "\u{0915}\u{094D}\u{200C}\u{0937}";
/// A rainbow flag: a white flag, an emoji presentation selector, a zero
/// width joiner and a rainbow.
const RAINBOW_FLAG: &str = "\u{1F3F3}\u{FE0F}\u{200D}\u{1F308}";
/// A red heart with an emoji presentation selector.
const HEART: &str = "\u{2764}\u{FE0F}";
/// A smiling face with a text presentation selector.
const SMILE_TEXT: &str = "\u{263A}\u{FE0E}";
/// A keycap: a digit, an emoji presentation selector and the enclosing
/// keycap.
const KEYCAP: &str = "1\u{FE0F}\u{20E3}";
/// A woman with red hair: a person, a zero width joiner, a hair component.
const RED_HAIR: &str = "\u{1F469}\u{200D}\u{1F9B0}";

fn name(input: &str) -> Result<String, Option<(Field, Code)>> {
    DisplayName::parse(input)
        .map(DisplayName::into_string)
        .map_err(|err| Some((err.field(), err.code())))
}

fn name_refused(input: &str) -> Option<Code> {
    DisplayName::parse(input).err().map(|err| {
        assert_eq!(err.field(), Field::DisplayName);
        err.code()
    })
}

#[test]
fn display_names_at_the_grapheme_limit() {
    let cases: [(&str, String); 7] = [
        ("latin", "a".repeat(60)),
        ("family emoji", FAMILY.repeat(60)),
        ("kiss emoji", KISS.repeat(60)),
        ("subdivision flags", SUBDIVISION_FLAG.repeat(60)),
        ("country flags", FLAG.repeat(60)),
        ("arabic", ARABIC.repeat(12)),
        ("decomposed accents", "e\u{0301}".repeat(60)),
    ];
    for (what, at_limit) in cases {
        assert_eq!(grapheme_len(&at_limit), DISPLAY_NAME_MAX, "{what}");
        let parsed = name(&at_limit).unwrap_or_else(|err| panic!("{what}: {err:?}"));
        assert_eq!(grapheme_len(&parsed), DISPLAY_NAME_MAX, "{what}");
        let over = format!("{at_limit}{}", at_limit.graphemes_first());
        assert_eq!(name_refused(&over), Some(Code::TooLong), "{what}");
    }
}

/// The first grapheme cluster of a string, for building one more.
trait FirstGrapheme {
    fn graphemes_first(&self) -> &str;
}

impl FirstGrapheme for String {
    fn graphemes_first(&self) -> &str {
        use unicode_segmentation::UnicodeSegmentation;
        self.graphemes(true).next().unwrap_or_default()
    }
}

#[test]
fn decomposed_names_are_stored_composed() {
    let decomposed = "Ve\u{0301}lmor Qu\u{0308}ast";
    let composed = "V\u{00E9}lmor Q\u{00FC}ast";
    assert_eq!(name(decomposed), Ok(composed.to_owned()));
    assert_eq!(name(composed), Ok(composed.to_owned()));
    // Hangul jamo compose to syllables.
    assert_eq!(name("\u{1100}\u{1161}\u{11A8}"), Ok("\u{AC01}".to_owned()));
    // A singleton decomposition: OHM SIGN becomes GREEK CAPITAL OMEGA.
    assert_eq!(name("\u{2126}"), Ok("\u{03A9}".to_owned()));
}

#[test]
fn right_to_left_names() {
    assert_eq!(name(ARABIC), Ok(ARABIC.to_owned()));
    assert_eq!(name(HEBREW), Ok(HEBREW.to_owned()));
    let mixed = format!("{ARABIC} 7 {HEBREW}");
    assert_eq!(name(&mixed), Ok(mixed.clone()));
    // Every bidirectional control is refused, the marks among them.
    for control in [
        '\u{061C}', '\u{200E}', '\u{200F}', '\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}',
        '\u{202E}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}',
    ] {
        assert!(is_bidi_control(control));
        for input in [
            format!("{control}{ARABIC}"),
            format!("{ARABIC}{control} 7"),
            format!("abc{control}"),
        ] {
            assert_eq!(
                name_refused(&input),
                Some(Code::InvalidCharacters),
                "{input:?}"
            );
            assert_eq!(
                Bio::parse(&input).err().map(|e| e.code()),
                Some(Code::InvalidCharacters),
                "{input:?}"
            );
        }
    }
}

#[test]
fn display_name_table() {
    let ok = [
        ("Quill Fern", "Quill Fern"),
        ("  Quill Fern  ", "Quill Fern"),
        ("Q", "Q"),
        ("\u{1F33F}", "\u{1F33F}"),
        ("7", "7"),
        ("Q?", "Q?"),
        ("\u{00A9}", "\u{00A9}"),
    ];
    for (input, stored) in ok {
        assert_eq!(name(input), Ok(stored.to_owned()), "{input:?}");
    }
    let bad = [
        ("", Code::TooShort),
        ("   ", Code::TooShort),
        ("Quill\nFern", Code::InvalidCharacters),
        ("Quill\rFern", Code::InvalidCharacters),
        ("Quill\r\nFern", Code::InvalidCharacters),
        ("Quill\u{0085}Fern", Code::InvalidCharacters),
        ("Quill\u{2028}Fern", Code::InvalidCharacters),
        ("Quill\u{2029}Fern", Code::InvalidCharacters),
        ("Quill\tFern", Code::InvalidCharacters),
        ("Quill\u{0000}Fern", Code::InvalidCharacters),
        ("Quill\u{001B}Fern", Code::InvalidCharacters),
        ("Quill\u{007F}Fern", Code::InvalidCharacters),
        ("Quill\u{009B}Fern", Code::InvalidCharacters),
        ("Quill\u{00A0}Fern", Code::InvalidCharacters),
        ("\u{3000}Quill\u{3000}", Code::InvalidCharacters),
        ("a\u{200D}b", Code::InvalidCharacters),
        ("Qu\u{200B}ill", Code::InvalidCharacters),
        ("?", Code::TooShort),
        ("#", Code::TooShort),
    ];
    for (input, expected) in bad {
        assert_eq!(name_refused(input), Some(expected), "{input:?}");
    }
}

#[test]
fn forbidden_characters_at_the_edges_are_refused_not_trimmed() {
    // Only plain spaces are trimmed. Any other character at an edge is
    // checked like one in the middle.
    for input in [
        "\nQuill",
        "Quill\n",
        "\tQuill",
        "Quill\t",
        "\u{2028}Quill",
        "Quill\u{2029}",
        "\rQuill",
        "Quill\u{0085}",
        "\u{000B}Quill",
        "Quill\u{000C}",
        "\u{00A0}Quill",
        "Quill\u{3000}",
        " \tQuill ",
    ] {
        assert_eq!(
            name_refused(input),
            Some(Code::InvalidCharacters),
            "{input:?}"
        );
    }
    // The same characters inside the name.
    for input in ["Qu\nill", "Qu\till", "Qu\u{2028}ill"] {
        assert_eq!(
            name_refused(input),
            Some(Code::InvalidCharacters),
            "{input:?}"
        );
    }
    // A bio trims spaces and line breaks, but no tab or other separator.
    assert_eq!(bio("\n Quill \n"), Ok(Some("Quill".to_owned())));
    for input in [
        "\tQuill",
        "Quill\t",
        "\u{2028}Quill",
        "Quill\u{2029}",
        "\u{00A0}Quill",
    ] {
        assert_eq!(bio(input), Err(Code::InvalidCharacters), "{input:?}");
    }
}

/// Characters a display name and a bio refuse in plain text, named by the
/// rules: the bidirectional controls, white space other than the space,
/// controls, default-ignorable characters and the blanks.
const NAMED_REFUSALS: &[char] = &[
    // Bidi_Control.
    '\u{061C}',
    '\u{200E}',
    '\u{200F}',
    '\u{202A}',
    '\u{202B}',
    '\u{202C}',
    '\u{202D}',
    '\u{202E}',
    '\u{2066}',
    '\u{2067}',
    '\u{2068}',
    '\u{2069}',
    // White_Space other than U+0020 and LF.
    '\u{0009}',
    '\u{000B}',
    '\u{000C}',
    '\u{000D}',
    '\u{0085}',
    '\u{00A0}',
    '\u{1680}',
    '\u{2000}',
    '\u{2007}',
    '\u{200A}',
    '\u{2028}',
    '\u{2029}',
    '\u{202F}',
    '\u{205F}',
    '\u{3000}',
    // Controls.
    '\u{0000}',
    '\u{001B}',
    '\u{007F}',
    '\u{009B}',
    // Default_Ignorable_Code_Point and other format characters.
    '\u{00AD}',
    '\u{034F}',
    '\u{115F}',
    '\u{1160}',
    '\u{17B4}',
    '\u{17B5}',
    '\u{180E}',
    '\u{200B}',
    '\u{200C}',
    '\u{200D}',
    '\u{2060}',
    '\u{2061}',
    '\u{2064}',
    '\u{3164}',
    '\u{FEFF}',
    '\u{FFA0}',
    '\u{FFF9}',
    '\u{FFFB}',
    '\u{1BCA0}',
    '\u{1D173}',
    '\u{E0001}',
    '\u{E0020}',
    '\u{E0061}',
    '\u{E007F}',
    // Blanks that no property above covers.
    '\u{2800}',
    '\u{1D159}',
];

/// Asserts that `c` is refused at the start, in the middle and at the end
/// of a display name and of a bio. A bio turns CR into LF, so a CR passes
/// there.
#[track_caller]
fn assert_refused_everywhere(c: char) {
    for input in [
        format!("{c}Quill"),
        format!("Qu{c}ill"),
        format!("Quill{c}"),
    ] {
        assert_eq!(
            name_refused(&input),
            Some(Code::InvalidCharacters),
            "U+{:04X} in {input:?}",
            u32::from(c)
        );
        if c != '\r' {
            assert_eq!(
                bio(&input),
                Err(Code::InvalidCharacters),
                "U+{:04X} in {input:?}",
                u32::from(c)
            );
        }
    }
}

#[test]
fn each_named_character_is_refused_at_the_start_middle_and_end() {
    for &c in NAMED_REFUSALS {
        assert_refused_everywhere(c);
    }
}

#[test]
fn every_character_of_the_refused_properties_is_refused_in_plain_text() {
    // The variation selectors are allowed after a base, see
    // `variation_selectors_follow_a_base`.
    let set = |c| {
        let refused = CodePointSetData::new::<BidiControl>().contains(c)
            || CodePointSetData::new::<DefaultIgnorableCodePoint>().contains(c)
            || (CodePointSetData::new::<WhiteSpace>().contains(c)
                && !matches!(c, ' ' | '\n' | '\r'))
            || CodePointMapData::<GeneralCategory>::new().get(c) == GeneralCategory::Control
                && !matches!(c, '\n' | '\r');
        refused && !CodePointSetData::new::<VariationSelector>().contains(c)
    };
    let mut checked = 0;
    for c in ('\0'..=char::MAX).filter(|&c| set(c)) {
        assert_refused_everywhere(c);
        checked += 1;
    }
    // About 4,000 characters, besides the 260 variation selectors.
    assert!(checked > 3900, "{checked}");
}

#[test]
fn a_check_mark_is_refused_in_a_name_and_a_title_and_stays_in_a_bio() {
    let marked = "\u{2713} Quill";
    assert_eq!(name_refused(marked), Some(Code::CheckMark));
    let title = parse_title(marked).unwrap_err();
    assert_eq!(
        (title.field(), title.code()),
        (Field::Title, Code::CheckMark)
    );
    assert!(Bio::parse(marked).is_ok());
}

#[test]
fn a_legal_notice_has_lines_and_a_letter_and_hides_nothing() {
    let notice = "Quill Fern\r\n1 Moss Lane\n";
    let parsed = parse_legal_notice(notice).unwrap();
    assert_eq!(parsed.as_deref(), Some("Quill Fern\n1 Moss Lane"));
    assert_eq!(parse_legal_notice(" \n ").unwrap(), None);
    let lines = "a\n".repeat(16) + "a";
    for (refused, code) in [
        ("\u{2713} Quill Fern", Code::CheckMark),
        ("Quill\u{200B} Fern", Code::InvalidCharacters),
        ("...", Code::TooShort),
        (lines.as_str(), Code::TooManyLineBreaks),
    ] {
        let error = parse_legal_notice(refused).unwrap_err();
        assert_eq!((error.field(), error.code()), (Field::LegalNotice, code));
    }
}

#[test]
fn names_without_a_letter_number_or_emoji_are_too_short() {
    for input in [
        "\u{0301}",
        "\u{0301}\u{0302}",
        " \u{0301} ",
        "\u{064B}",
        "\u{20E3}",
        "\u{0600}",
        // Punctuation and symbols alone, with or without a selector.
        "?",
        "...",
        "-_-",
        "#",
        "*",
        "\u{00B7}",
        "\u{2605}",
        "\u{266A}",
        "\u{2229}\u{FE00}",
        // ASCII digits, `#` and `*` have the `Emoji` property for keycaps.
        // A keycap of `#` or `*` has no letter or number, so it is too
        // short on its own.
        "#\u{FE0F}\u{20E3}",
        "*\u{FE0F}\u{20E3}",
    ] {
        assert_eq!(name_refused(input), Some(Code::TooShort), "{input:?}");
        // A bio needs nothing visible beyond its characters.
        assert!(bio(input).is_ok(), "{input:?}");
    }
    // Each of these shows something.
    for input in [
        "Q",
        "7",
        "\u{00B2}",
        "\u{0661}",
        "1\u{FE0F}\u{20E3}",
        "\u{00A9}",
        "\u{1F33F}",
        "\u{1F3FD}",
        FLAG,
        "? Q",
    ] {
        assert!(name(input).is_ok(), "{input:?}");
    }
    // Joiners, variation selectors, fillers and blanks alone are refused
    // as characters.
    for input in [
        "\u{200D}",
        "\u{200C}",
        "\u{200B}",
        "\u{FE0F}",
        "\u{2060}",
        "\u{3164}",
        "\u{115F}\u{1160}",
        "\u{2800}",
        "\u{00AD}",
        "\u{1D159}",
        "\u{200D}\u{200D}",
    ] {
        assert_eq!(
            name_refused(input),
            Some(Code::InvalidCharacters),
            "{input:?}"
        );
    }
}

#[test]
fn the_null_notehead_is_a_blank() {
    // U+1D159 MUSICAL SYMBOL NULL NOTEHEAD is a symbol with an empty
    // glyph.
    for input in [
        "\u{1D159}",
        "\u{1D159}\u{1D159}",
        "Quill\u{1D159}Fern",
        "Quill \u{1D159} Fern",
        "\u{2605}\u{1D159}\u{2605}",
    ] {
        assert_eq!(
            name_refused(input),
            Some(Code::InvalidCharacters),
            "{input:?}"
        );
        assert_eq!(bio(input), Err(Code::InvalidCharacters), "{input:?}");
    }
}

/// An ideograph with a variation selector, as some Japanese names use.
const IDEOGRAPH_VARIANT: &str = "\u{845B}\u{E0100}\u{98FE}";
/// A Mongolian word with a free variation selector.
const MONGOLIAN_VARIANT: &str = "\u{1820}\u{182D}\u{180B}\u{1820}";
/// A standardized variant of a CJK compatibility ideograph: U+4FAE with
/// VARIATION SELECTOR-1 stands for U+FA30, which NFC would turn into
/// U+4FAE.
const CJK_COMPATIBILITY_VARIANT: &str = "\u{4FAE}\u{FE00}";

#[test]
fn scripts_and_emoji_that_need_invisible_characters_pass() {
    for input in [
        FAMILY,
        KISS,
        RAINBOW_FLAG,
        RED_HAIR,
        HEART,
        SMILE_TEXT,
        KEYCAP,
        FLAG,
        SUBDIVISION_FLAG,
        PERSIAN,
        DEVANAGARI_ZWJ,
        DEVANAGARI_ZWNJ,
        ARABIC,
        HEBREW,
        IDEOGRAPH_VARIANT,
        MONGOLIAN_VARIANT,
        CJK_COMPATIBILITY_VARIANT,
    ] {
        assert_eq!(name(input), Ok(input.to_owned()), "{input:?}");
        assert_eq!(bio(input), Ok(Some(input.to_owned())), "{input:?}");
        let framed = format!("Quill {input} Fern");
        assert_eq!(name(&framed), Ok(framed.clone()), "{framed:?}");
    }
    // A decomposed accented name passes, composed.
    assert_eq!(name("Ve\u{0301}lmor"), Ok("V\u{00E9}lmor".to_owned()));
    // The same invisible characters out of their context are refused:
    // a joiner between letters, a non-joiner between Latin letters, a tag
    // run without its cancel tag, a selector without a base.
    for input in [
        "Quill\u{200D}Fern",
        "Quill\u{200C}Fern",
        "\u{1F469}\u{200D}",
        "\u{200D}\u{1F469}",
        "\u{1F3F4}\u{E0067}\u{E0062}",
        "Quill\u{E0067}\u{E007F}",
        "\u{E007F}",
        "\u{0645}\u{200C}",
        "\u{E0100}",
        "\u{845B}\u{E0100}\u{E0101}",
        "\u{180B}",
        "\u{182D}\u{180B}\u{180C}",
    ] {
        assert_eq!(
            name_refused(input),
            Some(Code::InvalidCharacters),
            "{input:?}"
        );
    }
}

/// Asserts that `input` passes as a bio and, framed by letters, as a
/// display name, both unchanged.
#[track_caller]
fn assert_passes(input: &str) {
    assert_eq!(bio(input), Ok(Some(input.to_owned())), "{input:?}");
    let framed = format!("Quill {input} Fern");
    assert_eq!(name(&framed), Ok(framed.clone()), "{framed:?}");
}

/// Asserts that `input` is refused as a display name and as a bio, for
/// its characters.
#[track_caller]
fn assert_invalid(input: &str) {
    assert_eq!(
        name_refused(input),
        Some(Code::InvalidCharacters),
        "{input:?}"
    );
    assert_eq!(bio(input), Err(Code::InvalidCharacters), "{input:?}");
}

#[test]
fn variation_selectors_follow_a_base() {
    for input in [
        CJK_COMPATIBILITY_VARIANT,
        IDEOGRAPH_VARIANT,
        MONGOLIAN_VARIANT,
        HEART,
        SMILE_TEXT,
        KEYCAP,
        // A mathematical symbol: INTERSECTION with serifs.
        "\u{2229}\u{FE00}",
        // Myanmar: a letter, and a spacing vowel sign, each in its dotted
        // form.
        "\u{1000}\u{FE00}",
        "\u{1000}\u{1031}\u{FE00}",
        // A selector that most fonts ignore. Accepted on purpose: display
        // names need not look different from each other.
        "Quill\u{FE0E}",
        "Quill\u{E0100}",
        "Quill\u{180B}",
        // After an emoji modifier.
        "\u{1F44D}\u{1F3FD}\u{FE0F}",
    ] {
        assert_passes(input);
    }
    for input in [
        // At the start.
        "\u{FE00}Quill",
        "\u{FE0F}",
        // After a space or a line break.
        "Quill \u{FE00}",
        "Quill\n\u{FE00}",
        // After another selector.
        "\u{4FAE}\u{FE00}\u{FE00}",
        "\u{4FAE}\u{FE00}\u{E0100}",
        "\u{2764}\u{FE0F}\u{FE0F}",
        "\u{263A}\u{FE0E}\u{FE0F}",
        // After a joiner that a virama allows.
        "\u{0915}\u{094D}\u{200D}\u{FE00}",
        // After a nonspacing or an enclosing mark.
        "e\u{0301}\u{FE00}",
        "1\u{FE0F}\u{20E3}\u{FE0F}",
        // After a tag sequence.
        "\u{1F3F4}\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}\u{FE0F}",
    ] {
        assert_invalid(input);
    }
    // Every variation selector follows the same rule.
    let selectors: Vec<char> = ('\0'..=char::MAX)
        .filter(|&c| CodePointSetData::new::<VariationSelector>().contains(c))
        .collect();
    assert_eq!(selectors.len(), 260);
    for c in selectors {
        assert_passes(&format!("Quill{c}"));
        for input in [
            format!("{c}Quill"),
            format!("Quill {c}"),
            format!("Quill{c}{c}"),
            format!("Qu\u{0301}{c}ill"),
        ] {
            assert_invalid(&input);
        }
    }
}

#[test]
fn emoji_exceptions_hold_only_inside_real_sequences() {
    let tags = |n: usize| -> String {
        std::iter::once('\u{1F3F4}')
            .chain(std::iter::repeat_n('\u{E0061}', n))
            .chain(['\u{E007F}'])
            .collect()
    };
    for input in [
        // A tag run after a digit, which has the `Emoji` property.
        "1\u{E0061}\u{E007F}".to_owned(),
        "#\u{E0061}\u{E007F}".to_owned(),
        // A tag run after an emoji that is not the black flag.
        "\u{1F600}\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}".to_owned(),
        "\u{1F3F3}\u{E0067}\u{E0062}\u{E007F}".to_owned(),
        // Tag characters outside the tag digits and small letters.
        "\u{1F3F4}\u{E0041}\u{E007F}".to_owned(),
        "\u{1F3F4}\u{E0020}\u{E007F}".to_owned(),
        "\u{1F3F4}\u{E0067}\u{E007E}\u{E007F}".to_owned(),
        "\u{1F3F4}\u{E0001}\u{E0067}\u{E007F}".to_owned(),
        // No tag, seven tags, two cancel tags, a selector in between.
        tags(0),
        tags(7),
        tags(14),
        "\u{1F3F4}\u{E0067}\u{E007F}\u{E007F}".to_owned(),
        "\u{1F3F4}\u{FE0F}\u{E0067}\u{E0062}\u{E007F}".to_owned(),
        // Stacked modifiers before a joiner.
        "\u{1F469}\u{1F3FB}\u{1F3FC}\u{200D}\u{1F9B0}".to_owned(),
        // A modifier after a character that is not a modifier base.
        "\u{2764}\u{1F3FB}\u{200D}\u{1F525}".to_owned(),
        // A modifier after U+FE0F.
        "\u{1F469}\u{FE0F}\u{1F3FB}\u{200D}\u{1F9B0}".to_owned(),
        // Two U+FE0F in a row, alone and before a joiner.
        "\u{2764}\u{FE0F}\u{FE0F}".to_owned(),
        "\u{2764}\u{FE0F}\u{FE0F}\u{200D}\u{1F525}".to_owned(),
        // A joiner next to something that is not a pictograph.
        "\u{1F469}\u{200D}a".to_owned(),
        "a\u{200D}\u{1F469}".to_owned(),
        "1\u{200D}\u{1F469}".to_owned(),
        "\u{1F469}\u{200D}\u{200D}\u{1F469}".to_owned(),
        "\u{1F469}\u{20E3}\u{200D}\u{1F469}".to_owned(),
    ] {
        assert_invalid(&input);
    }
    for input in [
        tags(1),
        tags(6),
        SUBDIVISION_FLAG.to_owned(),
        // A modifier, a selector or both before a joiner.
        "\u{1F3CB}\u{1F3FB}\u{200D}\u{2640}\u{FE0F}".to_owned(),
        "\u{1F3CB}\u{FE0F}\u{200D}\u{2640}\u{FE0F}".to_owned(),
        "\u{1F469}\u{1F3FD}\u{FE0F}\u{200D}\u{1F9B0}".to_owned(),
        "\u{1F3F3}\u{FE0F}\u{200D}\u{26A7}\u{FE0F}".to_owned(),
        // Two pictographs that no font joins. Accepted on purpose: the
        // joiner hides nothing, and display names need not look different
        // from each other.
        "\u{1F525}\u{200D}\u{1F525}".to_owned(),
        // A modifier outside a joiner sequence is a visible swatch.
        "\u{1F44D}\u{1F3FD}".to_owned(),
        "a\u{1F3FD}".to_owned(),
    ] {
        assert_passes(&input);
        assert_eq!(name(&input), Ok(input.clone()), "{input:?}");
    }
}

#[test]
fn size_is_checked_before_the_characters() {
    // A black flag, 20,000 tag characters and a cancel tag fit in the
    // body limit. They are refused for their size before any check of
    // their characters.
    let tag_run: String = std::iter::once('\u{1F3F4}')
        .chain(std::iter::repeat_n('\u{E0061}', 20_000))
        .chain(['\u{E007F}'])
        .collect();
    assert_eq!(name_refused(&tag_run), Some(Code::TooLong));
    assert_eq!(bio(&tag_run), Err(Code::TooLong));
    // The size counts the value as sent, spaces included.
    let padded = |spaces: usize| format!("{}Q", " ".repeat(spaces));
    assert_eq!(
        name(&padded(DISPLAY_NAME_MAX_CHARS - 1)),
        Ok("Q".to_owned())
    );
    assert_eq!(
        name_refused(&padded(DISPLAY_NAME_MAX_CHARS)),
        Some(Code::TooLong)
    );
    assert_eq!(bio(&padded(BIO_MAX_CHARS - 1)), Ok(Some("Q".to_owned())));
    assert_eq!(bio(&padded(BIO_MAX_CHARS)), Err(Code::TooLong));
    // A bio's CR LF counts as one code point.
    let lines = "a\r\n".repeat(BIO_MAX_LINE_BREAKS) + "a";
    let sent = " ".repeat(BIO_MAX_CHARS - lines.chars().count() + BIO_MAX_LINE_BREAKS) + &lines;
    assert_eq!(sent.chars().count(), BIO_MAX_CHARS + BIO_MAX_LINE_BREAKS);
    assert_eq!(bio(&sent), Ok(Some(lines.replace("\r\n", "\n"))));
    assert_eq!(bio(&format!(" {sent}")), Err(Code::TooLong));
    // The count is of the value as sent with each CR LF as one, however
    // many pairs there are and wherever they stand.
    let ending = |spaces: usize| format!("{}a\r\n", " ".repeat(spaces));
    assert_eq!(bio(&ending(BIO_MAX_CHARS - 2)), Ok(Some("a".to_owned())));
    assert_eq!(bio(&ending(BIO_MAX_CHARS - 1)), Err(Code::TooLong));
    let pairs = |n: usize| format!("{}a", "\r\n".repeat(n));
    assert_eq!(bio(&pairs(BIO_MAX_CHARS - 1)), Ok(Some("a".to_owned())));
    assert_eq!(bio(&pairs(BIO_MAX_CHARS)), Err(Code::TooLong));
    // A lone CR and a lone LF count as one each: only the pair is one.
    let lone = |n: usize| format!("{}a", "\r\r\n\n".repeat(n));
    assert_eq!(bio(&lone(BIO_MAX_CHARS / 3 - 1)), Ok(Some("a".to_owned())));
    assert_eq!(bio(&lone(BIO_MAX_CHARS / 3)), Err(Code::TooLong));
}

#[test]
fn the_non_joiner_looks_past_at_most_four_marks_on_each_side() {
    let word = |left: usize, right: usize| {
        format!(
            "\u{0645}{}\u{200C}{}\u{062E}",
            "\u{064E}".repeat(left),
            "\u{064E}".repeat(right)
        )
    };
    for (left, right) in [(0, 0), (4, 0), (0, 4), (4, 4)] {
        assert_passes(&word(left, right));
    }
    for (left, right) in [(5, 0), (0, 5), (5, 5)] {
        assert_invalid(&word(left, right));
    }
}

/// A grapheme cluster of 16 code points outside the BMP, in NFC: OLD
/// ITALIC LETTER A and 15 musical combining marks, sorted by their
/// combining class.
fn sixteen_code_points() -> String {
    std::iter::once('\u{10300}')
        .chain('\u{1D17B}'..='\u{1D182}')
        .chain('\u{1D18A}'..='\u{1D18B}')
        .chain('\u{1D185}'..='\u{1D189}')
        .collect()
}

#[test]
fn one_cluster_holds_at_most_16_code_points() {
    // `x` has no precomposed form with these marks, so NFC keeps them all.
    let marks = |n| {
        format!(
            "x{}",
            "\u{0301}\u{0316}"
                .repeat(n)
                .chars()
                .take(n)
                .collect::<String>()
        )
    };
    let at_limit = marks(CLUSTER_MAX - 1);
    assert_eq!(grapheme_len(&at_limit), 1);
    assert!(name(&at_limit).is_ok());
    assert_eq!(
        name_refused(&marks(CLUSTER_MAX)),
        Some(Code::ClusterTooLong)
    );
    assert_eq!(
        Bio::parse(&marks(CLUSTER_MAX)).err().map(|e| e.code()),
        Some(Code::ClusterTooLong)
    );
    let cluster = sixteen_code_points();
    assert_eq!(cluster.chars().count(), CLUSTER_MAX);
    assert_eq!(grapheme_len(&cluster), 1);
    assert_eq!(name(&cluster), Ok(cluster.clone()));
    // 60 of them are the largest display name, 300 the largest bio.
    let largest = cluster.repeat(DISPLAY_NAME_MAX);
    assert_eq!(largest.chars().count(), DISPLAY_NAME_MAX_CHARS);
    assert_eq!(name(&largest), Ok(largest.clone()));
    let largest = cluster.repeat(BIO_MAX);
    assert_eq!(largest.chars().count(), BIO_MAX_CHARS);
    assert_eq!(bio(&largest), Ok(Some(largest.clone())));
}

// Bios.

fn bio(input: &str) -> Result<Option<String>, Code> {
    Bio::parse(input)
        .map(|bio| bio.map(Bio::into_string))
        .map_err(|err| {
            assert_eq!(err.field(), Field::Bio);
            err.code()
        })
}

#[test]
fn bio_table() {
    assert_eq!(bio(""), Ok(None));
    assert_eq!(bio(" \n\r\n "), Ok(None));
    assert_eq!(bio(" \n\t\r\n "), Err(Code::InvalidCharacters));
    assert_eq!(bio("Hello"), Ok(Some("Hello".to_owned())));
    assert_eq!(bio("\nHello\n"), Ok(Some("Hello".to_owned())));
    assert_eq!(bio("a\r\nb\rc\nd"), Ok(Some("a\nb\nc\nd".to_owned())));
    assert_eq!(bio("Lo\u{0308}wen"), Ok(Some("L\u{00F6}wen".to_owned())));

    let five = "a\n".repeat(BIO_MAX_LINE_BREAKS) + "a";
    assert_eq!(bio(&five), Ok(Some(five.clone())));
    let six = "a\n".repeat(BIO_MAX_LINE_BREAKS + 1) + "a";
    assert_eq!(bio(&six), Err(Code::TooManyLineBreaks));
    // CR LF is one line break.
    let crlf = "a\r\n".repeat(BIO_MAX_LINE_BREAKS) + "a";
    assert!(bio(&crlf).is_ok());

    for input in [
        "a\tb",
        "a\u{0000}b",
        "a\u{0085}b",
        "a\u{2028}b",
        "a\u{2029}b",
        "a\u{000B}b",
        "a\u{000C}b",
    ] {
        assert_eq!(bio(input), Err(Code::InvalidCharacters), "{input:?}");
    }
}

#[test]
fn bios_at_the_grapheme_limit() {
    for (what, unit) in [
        ("latin", "a"),
        ("family emoji", FAMILY),
        ("kiss emoji", KISS),
        ("flags", FLAG),
        ("decomposed accents", "e\u{0301}"),
        ("arabic", "\u{0645}"),
    ] {
        let at_limit = unit.repeat(BIO_MAX);
        assert!(bio(&at_limit).is_ok(), "{what}");
        assert_eq!(bio(&(at_limit + unit)), Err(Code::TooLong), "{what}");
    }
    // Line breaks count as characters.
    let with_breaks =
        "a\n".repeat(BIO_MAX_LINE_BREAKS) + &"a".repeat(BIO_MAX - BIO_MAX_LINE_BREAKS * 2);
    assert_eq!(grapheme_len(&with_breaks), BIO_MAX);
    assert!(bio(&with_breaks).is_ok());
}

// Properties of normalisation.

/// A letter or a number by its general category, or an emoji outside
/// ASCII: the rule that a display name shows something, written apart
/// from the code. The blanks among the letters are refused as characters.
fn shows_something(c: char) -> bool {
    let category = CodePointMapData::<GeneralCategory>::new().get(c);
    let letter_or_number = [GeneralCategoryGroup::Letter, GeneralCategoryGroup::Number]
        .iter()
        .any(|group| group.contains(category));
    let emoji = !c.is_ascii() && CodePointSetData::new::<Emoji>().contains(c);
    (letter_or_number || emoji)
        && !matches!(
            c,
            '\u{3164}' | '\u{FFA0}' | '\u{115F}' | '\u{1160}' | '\u{2800}' | '\u{1D159}'
        )
}

/// Text with the shapes that matter: letters, marks, emoji parts, white
/// space, controls, line breaks and bidirectional controls.
fn texty() -> impl Strategy<Value = String> {
    let c = prop_oneof![
        6 => proptest::char::ranges(vec!['a'..='z', 'A'..='Z'].into()),
        2 => Just(' '),
        2 => proptest::char::range('\u{0300}', '\u{036F}'),
        1 => proptest::char::range('\u{0600}', '\u{06FF}'),
        1 => proptest::char::range('\u{1100}', '\u{11FF}'),
        1 => proptest::char::range('\u{1F300}', '\u{1F9FF}'),
        1 => Just('\u{200D}'),
        1 => Just('\u{200C}'),
        1 => Just('\u{200B}'),
        1 => Just('\u{FE0F}'),
        1 => Just('\u{094D}'),
        1 => Just('\u{3164}'),
        1 => Just('\u{2800}'),
        1 => Just('\u{E0067}'),
        1 => Just('\u{E007F}'),
        1 => Just('\u{FE00}'),
        1 => Just('\u{FE0E}'),
        1 => Just('\u{E0100}'),
        1 => Just('\u{180B}'),
        1 => Just('\u{1F3FB}'),
        1 => Just('\u{1D159}'),
        1 => Just('?'),
        1 => Just('\u{1F3F4}'),
        1 => Just('\u{061C}'),
        1 => Just('\u{200E}'),
        1 => Just('\n'),
        1 => Just('\r'),
        1 => Just('\t'),
        1 => Just('\u{200F}'),
        1 => Just('\u{202E}'),
        1 => Just('\u{2028}'),
        1 => Just('\u{00A0}'),
        1 => any::<char>(),
    ];
    proptest::collection::vec(c, 0..80).prop_map(|chars| chars.into_iter().collect())
}

proptest! {
    #[test]
    fn display_name_normalisation_is_idempotent_and_valid(input in texty()) {
        match DisplayName::parse(&input) {
            Ok(parsed) => {
                let text = parsed.as_str();
                prop_assert!(is_nfc(text));
                prop_assert_eq!(text.trim(), text);
                let len = grapheme_len(text);
                prop_assert!((1..=DISPLAY_NAME_MAX).contains(&len));
                let forbidden = |c: char| {
                    c.is_control() || is_bidi_control(c) || matches!(c, '\u{2028}' | '\u{2029}')
                };
                prop_assert!(!text.chars().any(forbidden));
                // The Unicode data itself, apart from the code.
                prop_assert!(!text.chars().any(|c| CodePointSetData::new::<BidiControl>().contains(c)));
                prop_assert!(!text.chars().any(|c| c != ' ' && CodePointSetData::new::<WhiteSpace>().contains(c)));
                prop_assert!(text.chars().any(shows_something), "{:?}", text);
                let again = DisplayName::parse(text)
                    .map_err(|e| TestCaseError::fail(format!("{e:?}")))?;
                prop_assert_eq!(again.as_str(), text);
            }
            Err(err) => {
                prop_assert_eq!(err.field(), Field::DisplayName);
                prop_assert_eq!(err.field().pointer(), "/display_name");
            }
        }
    }

    #[test]
    fn bio_normalisation_is_idempotent_and_valid(input in texty()) {
        match Bio::parse(&input) {
            Ok(Some(parsed)) => {
                let text = parsed.as_str();
                prop_assert!(is_nfc(text));
                prop_assert_eq!(text.trim(), text);
                prop_assert!(!text.contains('\r'));
                prop_assert!(grapheme_len(text) <= BIO_MAX);
                prop_assert!(text.matches('\n').nth(BIO_MAX_LINE_BREAKS).is_none());
                let again = Bio::parse(text).map_err(|e| TestCaseError::fail(format!("{e:?}")))?;
                prop_assert_eq!(again.as_ref().map(Bio::as_str), Some(text));
            }
            Ok(None) => prop_assert!(input.trim().is_empty()),
            Err(err) => {
                prop_assert_eq!(err.field(), Field::Bio);
                prop_assert_eq!(err.field().pointer(), "/bio");
            }
        }
    }

    #[test]
    fn valid_names_round_trip(words in proptest::collection::vec("[A-Za-z\u{00C0}-\u{00D6}\u{00D8}-\u{00F6}\u{00F8}-\u{00FF}\u{0621}-\u{064A}]{1,8}", 1..6)) {
        let input = words.join(" ");
        prop_assume!(grapheme_len(&input) <= DISPLAY_NAME_MAX);
        let parsed = DisplayName::parse(&input).map_err(|e| TestCaseError::fail(format!("{e:?}")))?;
        let expected: String = unicode_normalization::UnicodeNormalization::nfc(input.as_str()).collect();
        prop_assert_eq!(parsed.as_str(), expected.as_str());
    }

    #[test]
    fn emoji_names_count_each_sequence_once(n in 1usize..=60, pick in proptest::collection::vec(0usize..4, 60)) {
        let units = [FAMILY, KISS, SUBDIVISION_FLAG, FLAG];
        let input: String = pick.iter().take(n).map(|&i| units[i]).collect();
        let parsed = DisplayName::parse(&input).map_err(|e| TestCaseError::fail(format!("{e:?}")))?;
        prop_assert_eq!(grapheme_len(parsed.as_str()), n);
    }
}
