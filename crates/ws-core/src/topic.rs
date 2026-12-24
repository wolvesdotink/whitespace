//! The fixed list of topics.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// What a post is about, as its author says, or what somebody works on, as
/// they say in the directory. No signature covers it.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Topic {
    /// Art and design.
    Art,
    /// Photography.
    Photography,
    /// Music.
    Music,
    /// Film and series.
    Film,
    /// Books and writing.
    Books,
    /// Games.
    Games,
    /// Science and technology.
    Science,
    /// Nature and animals.
    Nature,
    /// Food.
    Food,
    /// Sport.
    Sport,
    /// Travel.
    Travel,
    /// Politics and society.
    Society,
}

impl Topic {
    /// Every topic.
    pub const ALL: [Self; 12] = [
        Self::Art,
        Self::Photography,
        Self::Music,
        Self::Film,
        Self::Books,
        Self::Games,
        Self::Science,
        Self::Nature,
        Self::Food,
        Self::Sport,
        Self::Travel,
        Self::Society,
    ];

    /// The word for the topic in paths, answers and the database.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Art => "art",
            Self::Photography => "photography",
            Self::Music => "music",
            Self::Film => "film",
            Self::Books => "books",
            Self::Games => "games",
            Self::Science => "science",
            Self::Nature => "nature",
            Self::Food => "food",
            Self::Sport => "sport",
            Self::Travel => "travel",
            Self::Society => "society",
        }
    }

    /// The topic that `word` stands for, if there is one.
    pub fn from_word(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|topic| topic.as_str() == word)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_topic_has_one_word() {
        for topic in Topic::ALL {
            let word = topic.as_str();
            assert_eq!(serde_json::to_value(topic).ok(), Some(word.into()));
            assert_eq!(Topic::from_word(word), Some(topic));
        }
    }
}
