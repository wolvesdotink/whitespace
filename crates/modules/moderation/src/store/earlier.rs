//! What the earlier decisions about an author count for in a case of theirs.

use sqlx::{PgConnection, Row};
use ws_core::{ProfileField, ProfileWords};

use super::cases::COMPLAINT_SECS;
use super::decisions::profile_fields;
use super::{Named, content, content_columns};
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
    /// Whether the author sent what this case is about, or for a profile a
    /// part of it, after the last of `removals`.
    fresh: bool,
    /// For a profile: the fields whose words came after the last of `removals`.
    pub(crate) fresh_fields: Vec<ProfileField>,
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
    /// content, and otherwise, as for the guidelines, repeated breaches that
    /// this case continues. `fields` are those a removal of a profile names,
    /// or none while nobody chose them.
    pub(crate) fn suspension(&self, ground: Ground, fields: &[ProfileField]) -> Option<Footing> {
        if self.illegal && ground == Ground::Illegal {
            return Some(Footing::IllegalRemoval);
        }
        let named = fields.is_empty() || fields.iter().any(|f| self.fresh_fields.contains(f));
        let count = self.removals.len();
        (count >= REPEATED && self.fresh && named).then_some(Footing::Repeated(count))
    }
}

/// What a case is about, as far as it tells when the author sent it.
#[derive(Debug, Clone)]
struct Sent {
    /// When they sent it, or last changed the profile, if the case says so.
    at: Option<i64>,
    /// The words of a profile at the report.
    words: Option<ProfileWords>,
    /// The fields of the profile that are at fault.
    fields: Vec<ProfileField>,
    opened_at: i64,
}

const FIELDS: [ProfileField; 3] = [
    ProfileField::Handle,
    ProfileField::DisplayName,
    ProfileField::Bio,
];

impl Sent {
    /// Whether it came after the removal decided at `warned`, and for a
    /// profile which of its fields did. Without a time it did not. A profile
    /// has one time for all its fields, so words that one of `cases`, opened
    /// by then, shows in any field are older, whatever that time says.
    fn after(&self, warned: i64, cases: &[&Sent]) -> (bool, Vec<ProfileField>) {
        if self.at.is_none_or(|at| at <= warned) {
            return (false, Vec::new());
        }
        let Some(words) = &self.words else {
            return (true, Vec::new());
        };
        let seen = |value: &str| {
            let by_then = cases.iter().filter(|case| case.opened_at <= warned);
            by_then
                .filter_map(|case| case.words.as_ref())
                .any(|old| FIELDS.iter().any(|field| old.of(*field) == Some(value)))
        };
        let mut fields = self.fields.clone();
        fields.retain(|field| words.of(*field).is_some_and(|value| !seen(value)));
        (!fields.is_empty(), fields)
    }
}

/// A removal that withheld content: its ground, what it was about and when it
/// was decided.
type Removal = (Ground, Sent, i64);

/// Those of `removals`, oldest decision first, that count as a warning of
/// their own: each whose content the author sent after the decision of the
/// one counted before it. What was up before a warning cannot have ignored
/// it, so ten posts of one hour count once, whenever they are reported and
/// decided.
fn counted(removals: &[Removal]) -> Vec<(Ground, i64)> {
    let cases: Vec<&Sent> = removals.iter().map(|(_, sent, _)| sent).collect();
    let mut counted: Vec<(Ground, i64)> = Vec::new();
    for (ground, sent, decided_at) in removals {
        if counted
            .last()
            .is_none_or(|(_, warned)| sent.after(*warned, &cases).0)
        {
            counted.push((*ground, *decided_at));
        }
    }
    counted
}

