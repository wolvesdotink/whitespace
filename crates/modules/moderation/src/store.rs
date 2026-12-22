//! The module's reads and writes in the schema `moderation`.
//!
//! A report runs at `READ COMMITTED` and takes its locks in this order:
//! the post id through [`PublishedPosts::lock_post`], the reporter's
//! standing through [`AccountStanding::lock_standing`], then the post's
//! open case row. A report of a comment first reads the comment through
//! [`PublishedComments::published_comment`], which locks nothing, then
//! takes the post id of the post it stands under and the standing of the
//! reporter, the comment's writer and the post's author, then the
//! comment's open case row. The case row is taken by one statement that opens the
//! case or finds the open one, so two reports of a post at the same moment
//! make one case, and two reports of one account wait for each other and
//! converge on the first. A case read, and a read of the comment a case
//! names, writes its staff log entry last, on its own transaction.
//!
//! A decision runs at `READ COMMITTED`. A removal of a post first
//! withholds it through [`PublishedPosts::withhold`], which locks the
//! post id exclusively, and one that delists media then lists the post's
//! media through [`MediaDelisting::delist_post_media`], which takes the
//! media module's delist list rows. A removal of a comment first
//! withholds it through [`PublishedComments::withhold`], which takes the
//! comment's row of the comments module. Then every decision locks the case
//! row, writes the decision, closes the case, locks the case's report
//! rows shared, publishes its events and appends its staff log entries
//! last, all on one transaction. A second
//! decision of the same case waits for the post id or the row and then
//! finds the first.
//!
//! So every transaction that takes two of these locks takes them in one
//! order: the post id or the comment's row, the delist list rows, the
//! reporter's standing, the case row, the report rows, the complaint rows,
//! the staff log. A report
//! takes the post id, the standing and the case row, a decision of a
//! removal the post id or the comment's row, for a delisting the list
//! rows, the case row, its
//! report rows and the log, a decision of no action the last three, a
//! case read only the log (it reads the case without locking it).
//! A complaint takes the complainant's standing, shared, and then its
//! own row of `moderation.complaints` through the unique index; it reads
//! the decision without a lock, since no decision changes once made. A
//! decision of a complaint takes, for a reversal of the author's
//! complaint, the post id through [`PublishedPosts::lift`] or the
//! comment's row through [`PublishedComments::lift`]; for a reversal of a
//! reporter's complaint that removes the content, the post id through
//! [`PublishedPosts::withhold`] or the comment's row through
//! [`PublishedComments::withhold`], for a comment the row of the contested
//! case, the delist list rows and the case row
//! of the removal and its report rows, as a decision of a case does; then
//! the complaint row and the staff log.
//! The posts module's publication, deletion and handlers, the comments
//! module's writes and handlers, the account
//! deletion and the media module take no case row and no staff log lock,
//! and [`unlink`] takes report rows and then complaint rows, each on its
//! own statement. No two transactions wait for each other in a cycle.

use std::collections::HashMap;

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{
    AccountStanding, AppealCaseComment, CommentRemoved, HeldComment, MediaDelisting, PostRemoved,
    PublishedComments, PublishedPosts, ReportDecided, StaffAction, StaffCaller, StaffId, StaffLog,
    StaffLogEntry, StaffResource, Standing,
};
use ws_protocol::{AccountId, ContentId};

use crate::error::{Code, Failure};
use crate::{
    CaseState, Category, Complaint, ComplaintOutcome, ContentKind, Ground, Outcome, Party, Reach,
    StartedBy, hex,
};

/// A report as the route checked it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Report {
    pub(crate) post_id: ContentId,
    /// For a report of a comment, the comment, which stands under the post.
    pub(crate) comment_id: Option<ContentId>,
    pub(crate) category: Category,
    pub(crate) ground: Ground,
    pub(crate) explanation: String,
    /// The reporter's name and email address, for a report on the ground
    /// `illegal` outside the category `child_sexual_abuse`.
    pub(crate) contact: Option<(String, String)>,
}

/// A report the hub holds: its id and when the hub received it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Received {
    pub(crate) report_id: [u8; 16],
    pub(crate) received_at: i64,
}

/// What a write did: a report, or a decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Written<T> {
    /// The hub took it now.
    New(T),
    /// The caller had sent the same before: the first.
    Existing(T),
}

async fn begin(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

fn random_id() -> Result<[u8; 16], Failure> {
    ws_crypto::random_bytes().map_err(|_| Failure::Internal("no random bytes"))
}

/// The database clock in whole seconds since the Unix epoch.
async fn db_now(conn: &mut PgConnection) -> Result<i64, Failure> {
    Ok(
        sqlx::query_scalar("SELECT floor(extract(epoch FROM now()))::bigint")
            .fetch_one(conn)
            .await?,
    )
}

/// Takes the standing of `account` and of `others` shared, and refuses a
/// deleted `account`, so an account deletion waits for the write or the
/// write sees the deletion. Returns whether one of `others` was deleted.
async fn lock_active(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    account: &AccountId,
    others: &[AccountId],
) -> Result<bool, Failure> {
    let accounts = [std::slice::from_ref(account), others].concat();
    let standings = standing.lock_standing(conn, &accounts).await?;
    match standings.split_first() {
        Some((Standing::Deleted, _)) => Err(Failure::refuse(
            Code::AccountDeleted,
            "The hub deleted this account.",
        )),
        Some((_, others)) => Ok(others.contains(&Standing::Deleted)),
        None => Err(Failure::Internal("no standing for the account")),
    }
}

/// Takes the report of `reporter`: opens the case of the post or the
/// comment it names, or joins its open one, and stores the report, or
/// finds the reporter's earlier report in that case. A comment others
/// cannot see under the post is refused as one that does not exist.
pub(crate) async fn report(
    pool: &PgPool,
    with: Reporting<'_>,
    reporter: &AccountId,
    report: &Report,
) -> Result<Written<Received>, Failure> {
    let mut tx = begin(pool).await?;
    let content = match report.comment_id {
        None => {
            let Some(author) = with.posts.lock_post(&mut tx, &report.post_id).await? else {
                return Err(Failure::refuse(
                    Code::PostNotFound,
                    "No published post has this id.",
                ));
            };
            lock_active(&mut tx, with.standing, reporter, &[]).await?;
            Content {
                author,
                post_id: report.post_id,
                comment_id: None,
            }
        }
        Some(comment_id) => {
            let not_found = || {
                Failure::refuse(
                    Code::CommentNotFound,
                    "No comment that others can see has this id under this post.",
                )
            };
            // What a comment names never changes, so it is read before the
            // locks; a deletion or hiding after the read is one after the
            // report, which the case outlives.
            let comment = with
                .comments
                .published_comment(&mut tx, &comment_id)
                .await?
                .filter(|comment| comment.post_id == report.post_id)
                .ok_or_else(not_found)?;
            let post_author = with
                .posts
                .lock_post(&mut tx, &report.post_id)
                .await?
                .ok_or_else(not_found)?;
            let others = [comment.writer, post_author];
            if lock_active(&mut tx, with.standing, reporter, &others).await? {
                return Err(not_found());
            }
            Content {
                author: comment.writer,
                post_id: report.post_id,
                comment_id: Some(comment_id),
            }
        }
    };
    let now = db_now(&mut tx).await?;
    // A no-op update on the conflict returns the open case and locks it.
    let case_id: Vec<u8> = sqlx::query_scalar(
        "INSERT INTO moderation.cases
             (case_id, kind, author, content_id, post_id, state, opened_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (kind, content_id) WHERE state = 'open'
         DO UPDATE SET state = moderation.cases.state
         RETURNING case_id",
    )
    .bind(&random_id()?[..])
    .bind(content.kind().as_str())
    .bind(&content.author.as_bytes()[..])
    .bind(&content.content_id().to_bytes()[..])
    .bind(content.comment_id.map(|_| content.post_id.to_bytes()))
    .bind(CaseState::Open.as_str())
    .bind(now)
    .fetch_one(&mut *tx)
    .await?;
    let (name, email) = report.contact.clone().unzip();
    let inserted: Option<(Vec<u8>, i64)> = sqlx::query_as(
        "INSERT INTO moderation.reports
             (report_id, case_id, reporter, received_at, category, ground, explanation, name, email)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         ON CONFLICT (case_id, reporter) DO NOTHING
         RETURNING report_id, received_at",
    )
    .bind(&random_id()?[..])
    .bind(&case_id)
    .bind(&reporter.as_bytes()[..])
    .bind(now)
    .bind(report.category.as_str())
    .bind(report.ground.as_str())
    .bind(&report.explanation)
    .bind(name)
    .bind(email)
    .fetch_optional(&mut *tx)
    .await?;
    let outcome = match inserted {
        Some(row) => Written::New(received(row)?),
        None => {
            let row: (Vec<u8>, i64) = sqlx::query_as(
                "SELECT report_id, received_at FROM moderation.reports
                 WHERE case_id = $1 AND reporter = $2",
            )
            .bind(&case_id)
            .bind(&reporter.as_bytes()[..])
            .fetch_one(&mut *tx)
            .await?;
            Written::Existing(received(row)?)
        }
    };
    tx.commit().await?;
    Ok(outcome)
}

/// The other modules' records a report reads.
#[derive(Clone, Copy)]
pub(crate) struct Reporting<'a> {
    pub(crate) posts: &'a dyn PublishedPosts,
    pub(crate) comments: &'a dyn PublishedComments,
    pub(crate) standing: &'a dyn AccountStanding,
}

fn received((report_id, received_at): (Vec<u8>, i64)) -> Result<Received, Failure> {
    Ok(Received {
        report_id: id16(report_id)?,
        received_at,
    })
}

pub(crate) fn id16(bytes: Vec<u8>) -> Result<[u8; 16], Failure> {
    <[u8; 16]>::try_from(bytes).map_err(|_| Failure::Internal("a stored id is not 16 bytes"))
}

/// What a case names: a post, or a comment under a post.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Content {
    /// The post's author, or the comment's writer.
    pub(crate) author: AccountId,
    /// The post, or the post the comment stands under.
    pub(crate) post_id: ContentId,
    /// For a comment, its id.
    pub(crate) comment_id: Option<ContentId>,
}

