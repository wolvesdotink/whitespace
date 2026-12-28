//! What an author and a reporter read of the decisions that concern them.

use std::collections::HashMap;

use sqlx::postgres::PgRow;
use sqlx::types::Json;
use sqlx::{PgConnection, PgPool, Row};
use ws_core::{
    AccountStanding, PublishedComments, PublishedPosts, PublishedStories, ReviewDecision,
    ReviewDecisions,
};
use ws_protocol::{AccountId, ContentId};

use super::cases::COMPLAINT_SECS;
use super::complaints::{ComplaintDecided, Lodged, complaint_decided};
use super::decisions::{Decided, decided};
use super::orders::order_json;
use super::unfounded::unfounded;
use super::{
    CaseMessage, Content, Named, PAGE, PageSources, Person, Received, begin, content,
    content_columns, exported_pages_of, id16, messages, pages_of, received,
};
use crate::error::Failure;
use crate::{
    Category, Complaint, Ground, Outcome, Party, StartedBy, StatementOrder, Unfounded, hex,
};

/// A decision that restricts content of its author, with what it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Statement {
    pub(crate) case_id: [u8; 16],
    pub(crate) content: Content,
    /// When the author sent the content, if the case knows it.
    pub(crate) sent_at: Option<i64>,
    /// The messages a warning is about, while the hub holds them.
    pub(crate) messages: Vec<CaseMessage>,
    pub(crate) decided: Decided,
    pub(crate) complaint: Complaint,
    /// Since when the decision no longer holds, if it does not: see [`reversals`].
    pub(crate) reversed_at: Option<i64>,
    /// The orders of authorities that name the content.
    pub(crate) orders: Vec<StatementOrder>,
    /// The first end of what the hub keeps of terrorist content, until then.
    pub(crate) kept_until: Option<i64>,
    /// For the decision of an appeal, what the review had decided.
    pub(crate) review: Option<ReviewDecision>,
}

impl Statement {
    fn position(&self) -> TimePosition {
        (self.decided.decided_at, self.case_id)
    }

    /// The comment whose appeal this decides, if it decides one.
    fn appealed_comment(&self) -> Option<ContentId> {
        match self.content.named {
            Named::Comment { comment_id, .. } if self.decided.started_by == StartedBy::Appeal => {
                Some(comment_id)
            }
            _ => None,
        }
    }
}

/// A comment of the reader that the review did not publish, and whether they
/// can ask a person or did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Review {
    pub(crate) decision: ReviewDecision,
    pub(crate) complaint: Complaint,
}

/// A page of what a reader reads of the decisions about them, each list newest
/// first, with the position of the last of both if more may follow.
pub(crate) struct StatementPage {
    pub(crate) statements: Vec<Statement>,
    pub(crate) reviews: Vec<Review>,
    pub(crate) next: Option<TimePosition>,
}

/// A position in a list that runs newest first: a time and an id, the
/// list sorted by the first, then the second. An author's statements use
/// the decision's time and its case id, or the position of the review's
/// decision, a reporter's reports the time
/// received and the report id.
pub(crate) type TimePosition = (i64, [u8; 16]);

/// Up to [`PAGE`] decisions that restrict `author`, content they wrote or the
/// page of an organisation as [`pages_of`] says, after `after`, newest first: a removal that
/// withheld it, suspended them or closed their account, and each removal from
/// a profile, also one that withheld nothing, and each warning for messages.
/// A decision of no action
/// restricts nothing, and a removal of other content
/// that was gone before it restricted nothing the author had not removed
/// themselves. One as terrorist content is listed all the same, since the hub
/// may keep a copy of what it still held. One they may not read yet
/// ([`super::tell`]) is left out.
/// Also what the review decided of `author`'s comments, until a moderator
/// decided the appeal.
/// With `member`, who published some of the organisation `author`'s posts and
/// stories, only the decisions about those, none of which they can complain
/// about.
/// Reads the decisions and the cases, never the reports, and writes
/// nothing.
pub(crate) async fn statements(
    pool: &PgPool,
    sources: PageSources<'_>,
    standing: &dyn AccountStanding,
    comments: &dyn PublishedComments,
    author: &AccountId,
    member: Option<(&AccountId, &dyn PublishedPosts, &dyn PublishedStories)>,
    after: Option<TimePosition>,
) -> Result<StatementPage, Failure> {
    let theirs = match member {
        Some((member, posts, stories)) => {
            Some(published_by(pool, author, member, posts, stories).await?)
        }
        None => None,
    };
    let pages = pages_of(&mut *begin(pool).await?, sources, standing, author).await?;
    listed(
        &mut *pool.acquire().await?,
        comments,
        author,
        pages,
        theirs,
        after,
    )
    .await
}

