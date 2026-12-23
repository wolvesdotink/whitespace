//! The checks the hub runs before it publishes a post, beyond
//! verification. Section 12 of the specification.

use core::fmt;

use crate::{
    Manifest, ObjectRole,
    limits::{MAX_ALT_TEXT_CLUSTERS, MAX_AUDIO_TITLE_CLUSTERS, MAX_POST_TEXT_CLUSTERS},
    post::{Block, Post, text::check_publishable},
};

/// Why the hub refuses to publish a post that verified.
///
/// Each variant is one `code` of a problem details answer (RFC 9457), see
/// section 18 of the specification. [`PublishCode::code`] returns it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PublishCode {
    /// A block the hub does not publish: a type, a value or a critical
    /// extension it does not know, or one that names an original of a media
    /// type it does not know.
    UnsupportedBlock,
    /// The manifest lists an original that no block shows.
    UnusedMedia,
    /// A text, title or alt text holds a character the publish rule refuses.
    InvalidCharacters,
    /// A text, title or alt text is not in NFC.
    NotNormalized,
    /// A text, title or alt text starts or ends with a space or a line
    /// break, or has more line breaks in a row than allowed, which is none
    /// in a title.
    InvalidFormat,
    /// A grapheme cluster has more code points than allowed.
    ClusterTooLong,
    /// The text blocks together, a title or an alt text have more grapheme
    /// clusters than allowed.
    TooLong,
    /// A collaboration deliverable without the paid-partnership label.
    MissingPartnershipLabel,
    /// A picture that is not of the shape its block states, which the hub
    /// finds out from the file, see
    /// [`AspectRatio::matches`](crate::post::AspectRatio::matches) and
    /// [`VideoBlock::fits_poster`](crate::post::VideoBlock::fits_poster).
    /// This crate never returns it.
    AspectMismatch,
    /// The terms of a collaboration hold a number outside what the sides may
    /// agree on, or an extension, see
    /// [`Terms::check_agreeable`](crate::terms::Terms::check_agreeable).
    OutOfRange,
}

impl PublishCode {
    /// The `code` of the problem details answer.
    pub const fn code(self) -> &'static str {
        match self {
            Self::UnsupportedBlock => "unsupported_block",
            Self::UnusedMedia => "unused_media",
            Self::InvalidCharacters => "invalid_characters",
            Self::NotNormalized => "not_normalized",
            Self::InvalidFormat => "invalid_format",
            Self::ClusterTooLong => "cluster_too_long",
            Self::TooLong => "too_long",
            Self::MissingPartnershipLabel => "missing_partnership_label",
            Self::AspectMismatch => "aspect_mismatch",
            Self::OutOfRange => "out_of_range",
        }
    }
}

/// A refusal of [`Post::check_publishable`]: the code, and the index of
/// the block at fault, if one is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PublishError {
    code: PublishCode,
    block: Option<usize>,
}

impl PublishError {
    /// A refusal with `code`, at `block` if one block is at fault.
    pub const fn new(code: PublishCode, block: Option<usize>) -> Self {
        Self { code, block }
    }

    /// The code.
    pub fn code(&self) -> PublishCode {
        self.code
    }

    /// The index of the block at fault, counted from 0, or `None` when the
    /// post as a whole is.
    pub fn block(&self) -> Option<usize> {
        self.block
    }
}

impl fmt::Display for PublishError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.block {
            Some(i) => write!(f, "{} in block {i}", self.code.code()),
            None => f.write_str(self.code.code()),
        }
    }
}

impl std::error::Error for PublishError {}