impl Content {
    pub(crate) fn kind(&self) -> ContentKind {
        match self.comment_id {
            Some(_) => ContentKind::Comment,
            None => ContentKind::Post,
        }
    }

    /// The id the column `content_id` holds: the comment's, or the post's.
    fn content_id(&self) -> ContentId {
        self.comment_id.unwrap_or(self.post_id)
    }
}

/// A case as the queue lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Queued {
    pub(crate) case_id: [u8; 16],
    pub(crate) content: Content,
    pub(crate) started_by: StartedBy,
    pub(crate) opened_at: i64,
    pub(crate) reports: i64,
    pub(crate) illegal: bool,
    pub(crate) seq: i64,
}

/// A position in the queue: whether the case has an `illegal` report, and
/// its seq. The queue sorts by the first, `illegal` before the rest, then
/// by the second.
pub(crate) type Position = (bool, i64);

/// Cases a page of the queue holds.
pub(crate) const PAGE: i64 = 50;

/// What a case names, from its columns `kind`, `author`, `content_id` and
/// `post_id`.
fn content(
    kind: &str,
    author: Vec<u8>,
    content_id: &[u8],
    post_id: Option<Vec<u8>>,
) -> Result<Content, Failure> {
    let id = |bytes: &[u8]| {
        ContentId::from_bytes(bytes).map_err(|_| Failure::Internal("a stored id does not parse"))
    };
    let (post_id, comment_id) = match (ContentKind::parse(kind), post_id) {
        (Some(ContentKind::Post), None) => (id(content_id)?, None),
        (Some(ContentKind::Comment), Some(post_id)) => (id(&post_id)?, Some(id(content_id)?)),
        _ => return Err(Failure::Internal("a stored case names its content wrongly")),
    };
    Ok(Content {
        author: AccountId::from_bytes(id16(author)?),
        post_id,
        comment_id,
    })
}

/// The columns of a queued case.
type QueuedRow = (
    Vec<u8>,
    String,
    Vec<u8>,
    Vec<u8>,
    Option<Vec<u8>>,
    String,
    i64,
    i64,
    bool,
    i64,
);

/// Up to [`PAGE`] open cases after `after`, in the queue's order.
pub(crate) async fn queue(pool: &PgPool, after: Option<Position>) -> Result<Vec<Queued>, Failure> {
    // Sorting by `NOT illegal` puts the cases with an illegal report first.
    // LEFT JOIN so appeal cases with no reports also appear, with count 0
    // and illegal false.
    let (illegal, seq) = after.unwrap_or((true, 0));
    let rows: Vec<QueuedRow> = sqlx::query_as(
        "SELECT c.case_id, c.kind, c.author, c.content_id, c.post_id, c.started_by, c.opened_at,
                count(r.report_id), coalesce(bool_or(r.ground = 'illegal'), false), c.seq
         FROM moderation.cases c LEFT JOIN moderation.reports r USING (case_id)
         WHERE c.state = 'open'
         GROUP BY c.case_id
         HAVING (NOT coalesce(bool_or(r.ground = 'illegal'), false), c.seq) > (NOT $1, $2)
         ORDER BY NOT coalesce(bool_or(r.ground = 'illegal'), false), c.seq
         LIMIT $3",
    )
    .bind(illegal)
    .bind(seq)
    .bind(PAGE)
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(
            |(
                case_id,
                kind,
                author,
                content_id,
                post_id,
                started_by,
                opened_at,
                reports,
                illegal,
                seq,
            )| {
                Ok(Queued {
                    case_id: id16(case_id)?,
                    content: content(&kind, author, &content_id, post_id)?,
                    started_by: StartedBy::parse(&started_by)
                        .ok_or(Failure::Internal("a stored started_by is unknown"))?,
                    opened_at,
                    reports,
                    illegal,
                    seq,
                })
            },
        )
        .collect()
}

/// A case with its reports, as a moderator reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Case {
    pub(crate) case_id: [u8; 16],
    pub(crate) content: Content,
    pub(crate) started_by: StartedBy,
    pub(crate) state: CaseState,
    pub(crate) opened_at: i64,
    pub(crate) reports: Vec<CaseReport>,
    pub(crate) decision: Option<Decided>,
    /// The complaints against the decision, without the complainant's
    /// account.
    pub(crate) complaints: Vec<CaseComplaint>,
}

/// A complaint as a moderator reads it in its case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CaseComplaint {
    pub(crate) complaint_id: [u8; 16],
    pub(crate) party: Party,
    pub(crate) received_at: i64,
    pub(crate) explanation: String,
    pub(crate) decided: Option<ComplaintDecided>,
}

/// A moderator's decision of a complaint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ComplaintDecided {
    pub(crate) outcome: ComplaintOutcome,
    pub(crate) reasons: String,
    pub(crate) staff: StaffId,
    /// Whether the moderator of the case's decision decided the complaint.
    pub(crate) same_moderator: bool,
    pub(crate) decided_at: i64,
    /// The case whose decision removed the post on this reversal of a
    /// reporter's complaint, if it removed it.
    pub(crate) removal_case: Option<[u8; 16]>,
}

/// The columns of a complaint's decision: outcome, reasons, staff, same
/// moderator and time, all null while it is open, and the case whose
/// decision names the complaint.
type ComplaintDecidedRow = (
    Option<String>,
    Option<String>,
    Option<Vec<u8>>,
    Option<bool>,
    Option<i64>,
    Option<Vec<u8>>,
);

fn complaint_decided(
    (outcome, reasons, staff, same_moderator, decided_at, removal): ComplaintDecidedRow,
) -> Result<Option<ComplaintDecided>, Failure> {
    let inconsistent = || Failure::Internal("a stored complaint decision is inconsistent");
    match (outcome, reasons, staff, same_moderator, decided_at) {
        (None, None, None, None, None) => Ok(None),
        (Some(outcome), Some(reasons), Some(staff), Some(same_moderator), Some(decided_at)) => {
            Ok(Some(ComplaintDecided {
                outcome: ComplaintOutcome::parse(&outcome).ok_or_else(inconsistent)?,
                reasons,
                staff: StaffId::from_bytes(id16(staff)?),
                same_moderator,
                decided_at,
                removal_case: removal.map(id16).transpose()?,
            }))
        }
        _ => Err(inconsistent()),
    }
}

/// A report of a case, without the reporter's account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CaseReport {
    pub(crate) report_id: [u8; 16],
    pub(crate) received_at: i64,
    pub(crate) category: Category,
    pub(crate) ground: Ground,
    pub(crate) explanation: String,
    pub(crate) contact: Option<(String, String)>,
}

