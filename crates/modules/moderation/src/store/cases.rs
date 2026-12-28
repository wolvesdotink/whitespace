//! What staff read: the queue, a case, and the post, the comment, the story,
//! the profile, the page, the request or the messages a case names; and which stories the cases
//! still need.

use sqlx::postgres::PgRow;
use sqlx::{PgConnection, PgPool, Postgres, Row, Transaction};
use ws_core::{
    AccountStanding, CollaborationRequests, CommentStanding, HeldComment, HeldManifest, HeldPage,
    HeldPicture, HeldPost, HeldProfile, HeldRequest, HeldStory, LookupError, ManifestRecords,
    MatchedImage, PagePictures, PageWords, ProfileWords, PublishedComments, PublishedPages,
    PublishedPosts, PublishedProfiles, PublishedStories, RequestWords, StaffAction, StaffCaller,
    StaffId, StaffLog, StaffLogEntry, StaffResource,
};
use ws_protocol::{AccountId, ContentId};

use super::complaints::{ComplaintDecided, complaint_decided, left_to};
use super::crime::crime_reports;
use super::decisions::{Decided, account_ids, decision_of};
use super::earlier::{Earlier, earlier};
use super::known::matched;
use super::orders::{Which, orders};
use super::unfounded::{records, unfounded};
use super::{
    CaseMessage, Content, Named, PAGE, PageOf, PageSources, begin, case_content, content,
    content_columns, id16, messages, started_by,
};
use crate::error::{Code, Failure};
use crate::{
    CaseState, Category, CrimeReportView, Ground, OrderView, Party, ReporterRecord, StartedBy,
    Unfounded,
};

/// A case as the queue lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Queued {
    pub(crate) case_id: [u8; 16],
    pub(crate) content: Content,
    pub(crate) started_by: StartedBy,
    pub(crate) opened_at: i64,
    pub(crate) reports: i64,
    /// Each category its reports named once, the urgent ones first.
    pub(crate) categories: Vec<Category>,
    /// The earliest deadline of the orders that name the content, or
    /// [`NO_DEADLINE`] or [`NO_ORDER`].
    pub(crate) due: i64,
    pub(crate) urgent: bool,
    pub(crate) illegal: bool,
    pub(crate) seq: i64,
}

/// When a case is due that only orders without a deadline name: after every
/// deadline.
pub(crate) const NO_DEADLINE: i64 = i64::MAX - 1;

/// When a case is due that no order names: after every order.
pub(crate) const NO_ORDER: i64 = i64::MAX;

/// A position in the queue: when the case is due, whether it is urgent, since a
/// report of it names an urgent category or it has a known picture, whether a
/// report says `illegal`, and its seq. The queue sorts by the first, then by the
/// second, urgent before the rest, then by the third, `illegal` before the rest,
/// then by the fourth.
pub(crate) type Position = (i64, bool, bool, i64);

/// The position after every order and every urgent case.
pub(crate) const AFTER_URGENT: Position = (NO_ORDER, true, false, i64::MAX);