/// [`statements`] of all that `author` published, as `author` reads them, on
/// the connection of an export and without a lock.
pub(crate) async fn export_statements(
    conn: &mut PgConnection,
    sources: PageSources<'_>,
    standing: &dyn AccountStanding,
    comments: &dyn PublishedComments,
    author: &AccountId,
    after: Option<TimePosition>,
) -> Result<StatementPage, Failure> {
    let pages = exported_pages_of(conn, sources, standing, author).await?;
    listed(conn, comments, author, pages, None, after).await
}

/// The page of [`statements`] about what `author` wrote and about `pages`.
/// With `theirs`, only those about these ids, none of which the reader can
/// complain about.
async fn listed(
    conn: &mut PgConnection,
    comments: &dyn PublishedComments,
    author: &AccountId,
    pages: Vec<Vec<u8>>,
    theirs: Option<Vec<Vec<u8>>>,
    after: Option<TimePosition>,
) -> Result<StatementPage, Failure> {
    let member = theirs.is_some();
    let (decided_at, case_id) = after.unzip();
    let rows = sqlx::query(concat!(
        "SELECT ",
        content_columns!(),
        ",
                c.sent_at, d.case_id, d.outcome, d.ground, d.law, d.rule, d.explanation, d.started_by,
                d.automated, d.reach, d.ends_at,
                d.staff, d.decided_at, d.delist_media, d.withheld, d.suspended_until, d.closed,
                d.counted_removals, d.fields, d.messages, d.withheld_fields, d.suspension_ended_at,
                d.suspension_end_reasons, d.suspension_end_staff, d.terrorist, d.not_followed,
                d.fell_at, d.taken_back_at, d.take_back_reasons, d.take_back_staff, d.matched, NULL::bigint AS untold_until, false AS silent_now, d.topic, d.area,
                (SELECT coalesce(d.told_at, d.decided_at) + $7 FROM moderation.preserved p
                 WHERE p.case_id = d.case_id
                   AND coalesce(d.told_at, d.decided_at) + $7 > extract(epoch FROM now()))
                    AS kept_until
         FROM moderation.decisions d JOIN moderation.cases c USING (case_id)
         WHERE (c.author = $1 OR c.organisation = ANY($5) OR c.project = ANY($5))
           AND NOT d.untold
           AND (d.withheld OR d.suspended_until IS NOT NULL OR d.closed IS NOT NULL
                OR d.fields <> '{}' OR d.topic IS NOT NULL OR d.area IS NOT NULL
                OR d.terrorist
                OR d.outcome IN ('warned', 'marked_as_ad')
                OR c.started_by = 'appeal')
           AND ($2::bigint IS NULL OR (d.decided_at, d.case_id) < ($2, $3))
           AND ($6::bytea[] IS NULL OR c.content_id = ANY($6))
         ORDER BY d.decided_at DESC, d.case_id DESC
         LIMIT $4",
    ))
    .bind(&author.as_bytes()[..])
    .bind(decided_at)
    .bind(case_id.as_ref().map(|id| &id[..]))
    .bind(PAGE)
    .bind(pages)
    .bind(theirs)
    .bind(COMPLAINT_SECS)
    .fetch_all(&mut *conn)
    .await?;
    let case_ids = case_ids(&rows)?;
    let reversed = reversals(conn, &case_ids).await?;
    let lodged = lodged(conn, Party::Author, &Person::Account(*author), &case_ids).await?;
    let mut warned = messages::warned(conn, &case_ids).await?;
    let mut orders = stated_orders(conn, &case_ids).await?;
    let statements = rows
        .iter()
        .zip(&case_ids)
        .map(|(row, case_id)| {
            let decided = decided(row)?;
            let complaint = match decided.started_by {
                StartedBy::Appeal => Complaint::NotAvailable,
                StartedBy::Report | StartedBy::Order | StartedBy::Scan
                    if member || decided.taken_back.is_some() && !lodged.contains_key(case_id) =>
                {
                    Complaint::NotAvailable
                }
                StartedBy::Report | StartedBy::Order | StartedBy::Scan => {
                    complaint(lodged.get(case_id).cloned())
                }
            };
            Ok(Statement {
                case_id: id16(case_id.clone())?,
                content: content(row)?,
                sent_at: row.try_get("sent_at")?,
                messages: warned.remove(case_id).unwrap_or_default(),
                decided,
                complaint,
                reversed_at: reversed.get(case_id).copied(),
                orders: orders.remove(case_id).unwrap_or_default(),
                kept_until: row.try_get("kept_until")?,
                review: None,
            })
        })
        .collect::<Result<_, Failure>>()?;
    with_reviews(conn, comments, author, statements, after).await
}

