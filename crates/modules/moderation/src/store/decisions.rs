//! Decisions of cases.

use sqlx::postgres::PgRow;
use sqlx::{PgConnection, PgPool, Postgres, Row, Transaction};
use ws_core::{
    AccountStanding, CommentRemoved, MediaDelisting, PostRemoved, PublishedComments,
    PublishedPosts, ReportDecided, StaffAction, StaffCaller, StaffId, StaffLog, StaffLogEntry,
    StaffResource, Standing,
};
use ws_protocol::ContentId;

use super::{Content, Written, author, begin, content, id16, started_by};
use crate::error::{Code, Failure};
use crate::{CaseState, Category, Ground, Outcome, Reach, StartedBy, hex};

/// What a removal rests on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Basis {
    /// The ground `illegal`, with the law the moderator names, and whether
    /// the moderator chose to delist the media of the removed post.
    Illegal {
        /// The law the content breaks.
        law: String,
        /// Whether every object of the post's manifest is delisted.
        delist_media: bool,
    },
    /// The ground `guideline`, with the rule the content breaks.
    Guideline(Category),
}

/// What a moderator decided, with what it rests on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Ruling {
    /// No action.
    NoAction,
    /// The content is no longer shown.
    Removed(Basis),
    /// An appeal case: the reviewer was wrong, the comment is published.
    AppealUpheld,
    /// An appeal case: the reviewer's verdict stands.
    AppealRejected,
}

impl Ruling {
    /// The outcome, the ground, the law and the rule, as stored and
    /// answered.
    pub(crate) fn columns(&self) -> (Outcome, Option<Ground>, Option<&str>, Option<Category>) {
        match self {
            Self::NoAction => (Outcome::NoAction, None, None, None),
            Self::Removed(Basis::Illegal { law, .. }) => {
                (Outcome::Removed, Some(Ground::Illegal), Some(law), None)
            }
            Self::Removed(Basis::Guideline(rule)) => {
                (Outcome::Removed, Some(Ground::Guideline), None, Some(*rule))
            }
            Self::AppealUpheld => (Outcome::AppealUpheld, None, None, None),
            Self::AppealRejected => (Outcome::AppealRejected, None, None, None),
        }
    }

    /// Whether the decision delists the media of the removed post.
    pub(crate) fn delists_media(&self) -> bool {
        matches!(
            self,
            Self::Removed(Basis::Illegal {
                delist_media: true,
                ..
            })
        )
    }

    /// Whether this is an appeal outcome.
    pub(crate) fn is_appeal(&self) -> bool {
        matches!(self, Self::AppealUpheld | Self::AppealRejected)
    }
}

/// A decision as the route checked it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Decision {
    pub(crate) ruling: Ruling,
    pub(crate) explanation: String,
}

/// A decision the hub holds, with what the hub adds to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Decided {
    pub(crate) decision: Decision,
    /// Whether the decision withheld the post: false for no action, and
    /// for a removal of a post that was gone before it.
    pub(crate) withheld: bool,
    pub(crate) started_by: StartedBy,
    pub(crate) automated: bool,
    pub(crate) reach: Reach,
    pub(crate) ends_at: Option<i64>,
    pub(crate) staff: StaffId,
    pub(crate) decided_at: i64,
}

/// The decision of `case_id`, if a moderator decided it.
pub(super) async fn decision_of(
    conn: &mut PgConnection,
    case_id: [u8; 16],
) -> Result<Option<Decided>, Failure> {
    let row = sqlx::query(
        "SELECT outcome, ground, law, rule, explanation, started_by, automated, reach, ends_at,
                staff, decided_at, delist_media, withheld
         FROM moderation.decisions WHERE case_id = $1",
    )
    .bind(&case_id[..])
    .fetch_optional(&mut *conn)
    .await?;
    row.as_ref().map(decided).transpose()
}