/// The columns of a report: id, time, category, ground, explanation, name
/// and email address.
pub(crate) type ReportRow = (
    Vec<u8>,
    i64,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
);

pub(crate) fn case_report(
    (report_id, received_at, category, ground, explanation, name, email): ReportRow,
) -> Result<CaseReport, Failure> {
    Ok(CaseReport {
        report_id: id16(report_id)?,
        received_at,
        category: Category::parse(&category)
            .ok_or(Failure::Internal("a stored category is unknown"))?,
        ground: Ground::parse(&ground).ok_or(Failure::Internal("a stored ground is unknown"))?,
        explanation,
        contact: name.zip(email),
    })
}

/// The case `case_id` with its reports, oldest first, or `None`. Writes
/// the entry `case_read` with `caller` to the staff log in the same
/// transaction, so the read is answered only once its entry committed.
pub(crate) async fn read_case(
    pool: &PgPool,
    log: &dyn StaffLog,
    caller: StaffCaller,
    case_id: [u8; 16],
) -> Result<Option<Case>, Failure> {
    let mut tx = begin(pool).await?;
    type CaseRow = (
        String,
        Vec<u8>,
        Vec<u8>,
        Option<Vec<u8>>,
        String,
        String,
        i64,
    );
    let row: Option<CaseRow> = sqlx::query_as(
        "SELECT kind, author, content_id, post_id, started_by, state, opened_at
         FROM moderation.cases WHERE case_id = $1",
    )
    .bind(&case_id[..])
    .fetch_optional(&mut *tx)
    .await?;
    let Some((kind, author, content_id, post_id, started_by, state, opened_at)) = row else {
        return Ok(None);
    };
    let reports: Vec<ReportRow> = sqlx::query_as(
        "SELECT report_id, received_at, category, ground, explanation, name, email
         FROM moderation.reports WHERE case_id = $1 ORDER BY seq",
    )
    .bind(&case_id[..])
    .fetch_all(&mut *tx)
    .await?;
    let case = Case {
        case_id,
        content: content(&kind, author, &content_id, post_id)?,
        started_by: StartedBy::parse(&started_by)
            .ok_or(Failure::Internal("a stored started_by is unknown"))?,
        state: CaseState::parse(&state).ok_or(Failure::Internal("a stored state is unknown"))?,
        opened_at,
        reports: reports
            .into_iter()
            .map(case_report)
            .collect::<Result<_, _>>()?,
        decision: decision_of(&mut tx, case_id).await?,
        complaints: complaints_of(&mut tx, case_id).await?,
    };
    let entry = StaffLogEntry {
        action: StaffAction::CaseRead,
        resource: StaffResource::Case(case_id),
    };
    log.append(&mut tx, caller, entry).await?;
    tx.commit().await?;
    Ok(Some(case))
}

/// What a moderator reads of a case's comment: the bytes, the state and
/// the keys, or `None` for a gone comment. For an appeal case the comment
/// may be in `held` or `rephrase` state with the reviewer's reason.
pub(crate) enum CaseCommentRead {
    /// A report case's comment: published, hidden or withheld, or gone.
    Report(AccountId, Option<HeldComment>),
    /// An appeal case's comment: held or rephrase with reason, or gone.
    Appeal(AccountId, Option<AppealCaseComment>),
}

/// The comment the case `case_id` names, with its writer, as the comments
/// module holds it now, `None` when it is gone or its writer's account was
/// deleted. Writes the entry `case_read` with `caller` to the staff log in
/// the same transaction, as [`read_case`] does. Refuses an unknown case
/// with `case_not_found` and a case of a post with `comment_not_found`,
/// and then writes nothing.
pub(crate) async fn read_case_comment(
    pool: &PgPool,
    log: &dyn StaffLog,
    comments: &dyn PublishedComments,
    standing: &dyn AccountStanding,
    caller: StaffCaller,
    case_id: [u8; 16],
) -> Result<CaseCommentRead, Failure> {
    let mut tx = begin(pool).await?;
    type CaseRow2 = (String, Vec<u8>, Vec<u8>, Option<Vec<u8>>, String);
    let row: Option<CaseRow2> = sqlx::query_as(
        "SELECT kind, author, content_id, post_id, started_by
         FROM moderation.cases WHERE case_id = $1",
    )
    .bind(&case_id[..])
    .fetch_optional(&mut *tx)
    .await?;
    let (kind, author, content_id, post_id, started_by) =
        row.ok_or(Failure::refuse(Code::CaseNotFound, "No case has this id."))?;
    let named = content(&kind, author, &content_id, post_id)?;
    let comment_id = named.comment_id.ok_or(Failure::refuse(
        Code::CommentNotFound,
        "The case names a post, not a comment.",
    ))?;
    let is_appeal = started_by == StartedBy::Appeal.as_str();
    let writer_deleted = !standing.deleted(&mut tx, &[named.author]).await?.is_empty();
    let result = if writer_deleted {
        if is_appeal {
            CaseCommentRead::Appeal(named.author, None)
        } else {
            CaseCommentRead::Report(named.author, None)
        }
    } else if is_appeal {
        // An appeal case answers the comment in whatever state it now
        // has: published, hidden, withheld after a later removal, or
        // still held or rephrase. Gone only when deleted or replaced.
        let published = comments.held_comment(&mut tx, &comment_id).await?;
        if published.is_some() {
            CaseCommentRead::Report(named.author, published)
        } else {
            let held = comments.comment_for_appeal(&mut tx, &comment_id).await?;
            CaseCommentRead::Appeal(named.author, held)
        }
    } else {
        let held = comments.held_comment(&mut tx, &comment_id).await?;
        CaseCommentRead::Report(named.author, held)
    };
    let entry = StaffLogEntry {
        action: StaffAction::CaseRead,
        resource: StaffResource::Case(case_id),
    };
    log.append(&mut tx, caller, entry).await?;
    tx.commit().await?;
    Ok(result)
}

/// The complaints against the decision of `case_id`, in the order
/// received, each with its decision once a moderator made it.
async fn complaints_of(
    conn: &mut PgConnection,
    case_id: [u8; 16],
) -> Result<Vec<CaseComplaint>, Failure> {
    type Row = (
        Vec<u8>,
        String,
        i64,
        String,
        Option<String>,
        Option<String>,
        Option<Vec<u8>>,
        Option<bool>,
        Option<i64>,
        Option<Vec<u8>>,
    );
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT k.complaint_id, k.party, k.received_at, k.explanation, k.outcome, k.reasons,
                k.staff, k.same_moderator, k.decided_at, r.case_id
         FROM moderation.complaints k
              LEFT JOIN moderation.cases r ON r.complaint_id = k.complaint_id
         WHERE k.case_id = $1 ORDER BY k.seq",
    )
    .bind(&case_id[..])
    .fetch_all(conn)
    .await?;
    rows.into_iter()
        .map(|(id, party, received_at, explanation, o, r, s, m, d, c)| {
            Ok(CaseComplaint {
                complaint_id: id16(id)?,
                party: Party::parse(&party)
                    .ok_or(Failure::Internal("a stored party is unknown"))?,
                received_at,
                explanation,
                decided: complaint_decided((o, r, s, m, d, c))?,
            })
        })
        .collect()
}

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

/// The columns of a decision.
type DecisionRow = (
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    String,
    String,
    bool,
    String,
    Option<i64>,
    Vec<u8>,
    i64,
    bool,
    bool,
);

/// The decision of `case_id`, if a moderator decided it.
async fn decision_of(
    conn: &mut PgConnection,
    case_id: [u8; 16],
) -> Result<Option<Decided>, Failure> {
    let row: Option<DecisionRow> = sqlx::query_as(
        "SELECT outcome, ground, law, rule, explanation, started_by, automated, reach, ends_at,
                staff, decided_at, delist_media, withheld
         FROM moderation.decisions WHERE case_id = $1",
    )
    .bind(&case_id[..])
    .fetch_optional(&mut *conn)
    .await?;
    row.map(decided).transpose()
}