/// `statements`, the page after `after`, together with what the review decided
/// of `author`'s comments: beside the decision of an appeal, and for every
/// comment without one in a list of its own.
async fn with_reviews(
    conn: &mut PgConnection,
    comments: &dyn PublishedComments,
    author: &AccountId,
    mut statements: Vec<Statement>,
    after: Option<TimePosition>,
) -> Result<StatementPage, Failure> {
    // The comment, the case, when the writer appealed, whether it is decided.
    let appeals: Vec<(Vec<u8>, Vec<u8>, i64, bool)> = sqlx::query_as(
        "SELECT c.content_id, c.case_id, c.opened_at, d.case_id IS NOT NULL
         FROM moderation.cases c LEFT JOIN moderation.decisions d USING (case_id)
         WHERE c.author = $1 AND c.started_by = 'appeal'",
    )
    .bind(&author.as_bytes()[..])
    .fetch_all(&mut *conn)
    .await?;
    let mut decided = Vec::new();
    let mut open = HashMap::new();
    for (comment_id, case_id, lodged_at, is_decided) in appeals {
        let comment_id = ContentId::from_bytes(&comment_id)
            .map_err(|_| Failure::Internal("a stored content id does not parse"))?;
        if is_decided {
            decided.push(comment_id);
        } else {
            let complaint_id = hex(&case_id);
            open.insert(
                comment_id,
                Complaint::Lodged {
                    complaint_id,
                    lodged_at,
                },
            );
        }
    }
    let ids: Vec<ContentId> = statements
        .iter()
        .filter_map(Statement::appealed_comment)
        .collect();
    let of = comments.review_decisions(conn, author, ReviewDecisions::Of(&ids));
    let mut of: HashMap<ContentId, ReviewDecision> = of
        .await?
        .into_iter()
        .map(|review| (review.comment_id, review))
        .collect();
    for statement in &mut statements {
        statement.review = statement.appealed_comment().and_then(|id| of.remove(&id));
    }
    let page = ReviewDecisions::Page {
        without: &decided,
        after,
        limit: PAGE,
    };
    let mut reviews: Vec<Review> = comments
        .review_decisions(conn, author, page)
        .await?
        .into_iter()
        .map(|decision| Review {
            complaint: match open.remove(&decision.comment_id) {
                Some(lodged) => lodged,
                None if decision.appealable => Complaint::Possible,
                None => Complaint::NotAvailable,
            },
            decision,
        })
        .collect();
    let mut positions: Vec<TimePosition> = statements.iter().map(Statement::position).collect();
    positions.extend(reviews.iter().map(|review| review.decision.position));
    positions.sort_unstable_by(|a, b| b.cmp(a));
    let next = usize::try_from(PAGE)
        .ok()
        .and_then(|page| positions.get(page.checked_sub(1)?).copied());
    if let Some(last) = next {
        statements.retain(|statement| statement.position() >= last);
        reviews.retain(|review| review.decision.position >= last);
    }
    Ok(StatementPage {
        statements,
        reviews,
        next,
    })
}

