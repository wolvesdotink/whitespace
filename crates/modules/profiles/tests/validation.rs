//! The rules for handles, display names and bios: tables of the worst
//! cases, and properties checked against a reference written apart from
//! the code.

use proptest::prelude::*;
use unicode_normalization::is_nfc;
use ws_profiles::Code;
use ws_profiles::fields::{
    BIO_MAX, BIO_MAX_LINE_BREAKS, Bio, CLUSTER_MAX, DISPLAY_NAME_MAX, DisplayName, Field,
    FieldError, HANDLE_MAX, HANDLE_MIN, Handle, grapheme_len, is_bidi_control,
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
    // Bidirectional marks are allowed.
    let marked = format!("{ARABIC}\u{200F} 7");
    assert_eq!(name(&marked), Ok(marked.clone()));
    assert_eq!(name("\u{200E}abc"), Ok("\u{200E}abc".to_owned()));
    assert_eq!(name("\u{061C}abc"), Ok("\u{061C}abc".to_owned()));
    // Overrides, embeddings and isolates are not.
    for control in [
        '\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}', '\u{202E}', '\u{2066}', '\u{2067}',
        '\u{2068}', '\u{2069}',
    ] {
        assert!(is_bidi_control(control));
        let input = format!("abc{control}def");
        assert_eq!(
            name_refused(&input),
            Some(Code::InvalidCharacters),
            "{control:?}"
        );
        assert_eq!(
            Bio::parse(&input).err().map(|e| e.code()),
            Some(Code::InvalidCharacters),
            "{control:?}"
        );
    }
}

#[test]
fn display_name_table() {
    let ok = [
        ("Quill Fern", "Quill Fern"),
        ("  Quill Fern  ", "Quill Fern"),
        ("\u{3000}Quill\u{3000}", "Quill"),
        ("Q", "Q"),
        ("\u{1F33F}", "\u{1F33F}"),
        ("a\u{200D}b", "a\u{200D}b"),
        ("Quill\u{00A0}Fern", "Quill\u{00A0}Fern"),
    ];
    for (input, stored) in ok {
        assert_eq!(name(input), Ok(stored.to_owned()), "{input:?}");
    }
    let bad = [
        ("", Code::TooShort),
        ("   ", Code::TooShort),
        ("\u{3000}\t ", Code::TooShort),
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
    ];
    for (input, expected) in bad {
        assert_eq!(name_refused(input), Some(expected), "{input:?}");
    }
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
    // A tag sequence of 16 code points is one cluster and fits.
    let tags: String = std::iter::once('\u{1F3F4}')
        .chain(('\u{E0061}'..='\u{E007A}').take(15))
        .collect();
    assert_eq!(grapheme_len(&tags), 1);
    assert!(name(&tags).is_ok());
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
    assert_eq!(bio(" \n\t\r\n "), Ok(None));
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
        1 => Just('\u{FE0F}'),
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
    fn valid_names_round_trip(words in proptest::collection::vec("[A-Za-z\u{00C0}-\u{00FF}\u{0600}-\u{0620}]{1,8}", 1..6)) {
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
