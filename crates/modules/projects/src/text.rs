//! How ids appear in JSON and in the database, and the validation of
//! names and descriptions.
//!
//! The character rules and normalisation live in [`ws_core::text`];
//! this module maps its errors to the project codes.

use crate::error::{Code, Failure};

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

/// The id of a project, an account or an invitation as stored in a `bytea`
/// column.
pub(crate) fn id_from_db(bytes: &[u8]) -> Result<[u8; 16], Failure> {
    <[u8; 16]>::try_from(bytes)
        .map_err(|_| Failure::Internal("an id of the wrong length in the database"))
}

/// A valid project name: trimmed of spaces, NFC, 1 to 60 grapheme
/// clusters, at least one letter, number or emoji. The same rules as the
/// profiles module's display name.
pub(crate) struct ValidName(pub(crate) String);

impl ValidName {
    /// Parses and normalises a name.
    pub(crate) fn parse(input: &str) -> Result<Self, Failure> {
        ws_core::text::parse_name(input)
            .map(Self)
            .map_err(|e| Failure::refuse(name_code(e), e.detail()))
    }
}

fn name_code(e: ws_core::text::NameError) -> Code {
    match e {
        ws_core::text::NameError::TooShort => Code::NameTooShort,
        ws_core::text::NameError::TooLong => Code::NameTooLong,
        ws_core::text::NameError::BadCharacters => Code::NameBadCharacters,
    }
}

/// A valid description: trimmed, NFC, 0 to 300 grapheme clusters, at
/// most 5 line breaks. The same rules as the profiles module's bio.
pub(crate) struct ValidDescription(pub(crate) String);

impl ValidDescription {
    /// Parses and normalises a description. An empty description is valid.
    pub(crate) fn parse(input: &str) -> Result<Self, Failure> {
        ws_core::text::parse_description(input)
            .map(Self)
            .map_err(|e| Failure::refuse(description_code(e), e.detail()))
    }
}

fn description_code(e: ws_core::text::DescriptionError) -> Code {
    match e {
        ws_core::text::DescriptionError::TooLong => Code::DescriptionTooLong,
        ws_core::text::DescriptionError::BadCharacters => Code::DescriptionBadCharacters,
        ws_core::text::DescriptionError::TooManyLineBreaks => Code::TooManyLineBreaks,
    }
}
