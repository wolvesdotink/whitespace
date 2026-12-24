//! The name and the description a client sends, by the rules of
//! [`ws_core::text`], with the codes of this module.

use ws_core::text::{
    DescriptionError, LINKS_RULE, NameError, parse_description, parse_links, parse_name,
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
    parse_description(input).map_err(|e| {
        let code = match e {
            DescriptionError::TooLong => Code::DescriptionTooLong,
            DescriptionError::BadCharacters => Code::DescriptionBadCharacters,
            DescriptionError::TooManyLineBreaks => Code::TooManyLineBreaks,
        };
        Failure::refuse(code, e.detail())
    })
}

/// The normalised links, or why they are refused.
pub(crate) fn links(input: &[String]) -> Result<Vec<String>, Failure> {
    parse_links(input).ok_or(Failure::refuse(Code::InvalidLinks, LINKS_RULE))
}