/// Up to [`PAGE`] open cases after `after`, in the queue's order, then how
/// many cases are open and how many of them are urgent.
pub(crate) async fn queue(
    pool: &PgPool,
    after: Option<Position>,
) -> Result<(Vec<Queued>, i64, i64), Failure> {
    let (due, urgent, illegal, seq) = after.unwrap_or((0, true, true, 0));
    let categories = Category::ALL.iter().filter(|c| c.urgent());
    // One statement, so the totals and the page agree. The totals give one
    // row also when the page is empty. Only the rows of the page read all
    // their reports.
    let rows = sqlx::query(
        "WITH queue AS MATERIALIZED (
             SELECT c.case_id, c.seq,
                    coalesce((SELECT min(coalesce(o.deadline_at, $6)) FROM moderation.ordered n
                              JOIN moderation.orders o USING (order_id)
                              WHERE n.case_id = c.case_id AND o.holds), $7) AS due,
                    EXISTS (SELECT FROM moderation.reports r
                            WHERE r.case_id = c.case_id AND r.category = ANY($1))
                        OR EXISTS (SELECT FROM moderation.known_images k
                                   WHERE k.case_id = c.case_id) AS urgent,
                    EXISTS (SELECT FROM moderation.reports r
                            WHERE r.case_id = c.case_id AND r.ground = 'illegal') AS illegal
             FROM moderation.cases c WHERE c.state = 'open')
         SELECT page.*, total.*
         FROM (SELECT count(*) AS open_cases, count(*) FILTER (WHERE urgent) AS urgent_cases
               FROM queue) total
              LEFT JOIN (
                  SELECT c.*, q.due, q.urgent, q.illegal, r.*
                  FROM (SELECT * FROM queue
                        WHERE (due, NOT urgent, NOT illegal, seq) > ($8, NOT $2, NOT $3, $4)
                        ORDER BY due, NOT urgent, NOT illegal, seq LIMIT $5) q
                       JOIN moderation.cases c ON c.case_id = q.case_id
                       CROSS JOIN LATERAL (
                           SELECT count(*) AS reports,
                                  coalesce(array_agg(DISTINCT category ORDER BY category), '{}')
                                      AS categories
                           FROM moderation.reports WHERE case_id = c.case_id) r) page ON true
         ORDER BY due, NOT urgent, NOT illegal, seq",
    )
    .bind(categories.map(|c| c.as_str()).collect::<Vec<_>>())
    .bind(urgent)
    .bind(illegal)
    .bind(seq)
    .bind(PAGE)
    .bind(NO_DEADLINE)
    .bind(NO_ORDER)
    .bind(due)
    .fetch_all(pool)
    .await?;
    let total = rows
        .first()
        .ok_or(Failure::Internal("the queue has no totals"))?;
    let cases = rows
        .iter()
        .filter(|row| !matches!(row.try_get::<Option<&[u8]>, _>("case_id"), Ok(None)))
        .map(|row| {
            let names: Vec<String> = row.try_get("categories")?;
            let categories: Option<Vec<_>> =
                names.iter().map(|name| Category::parse(name)).collect();
            let mut categories =
                categories.ok_or(Failure::Internal("a stored category is unknown"))?;
            categories.sort_by_key(|category| !category.urgent());
            Ok(Queued {
                case_id: id16(row.try_get("case_id")?)?,
                content: content(row)?,
                started_by: started_by(row)?,
                opened_at: row.try_get("opened_at")?,
                reports: row.try_get("reports")?,
                categories,
                due: row.try_get("due")?,
                urgent: row.try_get("urgent")?,
                illegal: row.try_get("illegal")?,
                seq: row.try_get("seq")?,
            })
        })
        .collect::<Result<_, Failure>>()?;
    Ok((
        cases,
        total.try_get("open_cases")?,
        total.try_get("urgent_cases")?,
    ))
}

/// A case with its reports, as a moderator reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Case {
    pub(crate) case_id: [u8; 16],
    pub(crate) content: Content,
    /// The handle the author has now, also a withheld one. `None` without a
    /// profile, without an author and once their account is deleted.
    pub(crate) author_handle: Option<String>,
    pub(crate) started_by: StartedBy,
    pub(crate) state: CaseState,
    pub(crate) opened_at: i64,
    pub(crate) reports: Vec<CaseReport>,
    pub(crate) decision: Option<Decided>,
    /// The complaints against the decision, without the complainant's
    /// account.
    pub(crate) complaints: Vec<CaseComplaint>,
    /// The other moderator who read the case last, and when, if within
    /// [`RECENT_SECS`] and since the decision of a closed case.
    pub(crate) read_by_other: Option<(StaffId, i64)>,
    /// What earlier decisions about the author count for: `None` unless a
    /// decision of this case can still act on their account.
    pub(crate) earlier: Option<Earlier>,
    /// The name of the author, if that is an organisation.
    pub(crate) author_organisation: Option<String>,
    /// The orders that name the content.
    pub(crate) orders: Vec<OrderView>,
    /// What moderators told the police.
    pub(crate) crime_reports: Vec<CrimeReportView>,
    /// The pictures of the content that a list of known pictures knows.
    pub(crate) known_images: Vec<MatchedImage>,
    /// See [`removals_by_owners`]; 0 for a closed case and an appeal.
    pub(crate) owner_removals: i64,
    /// Who decides the open complaints if the reader made the decision, see
    /// [`left_to`]. Empty if the reader may decide them.
    pub(crate) complaints_left_to: Vec<StaffId>,
}

/// How long a read by another moderator is worth telling: about as long as
/// one case may take to read and decide. An estimate, since nobody has
/// worked the queue yet.
const RECENT_SECS: i64 = 30 * 60;

/// A complaint as a moderator reads it in its case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CaseComplaint {
    pub(crate) complaint_id: [u8; 16],
    pub(crate) party: Party,
    pub(crate) received_at: i64,
    pub(crate) explanation: String,
    /// Whether it came with the code of a report without an account.
    pub(crate) without_account: bool,
    /// Whether the decision calls the complainant's report unfounded, and no
    /// complaint lifted that.
    pub(crate) unfounded: bool,
    pub(crate) decided: Option<ComplaintDecided>,
}

