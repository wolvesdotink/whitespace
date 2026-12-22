//! The review of comments: the interface a reviewer service implements,
//! so that the comments module can ask it about a comment without knowing
//! what runs behind it, and the binaries can hand it one.

use std::any::Any;
use std::fmt;
use std::future::Future;
use std::pin::Pin;

/// Why a reviewer sent a comment back or held it: a code about the manner
/// of the comment, never its opinion. The set is closed, so the client can
/// show each reason in the writer's language, and no text a model wrote
/// ever reaches the writer (section 11.1 of `docs/protocol/comments.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReviewReason {
    /// Attacks a person instead of answering what they said or showed.
    PersonalAttack,
    /// Mocks or belittles.
    Mockery,
    /// Demeaning words about a person or a group.
    DemeaningLanguage,
    /// Threatens harm.
    Threat,
    /// A sexual remark about a person.
    SexualRemark,
}

impl ReviewReason {
    /// Every reason, in the order of the specification.
    pub const ALL: [Self; 5] = [
        Self::PersonalAttack,
        Self::Mockery,
        Self::DemeaningLanguage,
        Self::Threat,
        Self::SexualRemark,
    ];

    /// The stable code the hub stores and the client reads.
    pub const fn code(self) -> &'static str {
        match self {
            Self::PersonalAttack => "personal_attack",
            Self::Mockery => "mockery",
            Self::DemeaningLanguage => "demeaning_language",
            Self::Threat => "threat",
            Self::SexualRemark => "sexual_remark",
        }
    }

    /// The reason with code `code`, or `None`.
    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|reason| reason.code() == code)
    }
}

impl fmt::Display for ReviewReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// A reviewer's answer about one comment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The comment may be published.
    Pass,
    /// The writer may rephrase it: the hub sends it back with the reason,
    /// and the writer can send a new comment in its place.
    Rephrase(ReviewReason),
    /// The hub keeps it from publication with the reason. Only its writer
    /// sees it.
    Hold(ReviewReason),
}

/// What a reviewer gets about a comment: its text and its language, and
/// nothing that names its writer, the post or its author.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ReviewInput {
    /// The text, as the writer signed it.
    pub text: String,
    /// The writer's language tag, if the comment carries one.
    pub language: Option<String>,
}

impl ReviewInput {
    /// The input for a comment with `text` in `language`.
    pub fn new(text: String, language: Option<String>) -> Self {
        Self { text, language }
    }
}

/// A review that gave no verdict: the reviewer could not be reached,
/// answered out of time, or answered with something outside the closed
/// set. The detail is for the log only. The comment stays waiting and the
/// hub asks again later.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("review failed: {0}")]
pub struct ReviewError(pub String);

/// The future a reviewer returns.
pub type ReviewFuture<'a> = Pin<Box<dyn Future<Output = Result<Verdict, ReviewError>> + Send + 'a>>;

/// The most reviews one worker asks for at once.
pub const MAX_REVIEWS_AT_ONCE: u8 = 10;

/// Judges the manner of a comment.
///
/// The comments module calls it outside any request and outside any
/// transaction, and may call it more than once for the same comment: after
/// a failure, after a worker stopped in the middle of a review, or when two
/// workers pick the same comment. The module keeps the first verdict it
/// records and drops the others, so a reviewer need not remember what it
/// answered. A binary that has no reviewer leaves it out of the state, and
/// comments wait.
pub trait CommentReviewer: Any + Send + Sync + 'static {
    /// The verdict about the comment `input` describes.
    fn review<'a>(&'a self, input: &'a ReviewInput) -> ReviewFuture<'a>;

    /// How many reviews it takes at once. A worker asks for no more, and
    /// reads 0 as 1 and anything above [`MAX_REVIEWS_AT_ONCE`] as that.
    fn at_once(&self) -> u8 {
        MAX_REVIEWS_AT_ONCE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_code_reads_back_as_its_reason() {
        for reason in ReviewReason::ALL {
            assert_eq!(ReviewReason::from_code(reason.code()), Some(reason));
            assert_eq!(reason.to_string(), reason.code());
        }
        assert_eq!(ReviewReason::from_code("rude"), None);
        assert_eq!(ReviewReason::from_code("Threat"), None);
        assert_eq!(ReviewReason::from_code("spam"), None);
    }
}
