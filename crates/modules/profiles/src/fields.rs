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
//! Trimmed of white space at both ends, then normalised to NFC. Then 1 to
//! 60 grapheme clusters, with no control character, no line or paragraph
//! separator and no bidirectional override or isolate. Bidirectional marks
//! (U+200E, U+200F, U+061C) are allowed, because right-to-left text needs
//! them, and so is the zero width joiner, because emoji sequences need it.
//!
//! # Bio
//!
//! Optional. CR LF and lone CR become LF, then the text is trimmed and
//! normalised to NFC. A bio that is empty after that is no bio. Then at
//! most 300 grapheme clusters and at most 5 line breaks, with the same
//! character rules as a display name except that LF is allowed.
//!
//! # Grapheme clusters
//!
//! Lengths count extended grapheme clusters (Unicode Standard Annex 29), so
//! an emoji sequence, a letter with its combining marks and a flag each
//! count as one, as a reader would count them. One cluster may hold at most
//! 16 code points. The longest emoji sequences have 10, and text in any
//! script stays far below. Without the limit, a single "character" could
//! stack thousands of combining marks over the lines around it.

use unicode_normalization::UnicodeNormalization;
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

/// A valid display name: trimmed and in NFC.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DisplayName(String);

impl DisplayName {
    /// Parses and normalises a display name. See the module docs for the
    /// rules.
    pub fn parse(input: &str) -> Result<Self, FieldError> {
        let name: String = input.trim().nfc().collect();
        check_text(Field::DisplayName, &name, 1, DISPLAY_NAME_MAX, None)?;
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
        let bio: String = unified.trim().nfc().collect();
        if bio.is_empty() {
            return Ok(None);
        }
        check_text(Field::Bio, &bio, 0, BIO_MAX, Some(BIO_MAX_LINE_BREAKS))?;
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

/// Whether `c` is a bidirectional embedding, override or isolate control:
/// U+202A to U+202E and U+2066 to U+2069. They change the order in which
/// the text around them is shown, so a name could show as something else
/// than it is.
pub fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// Whether `c` may appear in a display name, or in a bio if `line_breaks`.
fn allowed(c: char, line_breaks: bool) -> bool {
    if c == '\n' {
        return line_breaks;
    }
    !(c.is_control() || c == '\u{2028}' || c == '\u{2029}' || is_bidi_control(c))
}

/// Checks normalised text: its characters, its length in grapheme clusters
/// from `min` to `max`, the length of each cluster, and, when
/// `max_line_breaks` is set, that it has at most that many LF and no other
/// line break. Without it, no LF at all.
fn check_text(
    field: Field,
    text: &str,
    min: usize,
    max: usize,
    max_line_breaks: Option<usize>,
) -> Result<(), FieldError> {
    use Code::{ClusterTooLong, InvalidCharacters, TooLong, TooManyLineBreaks, TooShort};
    let refuse = |code, detail| Err(FieldError::new(field, code, detail));
    if !text.chars().all(|c| allowed(c, max_line_breaks.is_some())) {
        return refuse(
            InvalidCharacters,
            match field {
                Field::Bio => {
                    "A bio has no control characters other than line breaks, and no \
                     bidirectional overrides or isolates."
                }
                _ => {
                    "A display name has no control characters, no line breaks, and no \
                     bidirectional overrides or isolates."
                }
            },
        );
    }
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
    if len < min {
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
    fn bidi_controls_are_exactly_the_nine_overrides_and_isolates() {
        let all: Vec<char> = ('\0'..=char::MAX).filter(|&c| is_bidi_control(c)).collect();
        assert_eq!(
            all,
            [
                '\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}', '\u{202E}', '\u{2066}', '\u{2067}',
                '\u{2068}', '\u{2069}'
            ]
        );
    }
}