/// A report of a case, without the reporter's account or code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CaseReport {
    pub(crate) report_id: [u8; 16],
    pub(crate) received_at: i64,
    pub(crate) category: Category,
    pub(crate) ground: Ground,
    pub(crate) explanation: String,
    pub(crate) contact: Option<(String, String)>,
    /// Whether its reporter had no account.
    pub(crate) without_account: bool,
    /// What the decision said of it, if it is manifestly unfounded.
    pub(crate) unfounded: Option<Unfounded>,
    /// See [`records`]; `None` unless the case is open.
    pub(crate) reporter: Option<ReporterRecord>,
}

/// The report a row of `moderation.reports` holds.
pub(super) fn case_report(row: &PgRow) -> Result<CaseReport, Failure> {
    let name: Option<String> = row.try_get("name")?;
    Ok(CaseReport {
        report_id: id16(row.try_get("report_id")?)?,
        received_at: row.try_get("received_at")?,
        category: Category::parse(row.try_get("category")?)
            .ok_or(Failure::Internal("a stored category is unknown"))?,
        ground: Ground::parse(row.try_get("ground")?)
            .ok_or(Failure::Internal("a stored ground is unknown"))?,
        explanation: row.try_get("explanation")?,
        contact: name.zip(row.try_get("email")?),
        without_account: row.try_get("without_account")?,
        unfounded: unfounded(row)?,
        reporter: None,
    })
}

/// The case `case_id` with its reports, oldest first, or `None`. Writes
/// the entry `case_read` with `caller` to the staff log in the same
/// transaction, so the read is answered only once its entry committed.
pub(crate) async fn read_case(
    pool: &PgPool,
    log: &dyn StaffLog,
    (profiles, organisations): (&dyn PublishedProfiles, &dyn PublishedPages),
    standing: &dyn AccountStanding,
    caller: StaffCaller,
    case_id: [u8; 16],
) -> Result<Option<Case>, Failure> {
    let mut tx = begin(pool).await?;
    let row = sqlx::query(concat!(
        "SELECT ",
        content_columns!(),
        ", c.started_by, c.state, c.opened_at FROM moderation.cases c WHERE c.case_id = $1"
    ))
    .bind(&case_id[..])
    .fetch_optional(&mut *tx)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let reports = sqlx::query(
        "SELECT report_id, received_at, category, ground, explanation, name, email,
                unfounded, set_aside_until, unfounded_lifted_at, code_digest IS NOT NULL AS without_account
         FROM moderation.reports WHERE case_id = $1 ORDER BY seq",
    )
    .bind(&case_id[..])
    .fetch_all(&mut *tx)
    .await?;
    let entry = case_read(case_id);
    let mut case = Case {
        case_id,
        content: content(&row)?,
        author_handle: None,
        started_by: started_by(&row)?,
        state: CaseState::parse(row.try_get("state")?)
            .ok_or(Failure::Internal("a stored state is unknown"))?,
        opened_at: row.try_get("opened_at")?,
        reports: reports.iter().map(case_report).collect::<Result<_, _>>()?,
        decision: decision_of(&mut tx, case_id).await?,
        complaints: complaints_of(&mut tx, case_id).await?,
        read_by_other: None,
        earlier: None,
        author_organisation: None,
        orders: orders(&mut tx, Which::OfCase(&case_id)).await?,
        crime_reports: crime_reports(&mut tx, case_id).await?,
        known_images: matched(&mut tx, case_id).await?,
        owner_removals: 0,
        complaints_left_to: Vec::new(),
    };
    if let Some(author) = case.content.author
        && standing.deleted(&mut tx, &[author]).await?.is_empty()
    {
        let held = profiles.held_profile(&mut tx, &author, None).await?;
        case.author_handle = held.map(|held| held.words.handle);
        let held = organisations.held_page(&mut tx, author.as_bytes());
        case.author_organisation = held.await?.map(|held| held.words.name);
    }
    if case.state == CaseState::Open && case.started_by != StartedBy::Appeal {
        let mut records = records(&mut tx, case_id).await?;
        for report in &mut case.reports {
            report.reporter = records.remove(&report.report_id);
        }
        let of_person = case.author_organisation.is_none();
        if of_person && case.content.author.is_some() {
            case.earlier = Some(earlier(&mut tx, case_id).await?);
        }
        let publisher = match (&case.content.named, case.content.author) {
            (Named::Page { of, id, .. }, _) => match of {
                PageOf::Organisation => Some(AccountId::from_bytes(*id)),
                PageOf::Project => None,
            },
            (_, author) => author,
        };
        if let Some(publisher) = publisher {
            let owners = organisations.owners(&mut tx, publisher.as_bytes()).await?;
            let owners = match case.content.author {
                Some(author) if of_person => vec![author],
                Some(_) | None => owners,
            };
            case.owner_removals = removals_by_owners(&mut tx, case_id, &publisher, &owners).await?;
        }
    }
    log.append(&mut tx, caller, entry).await?;
    let reader = caller.staff();
    case.read_by_other = log
        .last_by_other(&mut tx, reader, entry, StaffAction::CaseDecide, RECENT_SECS)
        .await?;
    let own = case.decision.as_ref().is_some_and(|d| d.staff == reader);
    if own && case.complaints.iter().any(|k| k.decided.is_none()) {
        case.complaints_left_to = left_to(&mut tx, log, caller).await?;
    }
    tx.commit().await?;
    Ok(Some(case))
}

