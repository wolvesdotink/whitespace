//! The numbers behind the yearly transparency report, and what of them
//! everybody may see. `store/transparency.rs` counts them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::NotCounted;

/// The smallest count above zero that everybody may see: a smaller one could
/// point at a person.
pub const SMALLEST_SHOWN: i64 = 5;

/// How often something happened in a year, in all and by kind.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Tally {
    /// The sum of the kinds, or null when it is left out as small.
    pub total: Option<i64>,
    /// Each kind that happened. None beside a null total or one above zero
    /// means that all are left out.
    pub kinds: BTreeMap<String, i64>,
    /// Of decisions, the middle time from the first report, the complaint or
    /// the appeal until them. The published one is rounded up to whole hours.
    pub median_seconds: Option<i64>,
}

impl Tally {
    /// The tally without a small total, and without its kinds if one is
    /// small: the others, the total or another tally could give it away.
    fn published(mut self) -> Self {
        let small = |count: &i64| (1..SMALLEST_SHOWN).contains(count);
        if self.total.as_ref().is_some_and(small) {
            return Self::default();
        }
        if self.kinds.values().any(small) {
            self.kinds.clear();
        }
        self.median_seconds = self.median_seconds.map(|seconds| {
            let hours = seconds.saturating_add(3599).saturating_div(3600);
            hours.saturating_mul(3600)
        });
        self
    }
}

/// What moderators and the comment reviewer did in one UTC year. Section 9 of
/// docs/protocol/moderation.md lists the kinds and what counts when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct TransparencyNumbers {
    /// Reports received, by ground and category.
    pub reports: Tally,
    /// Decisions of cases that reports opened, also those reversed later.
    pub decisions: Tally,
    /// Decisions of cases with a picture that a list of known pictures of child
    /// abuse knew, also those reversed later: whether a person `confirmed` or
    /// `refuted` the match. The total is null in a year published before the hub
    /// counted them.
    #[serde(default)]
    pub known_images: Tally,
    /// Suspensions and closures of accounts by removals and warnings for messages,
    /// and the reporters warned or whose reports were set aside, also those reversed, lifted or
    /// ended early later.
    pub measures: Tally,
    /// Complaints received against decisions of moderators.
    pub complaints: Tally,
    /// Complaints decided: the decision contested `stands` or is
    /// `reversed`, or stands with `unfounded_lifted`.
    pub complaint_decisions: Tally,
    /// Appeals received about comments that the review did not publish.
    pub appeals: Tally,
    /// Appeals decided by a moderator: the comment stays unpublished,
    /// `stands`, or is published, `reversed`.
    pub appeal_decisions: Tally,
    /// The verdicts of the reviewer on comments, which no person made.
    pub reviewer: Tally,
    /// The first day of the year that `reviewer` counts, `YYYY-MM-DD`. The
    /// other numbers count from 1 January.
    pub reviewer_counted_from: String,
    /// Some of what such a report also asks for and the hub does not count,
    /// which says nothing of whether it happened. The categories of illegal
    /// content removed and the action taken on each notice are missing too.
    pub not_counted: Vec<NotCounted>,
}

impl TransparencyNumbers {
    /// The numbers as everybody may read them.
    pub(crate) fn published(self) -> Self {
        Self {
            reports: self.reports.published(),
            decisions: self.decisions.published(),
            known_images: self.known_images.published(),
            measures: self.measures.published(),
            complaints: self.complaints.published(),
            complaint_decisions: self.complaint_decisions.published(),
            appeals: self.appeals.published(),
            appeal_decisions: self.appeal_decisions.published(),
            reviewer: self.reviewer.published(),
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_published_count_gives_a_small_one_away() {
        // The counts, and those shown beside the total.
        for (counts, shown) in [
            (&[][..], &[][..]),
            (&[5, 15], &[5, 15]),
            // The small one is the total less the others.
            (&[1, 9, 20], &[]),
            // Five that sum to 5 are one each.
            (&[1, 1, 1, 1, 1, 20], &[]),
            // Two that sum to 8, neither above 5, are 4 each.
            (&[5, 4, 4], &[]),
            // Two complaints decided of the 10 of each party that came in.
            (&[9, 1, 6, 4], &[]),
        ] {
            let total = counts.iter().sum();
            assert_eq!(
                tally(total, counts, 3601).published(),
                tally(total, shown, 7200)
            );
        }
        assert_eq!(tally(4, &[1, 3], 60).published(), Tally::default());
    }

    fn tally(total: i64, counts: &[i64], median: i64) -> Tally {
        let kinds = ["a", "b", "c", "d", "e", "f"].map(str::to_owned);
        Tally {
            total: Some(total),
            kinds: kinds.into_iter().zip(counts.iter().copied()).collect(),
            median_seconds: Some(median),
        }
    }
}