impl Post {
    /// Checks the rules the hub applies before it publishes a post, beyond
    /// verification, in this order:
    ///
    /// 1. For each block in order: [`PublishCode::UnsupportedBlock`] for a
    ///    block this version cannot show, or one that names an original of
    ///    an unknown media type; then the publish rule of its text, title
    ///    and alt text, [`PublishCode::TooLong`] for a title of more than
    ///    [`MAX_AUDIO_TITLE_CLUSTERS`] grapheme clusters or an alt text of
    ///    more than [`MAX_ALT_TEXT_CLUSTERS`], and
    ///    [`PublishCode::InvalidFormat`] for a line break in a title.
    /// 2. [`PublishCode::TooLong`] if the text blocks together have more
    ///    than [`MAX_POST_TEXT_CLUSTERS`] grapheme clusters.
    /// 3. [`PublishCode::UnusedMedia`] if `manifest` lists an original that
    ///    no block names.
    ///
    /// The hub calls it after [`SignedPost::verify`](crate::post::SignedPost::verify)
    /// passed, with the same manifest. A viewer never calls it: these
    /// rules depend on the Unicode version and on what the hub knows, and
    /// a viewer shows every post that verifies.
    ///
    /// # Errors
    ///
    /// The first rule that fails, with the block at fault.
    pub fn check_publishable(&self, manifest: Option<&Manifest>) -> Result<(), PublishError> {
        let at = |i: usize| move |code: PublishCode| PublishError::new(code, Some(i));
        let mut text_clusters = 0usize;
        for (i, block) in self.blocks().iter().enumerate() {
            let shown = block.originals().all(|(id, shown_as)| {
                manifest
                    .and_then(|m| m.object(&id))
                    .is_some_and(|entry| shown_as.takes(entry.media_type()))
            });
            if !shown {
                return Err(PublishError::new(PublishCode::UnsupportedBlock, Some(i)));
            }
            let alt_text = match block {
                Block::Unsupported(_) => {
                    return Err(PublishError::new(PublishCode::UnsupportedBlock, Some(i)));
                }
                Block::Text(text) => {
                    text_clusters = text_clusters
                        .saturating_add(check_publishable(text.text()).map_err(at(i))?);
                    None
                }
                Block::Image(image) => image.alt_text(),
                Block::Video(video) => video.alt_text(),
                Block::Audio(audio) => {
                    check_up_to(audio.title(), MAX_AUDIO_TITLE_CLUSTERS).map_err(at(i))?;
                    if audio.title().contains('\n') {
                        return Err(PublishError::new(PublishCode::InvalidFormat, Some(i)));
                    }
                    audio.alt_text()
                }
            };
            check_up_to(alt_text.unwrap_or_default(), MAX_ALT_TEXT_CLUSTERS).map_err(at(i))?;
        }
        if text_clusters > MAX_POST_TEXT_CLUSTERS {
            return Err(PublishError::new(PublishCode::TooLong, None));
        }
        let unused = manifest.is_some_and(|m| {
            m.objects()
                .iter()
                .filter(|entry| entry.role() == ObjectRole::Original)
                .any(|entry| !self.originals().any(|(id, _)| id == entry.id()))
        });
        if unused {
            return Err(PublishError::new(PublishCode::UnusedMedia, None));
        }
        Ok(())
    }

    /// Checks the rule for a collaboration deliverable: it carries the
    /// paid-partnership label.
    ///
    /// # Errors
    ///
    /// [`PublishCode::MissingPartnershipLabel`] without the label.
    pub fn check_deliverable(&self) -> Result<(), PublishError> {
        if self.paid_partnership() {
            Ok(())
        } else {
            Err(PublishError::new(
                PublishCode::MissingPartnershipLabel,
                None,
            ))
        }
    }
}

/// The publish rule for a text of at most `max` grapheme clusters.
fn check_up_to(text: &str, max: usize) -> Result<(), PublishCode> {
    if check_publishable(text)? > max {
        return Err(PublishCode::TooLong);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_distinct() {
        use PublishCode::*;
        let all = [
            UnsupportedBlock,
            UnusedMedia,
            InvalidCharacters,
            NotNormalized,
            InvalidFormat,
            ClusterTooLong,
            TooLong,
            MissingPartnershipLabel,
            AspectMismatch,
            OutOfRange,
        ];
        let mut codes: Vec<_> = all.iter().map(|c| c.code()).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), all.len());
        assert_eq!(
            PublishError::new(TooLong, Some(2)).to_string(),
            "too_long in block 2"
        );
    }
}