/// The decision a row of `moderation.decisions` holds.
pub(super) fn decided(row: &PgRow) -> Result<Decided, Failure> {
    let inconsistent = || Failure::Internal("a stored decision is inconsistent");
    let ground = row
        .try_get::<Option<&str>, _>("ground")?
        .map(|ground| Ground::parse(ground).ok_or_else(inconsistent))
        .transpose()?;
    let rule = row
        .try_get::<Option<&str>, _>("rule")?
        .map(|rule| Category::parse(rule).ok_or_else(inconsistent))
        .transpose()?;
    let law: Option<String> = row.try_get("law")?;
    let delist_media = row.try_get("delist_media")?;
    let ruling = match (Outcome::parse(row.try_get("outcome")?), ground, law, rule) {
        (Some(Outcome::NoAction), None, None, None) => Ruling::NoAction,
        (Some(Outcome::Removed), Some(Ground::Illegal), Some(law), None) => {
            Ruling::Removed(Basis::Illegal { law, delist_media })
        }
        _ if delist_media => return Err(inconsistent()),
        (Some(Outcome::Removed), Some(Ground::Guideline), None, Some(rule)) => {
            Ruling::Removed(Basis::Guideline(rule))
        }
        (Some(Outcome::AppealUpheld), None, None, None) => Ruling::AppealUpheld,
        (Some(Outcome::AppealRejected), None, None, None) => Ruling::AppealRejected,
        _ => return Err(inconsistent()),
    };
    Ok(Decided {
        decision: Decision {
            ruling,
            explanation: row.try_get("explanation")?,
        },
        withheld: row.try_get("withheld")?,
        started_by: started_by(row)?,
        automated: row.try_get("automated")?,
        reach: Reach::parse(row.try_get("reach")?).ok_or_else(inconsistent)?,
        ends_at: row.try_get("ends_at")?,
        staff: StaffId::from_bytes(id16(row.try_get("staff")?)?),
        decided_at: row.try_get("decided_at")?,
    })
}

/// The modules through which a decision withholds content, delists
/// media and publishes a comment on an upheld appeal, in the decision's
/// transaction.
pub(crate) struct Restrictions<'a> {
    pub(crate) posts: &'a dyn PublishedPosts,
    pub(crate) comments: &'a dyn PublishedComments,
    pub(crate) delisting: &'a dyn MediaDelisting,
    pub(crate) standing: &'a dyn AccountStanding,
    pub(crate) directory: &'a dyn ws_core::KeyDirectory,
}

/// Decides the case `case_id` for `caller`: for a removal withholds the
/// post or the comment through `with`, and for one that withheld a post
/// and delists media lists the post's media, then stores the decision,
/// closes the case, publishes [`PostRemoved`] or [`CommentRemoved`] for a
/// removal that withheld the post or the comment, and [`ReportDecided`]
/// for each report that still names its reporter, and appends the entry `case_decide` to the staff log, and
/// `media_delist` after it for such a removal that delists the post's
/// media, on one transaction. A removal of a post that is gone stands as
/// the case's decision and withholds and lists nothing, as does one of a
/// comment that is gone. A comment has no media, so `delist_media` on a
/// comment's case is refused. If the case is decided already, answers
/// that decision when `caller` sent the same one, and refuses with
/// `case_closed` otherwise, changing nothing.
pub(crate) async fn decide(
    pool: &PgPool,
    with: &Restrictions<'_>,
    log: &dyn StaffLog,
    caller: StaffCaller,
    case_id: [u8; 16],
    decision: &Decision,
) -> Result<Written<Decided>, Failure> {
    let mut tx = begin(pool).await?;
    // What a case names never changes, but for the author, which an account
    // deletion clears: so it is read before the locks, and the author to
    // tell again after them.
    let row = sqlx::query(
        "SELECT kind, author, content_id, post_id, started_by
         FROM moderation.cases WHERE case_id = $1",
    )
    .bind(&case_id[..])
    .fetch_optional(&mut *tx)
    .await?;
    let Some(row) = row else {
        return Err(Failure::refuse(Code::CaseNotFound, "No case has this id."));
    };
    let content = content(&row)?;
    let started_by = started_by(&row)?;
    refuse_outcome_family(started_by, &decision.ruling)?;
    refuse_delisting(&content, decision, "/delist_media")?;
    // An appeal's case row comes first, so a repeat or a closed case answers
    // before anything is published; a report's after what the removal locks.
    let of_appeal = decision.ruling.is_appeal();
    if of_appeal && let Some(earlier) = lock_case(&mut tx, case_id, caller, decision).await? {
        return Ok(Written::Existing(earlier));
    }
    let withheld = match (&decision.ruling, content.comment_id) {
        (Ruling::Removed(_), None) => {
            with.posts
                .withhold(&mut tx, &content.post_id, case_id)
                .await?
        }
        (Ruling::Removed(_), Some(comment_id)) => {
            with.comments
                .withhold(&mut tx, &comment_id, case_id)
                .await?
        }
        (Ruling::NoAction, _) => false,
        (Ruling::AppealUpheld, Some(comment_id)) => {
            publish_appealed(&mut tx, with, &content, &comment_id).await?;
            false
        }
        (Ruling::AppealRejected, Some(comment_id)) => {
            with.comments
                .set_appeal(&mut tx, &comment_id, "rejected")
                .await?;
            false
        }
        (Ruling::AppealUpheld | Ruling::AppealRejected, None) => {
            return Err(Failure::Internal("an appeal case names no comment"));
        }
    };
    // Listed with the decision, so the list holds the media if and only if
    // the decision commits.
    let delisted = withheld && decision.ruling.delists_media();
    if delisted {
        with.delisting
            .delist_post_media(&mut tx, &content.post_id)
            .await?;
    }
    if !of_appeal && let Some(earlier) = lock_case(&mut tx, case_id, caller, decision).await? {
        return Ok(Written::Existing(earlier));
    }
    let decided_at =
        record_decision(&mut tx, caller, case_id, &content, decision, withheld).await?;
    log_decision(&mut tx, log, caller, case_id, delisted).await?;
    tx.commit().await?;
    Ok(Written::New(decided_now(
        decision, withheld, started_by, caller, decided_at,
    )))
}

