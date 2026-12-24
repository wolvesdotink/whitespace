//! The words on the picture of a story: section 7.5 of
//! `docs/protocol/stories.md`.

use crate::{
    Error,
    limits::{MAX_EXTENSION_LEN, MAX_STORY_WORDS_CLUSTERS},
    post::{
        PublishCode,
        text::{check_format, check_publishable},
    },
};

/// Where a viewer lays the words over the picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WordsPlace {
    /// Code 1.
    Top,
    /// Code 2.
    Middle,
    /// Code 3.
    Bottom,
}

impl WordsPlace {
    /// The code in the payload.
    pub const fn code(self) -> u8 {
        match self {
            Self::Top => 1,
            Self::Middle => 2,
            Self::Bottom => 3,
        }
    }

    /// The place of a code.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] for any other code.
    pub const fn from_code(code: u8) -> Result<Self, Error> {
        match code {
            1 => Ok(Self::Top),
            2 => Ok(Self::Middle),
            3 => Ok(Self::Bottom),
            _ => Err(Error::Malformed),
        }
    }
}

/// The words on the picture of a story, and where they stand.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct StoryWords {
    place: WordsPlace,
    text: Box<str>,
}

impl StoryWords {
    /// Builds the words of a story.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] for an empty text or one that breaks the format
    /// rule of posts section 9.1, [`Error::OverLimit`] for one of more than
    /// 1023 bytes.
    pub fn new(place: WordsPlace, text: &str) -> Result<Self, Error> {
        check_format(text)?;
        if text.is_empty() {
            return Err(Error::Malformed);
        }
        // The place takes one byte of the value.
        if text.len() >= MAX_EXTENSION_LEN {
            return Err(Error::OverLimit);
        }
        Ok(Self {
            place,
            text: text.into(),
        })
    }

    /// Where they stand.
    pub fn place(&self) -> WordsPlace {
        self.place
    }

    /// The words, plain text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The publish rule of section 10, step 3, on the words, of at most
    /// [`MAX_STORY_WORDS_CLUSTERS`] grapheme clusters.
    ///
    /// # Errors
    ///
    /// The first rule that fails.
    pub fn check_publishable(&self) -> Result<(), PublishCode> {
        if check_publishable(&self.text)? > MAX_STORY_WORDS_CLUSTERS {
            return Err(PublishCode::TooLong);
        }
        Ok(())
    }

    pub(super) fn read(value: &[u8]) -> Result<Self, Error> {
        let (place, text) = value.split_first().ok_or(Error::Malformed)?;
        let text = core::str::from_utf8(text).map_err(|_| Error::Malformed)?;
        Self::new(WordsPlace::from_code(*place)?, text)
    }

    pub(super) fn to_value(&self) -> Vec<u8> {
        let mut value = vec![self.place.code()];
        value.extend(self.text.as_bytes());
        value
    }
}
