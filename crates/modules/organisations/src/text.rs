//! The texts a client sends, by the rules of [`ws_core::text`], with the
//! codes of this module.

use ws_core::text::{
    DescriptionError, LINKS_RULE, NameError, parse_description, parse_links, parse_name,
};
use ws_core::{LegalNotice, SearchTextError};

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

/// The normalised legal notice, or why it is refused. Each text follows the
/// rules of a description and has a letter or a digit.
pub(crate) fn legal_notice(input: &LegalNotice) -> Result<LegalNotice, Failure> {
    let text = |input: &str, code, detail| {
        parse_description(input)
            .ok()
            .filter(|text| text.contains(char::is_alphanumeric))
            .filter(|text| code != Code::InvalidLegalEntity || !text.contains('\n'))
            .ok_or(Failure::refuse(code, detail))
    };
    Ok(LegalNotice {
        entity: text(
            &input.entity,
            Code::InvalidLegalEntity,
            "The name of the legal entity is one line of 1 to 300 characters.",
        )?,
        address: text(
            &input.address,
            Code::InvalidLegalAddress,
            "The address is 1 to 300 characters on at most 6 lines.",
        )?,
        contact: text(
            &input.contact,
            Code::InvalidLegalContact,
            "The contact is 1 to 300 characters on at most 6 lines.",
        )?,
    })
}

/// What a search answers for a text it refuses.
pub(crate) fn refused_search(error: SearchTextError) -> Failure {
    let code = if error.too_short {
        Code::QueryTooShort
    } else {
        Code::Malformed
    };
    Failure::refuse(code, error.detail)
}