/// The decision a row of [`DecisionRow`] holds.
fn decided(
    (
        outcome,
        ground,
        law,
        rule,
        explanation,
        started_by,
        automated,
        reach,
        ends_at,
        staff,
        decided_at,
        delist_media,
        withheld,
    ): DecisionRow,
) -> Result<Decided, Failure> {
    let inconsistent = || Failure::Internal("a stored decision is inconsistent");
    let ground = ground
        .map(|g| Ground::parse(&g).ok_or_else(inconsistent))
        .transpose()?;
    let rule = rule
        .map(|r| Category::parse(&r).ok_or_else(inconsistent))
        .transpose()?;
    let ruling = match (Outcome::parse(&outcome), ground, law, rule) {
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
            explanation,
        },
        withheld,
        started_by: StartedBy::parse(&started_by).ok_or_else(inconsistent)?,
        automated,
        reach: Reach::parse(&reach).ok_or_else(inconsistent)?,
        ends_at,
        staff: StaffId::from_bytes(id16(staff)?),
        decided_at,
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
    // What a case names never changes, so it is read before the locks.
    type CaseNameRow = (String, Vec<u8>, Vec<u8>, Option<Vec<u8>>, String);
    let row: Option<CaseNameRow> = sqlx::query_as(
        "SELECT kind, author, content_id, post_id, started_by
         FROM moderation.cases WHERE case_id = $1",
    )
    .bind(&case_id[..])
    .fetch_optional(&mut *tx)
    .await?;
    let Some((kind, author, content_id, post_id, started_by)) = row else {
        return Err(Failure::refuse(Code::CaseNotFound, "No case has this id."));
    };
    let content = content(&kind, author, &content_id, post_id)?;
    let started_by =
        StartedBy::parse(&started_by).ok_or(Failure::Internal("a stored started_by is unknown"))?;
    refuse_outcome_family(started_by, &decision.ruling)?;
    refuse_delisting(&content, decision, "/delist_media")?;
    // An appeal decision locks the case row first and reads decision_of,
    // so a repeated decision or a closed case answers the repeat rule
    // before the publish step runs. A report decision locks the post id
    // or the comment's row first, as a report takes the post id.
    if decision.ruling.is_appeal() {
        sqlx::query("SELECT 1 FROM moderation.cases WHERE case_id = $1 FOR UPDATE")
            .bind(&case_id[..])
            .execute(&mut *tx)
            .await?;
        if let Some(earlier) = decision_of(&mut tx, case_id).await? {
            if earlier.staff == caller.staff() && earlier.decision == *decision {
                return Ok(Written::Existing(earlier));
            }
            return Err(Failure::refuse(
                Code::CaseClosed,
                "A moderator decided this case before, and it is closed.",
            ));
        }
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
        (Ruling::AppealUpheld, _) => {
            let comment_id = content
                .comment_id
                .ok_or(Failure::Internal("an appeal case names no comment"))?;
            let post_author = with.posts.lock_post(&mut tx, &content.post_id).await?;
            let gone = match post_author {
                None => true,
                Some(post_author) => {
                    let standings = with
                        .standing
                        .lock_standing(&mut tx, &[content.author, post_author])
                        .await?;
                    standings.contains(&Standing::Deleted)
                }
            };
            if gone {
                return Err(Failure::refuse(
                    Code::CannotPublish,
                    "The post or an account is gone: the comment can no longer \
                     be published. Reject the appeal instead.",
                ));
            }
            let published = with
                .comments
                .publish_on_appeal(&mut tx, &comment_id, &content.post_id, with.directory)
                .await?;
            if !published {
                return Err(Failure::refuse(
                    Code::CannotPublish,
                    "The comment can no longer be published: it was deleted, \
                     replaced, or comments are closed for the post. \
                     Reject the appeal instead.",
                ));
            }
            false
        }
        (Ruling::AppealRejected, _) => {
            let comment_id = content
                .comment_id
                .ok_or(Failure::Internal("an appeal case names no comment"))?;
            with.comments
                .set_appeal(&mut tx, &comment_id, "rejected")
                .await?;
            false
        }
    };
    // The delist list's rows after the post id and before the case row,
    // so the list holds the media if and only if the decision commits.
    if withheld && decision.ruling.delists_media() {
        with.delisting
            .delist_post_media(&mut tx, &content.post_id)
            .await?;
    }
    // A report decision takes the case row here, after the post id or
    // the comment's row. An appeal decision took it above.
    if !decision.ruling.is_appeal() {
        sqlx::query("SELECT 1 FROM moderation.cases WHERE case_id = $1 FOR UPDATE")
            .bind(&case_id[..])
            .execute(&mut *tx)
            .await?;
        if let Some(earlier) = decision_of(&mut tx, case_id).await? {
            if earlier.staff == caller.staff() && earlier.decision == *decision {
                return Ok(Written::Existing(earlier));
            }
            return Err(Failure::refuse(
                Code::CaseClosed,
                "A moderator decided this case before, and it is closed.",
            ));
        }
    }
    let decided_at =
        record_decision(&mut tx, caller, case_id, &content, decision, withheld).await?;
    log_decision(
        &mut tx,
        log,
        caller,
        case_id,
        withheld && decision.ruling.delists_media(),
    )
    .await?;
    tx.commit().await?;
    Ok(Written::New(decided_now(
        decision, withheld, started_by, caller, decided_at,
    )))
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
fn refuse_delisting(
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
/// withheld a post, [`CommentRemoved`] for one that withheld a comment,
/// and [`ReportDecided`] for each report that still names its reporter.
/// Returns when the hub recorded it. A decision of a case and a removal
/// on a complaint's reversal share it.
async fn record_decision(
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
    sqlx::query("UPDATE moderation.cases SET state = $2 WHERE case_id = $1")
        .bind(&case_id[..])
        .bind(CaseState::Closed.as_str())
        .execute(&mut **tx)
        .await?;
    let published = match (withheld, content.comment_id) {
        (false, _) => Ok(()),
        (true, None) => {
            let event = PostRemoved {
                case_id: hex(&case_id),
                post_id: content.post_id.to_text(),
                account: hex(content.author.as_bytes()),
                delist_media: decision.ruling.delists_media(),
            };
            ws_core::publish(tx, &event).await.map(drop)
        }
        (true, Some(_)) => {
            let event = CommentRemoved {
                case_id: hex(&case_id),
                writer: hex(content.author.as_bytes()),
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
async fn log_decision(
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

/// A decision that restricts content of its author, with what it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Statement {
    pub(crate) case_id: [u8; 16],
    pub(crate) content: Content,
    pub(crate) decided: Decided,
    pub(crate) complaint: Complaint,
    /// When a moderator reversed the decision on a complaint, if one did.
    pub(crate) reversed_at: Option<i64>,
}

/// A position in a list that runs newest first: a time and an id, the
/// list sorted by the first, then the second. An author's statements use
/// the decision's time and its case id, a reporter's reports the time
/// received and the report id.
pub(crate) type TimePosition = (i64, [u8; 16]);

/// Up to [`PAGE`] decisions that restrict content `author` wrote, after
/// `after`, newest first: a removal that withheld their post or comment.
/// A decision of no action restricts nothing, and a removal of content
/// that was gone before it restricted nothing the author had not removed
/// themselves.
/// Reads the decisions and the cases, never the reports, and writes
/// nothing.
pub(crate) async fn statements(
    pool: &PgPool,
    author: &AccountId,
    after: Option<TimePosition>,
) -> Result<Vec<Statement>, Failure> {
    // Kind, content id, post id and case id, then the columns of a
    // decision but `withheld`, which the query asks to be true.
    type StatementRow = (
        String,
        Vec<u8>,
        Option<Vec<u8>>,
        Vec<u8>,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        String,
        String,
        bool,
        String,
        Option<i64>,
        Vec<u8>,
        i64,
        bool,
    );
    let (decided_at, case_id) = after.unzip();
    let rows: Vec<StatementRow> = sqlx::query_as(
        "SELECT c.kind, c.content_id, c.post_id, d.case_id, d.outcome, d.ground, d.law, d.rule,
                d.explanation, d.started_by, d.automated, d.reach, d.ends_at, d.staff,
                d.decided_at, d.delist_media
         FROM moderation.decisions d JOIN moderation.cases c USING (case_id)
         WHERE c.author = $1 AND (d.withheld OR c.started_by = 'appeal')
           AND ($2::bigint IS NULL OR (d.decided_at, d.case_id) < ($2, $3))
         ORDER BY d.decided_at DESC, d.case_id DESC
         LIMIT $4",
    )
    .bind(&author.as_bytes()[..])
    .bind(decided_at)
    .bind(case_id.as_ref().map(|id| &id[..]))
    .bind(PAGE)
    .fetch_all(pool)
    .await?;
    let case_ids: Vec<Vec<u8>> = rows.iter().map(|row| row.3.clone()).collect();
    let reversed = reversals(pool, &case_ids).await?;
    let lodged = lodged(pool, Party::Author, author, case_ids).await?;
    rows.into_iter()
        .map(
            |(
                kind,
                content_id,
                post_id,
                case_id,
                outcome,
                ground,
                law,
                rule,
                explanation,
                started_by,
                automated,
                reach,
                ends_at,
                staff,
                decided_at,
                delist_media,
            )| {
                let is_appeal = started_by == StartedBy::Appeal.as_str();
                let complaint = if is_appeal {
                    Complaint::NotAvailable
                } else {
                    complaint(lodged.get(&case_id).cloned())
                };
                let reversed_at = reversed.get(&case_id).copied();
                Ok(Statement {
                    reversed_at,
                    case_id: id16(case_id)?,
                    content: content(&kind, author.as_bytes().to_vec(), &content_id, post_id)?,
                    complaint,
                    decided: decided((
                        outcome,
                        ground,
                        law,
                        rule,
                        explanation,
                        started_by,
                        automated,
                        reach,
                        ends_at,
                        staff,
                        decided_at,
                        delist_media,
                        true,
                    ))?,
                })
            },
        )
        .collect()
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
    /// When a complaint reversed it, if one did.
    pub(crate) reversed_at: Option<i64>,
    pub(crate) replaced_by: Option<Replacement>,
}

/// A report as its reporter reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OwnReport {
    pub(crate) received: Received,
    /// What the report named; its author is not the reporter's to read.
    pub(crate) content: Content,
    /// The decision of the report's case, or `None` while the case is
    /// open.
    pub(crate) decision: Option<OwnDecision>,
}

/// Up to [`PAGE`] reports `reporter` sent, after `after`, newest first,
/// each with the decision of its own case. Reads no other report, and
/// writes nothing.
pub(crate) async fn own_reports(
    pool: &PgPool,
    reporter: &AccountId,
    after: Option<TimePosition>,
) -> Result<Vec<OwnReport>, Failure> {
    // Report id, time received, case id, what the case names, then
    // outcome, ground, automated and time of the decision, if any.
    type OwnRow = (
        Vec<u8>,
        i64,
        Vec<u8>,
        String,
        Vec<u8>,
        Vec<u8>,
        Option<Vec<u8>>,
        Option<String>,
        Option<String>,
        Option<bool>,
        Option<i64>,
    );
    let (received_at, report_id) = after.unzip();
    let rows: Vec<OwnRow> = sqlx::query_as(
        "SELECT r.report_id, r.received_at, r.case_id,
                c.kind, c.author, c.content_id, c.post_id,
                d.outcome, d.ground, d.automated, d.decided_at
         FROM moderation.reports r JOIN moderation.cases c USING (case_id)
              LEFT JOIN moderation.decisions d USING (case_id)
         WHERE r.reporter = $1
           AND ($2::bigint IS NULL OR (r.received_at, r.report_id) < ($2, $3))
         ORDER BY r.received_at DESC, r.report_id DESC
         LIMIT $4",
    )
    .bind(&reporter.as_bytes()[..])
    .bind(received_at)
    .bind(report_id.as_ref().map(|id| &id[..]))
    .bind(PAGE)
    .fetch_all(pool)
    .await?;
    let case_ids: Vec<Vec<u8>> = rows.iter().map(|row| row.2.clone()).collect();
    let reversed = reversals(pool, &case_ids).await?;
    let replaced = replacements(pool, &case_ids).await?;
    let lodged = lodged(pool, Party::Reporter, reporter, case_ids).await?;
    let inconsistent = || Failure::Internal("a stored decision is inconsistent");
    rows.into_iter()
        .map(
            |(
                id,
                at,
                case_id,
                kind,
                author,
                content_id,
                post_id,
                outcome,
                ground,
                automated,
                decided_at,
            )| {
                let decision = match (outcome, automated, decided_at) {
                    (None, None, None) if ground.is_none() => None,
                    (Some(outcome), Some(automated), Some(at)) => Some(OwnDecision {
                        verdict: Verdict::parse(&outcome, ground)?,
                        automated,
                        decided_at: at,
                        complaint: complaint(lodged.get(&case_id).cloned()),
                        reversed_at: reversed.get(&case_id).copied(),
                        replaced_by: replaced.get(&case_id).copied(),
                    }),
                    _ => return Err(inconsistent()),
                };
                Ok(OwnReport {
                    received: received((id, at))?,
                    content: content(&kind, author, &content_id, post_id)?,
                    decision,
                })
            },
        )
        .collect()
}

/// The removal a reversal made in place of the decision of each of
/// `case_ids`, by case id; a decision no reversal replaced is left out.
/// Says nothing of who complained.
async fn replacements(
    pool: &PgPool,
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
    .fetch_all(pool)
    .await?;
    let removals: Vec<Vec<u8>> = rows.iter().map(|row| row.1.clone()).collect();
    let reversed = reversals(pool, &removals).await?;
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

/// A complaint the hub holds: its id and when the hub received it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Lodged {
    pub(crate) complaint_id: [u8; 16],
    pub(crate) received_at: i64,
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
/// `case_ids`, by case id, each with its decision once made.
async fn lodged(
    pool: &PgPool,
    party: Party,
    complainant: &AccountId,
    case_ids: Vec<Vec<u8>>,
) -> Result<HashMap<Vec<u8>, (Lodged, Option<ComplaintDecided>)>, Failure> {
    type Row = (
        Vec<u8>,
        Vec<u8>,
        i64,
        Option<String>,
        Option<String>,
        Option<Vec<u8>>,
        Option<bool>,
        Option<i64>,
    );
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT case_id, complaint_id, received_at, outcome, reasons, staff, same_moderator, decided_at
         FROM moderation.complaints
         WHERE party = $1 AND complainant = $2 AND case_id = ANY($3)",
    )
    .bind(party.as_str())
    .bind(&complainant.as_bytes()[..])
    .bind(case_ids)
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(|(case_id, id, received_at, o, r, s, m, d)| {
            let lodged = Lodged {
                complaint_id: id16(id)?,
                received_at,
            };
            Ok((case_id, (lodged, complaint_decided((o, r, s, m, d, None))?)))
        })
        .collect()
}

/// When a moderator reversed the decision of each of `case_ids` on a
/// complaint, by case id; a decision that stands is left out. Says
/// nothing of who complained.
async fn reversals(pool: &PgPool, case_ids: &[Vec<u8>]) -> Result<HashMap<Vec<u8>, i64>, Failure> {
    let rows: Vec<(Vec<u8>, i64)> = sqlx::query_as(
        "SELECT case_id, min(decided_at) FROM moderation.complaints
         WHERE outcome = 'reversed' AND case_id = ANY($1) GROUP BY case_id",
    )
    .bind(case_ids)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().collect())
}

/// The decision a complaint names, by what the complainant holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Contested {
    /// The case id of a statement of reasons: the author's complaint.
    Case([u8; 16]),
    /// The report id of the complainant's report: the reporter's
    /// complaint against the decision of its case.
    Report([u8; 16]),
}

/// Takes the complaint of `complainant` against the decision `contested`
/// names, or finds their earlier complaint against it. A decision that is
/// not the complainant's to contest is refused as one that does not exist.
pub(crate) async fn complain(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    complainant: &AccountId,
    contested: Contested,
    explanation: &str,
) -> Result<Written<Lodged>, Failure> {
    let mut tx = begin(pool).await?;
    lock_active(&mut tx, standing, complainant, &[]).await?;
    let (party, id, sql) = match contested {
        Contested::Case(case_id) => (
            Party::Author,
            case_id,
            "SELECT d.case_id
             FROM moderation.decisions d JOIN moderation.cases c USING (case_id)
             WHERE d.case_id = $1 AND c.author = $2 AND d.withheld",
        ),
        Contested::Report(report_id) => (
            Party::Reporter,
            report_id,
            "SELECT d.case_id
             FROM moderation.reports r JOIN moderation.decisions d USING (case_id)
             WHERE r.report_id = $1 AND r.reporter = $2",
        ),
    };
    let found: Option<Vec<u8>> = sqlx::query_scalar(sql)
        .bind(&id[..])
        .bind(&complainant.as_bytes()[..])
        .fetch_optional(&mut *tx)
        .await?;
    let Some(case_id) = found else {
        return Err(Failure::refuse(
            Code::DecisionNotFound,
            "No decision with this id is yours to complain about.",
        ));
    };
    let now = db_now(&mut tx).await?;
    let inserted: Option<(Vec<u8>, i64)> = sqlx::query_as(
        "INSERT INTO moderation.complaints
             (complaint_id, case_id, party, complainant, received_at, explanation, state)
         VALUES ($1, $2, $3, $4, $5, $6, 'open')
         ON CONFLICT (case_id, party, complainant) DO NOTHING
         RETURNING complaint_id, received_at",
    )
    .bind(&random_id()?[..])
    .bind(&case_id)
    .bind(party.as_str())
    .bind(&complainant.as_bytes()[..])
    .bind(now)
    .bind(explanation)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((id, received_at)) = inserted {
        tx.commit().await?;
        let complaint_id = id16(id)?;
        return Ok(Written::New(Lodged {
            complaint_id,
            received_at,
        }));
    }
    let earlier: Option<(Vec<u8>, i64)> = sqlx::query_as(
        "SELECT complaint_id, received_at FROM moderation.complaints
         WHERE case_id = $1 AND party = $2 AND complainant = $3",
    )
    .bind(&case_id)
    .bind(party.as_str())
    .bind(&complainant.as_bytes()[..])
    .fetch_optional(&mut *tx)
    .await?;
    let Some((id, received_at)) = earlier else {
        return Err(Failure::Internal(
            "a complaint conflicted with one that is gone",
        ));
    };
    let complaint_id = id16(id)?;
    Ok(Written::Existing(Lodged {
        complaint_id,
        received_at,
    }))
}

/// An open complaint as staff list it: its id, its case, who lodged it,
/// when, and its place in the order received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpenComplaint {
    pub(crate) complaint_id: [u8; 16],
    pub(crate) case_id: [u8; 16],
    pub(crate) party: Party,
    pub(crate) received_at: i64,
    pub(crate) seq: i64,
}

/// Up to [`PAGE`] open complaints after the seq `after`, oldest first.
pub(crate) async fn open_complaints(
    pool: &PgPool,
    after: Option<i64>,
) -> Result<Vec<OpenComplaint>, Failure> {
    // Complaint id, case id, party, time received and seq.
    type Row = (Vec<u8>, Vec<u8>, String, i64, i64);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT complaint_id, case_id, party, received_at, seq FROM moderation.complaints
         WHERE state = 'open' AND seq > $1 ORDER BY seq LIMIT $2",
    )
    .bind(after.unwrap_or(0))
    .bind(PAGE)
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(|(complaint_id, case_id, party, received_at, seq)| {
            Ok(OpenComplaint {
                complaint_id: id16(complaint_id)?,
                case_id: id16(case_id)?,
                party: Party::parse(&party)
                    .ok_or(Failure::Internal("a stored party is unknown"))?,
                received_at,
                seq,
            })
        })
        .collect()
}

/// What a moderator decides of a complaint, as the route checked it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ComplaintRuling {
    pub(crate) outcome: ComplaintOutcome,
    pub(crate) reasons: String,
    /// The removal of the post that a reversal of a reporter's complaint
    /// against no action makes, checked as a case's removal.
    pub(crate) removal: Option<Decision>,
}