/// How many removals that stand withheld what an organisation with an account
/// of its own published: `publisher`, or one that somebody of `owners` owned
/// then. Without the case `case_id`, and for as long as a removal can be
/// contested, after which the module forgets the owners. No measure rests on
/// it: a moderator reads it, so that nobody collects removals through several
/// organisations unseen.
async fn removals_by_owners(
    conn: &mut PgConnection,
    case_id: [u8; 16],
    publisher: &AccountId,
    owners: &[AccountId],
) -> Result<i64, Failure> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM moderation.decisions d JOIN moderation.cases c USING (case_id)
         WHERE d.owners <> '{}' AND d.case_id <> $1
           AND (d.owners && $2 OR c.author = $3 OR c.organisation = $3)
           AND NOT EXISTS (SELECT FROM moderation.reversals k
                           WHERE k.case_id = d.case_id)",
    )
    .bind(&case_id[..])
    .bind(account_ids(owners))
    .bind(&publisher.as_bytes()[..])
    .fetch_one(conn)
    .await?)
}

fn case_read(case_id: [u8; 16]) -> StaffLogEntry {
    StaffLogEntry {
        action: StaffAction::CaseRead,
        resource: StaffResource::Case(case_id),
    }
}

/// How long after someone's `case_read` their read of the case's content
/// belongs to the same opening. The page asks for the content once it has the
/// case, and a minute leaves room for a slow connection.
const SAME_OPENING_SECS: i64 = 60;

/// Nobody's staff id, since ids are random: leaving it out leaves out no one.
const NOBODY: StaffId = StaffId::from_bytes([0; 16]);

/// Commits a read of the case's content with an entry `case_read` for
/// `caller`, unless the last such entry of the case is theirs, at most
/// [`SAME_OPENING_SECS`] old and written since the decision. That entry has
/// committed, so of two reads at the same moment both write one.
async fn commit_read(
    mut tx: Transaction<'static, Postgres>,
    log: &dyn StaffLog,
    caller: StaffCaller,
    case_id: [u8; 16],
) -> Result<(), Failure> {
    let entry = case_read(case_id);
    let decided = StaffAction::CaseDecide;
    let last = log
        .last_by_other(&mut tx, NOBODY, entry, decided, SAME_OPENING_SECS)
        .await?;
    if last.is_none_or(|(staff, _)| staff != caller.staff()) {
        log.append(&mut tx, caller, entry).await?;
    }
    Ok(tx.commit().await?)
}

/// The post the case `case_id` names, with its author, as the posts module
/// holds it now with its manifest from `manifests`, each `None` when it is
/// gone. The post of a deleted account is gone. Writes the entry `case_read`
/// as [`read_case_comment`] does. Refuses an unknown case with
/// `case_not_found` and a case of other content with `post_not_found`, also
/// one of a comment, whose post is not what it is about, and then writes
/// nothing.
pub(crate) async fn read_case_post(
    pool: &PgPool,
    log: &dyn StaffLog,
    (posts, manifests): (&dyn PublishedPosts, &dyn ManifestRecords),
    standing: &dyn AccountStanding,
    caller: StaffCaller,
    case_id: [u8; 16],
) -> Result<(Option<AccountId>, Option<HeldPost>), Failure> {
    let mut tx = begin(pool).await?;
    let (content, _) = case_content(&mut tx, case_id).await?;
    let post_id = match content.named {
        Named::Post(post_id) => post_id,
        Named::Comment { .. }
        | Named::Story(_)
        | Named::Profile(_)
        | Named::Page { .. }
        | Named::Request { .. }
        | Named::Messages(_) => {
            return Err(Failure::refuse(
                Code::PostNotFound,
                "The case is about no post.",
            ));
        }
    };
    let held = match content.author {
        Some(author) if standing.deleted(&mut tx, &[author]).await?.is_empty() => {
            posts.held_post(&mut tx, &post_id, manifests).await?
        }
        Some(_) | None => None,
    };
    commit_read(tx, log, caller, case_id).await?;
    Ok((content.author, held))
}