/// What counts in the case `case_id`. A removal that withheld nothing is no
/// warning, since its author may never have read of it, and neither is a
/// decision that a complaint reversed. A removal counts for as long as it can
/// be contested, [`COMPLAINT_SECS`].
pub(super) async fn earlier(
    conn: &mut PgConnection,
    case_id: [u8; 16],
) -> Result<Earlier, Failure> {
    // The case itself comes with no decision, or with the one being made.
    let rows = sqlx::query(concat!(
        "SELECT ",
        content_columns!(),
        ", c.case_id = $1 AS present, c.sent_at, c.opened_at, d.ground,
                coalesce(d.decided_at, 0) AS decided_at, coalesce(d.withheld, false) AS withheld,
                coalesce(d.withheld_fields, '{}') AS withheld_fields,
                d.suspended_until IS NOT NULL AS suspends,
                d.decided_at >= floor(extract(epoch FROM now()))::bigint - $2 AS recent
         FROM moderation.cases p JOIN moderation.cases c ON c.author = p.author
              LEFT JOIN moderation.decisions d ON d.case_id = c.case_id
         WHERE p.case_id = $1
           AND (c.case_id = $1
                OR d.outcome = 'removed' AND d.decided_at <= p.opened_at
                   AND NOT EXISTS (SELECT FROM moderation.complaints k
                                   WHERE k.case_id = d.case_id AND k.outcome = 'reversed'))
         ORDER BY d.decided_at, d.case_id"
    ))
    .bind(&case_id[..])
    .bind(COMPLAINT_SECS)
    .fetch_all(conn)
    .await?;
    let (mut illegal, mut suspended, mut removals) = (false, false, Vec::new());
    let mut present = None;
    for row in &rows {
        let mut sent = Sent {
            at: row.try_get("sent_at")?,
            words: match content(row)?.named {
                Named::Profile(words) => words,
                _ => None,
            },
            fields: profile_fields(row, "withheld_fields")?,
            opened_at: row.try_get("opened_at")?,
        };
        if row.try_get("present")? {
            sent.fields = FIELDS.to_vec();
            present = Some(sent);
            continue;
        }
        let ground = Ground::parse(row.try_get("ground")?)
            .ok_or(Failure::Internal("a stored ground is unknown"))?;
        let withheld: bool = row.try_get("withheld")?;
        suspended |= row.try_get::<bool, _>("suspends")?;
        illegal |= withheld && ground == Ground::Illegal;
        if withheld && row.try_get("recent")? {
            removals.push((ground, sent, row.try_get("decided_at")?));
        }
    }
    let present = present.ok_or(Failure::Internal("the case has no author"))?;
    let cases: Vec<&Sent> = removals.iter().map(|(_, sent, _)| sent).collect();
    let counted = counted(&removals);
    let (fresh, fresh_fields) = match counted.last() {
        Some((_, warned)) => present.after(*warned, &cases),
        None => (true, FIELDS.to_vec()),
    };
    Ok(Earlier {
        removals: counted,
        suspended,
        illegal,
        fresh,
        fresh_fields,
    })
}

#[cfg(test)]
mod tests {
    use super::{Earlier, Footing, Sent, counted};
    use crate::Ground::{Guideline, Illegal};

    #[test]
    fn a_removal_counts_when_its_content_followed_the_warning_before_it() {
        let sent = |at| Sent {
            at: Some(at),
            words: None,
            fields: Vec::new(),
            opened_at: at,
        };
        for (label, removals, count) in [
            (
                "one of the first hour decided between two warnings",
                vec![
                    (Guideline, sent(1), 100),
                    (Illegal, sent(2), 200),
                    (Guideline, sent(101), 300),
                ],
                2,
            ),
            (
                "sent as the first was decided",
                vec![(Guideline, sent(1), 100), (Guideline, sent(100), 200)],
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
            fresh: true,
            fresh_fields: Vec::new(),
        };
        assert_eq!(both.suspension(Illegal, &[]), Some(Footing::IllegalRemoval));
        assert_eq!(both.suspension(Guideline, &[]), Some(Footing::Repeated(2)));
    }
}