/// Locks the row of `case_id`. Answers its decision if `caller` made the
/// same one before, `None` while the case is open, and refuses any other
/// decision of a closed case with `case_closed`.
async fn lock_case(
    conn: &mut PgConnection,
    case_id: [u8; 16],
    caller: StaffCaller,
    decision: &Decision,
) -> Result<Option<Decided>, Failure> {
    sqlx::query("SELECT 1 FROM moderation.cases WHERE case_id = $1 FOR UPDATE")
        .bind(&case_id[..])
        .execute(&mut *conn)
        .await?;
    match decision_of(conn, case_id).await? {
        Some(earlier) if earlier.staff != caller.staff() || earlier.decision != *decision => {
            Err(Failure::refuse(
                Code::CaseClosed,
                "A moderator decided this case before, and it is closed.",
            ))
        }
        earlier => Ok(earlier),
    }
}

/// Publishes the comment of an upheld appeal, or refuses with
/// `cannot_publish` when the comment, its post or an account is gone, or
/// comments are closed for the post.
async fn publish_appealed(
    conn: &mut PgConnection,
    with: &Restrictions<'_>,
    content: &Content,
    comment_id: &ContentId,
) -> Result<(), Failure> {
    let post_author = with.posts.lock_post(conn, &content.post_id).await?;
    let held = match (content.author, post_author) {
        (Some(writer), Some(post_author)) => !with
            .standing
            .lock_standing(conn, &[writer, post_author])
            .await?
            .contains(&Standing::Deleted),
        (None, _) | (_, None) => false,
    };
    if !held {
        return Err(Failure::refuse(
            Code::CannotPublish,
            "The post or an account is gone: the comment can no longer \
             be published. Reject the appeal instead.",
        ));
    }
    let published = with
        .comments
        .publish_on_appeal(conn, comment_id, &content.post_id, with.directory)
        .await?;
    if !published {
        return Err(Failure::refuse(
            Code::CannotPublish,
            "The comment can no longer be published: it was deleted, \
             replaced, or comments are closed for the post. \
             Reject the appeal instead.",
        ));
    }
    Ok(())
}

/// Refuses an outcome that belongs to the wrong family of case.
fn refuse_outcome_family(started_by: StartedBy, ruling: &Ruling) -> Result<(), Failure> {
    let appeal_outcome = ruling.is_appeal();
    let appeal_case = started_by == StartedBy::Appeal;
    if appeal_case && !appeal_outcome {
        return Err(Failure::invalid_decision(
            "/outcome",
            "An appeal case takes appeal_upheld or appeal_rejected, not the \
             outcomes of a report case.",
        ));
    }
    if !appeal_case && appeal_outcome {
        return Err(Failure::invalid_decision(
            "/outcome",
            "A report case takes no_action or removed, not the outcomes of an \
             appeal case.",
        ));
    }
    Ok(())
}

/// Refuses a removal of a comment that delists media, at `pointer`: a
/// comment has no media.
pub(super) fn refuse_delisting(
    content: &Content,
    decision: &Decision,
    pointer: &'static str,
) -> Result<(), Failure> {
    if content.comment_id.is_some() && decision.ruling.delists_media() {
        return Err(Failure::invalid_decision(
            pointer,
            "A comment has no media to delist.",
        ));
    }
    Ok(())
}

/// What the hub holds of a decision `caller` recorded now.
fn decided_now(
    decision: &Decision,
    withheld: bool,
    started_by: StartedBy,
    caller: StaffCaller,
    decided_at: i64,
) -> Decided {
    Decided {
        decision: decision.clone(),
        withheld,
        started_by,
        automated: false,
        reach: Reach::Platform,
        ends_at: None,
        staff: caller.staff(),
        decided_at,
    }
}

