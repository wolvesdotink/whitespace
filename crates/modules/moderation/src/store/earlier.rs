//! What the earlier decisions about an author count for in a case of theirs.

use sqlx::PgConnection;

use super::cases::COMPLAINT_SECS;
use crate::Ground;
use crate::error::Failure;

/// How many earlier removals a suspension for repeated breaches takes. The
/// README says why two.
const REPEATED: usize = 2;

/// The earlier decisions about the author of a case that stand and were made
/// at or before its opening, as far as they count for a measure against the
/// author.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Earlier {
    /// The ground and the time of each removal that counts as a warning, see
    /// [`counted`], oldest first.
    pub(crate) removals: Vec<(Ground, i64)>,
    /// Whether one of the decisions suspended the author.
    pub(crate) suspended: bool,
    /// Whether one withheld illegal content, however long ago.
    pub(crate) illegal: bool,
}

/// What a suspension rests on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Footing {
    /// An earlier removal of illegal content.
    IllegalRemoval,
    /// This many earlier removals that count.
    Repeated(usize),
}

impl Earlier {
    /// What a suspension with a removal on `ground` rests on, if the author
    /// can be suspended: for illegal content one earlier removal of illegal
    /// content, and otherwise, as for the guidelines, repeated breaches.
    pub(crate) fn suspension(&self, ground: Ground) -> Option<Footing> {
        let count = self.removals.len();
        if self.illegal && ground == Ground::Illegal {
            return Some(Footing::IllegalRemoval);
        }
        (count >= REPEATED).then_some(Footing::Repeated(count))
    }
}

/// A removal that withheld content: its ground, when the content was
/// published and when it was decided.
type Removal = (Ground, i64, i64);

/// Those of `removals`, oldest decision first, that count as a warning of
/// their own: each whose content was published after the decision of the one
/// counted before it. What was up before a warning cannot have ignored it, so
/// ten posts of one hour count once, whenever they are reported and decided.
fn counted(removals: &[Removal]) -> Vec<(Ground, i64)> {
    let mut counted: Vec<(Ground, i64)> = Vec::new();
    for &(ground, published_at, decided_at) in removals {
        if counted
            .last()
            .is_none_or(|(_, warned)| published_at > *warned)
        {
            counted.push((ground, decided_at));
        }
    }
    counted
}

/// What counts in the case `case_id`. A removal that withheld nothing is no
/// warning, since its author may never have read of it, and neither is a
/// decision that a complaint reversed. A removal counts for as long as it can
/// be contested, [`COMPLAINT_SECS`]. The words of a profile have no time of their own,
/// so its first report stands in for their publication.
pub(super) async fn earlier(
    conn: &mut PgConnection,
    case_id: [u8; 16],
) -> Result<Earlier, Failure> {
    // Ground, publication, decision, and whether it withheld, suspended and
    // is recent.
    let rows: Vec<(String, i64, i64, bool, bool, bool)> = sqlx::query_as(
        "SELECT d.ground, coalesce(d.published_at, w.opened_at), d.decided_at, d.withheld,
                d.suspended_until IS NOT NULL,
                d.decided_at >= floor(extract(epoch FROM now()))::bigint - $2
         FROM moderation.cases c
              JOIN moderation.cases w ON w.author = c.author AND w.case_id <> c.case_id
              JOIN moderation.decisions d ON d.case_id = w.case_id
         WHERE c.case_id = $1 AND d.outcome = 'removed' AND d.decided_at <= c.opened_at
           AND NOT EXISTS (SELECT FROM moderation.complaints k
                           WHERE k.case_id = d.case_id AND k.outcome = 'reversed')
         ORDER BY d.decided_at",
    )
    .bind(&case_id[..])
    .bind(COMPLAINT_SECS)
    .fetch_all(conn)
    .await?;
    let (mut illegal, mut suspended, mut removals) = (false, false, Vec::new());
    for (ground, published_at, decided_at, withheld, suspends, recent) in rows {
        let ground =
            Ground::parse(&ground).ok_or(Failure::Internal("a stored ground is unknown"))?;
        suspended |= suspends;
        illegal |= withheld && ground == Ground::Illegal;
        if withheld && recent {
            removals.push((ground, published_at, decided_at));
        }
    }
    Ok(Earlier {
        removals: counted(&removals),
        suspended,
        illegal,
    })
}

#[cfg(test)]
mod tests {
    use super::{Earlier, Footing, counted};
    use crate::Ground::{Guideline, Illegal};

    #[test]
    fn a_removal_counts_when_its_content_followed_the_warning_before_it() {
        for (label, removals, count) in [
            (
                "one of the first hour decided between two warnings",
                vec![
                    (Guideline, 1, 100),
                    (Illegal, 2, 200),
                    (Guideline, 101, 300),
                ],
                2,
            ),
            (
                "published as the first was decided",
                vec![(Guideline, 1, 100), (Guideline, 100, 200)],
                1,
            ),
        ] {
            assert_eq!(counted(&removals).len(), count, "{label}");
        }
    }

    #[test]
    fn a_suspension_for_illegal_content_rests_on_an_illegal_removal_first() {
        let both = Earlier {
            removals: vec![(Guideline, 1), (Illegal, 2)],
            suspended: false,
            illegal: true,
        };
        assert_eq!(both.suspension(Illegal), Some(Footing::IllegalRemoval));
        assert_eq!(both.suspension(Guideline), Some(Footing::Repeated(2)));
    }
}