/// The comment the case `case_id` names, with its writer, as the comments
/// module holds it now, each `None` when it is gone. The comment of a
/// deleted account is gone. One that its writer can appeal is answered for an appeal alone.
/// Writes the entry `case_read` in the same transaction unless the same
/// opening of the case wrote it, see [`commit_read`]. Refuses an unknown case
/// with `case_not_found` and a case of other content with `comment_not_found`,
/// and then writes nothing.
pub(crate) async fn read_case_comment(
    pool: &PgPool,
    log: &dyn StaffLog,
    comments: &dyn PublishedComments,
    standing: &dyn AccountStanding,
    caller: StaffCaller,
    case_id: [u8; 16],
) -> Result<(Option<AccountId>, Option<HeldComment>), Failure> {
    let mut tx = begin(pool).await?;
    let (content, started_by) = case_content(&mut tx, case_id).await?;
    let comment_id = match content.named {
        Named::Comment { comment_id, .. } => comment_id,
        Named::Post(_)
        | Named::Story(_)
        | Named::Profile(_)
        | Named::Page { .. }
        | Named::Request { .. }
        | Named::Messages(_) => {
            return Err(Failure::refuse(
                Code::CommentNotFound,
                "The case names no comment.",
            ));
        }
    };
    let of_appeal = started_by == StartedBy::Appeal;
    let held = match content.author {
        Some(writer) if standing.deleted(&mut tx, &[writer]).await?.is_empty() => comments
            .held_comment(&mut tx, &comment_id)
            .await?
            .filter(|held| match held.standing {
                CommentStanding::Published
                | CommentStanding::Hidden
                | CommentStanding::Withheld
                | CommentStanding::Deleted => true,
                CommentStanding::Held
                | CommentStanding::Rephrase
                | CommentStanding::Unreviewable => of_appeal,
            }),
        Some(_) | None => None,
    };
    commit_read(tx, log, caller, case_id).await?;
    Ok((content.author, held))
}

/// A story as the hub holds it, and the opening of its mention while it stands.
pub(crate) type MentioningStory = (HeldStory, Option<Vec<u8>>);

/// The story the case `case_id` names, with its author, as the stories
/// module holds it now, each `None` when it is gone. The story of a deleted
/// account is gone. Writes the entry `case_read` as [`read_case_comment`]
/// does. Refuses an unknown case with `case_not_found` and a case of other
/// content with `story_not_found`, and then writes nothing.
pub(crate) async fn read_case_story(
    pool: &PgPool,
    log: &dyn StaffLog,
    stories: &dyn PublishedStories,
    standing: &dyn AccountStanding,
    caller: StaffCaller,
    case_id: [u8; 16],
) -> Result<(Option<AccountId>, Option<MentioningStory>), Failure> {
    let mut tx = begin(pool).await?;
    let (content, _) = case_content(&mut tx, case_id).await?;
    let story_id = match content.named {
        Named::Story(story_id) => story_id,
        Named::Post(_)
        | Named::Comment { .. }
        | Named::Profile(_)
        | Named::Page { .. }
        | Named::Request { .. }
        | Named::Messages(_) => {
            return Err(Failure::refuse(
                Code::StoryNotFound,
                "The case names no story.",
            ));
        }
    };
    let held = match content.author {
        Some(author) if standing.deleted(&mut tx, &[author]).await?.is_empty() => {
            match stories.held_story(&mut tx, &story_id).await? {
                Some(held) => Some((held, stories.mention(&mut tx, &story_id).await?)),
                None => None,
            }
        }
        Some(_) | None => None,
    };
    commit_read(tx, log, caller, case_id).await?;
    Ok((content.author, held))
}

/// The manifest of the post or the story the case `case_id` is about, `None`
/// for one without, when it is gone and for a case of other content, and for a
/// profile or a page the picture the case is about and the one it has now.
/// Writes the entry `case_read` as [`read_case_comment`] does: a player reads a
/// video in many pieces.
pub(crate) async fn read_case_media(
    pool: &PgPool,
    log: &dyn StaffLog,
    (posts, stories, manifests): (
        &dyn PublishedPosts,
        &dyn PublishedStories,
        &dyn ManifestRecords,
    ),
    pictures: Option<&dyn PagePictures>,
    standing: &dyn AccountStanding,
    caller: StaffCaller,
    case_id: [u8; 16],
) -> Result<(Option<HeldManifest>, CasePictures), Failure> {
    let mut tx = begin(pool).await?;
    let (content, _) = case_content(&mut tx, case_id).await?;
    let author: Vec<AccountId> = content.author.into_iter().collect();
    let gone = author.is_empty() || !standing.deleted(&mut tx, &author).await?.is_empty();
    let page = match (&content.named, author.first()) {
        (Named::Page { id, .. }, _) => Some(AccountId::from_bytes(*id)),
        (Named::Profile(_), Some(account)) if !gone => Some(*account),
        _ => None,
    };
    let held = match page {
        Some(page) => pictures_of(&mut tx, pictures, &page, content.picture).await?,
        None => CasePictures::default(),
    };
    let manifest = match content.named {
        _ if gone => None,
        Named::Post(id) => {
            let held = posts.held_post(&mut tx, &id, manifests).await?;
            held.and_then(|held| held.manifest)
        }
        Named::Story(id) => {
            let held = stories.held_story(&mut tx, &id).await?;
            held.and_then(|held| held.manifest)
        }
        Named::Comment { .. }
        | Named::Profile(_)
        | Named::Page { .. }
        | Named::Request { .. }
        | Named::Messages(_) => None,
    };
    commit_read(tx, log, caller, case_id).await?;
    Ok((manifest, held))
}

