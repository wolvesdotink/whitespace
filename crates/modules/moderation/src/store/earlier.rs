//! What the earlier decisions about an author count for in a case of theirs.

use sqlx::{PgConnection, Row};
use ws_core::{ProfileField, ProfileWords};
use ws_protocol::ContentId;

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
/// author. What was sent before a measure is no breach after it, so each
/// measure rests only on decisions made before the content was sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Earlier {
    /// The ground and the time of each removal that counts as a warning, see
    /// [`counted`], oldest first.
    pub(crate) removals: Vec<(Ground, i64)>,
    /// What of this case the author sent after the first removal of illegal
    /// content, however long ago it was, see [`sent_after`].
    pub(crate) after_illegal: Option<Vec<ProfileField>>,
    /// The same after the first suspension.
    pub(crate) after_suspension: Option<Vec<ProfileField>>,
    /// The same after the last of `removals`, if they are enough.
    pub(crate) after_removals: Option<Vec<ProfileField>>,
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
    /// `fields` are those a removal of a profile names, and none for other
    /// content.
    pub(crate) fn suspension(&self, ground: Ground, fields: &[ProfileField]) -> Option<Footing> {
        if ground == Ground::Illegal && names(&self.after_illegal, fields) {
            return Some(Footing::IllegalRemoval);
        }
        names(&self.after_removals, fields).then_some(Footing::Repeated(self.removals.len()))
    }
}

/// Whether a removal takes something of `after`: one of `fields` of a profile,
/// or other content, which has none.
pub(super) fn names(after: &Option<Vec<ProfileField>>, fields: &[ProfileField]) -> bool {
    let of = |after: &Vec<_>| fields.is_empty() || fields.iter().any(|f| after.contains(f));
    after.as_ref().is_some_and(of)
}

/// When the author sent each part of a content: the fields of a profile, or
/// all of anything else at once. Empty where no time is known.
type Parts = Vec<(Option<ProfileField>, i64)>;

/// The fields among those of `parts` sent after `warned`, or `None` if no part
/// was. In whole seconds, so what came in the same second did not.
fn sent_after(parts: &Parts, warned: i64) -> Option<Vec<ProfileField>> {
    let new = parts.iter().filter(|(_, at)| *at > warned);
    let new: Vec<_> = new.map(|(field, _)| *field).collect();
    (!new.is_empty()).then(|| new.into_iter().flatten().collect())
}

/// What a case is about, as far as it tells when the author sent it.
#[derive(Debug, Clone)]
struct Sent {
    /// When they sent it, or last changed the profile, if the case says so.
    at: Option<i64>,
    /// The words of a profile at the report.
    words: Option<ProfileWords>,
    /// The picture of the profile at the report.
    picture: Option<ContentId>,
    /// The fields of the profile that are at fault.
    fields: Vec<ProfileField>,
    opened_at: i64,
}

const FIELDS: [ProfileField; 8] = [
    ProfileField::Handle,
    ProfileField::DisplayName,
    ProfileField::Bio,
    ProfileField::Goal,
    ProfileField::Links,
    ProfileField::Title,
    ProfileField::LegalNotice,
    ProfileField::Picture,
];

impl Sent {
    /// What `field` of the profile was at the report.
    fn of(&self, field: ProfileField) -> Option<String> {
        match (field, &self.words) {
            (ProfileField::Picture, _) => self.picture.map(|picture| picture.to_text()),
            (field, Some(words)) => words.of(field).map(str::to_owned),
            (_, None) => None,
        }
    }

    /// When the author sent each part. A profile has one time for all its
    /// fields, so a field that was the same in one of `cases` is
    /// at least as old as its opening, whatever that time says.
    fn parts(&self, cases: &[&Sent]) -> Parts {
        let Some(at) = self.at else {
            return Vec::new();
        };
        if self.words.is_none() {
            return vec![(None, at)];
        }
        let part = |field: &ProfileField| {
            let value = Some(self.of(*field)?);
            let shown = cases.iter().filter(|case| case.of(*field) == value);
            let times = shown.map(|case| case.opened_at).chain([at]);
            Some((Some(*field), times.min()?))
        };
        self.fields.iter().filter_map(part).collect()
    }
}

/// A removal that withheld content: its ground, what it was about and when it
/// was decided.
type Removal = (Ground, Parts, i64);