/// The ids of the posts and stories of `organisation` that a case names and
/// `member` published.
pub(super) async fn published_by(
    pool: &PgPool,
    organisation: &AccountId,
    member: &AccountId,
    posts: &dyn PublishedPosts,
    stories: &dyn PublishedStories,
) -> Result<Vec<Vec<u8>>, Failure> {
    let mut conn = pool.acquire().await?;
    let named: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT DISTINCT content_id FROM moderation.cases
         WHERE author = $1 AND kind IN ('post', 'story')",
    )
    .bind(&organisation.as_bytes()[..])
    .fetch_all(&mut *conn)
    .await?;
    let named = named.iter().map(|bytes| {
        ContentId::from_bytes(bytes)
            .map_err(|_| Failure::Internal("a stored content id does not parse"))
    });
    let named = named.collect::<Result<Vec<_>, _>>()?;
    let mut theirs = posts.published_by(&mut conn, member, &named).await?;
    theirs.extend(stories.published_by(&mut conn, member, &named).await?);
    Ok(theirs.iter().map(|id| id.to_bytes().to_vec()).collect())
}

/// The column `case_id` of each of `rows`.
fn case_ids(rows: &[PgRow]) -> Result<Vec<Vec<u8>>, Failure> {
    Ok(rows
        .iter()
        .map(|row| row.try_get("case_id"))
        .collect::<Result<_, _>>()?)
}

/// What a reporter learns of their report's case: its decision, without
/// the law, the rule, the explanation, the delisting or the moderator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// No action.
    NoAction,
    /// The moderator decided that the content is removed, on this
    /// ground, also when it was gone before the decision.
    Removed(Ground),
    /// The post stays and lost its topic, on this ground.
    TopicRemoved(Ground),
    /// The post stays and is no longer about its place, on this ground.
    AreaRemoved(Ground),
    /// The post or story stays, marked as an advertisement, on this ground.
    MarkedAsAd(Ground),
    /// The moderator warned the author of the messages, on this ground.
    Warned(Ground),
}

impl Verdict {
    /// The verdict of a stored outcome and ground.
    fn parse(outcome: &str, ground: Option<String>) -> Result<Self, Failure> {
        let inconsistent = || Failure::Internal("a stored decision is inconsistent");
        let ground = ground
            .map(|g| Ground::parse(&g).ok_or_else(inconsistent))
            .transpose()?;
        match (Outcome::parse(outcome), ground) {
            (Some(Outcome::NoAction), None) => Ok(Self::NoAction),
            (Some(Outcome::Removed), Some(ground)) => Ok(Self::Removed(ground)),
            (Some(Outcome::TopicRemoved), Some(ground)) => Ok(Self::TopicRemoved(ground)),
            (Some(Outcome::AreaRemoved), Some(ground)) => Ok(Self::AreaRemoved(ground)),
            (Some(Outcome::MarkedAsAd), Some(ground)) => Ok(Self::MarkedAsAd(ground)),
            (Some(Outcome::Warned), Some(ground)) => Ok(Self::Warned(ground)),
            _ => Err(inconsistent()),
        }
    }
}

/// The decision that holds in place of a reporter's decision of no action
/// that a complaint reversed: the removal the reversal made, when, and
/// when a complaint reversed that in turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Replacement {
    pub(crate) verdict: Verdict,
    pub(crate) decided_at: i64,
    pub(crate) reversed_at: Option<i64>,
}

/// The decision of a report's case as its reporter reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OwnDecision {
    pub(crate) verdict: Verdict,
    pub(crate) automated: bool,
    pub(crate) decided_at: i64,
    /// Where the reporter's own complaint against it stands.
    pub(crate) complaint: Complaint,
    /// Since when it holds no longer, if it does not.
    pub(crate) reversed_at: Option<i64>,
    pub(crate) replaced_by: Option<Replacement>,
    /// What it said of the report, if that is manifestly unfounded.
    pub(crate) unfounded: Option<Unfounded>,
}

/// A report as its reporter reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OwnReport {
    pub(crate) received: Received,
    /// What the reporter said is wrong.
    pub(crate) category: Category,
    /// What the report named. Its author is the reporter's to read only for
    /// a profile, which the report named by its account, and the words of a
    /// profile's case are not.
    pub(crate) content: Content,
    /// The decision of the report's case, or `None` while the case is
    /// open.
    pub(crate) decision: Option<OwnDecision>,
}