/// The picture a case is about, and the one its page has now, also a removed
/// one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CasePictures {
    pub(crate) reported: Option<ContentId>,
    pub(crate) now: Option<HeldPicture>,
}

impl CasePictures {
    /// Whether `picture` is one of the two.
    pub(crate) fn hold(&self, picture: &ContentId) -> bool {
        self.reported.as_ref() == Some(picture)
            || self.now.is_some_and(|now| now.picture == *picture)
    }
}

async fn pictures_of(
    conn: &mut PgConnection,
    pictures: Option<&dyn PagePictures>,
    page: &AccountId,
    reported: Option<ContentId>,
) -> Result<CasePictures, Failure> {
    let held = match pictures {
        Some(pictures) => pictures.held(conn, &[*page]).await?,
        None => Vec::new(),
    };
    Ok(CasePictures {
        reported,
        now: held.into_iter().next(),
    })
}

/// What a moderator reads of the profile a case names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CaseProfile {
    pub(crate) account: Option<AccountId>,
    /// The words the case is about, `None` for a deleted account.
    pub(crate) reported: Option<ProfileWords>,
    /// The profile now, `None` when there is none.
    pub(crate) now: Option<HeldProfile>,
    pub(crate) pictures: CasePictures,
}

/// The words and the picture the case `case_id` is about, and the profile as
/// the hub holds it now. All of a deleted account are gone, also before
/// [`unlink`](super::unlink) ran. Writes the entry `case_read` as
/// [`read_case_comment`] does. Refuses an unknown case with
/// `case_not_found` and a case of other content with `profile_not_found`,
/// and then writes nothing.
pub(crate) async fn read_case_profile(
    pool: &PgPool,
    log: &dyn StaffLog,
    (profiles, pictures): (&dyn PublishedProfiles, Option<&dyn PagePictures>),
    standing: &dyn AccountStanding,
    caller: StaffCaller,
    case_id: [u8; 16],
) -> Result<CaseProfile, Failure> {
    let mut tx = begin(pool).await?;
    let (content, _) = case_content(&mut tx, case_id).await?;
    let words = match content.named {
        Named::Profile(words) => words,
        Named::Post(_)
        | Named::Comment { .. }
        | Named::Story(_)
        | Named::Page { .. }
        | Named::Request { .. }
        | Named::Messages(_) => {
            return Err(Failure::refuse(
                Code::ProfileNotFound,
                "The case names no profile.",
            ));
        }
    };
    let (reported, now, pictures) = match content.author {
        Some(account) if standing.deleted(&mut tx, &[account]).await?.is_empty() => {
            let now = profiles.held_profile(&mut tx, &account, words.as_ref());
            let now = now.await?;
            let pictures = pictures_of(&mut tx, pictures, &account, content.picture).await?;
            (words, now, pictures)
        }
        Some(_) | None => (None, None, CasePictures::default()),
    };
    commit_read(tx, log, caller, case_id).await?;
    Ok(CaseProfile {
        account: content.author,
        reported,
        now,
        pictures,
    })
}

