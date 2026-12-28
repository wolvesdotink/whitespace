//! The removal that a reversal of a reporter's complaint makes.

use sqlx::{Postgres, Transaction};
use ws_core::StaffCaller;

use super::decisions::{Decision, Made, Restrictions, Withheld, field_names, record_decision};
use super::known::matched;
use super::notice::silence;
use super::orders::unanswered;
use super::{Content, Named, id16, lock_author, messages, open_case, random_id};
use crate::StartedBy;
use crate::error::{Code, Failure};

/// A reversal of a reporter's complaint against a decision of no action.
pub(super) struct Reversal<'a> {
    pub(super) complaint_id: [u8; 16],
    /// The case whose decision of no action the complaint contests.
    pub(super) case_id: [u8; 16],
    pub(super) content: &'a Content,
    pub(super) removal: Option<&'a Decision>,
}

/// What [`remove_on_reversal`] did.
pub(super) enum Removed {
    /// It recorded the removal on this transaction, or found the one this
    /// complaint made before.
    Now(Made),
    /// Another complaint reversed the decision and removed the post
    /// before, and that removal stands, so this reversal removes nothing.
    Before,
    /// The post's open case changed since it was read: try again.
    Changed,
}

/// Removes the content of a reversal as a decision of a case
/// removes it, on `tx`, before the complaint row: withholds it through
/// `with`; for a removal that withheld it and delists media, or a warning that
/// delists photos, lists them; then decides the content's open case with the removal, or
/// a new case closed at once, which names the complaint. Content that is
/// gone is withheld by nobody, and the removal stands with `withheld`
/// false.
///
/// The first reversal of a decision of no action names the removal, and
/// a later one does not: the content is removed already. Refuses with
/// `reversal_not_built` while another case's removal of the content
/// stands, while an authority forbids to tell of one, and once the removal a complaint made on this decision was
/// reversed.
pub(super) async fn remove_on_reversal(
    tx: &mut Transaction<'static, Postgres>,
    with: &Restrictions<'_>,
    caller: StaffCaller,
    reversal: &Reversal<'_>,
) -> Result<Removed, Failure> {
    let content = reversal.content;
    let (kind, content_id) = (
        content.named.kind().as_str(),
        content.content_id().map(|id| id.to_bytes()),
    );
    // The case the removal decides is needed before the post id or the row of
    // the comment or the story, which a withholding locks, so it is read first
    // and checked under the lock.
    let open: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT case_id FROM moderation.cases
         WHERE kind = $1 AND content_id = $2 AND state = 'open'",
    )
    .bind(kind)
    .bind(content_id)
    .fetch_optional(&mut **tx)
    .await?;
    let case_id = match &open {
        Some(open) => id16(open.clone())?,
        None => random_id()?,
    };
    // The author's standing is locked after the post id or the story's row
    // and before the row of the comment, the profile or the organisation, for the case a
    // removal may insert below.
    let (withheld, author) = match (reversal.removal, &content.named) {
        (
            Some(removal),
            Named::Comment { .. }
            | Named::Profile(_)
            | Named::Page { .. }
            | Named::Request { .. }
            | Named::Messages(_),
        ) => {
            let author = lock_author(tx, with.standing, content.author).await?;
            let withheld = with.withhold(tx, content, &removal.fields, case_id).await?;
            (withheld, author)
        }
        (Some(_), Named::Post(_) | Named::Story(_)) => {
            let withheld = with.withhold(tx, content, &[], case_id).await?;
            let author = lock_author(tx, with.standing, content.author).await?;
            (withheld, author)
        }
        (None, _) => (Withheld::default(), None),
    };
    // A comment, a story, a profile, a page or a request that is gone locks nothing in its
    // withholding, so the contested case's row puts two reversals that remove on the same
    // decision one after the other. A post id locks whatever became of the
    // post, and a reversal that names no removal makes none.
    let locks_nothing = match content.named {
        Named::Comment { .. }
        | Named::Story(_)
        | Named::Profile(_)
        | Named::Page { .. }
        | Named::Request { .. }
        | Named::Messages(_) => true,
        Named::Post(_) => false,
    };
    if locks_nothing && reversal.removal.is_some() {
        sqlx::query("SELECT 1 FROM moderation.cases WHERE case_id = $1 FOR UPDATE")
            .bind(&reversal.case_id[..])
            .execute(&mut **tx)
            .await?;
    }
    // The removal a complaint of the same case made, by which complaint,
    // and whether the author's complaint reversed it.
    let earlier: Option<(Vec<u8>, Vec<u8>, bool)> = sqlx::query_as(
        "SELECT r.case_id, r.complaint_id,
                EXISTS (SELECT FROM moderation.reversals a
                        WHERE a.case_id = r.case_id)
         FROM moderation.cases r JOIN moderation.complaints k ON k.complaint_id = r.complaint_id
         WHERE k.case_id = $1",
    )
    .bind(&reversal.case_id[..])
    .fetch_optional(&mut **tx)
    .await?;
    let removal = match (earlier, reversal.removal) {
        (Some((made, by, _)), _) if by == reversal.complaint_id => {
            // A repeat: the complaint row shows what it decided.
            return Ok(Removed::Now(Made {
                case_id: id16(made)?,
                delisted: false,
                sanction: None,
                fields: Vec::new(),
            }));
        }
        (Some((_, _, true)), _) => {
            return Err(Failure::refuse(
                Code::ReversalNotBuilt,
                "A moderator reversed the removal another complaint made on this decision, on \
                 the author's complaint: a second removal on the same decision is not built.",
            ));
        }
        (Some(_), None) => return Ok(Removed::Before),
        (Some(_), Some(_)) => {
            return Err(Failure::invalid_decision(
                "/removal",
                "Another complaint reversed this decision and removed the content before: send \
                 the reversal without a removal.",
            ));
        }
        (None, None) => {
            return Err(Failure::invalid_decision(
                "/removal",
                "A reversal of a reporter's complaint against no action names the removal.",
            ));
        }
        (None, Some(removal)) => removal,
    };
    // A removal that stands withholds the content already, and the modules
    // that own it keep one withholding case each, so this removal would
    // withhold nothing and could stand while that one is reversed and the
    // content served. One that names fields withholds those alone.
    let stands: bool = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT FROM moderation.decisions d JOIN moderation.cases c USING (case_id)
             WHERE c.kind = $1 AND c.content_id = $2 AND (d.withheld OR d.outcome = 'warned')
               AND (d.withheld_fields = '{}' OR d.withheld_fields && $3)
               AND NOT EXISTS (SELECT FROM moderation.reversals k
                               WHERE k.case_id = d.case_id))",
    )
    .bind(kind)
    .bind(content_id)
    .bind(field_names(&removal.fields))
    .fetch_one(&mut **tx)
    .await?;
    if stands {
        return Err(Failure::refuse(
            Code::ReversalNotBuilt,
            "Another case's removal withholds the content: reverse this complaint once that \
             removal is reversed, or uphold it.",
        ));
    }
    let mut delisted = removal.ruling.delists_media();
    if matches!(content.named, Named::Messages(_)) {
        // The open case has the same messages, but maybe not their places.
        let places = &removal.messages;
        if delisted && !messages::delist(tx, with.attachments, reversal.case_id, places).await? {
            return Err(messages::nothing_to_delist("/removal/delist_media"));
        }
    } else {
        delisted = delisted && withheld.any;
        if delisted && let Some(id) = content.content_id() {
            with.delisting.delist_media(tx, &id).await?;
        }
    }
    // The case row: the open case read above, still open, or a new one
    // when there was none and still is none.
    let locked = match open {
        Some(_) => {
            let decided = sqlx::query(
                "UPDATE moderation.cases SET complaint_id = $2
                 WHERE case_id = $1 AND state = 'open'",
            )
            .bind(&case_id[..])
            .bind(&reversal.complaint_id[..])
            .execute(&mut **tx)
            .await?;
            decided.rows_affected() == 1
        }
        None => {
            // A deletion since `content` was read took the words with it.
            let named = match (&content.named, author) {
                (Named::Profile(_), None) => Named::Profile(None),
                (Named::Request { id, .. }, None) => Named::Request {
                    id: *id,
                    words: None,
                },
                (named, _) => named.clone(),
            };
            let picture = match named {
                Named::Profile(None) => None,
                _ => content.picture,
            };
            let content = Content {
                author,
                named,
                picture,
            };
            let by = (StartedBy::Report, Some(reversal.complaint_id));
            open_case(tx, case_id, &content, by.0, by.1, None).await? == case_id
        }
    };
    if !locked {
        return Ok(Removed::Changed);
    }
    // A deletion takes the messages of the cases that name the account. This
    // one may name nobody already.
    if author.is_some() {
        messages::copy(tx, reversal.case_id, case_id).await?;
    }
    messages::at_fault(tx, case_id, &removal.messages, "/removal/messages").await?;
    if !matched(tx, case_id).await?.is_empty() {
        return Err(Failure::refuse(
            Code::ReversalNotBuilt,
            "The content waits for a decision about a known picture: decide its open case first, \
             and then this complaint.",
        ));
    }
    // Whoever complained reads what became of it.
    if silence(tx, case_id).await?.is_some() || silence(tx, reversal.case_id).await?.is_some() {
        return Err(Failure::refuse(
            Code::ReversalNotBuilt,
            "An authority forbids to tell of a removal of this content: decide its open case \
             first, or this complaint once the silence is over.",
        ));
    }
    // An order may have joined the open case.
    if let Some((_, detail)) = unanswered(tx, case_id, caller, &removal.ruling).await? {
        return Err(Failure::invalid_decision("/removal", detail));
    }
    // The removal tells the reporters of its case, and the reversal then lifts
    // what the contested decision said of the reports of the other: all of
    // them are locked here at once, by report id, as `unlink` locks them.
    sqlx::query(
        "SELECT FROM moderation.reports WHERE case_id IN ($1, $2) ORDER BY report_id FOR UPDATE",
    )
    .bind(&case_id[..])
    .bind(&reversal.case_id[..])
    .execute(&mut **tx)
    .await?;
    record_decision(tx, with, caller, case_id, content, removal, &withheld).await?;
    Ok(Removed::Now(Made {
        case_id,
        delisted,
        sanction: None,
        fields: withheld.fields,
    }))
}