/// Up to [`PAGE`] reports `reporter` sent, after `after`, newest first,
/// each with the decision of its own case. One that an authority forbids to tell
/// of reads as a case that is not decided. Reads no other report, and writes
/// nothing.
pub(crate) async fn own_reports(
    pool: &PgPool,
    reporter: &Person,
    after: Option<TimePosition>,
) -> Result<Vec<OwnReport>, Failure> {
    let mut conn = pool.acquire().await?;
    let (account, digest) = reporter.columns();
    let (received_at, report_id) = after.unzip();
    let rows = sqlx::query(concat!(
        "SELECT ",
        content_columns!(),
        ", r.report_id, r.received_at, r.category, r.case_id,
                r.unfounded, r.set_aside_until, r.unfounded_lifted_at,
                d.outcome, d.ground, d.automated, d.decided_at
         FROM moderation.reports r JOIN moderation.cases c USING (case_id)
              LEFT JOIN moderation.decisions d ON d.case_id = r.case_id AND NOT d.silenced
         WHERE (r.reporter = $1 OR r.code_digest = $5)
           AND ($2::bigint IS NULL OR (r.received_at, r.report_id) < ($2, $3))
         ORDER BY r.received_at DESC, r.report_id DESC
         LIMIT $4",
    ))
    .bind(account)
    .bind(received_at)
    .bind(report_id.as_ref().map(|id| &id[..]))
    .bind(PAGE)
    .bind(digest)
    .fetch_all(&mut *conn)
    .await?;
    let case_ids = case_ids(&rows)?;
    let reversed = reversals(&mut conn, &case_ids).await?;
    let replaced = replacements(&mut conn, &case_ids).await?;
    let lodged = lodged(&mut conn, Party::Reporter, reporter, &case_ids).await?;
    rows.iter()
        .zip(&case_ids)
        .map(|(row, case_id)| {
            let decision = match row.try_get::<Option<&str>, _>("outcome")? {
                None => None,
                Some(outcome) => Some(OwnDecision {
                    verdict: Verdict::parse(outcome, row.try_get("ground")?)?,
                    automated: row.try_get("automated")?,
                    decided_at: row.try_get("decided_at")?,
                    complaint: complaint(lodged.get(case_id).cloned()),
                    reversed_at: reversed.get(case_id).copied(),
                    replaced_by: replaced.get(case_id).copied(),
                    unfounded: unfounded(row)?,
                }),
            };
            Ok(OwnReport {
                received: received((row.try_get("report_id")?, row.try_get("received_at")?))?,
                category: Category::parse(row.try_get("category")?)
                    .ok_or(Failure::Internal("a stored category is unknown"))?,
                content: content(row)?,
                decision,
            })
        })
        .collect()
}

/// The removal a reversal made in place of the decision of each of
/// `case_ids`, by case id; a decision no reversal replaced is left out.
/// Says nothing of who complained.
async fn replacements(
    conn: &mut PgConnection,
    case_ids: &[Vec<u8>],
) -> Result<HashMap<Vec<u8>, Replacement>, Failure> {
    // The contested case id, the removal's case id, outcome, ground and
    // time.
    type Row = (Vec<u8>, Vec<u8>, String, Option<String>, i64);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT k.case_id, d.case_id, d.outcome, d.ground, d.decided_at
         FROM moderation.complaints k
              JOIN moderation.cases r ON r.complaint_id = k.complaint_id
              JOIN moderation.decisions d ON d.case_id = r.case_id
         WHERE k.case_id = ANY($1)",
    )
    .bind(case_ids)
    .fetch_all(&mut *conn)
    .await?;
    let removals: Vec<Vec<u8>> = rows.iter().map(|row| row.1.clone()).collect();
    let reversed = reversals(conn, &removals).await?;
    rows.into_iter()
        .map(|(contested, removal, outcome, ground, decided_at)| {
            let replacement = Replacement {
                verdict: Verdict::parse(&outcome, ground)?,
                decided_at,
                reversed_at: reversed.get(&removal).copied(),
            };
            Ok((contested, replacement))
        })
        .collect()
}