/// The id of the organisation or the project, as `of` says, the case `case_id`
/// is about, the words the case is about, the page as its module holds it
/// now, `None` once it closed, and its pictures. Writes the entry `case_read` as [`read_case_comment`] does.
/// Refuses an unknown case with `case_not_found` and a case of other content
/// with `organisation_not_found` or `project_not_found`, and then writes
/// nothing.
pub(crate) async fn read_case_page(
    pool: &PgPool,
    log: &dyn StaffLog,
    (sources, of): (PageSources<'_>, PageOf),
    pictures: Option<&dyn PagePictures>,
    caller: StaffCaller,
    case_id: [u8; 16],
) -> Result<([u8; 16], PageWords, Option<HeldPage>, CasePictures), Failure> {
    let mut tx = begin(pool).await?;
    let (content, _) = case_content(&mut tx, case_id).await?;
    let (id, reported) = match content.named {
        Named::Page {
            of: named,
            id,
            words,
        } if named == of => (id, words),
        Named::Page { .. }
        | Named::Post(_)
        | Named::Comment { .. }
        | Named::Story(_)
        | Named::Profile(_)
        | Named::Request { .. }
        | Named::Messages(_) => {
            return Err(match of {
                PageOf::Organisation => Failure::refuse(
                    Code::OrganisationNotFound,
                    "The case names no organisation.",
                ),
                PageOf::Project => {
                    Failure::refuse(Code::ProjectNotFound, "The case names no project.")
                }
            });
        }
    };
    let now = sources.of(of).held_page(&mut tx, &id).await?;
    let page = AccountId::from_bytes(id);
    let pictures = pictures_of(&mut tx, pictures, &page, content.picture).await?;
    commit_read(tx, log, caller, case_id).await?;
    Ok((id, reported, now, pictures))
}

/// The id of the request to work together the case `case_id` is about, the words
/// the case is about, which are gone with the account of who wrote them, and
/// the request as the collaborations module holds it now, `None` once it is
/// gone. Writes the entry `case_read` as [`read_case_comment`] does. Refuses an
/// unknown case with `case_not_found` and a case of other content with
/// `request_not_found`, and then writes nothing.
pub(crate) async fn read_case_request(
    pool: &PgPool,
    log: &dyn StaffLog,
    requests: &dyn CollaborationRequests,
    standing: &dyn AccountStanding,
    caller: StaffCaller,
    case_id: [u8; 16],
) -> Result<([u8; 16], Option<RequestWords>, Option<HeldRequest>), Failure> {
    let mut tx = begin(pool).await?;
    let (content, _) = case_content(&mut tx, case_id).await?;
    let (id, words) = match content.named {
        Named::Request { id, words } => (id, words),
        Named::Post(_)
        | Named::Comment { .. }
        | Named::Story(_)
        | Named::Profile(_)
        | Named::Page { .. }
        | Named::Messages(_) => {
            return Err(Failure::refuse(
                Code::RequestNotFound,
                "The case names no request to work together.",
            ));
        }
    };
    let (reported, now) = match content.author {
        Some(author) if standing.deleted(&mut tx, &[author]).await?.is_empty() => {
            (words, requests.held_request(&mut tx, &id, &author).await?)
        }
        Some(_) | None => (None, None),
    };
    commit_read(tx, log, caller, case_id).await?;
    Ok((id, reported, now))
}

/// The account that sent the messages the case `case_id` is about, and the
/// messages, without those of a deleted account, also before
/// [`unlink`](super::unlink) ran. Writes the entry `case_read` as
/// [`read_case_comment`] does. Refuses an unknown case with `case_not_found`
/// and a case of other content with `messages_not_found`, and then writes
/// nothing.
pub(crate) async fn read_case_messages(
    pool: &PgPool,
    log: &dyn StaffLog,
    standing: &dyn AccountStanding,
    caller: StaffCaller,
    case_id: [u8; 16],
) -> Result<(Option<AccountId>, Vec<CaseMessage>), Failure> {
    let mut tx = begin(pool).await?;
    let (content, _) = case_content(&mut tx, case_id).await?;
    if !matches!(content.named, Named::Messages(_)) {
        return Err(Failure::refuse(
            Code::MessagesNotFound,
            "The case names no messages.",
        ));
    }
    let messages = match content.author {
        Some(sender) if standing.deleted(&mut tx, &[sender]).await?.is_empty() => {
            messages::of_case(&mut tx, case_id).await?
        }
        Some(_) | None => Vec::new(),
    };
    commit_read(tx, log, caller, case_id).await?;
    Ok((content.author, messages))
}

/// How long a decided case still needs its story or its messages and, at least, its
/// reporters' contact data: article 20(1) of the Digital Services Act gives a
/// complainant at least six months, and no six months are longer than 184
/// days.
pub(crate) const COMPLAINT_DAYS: u32 = 184;
pub(super) const COMPLAINT_SECS: i64 = COMPLAINT_DAYS as i64 * 86_400;

/// Whether the case `c` with the decision `d` still needs its content, with
/// [`COMPLAINT_SECS`] as `$2` and whether the author deleted it as `$3`.
macro_rules! still_needed {
    () => {
        "(d.case_id IS NULL
          OR (d.untold OR coalesce(d.told_at, d.decided_at)
                 > floor(extract(epoch FROM now()))::bigint - $2)
             AND (NOT $3 OR d.outcome = 'removed'
                  AND NOT EXISTS (SELECT FROM moderation.reversals k
                                  WHERE k.case_id = c.case_id))
          OR EXISTS (SELECT FROM moderation.complaints k
                     WHERE k.case_id = c.case_id AND k.state = 'open'))"
    };
}

