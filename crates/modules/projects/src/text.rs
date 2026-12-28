//! The name and the description a client sends, by the rules of
//! [`ws_core::text`], with the codes of this module.

use ws_core::text::{
    DescriptionError, LINKS_RULE, NameError, parse_description, parse_links, parse_name, parse_text,
};

use crate::error::{Code, Failure};

/// The normalised name, or why it is refused.
pub(crate) fn name(input: &str) -> Result<String, Failure> {
    parse_name(input).map_err(|e| {
        let code = match e {
            NameError::TooShort => Code::NameTooShort,
            NameError::TooLong => Code::NameTooLong,
            NameError::BadCharacters => Code::NameBadCharacters,
            NameError::CheckMark => Code::NameCheckMark,
        };
        Failure::refuse(code, e.detail())
    })
}

/// The normalised description, which may be empty, or why it is refused.
pub(crate) fn description(input: &str) -> Result<String, Failure> {
    parse_description(input).map_err(|e| refused(e, e.detail()))
}

/// What a fund is for, by the rules of a description, or why it is refused.
/// It is never empty.
pub(crate) fn purpose(input: &str) -> Result<String, Failure> {
    said(description(input)?)
}

/// The most grapheme clusters of what the fund was spent on.
const LINE_MAX: usize = 200;

/// One normalised line that says something, or why it is refused.
pub(crate) fn line(input: &str) -> Result<String, Failure> {
    let line = parse_text(input, LINE_MAX, 0).map_err(|e| {
        let detail = match e {
            DescriptionError::TooLong => "An entry has at most 200 characters.",
            DescriptionError::BadCharacters => "The entry holds a character that is not allowed.",
            DescriptionError::TooManyLineBreaks => "An entry has no line breaks.",
        };
        refused(e, detail)
    })?;
    said(line)
}

fn said(words: String) -> Result<String, Failure> {
    if words.is_empty() {
        let detail = "The words say nothing.";
        return Err(Failure::refuse(Code::Malformed, detail));
    }
    Ok(words)
}

fn refused(e: DescriptionError, detail: &'static str) -> Failure {
    let code = match e {
        DescriptionError::TooLong => Code::DescriptionTooLong,
        DescriptionError::BadCharacters => Code::DescriptionBadCharacters,
        DescriptionError::TooManyLineBreaks => Code::TooManyLineBreaks,
    };
    Failure::refuse(code, detail)
}

/// The normalised links, or why they are refused.
pub(crate) fn links(input: &[String]) -> Result<Vec<String>, Failure> {
    parse_links(input).ok_or(Failure::refuse(Code::InvalidLinks, LINKS_RULE))
}