/// The orders of authorities that name the content of the removals `case_ids`, by
/// case id, the one entered first first: without one that was none, one that was
/// over before the decision, and one that the hub may not tell of yet.
async fn stated_orders(
    conn: &mut PgConnection,
    case_ids: &[Vec<u8>],
) -> Result<HashMap<Vec<u8>, Vec<StatementOrder>>, Failure> {
    let rows: Vec<(Vec<u8>, Json<Vec<StatementOrder>>)> = sqlx::query_as(concat!(
        "SELECT n.case_id,
                jsonb_agg(jsonb_build_object('order', ",
        order_json!(),
        ", 'ended', o.ended, 'ended_at', o.ended_at) ORDER BY o.seq)
         FROM moderation.ordered n JOIN moderation.orders o USING (order_id)
         WHERE n.case_id = ANY($1) AND NOT o.not_an_order AND n.rests IS NOT NULL
           AND (o.silent_until IS NULL OR o.silent_until <= extract(epoch FROM now()))
         GROUP BY n.case_id",
    ))
    .bind(case_ids)
    .fetch_all(conn)
    .await?;
    let rows = rows.into_iter();
    Ok(rows
        .map(|(case_id, Json(orders))| (case_id, orders))
        .collect())
}

/// Where the reader's complaint about a decision stands: decided once a
/// moderator decided it, lodged before, possible if they lodged none. The
/// hub takes a complaint against a decision at any time.
pub(crate) fn complaint(lodged: Option<(Lodged, Option<ComplaintDecided>)>) -> Complaint {
    match lodged {
        Some((lodged, None)) => Complaint::Lodged {
            complaint_id: hex(&lodged.complaint_id),
            lodged_at: lodged.received_at,
        },
        Some((lodged, Some(decided))) => Complaint::Decided {
            complaint_id: hex(&lodged.complaint_id),
            lodged_at: lodged.received_at,
            outcome: decided.outcome,
            decided_at: decided.decided_at,
            reasons: decided.reasons,
        },
        None => Complaint::Possible,
    }
}

/// The complaints of `party` by `complainant` against the decisions of
/// `case_ids`, by case id, each with its decision once made. An organisation
/// also reads the last one of an owner from before it had an account.
async fn lodged(
    conn: &mut PgConnection,
    party: Party,
    complainant: &Person,
    case_ids: &[Vec<u8>],
) -> Result<HashMap<Vec<u8>, (Lodged, Option<ComplaintDecided>)>, Failure> {
    let (account, digest) = complainant.columns();
    let rows = sqlx::query(
        "SELECT k.case_id, k.complaint_id, k.received_at, k.outcome, k.reasons, k.staff,
                k.same_moderator, k.decided_at, NULL::bytea AS removal_case
         FROM moderation.complaints k JOIN moderation.cases c USING (case_id)
         WHERE k.party = $1 AND k.case_id = ANY($3)
           AND (k.complainant = $2 OR k.code_digest = $4
                OR k.party = 'author' AND c.organisation = $2)
         ORDER BY k.seq",
    )
    .bind(party.as_str())
    .bind(account)
    .bind(case_ids)
    .bind(digest)
    .fetch_all(conn)
    .await?;
    rows.iter()
        .map(|row| {
            let lodged = Lodged {
                complaint_id: id16(row.try_get("complaint_id")?)?,
                received_at: row.try_get("received_at")?,
            };
            Ok((row.try_get("case_id")?, (lodged, complaint_decided(row)?)))
        })
        .collect()
}

/// Since when the decision of each of `case_ids` no longer holds, by case id: a
/// moderator reversed it on a complaint, or it lost the order it rested on. A
/// decision that stands is left out. Says nothing of who complained.
async fn reversals(
    conn: &mut PgConnection,
    case_ids: &[Vec<u8>],
) -> Result<HashMap<Vec<u8>, i64>, Failure> {
    let rows: Vec<(Vec<u8>, i64)> = sqlx::query_as(
        "SELECT case_id, min(reversed_at) FROM moderation.reversals
         WHERE case_id = ANY($1) GROUP BY case_id",
    )
    .bind(case_ids)
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().collect())
}