/// Attempts of [`decide_complaint`]: one retries only when a report or a
/// decision of no action changed the post's open case between the read
/// and the post id lock, which a second attempt sees. After the last the
/// moderator is told to ask again.
const ATTEMPTS: usize = 3;

/// Decides the complaint `complaint_id` for `caller`, on one transaction:
/// for a reversal of the author's complaint lifts the case's withholding
/// of the post or the comment through `with`; for a reversal of a
/// reporter's complaint against no action removes the post or the
/// comment as a case's decision does (see
/// [`remove_on_reversal`]); then stores the decision and appends the
/// staff log entries, `complaint_decide` last. A reporter's complaint
/// against a removal is refused a reversal with `reversal_not_built`. If
/// the complaint is decided already, answers that decision when `caller`
/// sent the same one, and refuses with `complaint_decided` otherwise,
/// changing nothing, whatever the ruling would do to an open complaint.
/// Answers [`Failure::Busy`] when the post's open case changed on every
/// attempt.
pub(crate) async fn decide_complaint(
    pool: &PgPool,
    with: &Restrictions<'_>,
    log: &dyn StaffLog,
    caller: StaffCaller,
    complaint_id: [u8; 16],
    ruling: &ComplaintRuling,
) -> Result<Written<ComplaintDecided>, Failure> {
    for _ in 0..ATTEMPTS {
        let decided = decide_complaint_once(pool, with, log, caller, complaint_id, ruling).await?;
        if let Some(decided) = decided {
            return Ok(decided);
        }
    }
    Err(Failure::Busy)
}