/// Stores `decision` of the case `case_id`, whose row the caller locked,
/// closes the case, publishes [`PostRemoved`] for a removal that
/// withheld a post, [`CommentRemoved`] for one that withheld a comment
/// whose writer the case still names,
/// and [`ReportDecided`] for each report that still names its reporter.
/// Returns when the hub recorded it. A decision of a case and a removal
/// on a complaint's reversal share it.
pub(super) async fn record_decision(
    tx: &mut Transaction<'static, Postgres>,
    caller: StaffCaller,
    case_id: [u8; 16],
    content: &Content,
    decision: &Decision,
    withheld: bool,
) -> Result<i64, Failure> {
    let (outcome, ground, law, rule) = decision.ruling.columns();
    let started_by = if decision.ruling.is_appeal() {
        StartedBy::Appeal
    } else {
        StartedBy::Report
    };
    let decided_at: i64 = sqlx::query_scalar(
        "INSERT INTO moderation.decisions
             (case_id, outcome, ground, law, rule, explanation, started_by, automated, reach,
              staff, decided_at, delist_media, withheld)
         VALUES ($1, $2, $3, $4, $5, $6, $7, false, $8, $9,
                 floor(extract(epoch FROM now()))::bigint, $10, $11)
         RETURNING decided_at",
    )
    .bind(&case_id[..])
    .bind(outcome.as_str())
    .bind(ground.map(Ground::as_str))
    .bind(law)
    .bind(rule.map(Category::as_str))
    .bind(&decision.explanation)
    .bind(started_by.as_str())
    .bind(Reach::Platform.as_str())
    .bind(&caller.staff().as_bytes()[..])
    .bind(decision.ruling.delists_media())
    .bind(withheld)
    .fetch_one(&mut **tx)
    .await?;
    // The author as the locked row names them: an account deletion may have
    // taken them off since `content` was read.
    let stored: Option<Vec<u8>> = sqlx::query_scalar(
        "UPDATE moderation.cases SET state = $2 WHERE case_id = $1 RETURNING author",
    )
    .bind(&case_id[..])
    .bind(CaseState::Closed.as_str())
    .fetch_one(&mut **tx)
    .await?;
    let account = author(stored)?.map(|author| hex(author.as_bytes()));
    let published = match (withheld, content.comment_id, account) {
        (false, _, _) | (true, Some(_), None) => Ok(()),
        (true, None, account) => {
            let event = PostRemoved {
                case_id: hex(&case_id),
                post_id: content.post_id.to_text(),
                account,
                delist_media: decision.ruling.delists_media(),
            };
            ws_core::publish(tx, &event).await.map(drop)
        }
        (true, Some(_), Some(writer)) => {
            let event = CommentRemoved {
                case_id: hex(&case_id),
                writer,
            };
            ws_core::publish(tx, &event).await.map(drop)
        }
    };
    published.map_err(|_| Failure::Internal("publishing an event failed"))?;
    tell_reporters(tx, case_id).await?;
    Ok(decided_at)
}

/// Publishes [`ReportDecided`] for each report of the case `case_id` that
/// still names its reporter, one event per report. The report rows are
/// locked shared, so `moderation.unlink_reporter`, which an account's
/// erasure waits for, either took the account off first or waits for this
/// transaction, and the erasure sees the event.
async fn tell_reporters(
    tx: &mut Transaction<'static, Postgres>,
    case_id: [u8; 16],
) -> Result<(), Failure> {
    let reports: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT report_id, reporter FROM moderation.reports
         WHERE case_id = $1 AND reporter IS NOT NULL ORDER BY report_id FOR SHARE",
    )
    .bind(&case_id[..])
    .fetch_all(&mut **tx)
    .await?;
    let events: Vec<ReportDecided> = reports
        .iter()
        .map(|(report_id, reporter)| ReportDecided {
            report_id: hex(report_id),
            reporter: hex(reporter),
        })
        .collect();
    ws_core::publish_all(tx, &events)
        .await
        .map_err(|_| Failure::Internal("publishing an event failed"))?;
    Ok(())
}

/// Appends the entry `case_decide` of the case `case_id` to the staff
/// log, and `media_delist` after it when `delisted`: an entry of its own,
/// so an auditor can count the delistings, which cannot be undone.
pub(super) async fn log_decision(
    tx: &mut Transaction<'static, Postgres>,
    log: &dyn StaffLog,
    caller: StaffCaller,
    case_id: [u8; 16],
    delisted: bool,
) -> Result<(), Failure> {
    let actions: &[StaffAction] = match delisted {
        true => &[StaffAction::CaseDecide, StaffAction::MediaDelist],
        false => &[StaffAction::CaseDecide],
    };
    for &action in actions {
        let entry = StaffLogEntry {
            action,
            resource: StaffResource::Case(case_id),
        };
        log.append(tx, caller, entry).await?;
    }
    Ok(())
}