/// For [`ws_core::ContentCases::needed_pictures`].
pub(crate) async fn needed_pictures(
    conn: &mut PgConnection,
    pictures: &[ContentId],
) -> Result<Vec<ContentId>, LookupError> {
    let ids: Vec<Vec<u8>> = pictures.iter().map(|id| id.to_bytes().to_vec()).collect();
    let needed: Vec<Vec<u8>> = sqlx::query_scalar(concat!(
        "SELECT DISTINCT c.picture
         FROM moderation.cases c LEFT JOIN moderation.decisions d USING (case_id)
         WHERE c.picture = ANY($1) AND ",
        still_needed!()
    ))
    .bind(&ids)
    .bind(COMPLAINT_SECS)
    .bind(true)
    .fetch_all(conn)
    .await?;
    let needed = needed.iter().map(|id| ContentId::from_bytes(id));
    needed
        .collect::<Result<_, _>>()
        .map_err(|_| LookupError::Internal("a stored id does not parse"))
}

/// For [`ws_core::ContentCases::needed`].
pub(crate) async fn needed(
    conn: &mut PgConnection,
    content_ids: &[ContentId],
    deleted: bool,
) -> Result<Vec<(ContentId, [u8; 16])>, LookupError> {
    let ids: Vec<Vec<u8>> = content_ids
        .iter()
        .map(|id| id.to_bytes().to_vec())
        .collect();
    let needed: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(concat!(
        "SELECT DISTINCT ON (c.content_id) c.content_id, c.case_id
         FROM moderation.cases c LEFT JOIN moderation.decisions d USING (case_id)
         WHERE c.kind IN ('post', 'comment', 'story') AND c.content_id = ANY($1) AND ",
        still_needed!()
    ))
    .bind(&ids)
    .bind(COMPLAINT_SECS)
    .bind(deleted)
    .fetch_all(conn)
    .await?;
    needed
        .into_iter()
        .map(|(content, case)| Some((ContentId::from_bytes(&content).ok()?, case.try_into().ok()?)))
        .collect::<Option<_>>()
        .ok_or(LookupError::Internal("a stored id does not parse"))
}

/// For [`ws_core::ContentCases::story_removed`].
pub(crate) async fn story_removed(
    conn: &mut PgConnection,
    story: &ContentId,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT FROM moderation.decisions d JOIN moderation.cases c USING (case_id)
             WHERE c.kind = 'story' AND c.content_id = $1
               AND d.outcome = 'removed'
               AND NOT EXISTS (SELECT FROM moderation.reversals k
                               WHERE k.case_id = d.case_id))",
    )
    .bind(story.to_bytes())
    .fetch_one(conn)
    .await
}

/// For [`ws_core::ContentCases::removed_for_good`].
pub(crate) async fn removed_for_good(
    conn: &mut PgConnection,
    content: &ContentId,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT FROM moderation.cases c JOIN moderation.decisions d USING (case_id)
                  JOIN moderation.complaints k USING (case_id)
             WHERE c.kind IN ('post', 'story') AND c.content_id = $1
               AND d.outcome = 'removed' AND k.party = 'author' AND k.outcome = 'upheld'
               AND NOT EXISTS (SELECT FROM moderation.reversals r WHERE r.case_id = d.case_id))",
    )
    .bind(content.to_bytes())
    .fetch_one(conn)
    .await
}

/// The complaints against the decision of `case_id`, in the order
/// received, each with its decision once a moderator made it.
async fn complaints_of(
    conn: &mut PgConnection,
    case_id: [u8; 16],
) -> Result<Vec<CaseComplaint>, Failure> {
    let rows = sqlx::query(
        "SELECT k.complaint_id, k.party, k.received_at, k.explanation, k.outcome, k.reasons,
                k.staff, k.same_moderator, k.decided_at,
                k.code_digest IS NOT NULL AS without_account, r.case_id AS removal_case,
                k.party = 'reporter' AND EXISTS (
                    SELECT FROM moderation.reports o
                    WHERE o.case_id = k.case_id AND o.reporter = k.complainant
                      AND o.unfounded IS NOT NULL AND o.unfounded_lifted_at IS NULL) AS unfounded
         FROM moderation.complaints k
              LEFT JOIN moderation.cases r ON r.complaint_id = k.complaint_id
         WHERE k.case_id = $1 ORDER BY k.seq",
    )
    .bind(&case_id[..])
    .fetch_all(conn)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(CaseComplaint {
                complaint_id: id16(row.try_get("complaint_id")?)?,
                party: Party::parse(row.try_get("party")?)
                    .ok_or(Failure::Internal("a stored party is unknown"))?,
                received_at: row.try_get("received_at")?,
                explanation: row.try_get("explanation")?,
                without_account: row.try_get("without_account")?,
                unfounded: row.try_get("unfounded")?,
                decided: complaint_decided(row)?,
            })
        })
        .collect()
}