/// One attempt of [`decide_complaint`], or `None` to try again.
async fn decide_complaint_once(
    pool: &PgPool,
    with: &Restrictions<'_>,
    log: &dyn StaffLog,
    caller: StaffCaller,
    complaint_id: [u8; 16],
    ruling: &ComplaintRuling,
) -> Result<Option<Written<ComplaintDecided>>, Failure> {
    let mut tx = begin(pool).await?;
    // What a complaint names never changes, so it is read before the locks.
    // Case id, party, the case's content, the moderator and outcome of its
    // decision, and whether the complaint is decided, which never changes
    // back.
    type Row = (
        Vec<u8>,
        String,
        String,
        Vec<u8>,
        Vec<u8>,
        Option<Vec<u8>>,
        Vec<u8>,
        String,
        bool,
    );
    let row: Option<Row> = sqlx::query_as(
        "SELECT k.case_id, k.party, c.kind, c.author, c.content_id, c.post_id, d.staff, d.outcome,
                k.state = 'decided'
         FROM moderation.complaints k JOIN moderation.decisions d USING (case_id)
              JOIN moderation.cases c USING (case_id)
         WHERE k.complaint_id = $1",
    )
    .bind(&complaint_id[..])
    .fetch_optional(&mut *tx)
    .await?;
    let Some((case_id, party, kind, author, content_id, post_id, first_staff, contested, decided)) =
        row
    else {
        return Err(Failure::refuse(
            Code::ComplaintNotFound,
            "No complaint has this id.",
        ));
    };
    let case_id = id16(case_id)?;
    let content = content(&kind, author, &content_id, post_id)?;
    let party = Party::parse(&party).ok_or(Failure::Internal("a stored party is unknown"))?;
    let contested =
        Outcome::parse(&contested).ok_or(Failure::Internal("a stored outcome is unknown"))?;
    // The post id or the comment's row before the case and complaint rows,
    // as a decision of a case takes it before the case row. A decision that does not commit
    // lifts and withholds nothing. A decided complaint goes straight to the
    // complaint row, which answers the repeat or refuses.
    let removal = match (ruling.outcome, party, contested, &ruling.removal) {
        _ if decided => None,
        (ComplaintOutcome::Upheld, _, _, None) => None,
        (ComplaintOutcome::Reversed, Party::Reporter, Outcome::Removed, _) => {
            return Err(Failure::refuse(
                Code::ReversalNotBuilt,
                "A reporter's complaint against a removal can only be upheld: reversing it \
                 changes the ground of a removal that stands, which this version does not build.",
            ));
        }
        (ComplaintOutcome::Reversed, Party::Reporter, Outcome::NoAction, removal) => {
            if let Some(removal) = removal {
                refuse_delisting(&content, removal, "/removal/delist_media")?;
            }
            let reversal = Reversal {
                complaint_id,
                case_id,
                content: &content,
                removal: removal.as_ref(),
            };
            match remove_on_reversal(&mut tx, with, caller, &reversal).await? {
                Removed::Now(removal) => Some(removal),
                Removed::Before => None,
                Removed::Changed => return Ok(None),
            }
        }
        // An author's complaint is always against a removal that withheld
        // the post or the comment.
        (ComplaintOutcome::Reversed, Party::Author, _, None) => {
            match content.comment_id {
                Some(comment_id) => with.comments.lift(&mut tx, &comment_id, case_id).await?,
                None => with.posts.lift(&mut tx, &content.post_id, case_id).await?,
            }
            None
        }
        (ComplaintOutcome::Upheld, _, _, Some(_))
        | (ComplaintOutcome::Reversed, Party::Author, _, Some(_)) => {
            return Err(Failure::invalid_decision(
                "/removal",
                "Only a reversal of a reporter's complaint against no action removes the content.",
            ));
        }
        (
            ComplaintOutcome::Reversed,
            Party::Reporter,
            Outcome::AppealUpheld | Outcome::AppealRejected,
            _,
        ) => {
            return Err(Failure::Internal(
                "a reporter's complaint against an appeal decision should not exist",
            ));
        }
    };
    /// The complainant and the decision columns of a locked complaint.
    type Locked = (
        Option<Vec<u8>>,
        Option<String>,
        Option<String>,
        Option<Vec<u8>>,
        Option<bool>,
        Option<i64>,
        Option<Vec<u8>>,
    );
    let (complainant, c_outcome, c_reasons, c_staff, c_same_mod, c_at, c_removal): Locked =
        sqlx::query_as(
            "SELECT k.complainant, k.outcome, k.reasons, k.staff, k.same_moderator, k.decided_at, r.case_id
             FROM moderation.complaints k
                  LEFT JOIN moderation.cases r ON r.complaint_id = k.complaint_id
             WHERE k.complaint_id = $1 FOR UPDATE OF k",
        )
        .bind(&complaint_id[..])
        .fetch_one(&mut *tx)
        .await?;
    let earlier: ComplaintDecidedRow = (c_outcome, c_reasons, c_staff, c_same_mod, c_at, c_removal);
    if let Some(earlier) = complaint_decided(earlier)? {
        let same_removal = match (earlier.removal_case, &ruling.removal) {
            (Some(case), Some(removal)) => decision_of(&mut tx, case)
                .await?
                .is_some_and(|made| made.decision == *removal),
            (None, None) => true,
            (Some(_), None) | (None, Some(_)) => false,
        };
        if earlier.staff == caller.staff()
            && earlier.outcome == ruling.outcome
            && earlier.reasons == ruling.reasons
            && same_removal
        {
            return Ok(Some(Written::Existing(earlier)));
        }
        return Err(Failure::refuse(
            Code::ComplaintDecided,
            "A moderator decided this complaint before.",
        ));
    }
    let same_moderator = first_staff == caller.staff().as_bytes();
    let decided_at: i64 = sqlx::query_scalar(
        "UPDATE moderation.complaints
         SET state = 'decided', outcome = $2, reasons = $3, staff = $4, same_moderator = $5,
             decided_at = floor(extract(epoch FROM now()))::bigint
         WHERE complaint_id = $1
         RETURNING decided_at",
    )
    .bind(&complaint_id[..])
    .bind(ruling.outcome.as_str())
    .bind(&ruling.reasons)
    .bind(&caller.staff().as_bytes()[..])
    .bind(same_moderator)
    .fetch_one(&mut *tx)
    .await?;
    if let Some(complainant) = &complainant {
        let event = ws_core::ComplaintDecided {
            complaint_id: hex(&complaint_id),
            complainant: hex(complainant),
        };
        ws_core::publish(&mut tx, &event)
            .await
            .map_err(|_| Failure::Internal("publishing an event failed"))?;
    }
    if let Some(made) = &removal {
        log_decision(&mut tx, log, caller, made.case_id, made.delisted).await?;
    }
    let entry = StaffLogEntry {
        action: StaffAction::ComplaintDecide,
        resource: StaffResource::Case(case_id),
    };
    log.append(&mut tx, caller, entry).await?;
    tx.commit().await?;
    Ok(Some(Written::New(ComplaintDecided {
        outcome: ruling.outcome,
        reasons: ruling.reasons.clone(),
        staff: caller.staff(),
        same_moderator,
        decided_at,
        removal_case: removal.map(|made| made.case_id),
    })))
}