/// Those of `removals`, oldest decision first, that count as a warning of
/// their own: each whose content the author sent after the decision of the
/// one counted before it. What was up before a warning cannot have ignored
/// it, so ten posts of one hour count once, whenever they are reported and
/// decided.
fn counted(removals: &[Removal]) -> Vec<(Ground, i64)> {
    let mut counted: Vec<(Ground, i64)> = Vec::new();
    for (ground, parts, decided_at) in removals {
        let last = counted.last();
        if last.is_none_or(|(_, warned)| sent_after(parts, *warned).is_some()) {
            counted.push((*ground, *decided_at));
        }
    }
    counted
}

/// What counts in the case `case_id`. A warning for messages counts as a
/// removal does. A removal that withheld nothing is no
/// warning, since its author may never have read of it, and neither is one that
/// they may not read yet ([`super::tell`]) or that a complaint reversed. One
/// they could not read at first counts from when they could. A suspension that a moderator ended
/// counts no more, and its removal does. A removal counts for as long as it can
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
                coalesce(d.told_at, d.decided_at, 0) AS decided_at, coalesce(d.withheld OR d.outcome = 'warned', false) AS withheld,
                coalesce(d.withheld_fields, '{}') AS withheld_fields,
                d.suspended_until IS NOT NULL AND d.suspension_ended_at IS NULL AS suspends,
                coalesce(d.told_at, d.decided_at)
                    >= floor(extract(epoch FROM now()))::bigint - $2 AS recent
         FROM moderation.cases p JOIN moderation.cases c ON c.author = p.author
              LEFT JOIN moderation.decisions d ON d.case_id = c.case_id
         WHERE p.case_id = $1
           AND (c.case_id = $1
                OR d.outcome IN ('removed', 'warned') AND NOT d.untold
                   AND coalesce(d.told_at, d.decided_at) <= p.opened_at
                   AND NOT EXISTS (SELECT FROM moderation.complaints k
                                   WHERE k.case_id = d.case_id AND k.outcome = 'reversed'))
         ORDER BY coalesce(d.told_at, d.decided_at), d.case_id"
    ))
    .bind(&case_id[..])
    .bind(COMPLAINT_SECS)
    .fetch_all(conn)
    .await?;
    let (mut illegal, mut suspended, mut measures) = (None, None, Vec::new());
    let mut present = None;
    for row in &rows {
        let content = content(row)?;
        let mut sent = Sent {
            at: row.try_get("sent_at")?,
            picture: content.picture,
            words: match content.named {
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
        let decided_at: i64 = row.try_get("decided_at")?;
        let suspends: bool = row.try_get("suspends")?;
        suspended = suspended.or(suspends.then_some(decided_at));
        let withheld: bool = row.try_get("withheld")?;
        illegal = illegal.or((withheld && ground == Ground::Illegal).then_some(decided_at));
        if withheld || suspends {
            let counts = withheld && row.try_get("recent")?;
            measures.push((ground, sent, decided_at, counts));
        }
    }
    let present = present.ok_or(Failure::Internal("the case has no author"))?;
    let cases: Vec<&Sent> = measures.iter().map(|(_, sent, ..)| sent).collect();
    let recent = measures.iter().filter(|(.., counts)| *counts);
    let recent = recent.map(|(ground, sent, at, _)| (*ground, sent.parts(&cases), *at));
    let removals = counted(&recent.collect::<Vec<_>>());
    let last = removals.last().filter(|_| removals.len() >= REPEATED);
    let parts = present.parts(&cases);
    let after = |measure: Option<i64>| sent_after(&parts, measure?);
    Ok(Earlier {
        after_illegal: after(illegal),
        after_suspension: after(suspended),
        after_removals: after(last.map(|(_, at)| *at)),
        removals,
    })
}

#[cfg(test)]
mod tests {
    use super::{Earlier, Footing, counted};
    use crate::Ground::{Guideline, Illegal};

    #[test]
    fn content_sent_as_the_warning_was_decided_does_not_count() {
        let sent = |at| vec![(None, at)];
        let mut removals = vec![(Guideline, sent(1), 100), (Guideline, sent(100), 200)];
        assert_eq!(counted(&removals).len(), 1);
        removals.push((Illegal, sent(101), 300));
        assert_eq!(counted(&removals).len(), 2);
    }

    #[test]
    fn a_suspension_for_illegal_content_rests_on_an_illegal_removal_first() {
        let both = Earlier {
            removals: vec![(Guideline, 1), (Illegal, 2)],
            after_illegal: Some(Vec::new()),
            after_suspension: None,
            after_removals: Some(Vec::new()),
        };
        assert_eq!(both.suspension(Illegal, &[]), Some(Footing::IllegalRemoval));
        assert_eq!(both.suspension(Guideline, &[]), Some(Footing::Repeated(2)));
    }
}