/// A reversal of a reporter's complaint against a decision of no action.
struct Reversal<'a> {
    complaint_id: [u8; 16],
    /// The case whose decision of no action the complaint contests.
    case_id: [u8; 16],
    content: &'a Content,
    removal: Option<&'a Decision>,
}

/// A removal a reversal made, for its staff log entries.
struct Removal {
    case_id: [u8; 16],
    /// Whether it withheld the post and delists its media.
    delisted: bool,
}

/// What [`remove_on_reversal`] did.
enum Removed {
    /// It recorded the removal on this transaction, or found the one this
    /// complaint made before.
    Now(Removal),
    /// Another complaint reversed the decision and removed the post
    /// before, and that removal stands, so this reversal removes nothing.
    Before,
    /// The post's open case changed since it was read: try again.
    Changed,
}

/// Removes the post or the comment of a reversal as a decision of a case
/// removes it, on `tx`, before the complaint row: withholds it through
/// `with`; for a removal that withheld a post and delists media, lists
/// the media; then decides the content's open case with the removal, or
/// a new case closed at once, which names the complaint. Content that is
/// gone is withheld by nobody, and the removal stands with `withheld`
/// false.
///
/// The first reversal of a decision of no action names the removal, and
/// a later one does not: the content is removed already. Refuses with
/// `reversal_not_built` while another case's removal of the content
/// stands, and once the removal a complaint made on this decision was
/// reversed.
async fn remove_on_reversal(
    tx: &mut Transaction<'static, Postgres>,
    with: &Restrictions<'_>,
    caller: StaffCaller,
    reversal: &Reversal<'_>,
) -> Result<Removed, Failure> {
    let content = reversal.content;
    let (kind, content_id) = (
        content.kind().as_str(),
        &content.content_id().to_bytes()[..],
    );
    // The case the removal decides is needed before the post id or the
    // comment's row, which a withholding locks, so it is read first and
    // checked under the lock.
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
    let withheld = match (reversal.removal, content.comment_id) {
        (Some(_), Some(comment_id)) => with.comments.withhold(tx, &comment_id, case_id).await?,
        (Some(_), None) => with.posts.withhold(tx, &content.post_id, case_id).await?,
        (None, _) => false,
    };
    // A comment that is gone locks nothing in its withholding, so the
    // contested case's row puts two reversals that remove on the same
    // decision one after the other. A post id locks whatever became of
    // the post, and a reversal that names no removal makes none.
    if content.comment_id.is_some() && reversal.removal.is_some() {
        sqlx::query("SELECT 1 FROM moderation.cases WHERE case_id = $1 FOR UPDATE")
            .bind(&reversal.case_id[..])
            .execute(&mut **tx)
            .await?;
    }
    // The removal a complaint of the same case made, by which complaint,
    // and whether the author's complaint reversed it.
    let earlier: Option<(Vec<u8>, Vec<u8>, bool)> = sqlx::query_as(
        "SELECT r.case_id, r.complaint_id,
                EXISTS (SELECT FROM moderation.complaints a
                        WHERE a.case_id = r.case_id AND a.outcome = 'reversed')
         FROM moderation.cases r JOIN moderation.complaints k ON k.complaint_id = r.complaint_id
         WHERE k.case_id = $1",
    )
    .bind(&reversal.case_id[..])
    .fetch_optional(&mut **tx)
    .await?;
    let removal = match (earlier, reversal.removal) {
        (Some((made, by, _)), _) if by == reversal.complaint_id => {
            // A repeat: the complaint row shows what it decided.
            return Ok(Removed::Now(Removal {
                case_id: id16(made)?,
                delisted: false,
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
    // A removal that stands withholds the content already, and the posts
    // and the comments modules keep one withholding case per post or
    // comment, so this removal would withhold nothing and could stand
    // while that one is reversed and the content served.
    let stands: bool = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT FROM moderation.decisions d JOIN moderation.cases c USING (case_id)
             WHERE c.kind = $1 AND c.content_id = $2 AND d.withheld
               AND NOT EXISTS (SELECT FROM moderation.complaints k
                               WHERE k.case_id = d.case_id AND k.outcome = 'reversed'))",
    )
    .bind(kind)
    .bind(content_id)
    .fetch_one(&mut **tx)
    .await?;
    if stands {
        return Err(Failure::refuse(
            Code::ReversalNotBuilt,
            "Another case's removal withholds the content: reverse this complaint once that \
             removal is reversed, or uphold it.",
        ));
    }
    let delisted = withheld && removal.ruling.delists_media();
    if delisted {
        with.delisting
            .delist_post_media(tx, &content.post_id)
            .await?;
    }
    // The case row: the open case read above, still open, or a new one
    // when there was none and still is none.
    let locked: Option<Vec<u8>> = match open {
        Some(_) => {
            sqlx::query_scalar(
                "UPDATE moderation.cases SET complaint_id = $2
                 WHERE case_id = $1 AND state = 'open' RETURNING case_id",
            )
            .bind(&case_id[..])
            .bind(&reversal.complaint_id[..])
            .fetch_optional(&mut **tx)
            .await?
        }
        None => {
            sqlx::query_scalar(
                "INSERT INTO moderation.cases
                     (case_id, kind, author, content_id, post_id, state, opened_at, complaint_id)
                 VALUES ($1, $2, $3, $4, $5, $6, floor(extract(epoch FROM now()))::bigint, $7)
                 ON CONFLICT (kind, content_id) WHERE state = 'open' DO NOTHING
                 RETURNING case_id",
            )
            .bind(&case_id[..])
            .bind(kind)
            .bind(&content.author.as_bytes()[..])
            .bind(content_id)
            .bind(content.comment_id.map(|_| content.post_id.to_bytes()))
            .bind(CaseState::Open.as_str())
            .bind(&reversal.complaint_id[..])
            .fetch_optional(&mut **tx)
            .await?
        }
    };
    if locked.is_none() {
        return Ok(Removed::Changed);
    }
    record_decision(tx, caller, case_id, content, removal, withheld).await?;
    Ok(Removed::Now(Removal { case_id, delisted }))
}

/// Takes the appeal of `appellant` for the comment `comment_id`: checks
/// whether the account has an appealable comment, opens a case, marks the
/// comment and answers the case id. The 404 for every other comment tells
/// nothing about comments that are not the caller's own held ones. A
/// repeat by the same account answers the first case, unchanged.
pub(crate) async fn appeal(
    pool: &PgPool,
    comments: &dyn PublishedComments,
    standing: &dyn AccountStanding,
    appellant: &AccountId,
    comment_id: &ContentId,
) -> Result<Written<AppealReceived>, Failure> {
    let mut tx = begin(pool).await?;
    lock_active(&mut tx, standing, appellant, &[]).await?;
    let found = comments
        .appealable_comment(&mut tx, comment_id, appellant)
        .await?;
    let Some(info) = found else {
        return Err(Failure::refuse(
            Code::CommentNotFound,
            "No comment of this account in held or rephrase state has this id.",
        ));
    };
    let now = db_now(&mut tx).await?;
    let new_id = random_id()?;
    // One appeal per comment, ever: the unique index on (kind,
    // content_id) WHERE started_by = 'appeal' catches both open and
    // closed cases, so a second appeal answers the first unchanged.
    // DO NOTHING so the insert takes no row lock on the existing case,
    // which a concurrent decision holds in the other order.
    let case_id: Option<Vec<u8>> = sqlx::query_scalar(
        "INSERT INTO moderation.cases
             (case_id, kind, author, content_id, post_id, state, opened_at, started_by)
         VALUES ($1, 'comment', $2, $3, $4, 'open', $5, 'appeal')
         ON CONFLICT (kind, content_id) WHERE started_by = 'appeal'
         DO NOTHING
         RETURNING case_id",
    )
    .bind(&new_id[..])
    .bind(&appellant.as_bytes()[..])
    .bind(&comment_id.to_bytes()[..])
    .bind(&info.post_id.to_bytes()[..])
    .bind(now)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(case_id) = case_id {
        let case_id = id16(case_id)?;
        comments.set_appeal(&mut tx, comment_id, "open").await?;
        tx.commit().await?;
        Ok(Written::New(AppealReceived {
            case_id,
            received_at: now,
        }))
    } else {
        let row: (Vec<u8>, i64) = sqlx::query_as(
            "SELECT case_id, opened_at FROM moderation.cases
             WHERE kind = 'comment' AND content_id = $1 AND started_by = 'appeal'",
        )
        .bind(&comment_id.to_bytes()[..])
        .fetch_one(&mut *tx)
        .await?;
        let case_id = id16(row.0)?;
        Ok(Written::Existing(AppealReceived {
            case_id,
            received_at: row.1,
        }))
    }
}

/// An appeal the hub accepted: the case id and when.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AppealReceived {
    pub(crate) case_id: [u8; 16],
    pub(crate) received_at: i64,
}

/// Reports a page of the export holds.
pub(crate) const BATCH: i64 = 100;

/// The reports of `account` after the report id `after`, by report id, at
/// most [`BATCH`], each with what its case names.
pub(crate) async fn export_page(
    conn: &mut PgConnection,
    account: &AccountId,
    after: &[u8],
) -> Result<Vec<(ReportRow, Content)>, Failure> {
    // The columns of a report, then what the case names.
    type ExportRow = (
        Vec<u8>,
        i64,
        String,
        String,
        String,
        Option<String>,
        Option<String>,
        String,
        Vec<u8>,
        Vec<u8>,
        Option<Vec<u8>>,
    );
    let rows: Vec<ExportRow> = sqlx::query_as(
        "SELECT r.report_id, r.received_at, r.category, r.ground, r.explanation, r.name,
                    r.email, c.kind, c.author, c.content_id, c.post_id
             FROM moderation.reports r JOIN moderation.cases c USING (case_id)
             WHERE r.reporter = $1 AND r.report_id > $2
             ORDER BY r.report_id LIMIT $3",
    )
    .bind(&account.as_bytes()[..])
    .bind(after)
    .bind(BATCH)
    .fetch_all(&mut *conn)
    .await?;
    rows.into_iter()
        .map(
            |(
                id,
                at,
                category,
                ground,
                explanation,
                name,
                email,
                kind,
                author,
                content_id,
                post_id,
            )| {
                let named = content(&kind, author, &content_id, post_id)?;
                Ok(((id, at, category, ground, explanation, name, email), named))
            },
        )
        .collect()
}

/// The columns of a complaint as its complainant exports it: id, time,
/// party, text, the case id for the author or the report id for a
/// reporter, and the outcome, the reasons and the time of its decision.
pub(crate) type ComplaintRow = (
    Vec<u8>,
    i64,
    String,
    String,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<String>,
    Option<String>,
    Option<i64>,
);

/// The complaints of `account` after the complaint id `after`, by
/// complaint id, at most [`BATCH`]. A reporter's complaint names their
/// report, never the case.
pub(crate) async fn export_complaints(
    conn: &mut PgConnection,
    account: &AccountId,
    after: &[u8],
) -> Result<Vec<ComplaintRow>, Failure> {
    Ok(sqlx::query_as(
        "SELECT k.complaint_id, k.received_at, k.party, k.explanation,
                CASE WHEN k.party = 'author' THEN k.case_id END, r.report_id,
                k.outcome, k.reasons, k.decided_at
         FROM moderation.complaints k LEFT JOIN moderation.reports r
              ON k.party = 'reporter' AND r.case_id = k.case_id AND r.reporter = k.complainant
         WHERE k.complainant = $1 AND k.complaint_id > $2
         ORDER BY k.complaint_id LIMIT $3",
    )
    .bind(&account.as_bytes()[..])
    .bind(after)
    .bind(BATCH)
    .fetch_all(&mut *conn)
    .await?)
}

/// Takes the account off its reports and its complaints, in batches, each
/// its own transaction. They stay with their cases. A second run finds
/// nothing to change.
pub(crate) async fn unlink(pool: &PgPool, account: &AccountId) -> Result<(), Failure> {
    for sql in [
        "UPDATE moderation.reports SET reporter = NULL WHERE report_id IN (
             SELECT report_id FROM moderation.reports WHERE reporter = $1 LIMIT $2)",
        "UPDATE moderation.complaints SET complainant = NULL WHERE complaint_id IN (
             SELECT complaint_id FROM moderation.complaints WHERE complainant = $1 LIMIT $2)",
    ] {
        loop {
            let count = sqlx::query(sql)
                .bind(&account.as_bytes()[..])
                .bind(BATCH)
                .execute(pool)
                .await?
                .rows_affected();
            if count < BATCH.unsigned_abs() {
                break;
            }
        }
    }
    Ok(())
}
