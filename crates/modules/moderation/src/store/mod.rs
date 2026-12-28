//! The module's reads and writes in the schema `moderation`.
//!
//! # Locking
//!
//! Every transaction runs at `READ COMMITTED`, so a statement after a wait
//! sees what the lock holder committed, and takes its locks in this order:
//!
//! 1. the post id, through [`ws_core::PublishedPosts`], or the story's row,
//!    through [`ws_core::PublishedStories`]: shared for a report and an
//!    upheld appeal, exclusive to withhold or lift;
//! 2. the standing of the accounts it acts for, shared, through
//!    [`AccountStanding::lock_standing`];
//! 3. the comment's row, through [`ws_core::PublishedComments`], or the
//!    account's row of the profiles module and the row of the profile's
//!    handle, through [`ws_core::PublishedProfiles`], or the organisation's
//!    row, through [`ws_core::PublishedPages`], each before the row of its
//!    picture, through [`ws_core::PagePictures`], or the row of a request to work
//!    together, through [`ws_core::CollaborationRequests`]: shared for a report,
//!    exclusive to withhold or lift;
//! 4. the rows of the media module's delist list of the post or the story,
//!    through [`ws_core::MediaDelisting::delist_media`], or of the photos of
//!    messages, through [`ws_core::MessageAttachments::delist`];
//! 5. the case row, and of several the one that opened first, then the rows
//!    of its messages;
//! 6. the case's report rows, by report id;
//! 7. the complaint row, and of several by complaint id;
//! 8. the author's account and device keys, through
//!    [`ws_core::AccountSuspension::suspend`] or
//!    [`lock`](ws_core::AccountSuspension::lock), then the suspension that
//!    [`lift`](ws_core::AccountSuspension::lift) ends, and then the hub clock;
//! 9. the staff log, last, held until the commit.
//!
//! | Transaction | Locks |
//! |---|---|
//! | [`report`] | 1; 2 the reporter's account, if they have one, and the author of the post or the story, and for a comment its writer, or the profile's account, or whoever sent the messages; 3, shared, for a comment, a profile, an organisation or a request; 5 the open case, by opening or finding it |
//! | [`enter_order`] | for each piece of content 1, 2 the author, 3 and 5, all as [`report`] takes them, or 5 the open case that withholds it for a known picture, or the closed cases about content that nobody is shown, shared, which it gives back before it looks at that content a second time; the row of an order entered before, if it changes; 9 |
//! | [`answer_order`] | the order's row; 9 |
//! | [`set_silence`] | the order's row; 5 each case of it, by case id; 9 |
//! | [`end_order`], and [`answer_order`] that says there was none | the order's row; for each piece of content whose removal rested on it 1 or 3, then 5, then of 8 the suspension alone and for a page 2 its owners, and for each other piece 5; 9 |
//! | [`enter_information`], [`answer_information`], [`silence_information`], [`tell_information`] | the row of the order for information; for the last the rows of what was given out for it, by account; 9 |
//! | [`crate::information::gave`] | 2 the account; the row of the order for information, then that of what was given out |
//! | [`note_crime_report`] | 5; 9 |
//! | [`hold`] | in the transaction of a publication, which has 1 for itself, or in one of its own: 1; 2 the author; 5 the open case, by opening or finding it |
//! | [`appeal`] | 2 the writer; 3; 5 the appeal's case, by inserting it: an earlier one is read without a lock |
//! | [`decide`] a report's case | for one that calls reports unfounded, among 6 their reporters' earlier ones of other cases that were; for no action on one with a known picture 1; for a removal 1, 2 the organisation that published it and its owners, or 2 and 3; 4 when it delists; 5; 6; 7 the author's open complaints, shared, and 8 when it suspends or closes; 9 |
//! | [`decide`] an appeal's case | 5; for an upheld one 1, 2 the writer and the post's author, whether a block stands between them through [`ws_core::BlockCheck`], then what a pass of the review takes: the switch, 3, the position and the hub clock; for a rejected one 3; 9 |
//! | [`complain`] | for an organisation 2 the person who acts for it, and its row, shared; 2 the complainant and the organisations they own; 7, by inserting it |
//! | [`complain_with_code`] | 7, by inserting it |
//! | [`decide_complaint`] | for a reversal that lifts 1 or 3; for one that removes 1 and 2 the author, or 2 the writer or the profile's account and 3, or 2 alone for messages, whoever sent them, or 3 alone for an organisation, whose case names no author; for all but a post 5 the contested case; 4, 5 the removal's case, for messages with their rows, 6 its reports and those of the contested case at once; 7; of 8 the suspension alone, for the author's; without a removal, 6 the reports it lifts a mark of, which nobody holds who waits for this complaint's row; 9 |
//! | [`tell`] | 5; for a page 2 its owners; 6 when it tells the reporters; 9 |
//! | [`end_suspension`] | 5 with its decision; 7 the author's, shared; 8; 9 |
//! | [`take_back`] | 1 or 3; 5 with its decision; of 8 the suspension alone; for a page 2 its owners; 9 |
//! | [`read_case`], [`read_case_post`], [`read_case_comment`], [`read_case_story`], [`read_case_media`], [`read_case_profile`], [`read_case_page`], [`read_case_request`], [`read_case_messages`] | 9 |
//! | [`publish_year`] | the year's row, by inserting it; 9 |
//! | [`unlink`], one batch | rows of messages, by case id, or 5, or 6, or 7, or rows of decisions, by case id, or of what was given out about the account |
//! | [`clear_contacts`], one batch | 6 |
//! | [`drop_unneeded`] | rows of messages of decided cases, which nothing else locks but [`unlink`] |
//!
//! An order alone takes locks 1, 2, 3 and 5 again for each piece it names, so
//! it goes back in this order. A cycle is possible: an order holds the row of an
//! organisation and wants the standing of its account for a post, while an owner
//! who closes the organisation holds the standing and wants the row. Postgres
//! then fails one of the two whole, and whoever sent it sends it again.
//!
//! [`tell`], [`take_back`] and the end of an order take 2 after 5, for the owners of a page.
//! No cycle comes of it: they take the standing shared, as the closing of an
//! account does, and its deletion, which alone takes it for itself, waits for no
//! case.
//!
//! # The author of a case after an account deletion
//!
//! [`unlink`] takes a deleted account off its cases, with the words of its
//! profile, and no case gets the id
//! back: every insert of a case locks the author's standing first, so it
//! commits before the deletion does, and [`unlink`] finds its row, or it sees
//! the deletion and names nobody. A decision reads the author it tells from
//! the case row it has locked, so [`unlink`] came first and nobody is told,
//! or it waits for the decision and the erasure for the event's delivery. A
//! case of an organisation's page names nobody: the decision tells the
//! organisation, or without an account of it the owners that it
//! finds with the organisation's row locked, which the deletion's handler in
//! the organisations module locks before it takes an owner off.
//!
//! The decision of an appeal alone takes its case row before the others, so
//! that a closed case answers before anything is published. That closes no
//! cycle: only another decision of the same appeal and [`unlink`] wait for
//! that row. The decision holds nothing yet, and [`unlink`] holds only rows
//! of cases that opened earlier, which this decision never asks for. No other
//! module takes a lock of this one, but for the staff log, which every
//! transaction that writes it takes last.
//!
//! [`report`] learns from a first look at a comment whom to lock, and looks
//! again with the comment's row locked, shared: a deletion that waits for
//! that row sees the case, and keeps the comment for it. Two reversals that
//! remove one comment meet at the contested case's row, also when the
//! comment is gone. A report holds a story's row shared from its look at the story on, so it
//! looks once, and the stories module's removal of ended stories, which
//! asks [`needed`] with the row locked, sees the case. Two reversals
//! meet as a comment's do. A report holds the profile's words shared from its
//! look at them on, and those of an organisation's page, and the picture of
//! both, so the case it opens or joins is about the words and the picture that
//! stand until the report commits.

mod accounts;
mod appeals;
mod cases;
mod complaints;
mod crime;
mod decisions;
mod earlier;
mod fallen;
mod information;
mod known;
mod messages;
mod notice;
mod orders;
mod own;
mod preserved;
mod reports;
mod reversal;
mod suspension;
mod taken_back;
mod transparency;
mod unfounded;

use sqlx::postgres::PgRow;
use sqlx::types::Json;
use sqlx::{PgConnection, PgPool, Postgres, Row, Transaction};
use ws_core::{AccountStanding, PageWords, ProfileWords, PublishedPages, RequestWords, Standing};
use ws_protocol::{AccountId, ContentId};

use crate::error::{Code, Failure};
use crate::{CaseState, ContentKind, StartedBy, hex};

pub(crate) use accounts::{
    BATCH, clear_contacts, clear_owners, export_appeals, export_complaints, export_owned_removals,
    export_page, export_removed_profiles, unlink,
};
pub(crate) use appeals::appeal;
pub(crate) use cases::{
    AFTER_URGENT, COMPLAINT_DAYS, CasePictures, NO_DEADLINE, NO_ORDER, Position, needed,
    needed_pictures, queue, read_case, read_case_comment, read_case_media, read_case_messages,
    read_case_page, read_case_post, read_case_profile, read_case_request, read_case_story,
    removed_for_good, story_removed,
};
pub(crate) use complaints::{
    ComplaintDecided, ComplaintRuling, Contested, Lodged, complain, complain_with_code,
    decide_complaint, open_complaints,
};
pub(crate) use crime::note_crime_report;
pub(crate) use decisions::{Basis, Decided, Decision, Restrictions, Ruling, Sanction, decide};
pub(crate) use earlier::Earlier;
pub(crate) use fallen::end_order;
pub(crate) use information::{
    answer_information, disclosures, enter_information, information, silence_information,
    tell_information,
};
pub(crate) use known::{expect_known, held, hold};
pub(crate) use messages::{CaseMessage, ShownMessage, ShownMessages, drop_unneeded, photos_needed};
pub(crate) use notice::{set_silence, tell, tell_due, told};
pub(crate) use orders::{Which, answer_order, enter_order, orders};
pub(crate) use own::{
    OwnDecision, OwnReport, Review, Statement, TimePosition, Verdict, export_statements,
    own_reports, statements,
};
pub(crate) use preserved::{clear_preserved, export_preserved};
pub(crate) use reports::{Report, Reported, Reporting, report};
pub(crate) use suspension::end_suspension;
pub(crate) use taken_back::take_back;
pub(crate) use transparency::{numbers, publish_year, published};
pub(crate) use unfounded::Marks;

/// A report the hub holds: its id and when the hub received it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Received {
    pub(crate) report_id: [u8; 16],
    pub(crate) received_at: i64,
}

/// Who reports, reads what became of it and complains about the decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Person {
    /// A signed-in account.
    Account(AccountId),
    /// Somebody without an account, by the digest of the code that stands
    /// for their one report.
    Code([u8; 32]),
}

impl Person {
    fn account(&self) -> Option<&AccountId> {
        match self {
            Self::Account(account) => Some(account),
            Self::Code(_) => None,
        }
    }

    /// What the columns for the account and for the code's digest hold.
    fn columns(&self) -> (Option<&[u8]>, Option<&[u8]>) {
        match self {
            Self::Account(account) => (Some(account.as_bytes()), None),
            Self::Code(digest) => (None, Some(digest)),
        }
    }
}

/// What a write did: a report, or a decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Written<T> {
    /// The hub took it now.
    New(T),
    /// The caller had sent the same before: the first.
    Existing(T),
}

/// The organisations and projects `account` owns, and `account` itself.
async fn owned_pages(
    conn: &mut PgConnection,
    sources: PageSources<'_>,
    account: &AccountId,
) -> Result<Vec<AccountId>, Failure> {
    let mut owned = sources.organisations.owned(conn, account).await?;
    owned.extend(sources.projects.owned(conn, account).await?);
    let mut pages: Vec<_> = owned.into_iter().map(AccountId::from_bytes).collect();
    pages.push(*account);
    Ok(pages)
}

/// The organisations and projects the decisions about whose page `account`
/// reads and contests, as the queries bind them: an organisation its own, and
/// a person those they own that have no account of their own. Locks their standing,
/// shared.
async fn pages_of(
    conn: &mut PgConnection,
    sources: PageSources<'_>,
    standing: &dyn AccountStanding,
    account: &AccountId,
) -> Result<Vec<Vec<u8>>, Failure> {
    let pages = owned_pages(conn, sources, account).await?;
    let standings = standing.lock_standing(conn, &pages).await?;
    let read = pages
        .iter()
        .zip(standings)
        .filter(|(page, standing)| (*standing == Standing::Organisation) == (*page == account));
    Ok(read.map(|(page, _)| page.as_bytes().to_vec()).collect())
}

/// [`pages_of`] in the read-only transaction of an export, where Postgres
/// refuses a lock.
async fn exported_pages_of(
    conn: &mut PgConnection,
    sources: PageSources<'_>,
    standing: &dyn AccountStanding,
    account: &AccountId,
) -> Result<Vec<Vec<u8>>, Failure> {
    let mut read = Vec::new();
    for page in owned_pages(conn, sources, account).await? {
        if standing.is_organisation(conn, &page).await? == (page == *account) {
            read.push(page.as_bytes().to_vec());
        }
    }
    Ok(read)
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

/// Takes the standing of `account`, if there is one, and of `others` shared,
/// and refuses a deleted `account`, so an account deletion waits for the write or the
/// write sees the deletion. Returns whether nobody is shown what one of
/// `others` published: the hub deleted that account, or a decision closed it.
async fn lock_active(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    account: Option<&AccountId>,
    others: &[AccountId],
) -> Result<bool, Failure> {
    let accounts: Vec<_> = account.into_iter().chain(others).copied().collect();
    let standings = standing.lock_standing(conn, &accounts).await?;
    if account.is_some() && standings.first() == Some(&Standing::Deleted) {
        return Err(Failure::refuse(
            Code::AccountDeleted,
            "The hub deleted this account.",
        ));
    }
    Ok(!standing.hidden(conn, others).await?.is_empty())
}

/// `author` with their standing locked shared until the commit, or `None`
/// once their account is deleted: what an insert of a case may name.
async fn lock_author(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    author: Option<AccountId>,
) -> Result<Option<AccountId>, Failure> {
    let Some(author) = author else {
        return Ok(None);
    };
    let standings = standing.lock_standing(conn, &[author]).await?;
    Ok(matches!(standings[..], [Standing::Active | Standing::Organisation]).then_some(author))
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

/// The content a case names, by its ids, and a profile or an organisation by
/// its words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Named {
    /// A post.
    Post(ContentId),
    /// A comment, and the post it stands under.
    Comment {
        comment_id: ContentId,
        post_id: ContentId,
    },
    /// A story.
    Story(ContentId),
    /// The profile of the case's author, by the words it had when the case
    /// opened, `None` once their account was deleted.
    Profile(Option<ProfileWords>),
    /// An organisation or a project, and the words its page had when the case
    /// opened.
    Page {
        of: PageOf,
        id: [u8; 16],
        words: PageWords,
    },
    /// What the case's author, one of the two sides, wrote in a request to work
    /// together, by the words it had when the case opened, `None` once their
    /// account was deleted.
    Request {
        id: [u8; 16],
        words: Option<RequestWords>,
    },
    /// Messages that the case's author sent to a conversation, by the content
    /// id that [`ShownMessages::prove`] gives.
    Messages(ContentId),
}

impl Named {
    pub(crate) fn kind(&self) -> ContentKind {
        match self {
            Self::Post(_) => ContentKind::Post,
            Self::Comment { .. } => ContentKind::Comment,
            Self::Story(_) => ContentKind::Story,
            Self::Profile(_) => ContentKind::Profile,
            Self::Page { of, .. } => match of {
                PageOf::Organisation => ContentKind::Organisation,
                PageOf::Project => ContentKind::Project,
            },
            Self::Request { .. } => ContentKind::Request,
            Self::Messages(_) => ContentKind::Messages,
        }
    }

    /// What the column `post_id` holds: the post a comment stands under.
    fn under(&self) -> Option<[u8; 33]> {
        match self {
            Self::Comment { post_id, .. } => Some(post_id.to_bytes()),
            Self::Post(_)
            | Self::Story(_)
            | Self::Profile(_)
            | Self::Page { .. }
            | Self::Request { .. }
            | Self::Messages(_) => None,
        }
    }
}

/// What the page a case names is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PageOf {
    Organisation,
    Project,
}

/// Where the pages of organisations and of projects are read, withheld and
/// lifted.
#[derive(Clone, Copy)]
pub(crate) struct PageSources<'a> {
    pub(crate) organisations: &'a dyn PublishedPages,
    pub(crate) projects: &'a dyn PublishedPages,
}

impl<'a> PageSources<'a> {
    fn of(self, of: PageOf) -> &'a dyn PublishedPages {
        match of {
            PageOf::Organisation => self.organisations,
            PageOf::Project => self.projects,
        }
    }
}

/// What a case names, and whose it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Content {
    /// The author of the post or the story, the comment's writer, or whoever
    /// sent the messages, `None` once their account was deleted, and for an
    /// organisation.
    pub(crate) author: Option<AccountId>,
    pub(crate) named: Named,
    /// The picture a profile or a page showed when the case opened. `None` for
    /// one without, for every other content and once the author's account was
    /// deleted.
    pub(crate) picture: Option<ContentId>,
}

impl Content {
    /// The page whose picture the case can be about.
    fn page(&self) -> Option<AccountId> {
        match (&self.named, self.author) {
            (Named::Page { id, .. }, _) => Some(AccountId::from_bytes(*id)),
            (Named::Profile(_), author) => author,
            _ => None,
        }
    }

    /// What the column `content_id` holds: the id of the content, and for a
    /// profile or a page the content id of whose it is, its words and its
    /// picture, so that the same words and picture of the same account or
    /// organisation are one piece of content. `None` for the profile of a deleted account, and for
    /// what it wrote in a request, whose content id is that of the request, its
    /// side and its words: the number of a version is no word, so writing the
    /// same again makes no other piece. No word holds a NUL.
    fn content_id(&self) -> Option<ContentId> {
        // Without a picture, the id stays what it was before there were any.
        let picture = self.picture.map(|picture| picture.to_text());
        match (&self.named, &self.author) {
            (Named::Post(id) | Named::Story(id) | Named::Messages(id), _) => Some(*id),
            (Named::Comment { comment_id, .. }, _) => Some(*comment_id),
            (Named::Profile(Some(words)), Some(account)) => {
                let bio = words.bio.as_deref().unwrap_or_default();
                let mut texts = vec![words.handle.as_str(), &words.display_name, bio];
                // Without a goal, links, a title and a legal notice, the id stays what it was before
                // there were any. The place of a missing one before another is empty.
                let later = [&words.goal, &words.links, &words.title, &words.legal_notice];
                texts.extend(later.map(|text| text.as_deref().unwrap_or_default()));
                match &picture {
                    Some(picture) => texts.push(picture),
                    None => {
                        while texts.len() > 3 && texts.last() == Some(&"") {
                            texts.pop();
                        }
                    }
                }
                Some(words_id(account.as_bytes(), &texts))
            }
            (Named::Page { id, words, .. }, _) => {
                let notice = words.legal_notice.as_ref();
                let texts: [&str; 6] = [
                    &words.name,
                    &words.description,
                    words.website.as_deref().unwrap_or_default(),
                    notice.map_or("", |notice| notice.entity.as_str()),
                    notice.map_or("", |notice| notice.address.as_str()),
                    notice.map_or("", |notice| notice.contact.as_str()),
                ];
                // Without links, the id stays what it was before there were any.
                let links = words.links.iter().map(String::as_str);
                // Nor without anything on a project's fund.
                let fund = words.fund.as_ref();
                let entries = fund.into_iter().flat_map(|fund| &fund.entries);
                let fund = fund.map(|fund| fund.purpose.as_str());
                let fund = fund
                    .into_iter()
                    .chain(entries.flat_map(|e| e.words.as_deref()));
                // Nor without a goal. No other text begins with a line break.
                let goal = words.goal.iter();
                let goal = goal.flat_map(|goal| ["\ngoal", goal.as_str()]);
                let texts = texts.into_iter().chain(links).chain(fund).chain(goal);
                let texts = texts.chain(picture.as_deref());
                Some(words_id(id, &texts.collect::<Vec<_>>()))
            }
            (
                Named::Request {
                    id,
                    words: Some(words),
                },
                Some(author),
            ) => {
                let side = hex(author.as_bytes());
                let mut texts = vec![side.as_str(), &words.title, &words.brief];
                if let Some(terms) = &words.terms {
                    texts.extend([terms.title.as_str(), &terms.agreed, &terms.note]);
                    texts.extend(terms.parts.iter().map(String::as_str));
                }
                Some(words_id(id, &texts))
            }
            (Named::Profile(_) | Named::Request { .. }, _) => None,
        }
    }

    /// The words of a profile's case, `None` for every other.
    pub(crate) fn words(&self) -> Option<&ProfileWords> {
        match &self.named {
            Named::Profile(words) => words.as_ref(),
            Named::Post(_)
            | Named::Comment { .. }
            | Named::Story(_)
            | Named::Page { .. }
            | Named::Request { .. }
            | Named::Messages(_) => None,
        }
    }
}

/// The content id of the `texts` of `whose`, none of which holds a NUL.
fn words_id(whose: &[u8; 16], texts: &[&str]) -> ContentId {
    ContentId::of(&[&whose[..], texts.join("\0").as_bytes()].concat())
}

/// The columns of `moderation.cases c` that [`content`] reads.
macro_rules! content_columns {
    () => {
        "c.kind, c.author, c.content_id, c.post_id, c.handle, c.display_name, c.bio, c.goal, c.links,
         c.title, c.legal_notice, c.organisation, c.project, c.page, c.request, c.request_words,
         c.picture"
    };
}
use content_columns;

/// Opens a case about `content` as `case_id`, or finds the open one, and
/// locks its row. Returns the id of the case that is open. `by` says what
/// started one it opens, and `complaint_id` names the complaint whose reversal
/// opens it. `sent_at` says when the author sent the content; a reversal takes
/// it from the case it reverses.
async fn open_case(
    conn: &mut PgConnection,
    case_id: [u8; 16],
    content: &Content,
    by: StartedBy,
    complaint_id: Option<[u8; 16]>,
    sent_at: Option<i64>,
) -> Result<[u8; 16], Failure> {
    let words = content.words();
    let (organisation, project, page) = match &content.named {
        Named::Page { of, id, words } => match of {
            PageOf::Organisation => (Some(id), None, Some(Json(words))),
            PageOf::Project => (None, Some(id), Some(Json(words))),
        },
        Named::Post(_)
        | Named::Comment { .. }
        | Named::Story(_)
        | Named::Profile(_)
        | Named::Request { .. }
        | Named::Messages(_) => (None, None, None),
    };
    let (request, request_words) = match &content.named {
        Named::Request { id, words } => (Some(id), words.as_ref().map(Json)),
        _ => (None, None),
    };
    // A no-op update on the conflict returns the open case and locks it.
    let open: Vec<u8> = sqlx::query_scalar(
        "INSERT INTO moderation.cases
             (case_id, kind, author, content_id, post_id, state, opened_at, complaint_id,
              handle, display_name, bio, organisation, page, project, sent_at, goal, links,
              title, started_by, request, request_words, legal_notice, picture)
         VALUES ($1, $2, $3, $4, $5, $6, floor(extract(epoch FROM now()))::bigint, $7,
                 $8, $9, $10, $11, $12, $13,
                 coalesce($14, (SELECT w.sent_at FROM moderation.complaints k
                                JOIN moderation.cases w USING (case_id)
                                WHERE k.complaint_id = $7)), $15, $16, $17, $18, $19, $20, $21, $22)
         ON CONFLICT (kind, content_id) WHERE state = 'open'
         DO UPDATE SET state = moderation.cases.state
         RETURNING case_id",
    )
    .bind(&case_id[..])
    .bind(content.named.kind().as_str())
    .bind(content.author.map(|author| *author.as_bytes()))
    .bind(content.content_id().map(|id| id.to_bytes()))
    .bind(content.named.under())
    .bind(CaseState::Open.as_str())
    .bind(complaint_id)
    .bind(words.map(|words| &words.handle))
    .bind(words.map(|words| &words.display_name))
    .bind(words.and_then(|words| words.bio.as_ref()))
    .bind(organisation)
    .bind(page)
    .bind(project)
    .bind(sent_at)
    .bind(words.and_then(|words| words.goal.as_ref()))
    .bind(words.and_then(|words| words.links.as_ref()))
    .bind(words.and_then(|words| words.title.as_ref()))
    .bind(by.as_str())
    .bind(request)
    .bind(request_words)
    .bind(words.and_then(|words| words.legal_notice.as_ref()))
    .bind(content.picture.map(|picture| picture.to_bytes()))
    .fetch_one(conn)
    .await?;
    id16(open)
}

/// Cases a page of the queue holds.
pub(crate) const PAGE: i64 = 50;

/// What a case names, from the columns [`content_columns`] of a row.
fn content(row: &PgRow) -> Result<Content, Failure> {
    let id = |bytes: &[u8]| {
        ContentId::from_bytes(bytes).map_err(|_| Failure::Internal("a stored id does not parse"))
    };
    let content_id: Option<&[u8]> = row.try_get("content_id")?;
    let content_id = content_id.map(id).transpose()?;
    let post_id: Option<&[u8]> = row.try_get("post_id")?;
    let picture: Option<&[u8]> = row.try_get("picture")?;
    let kind = ContentKind::parse(row.try_get("kind")?);
    let page = |of| {
        let column = match of {
            PageOf::Organisation => "organisation",
            PageOf::Project => "project",
        };
        Ok::<_, Failure>(Named::Page {
            of,
            id: id16(row.try_get(column)?)?,
            words: row.try_get::<Json<_>, _>("page")?.0,
        })
    };
    let named = match (kind, content_id, post_id) {
        (Some(ContentKind::Post), Some(id), None) => Named::Post(id),
        (Some(ContentKind::Story), Some(id), None) => Named::Story(id),
        (Some(ContentKind::Messages), Some(id), None) => Named::Messages(id),
        (Some(ContentKind::Comment), Some(comment_id), Some(post_id)) => Named::Comment {
            comment_id,
            post_id: id(post_id)?,
        },
        (Some(ContentKind::Profile), None, None) => Named::Profile(None),
        (Some(ContentKind::Profile), Some(_), None) => Named::Profile(Some(ProfileWords {
            handle: row.try_get("handle")?,
            display_name: row.try_get("display_name")?,
            bio: row.try_get("bio")?,
            goal: row.try_get("goal")?,
            links: row.try_get("links")?,
            title: row.try_get("title")?,
            legal_notice: row.try_get("legal_notice")?,
        })),
        (Some(ContentKind::Organisation), Some(_), None) => page(PageOf::Organisation)?,
        (Some(ContentKind::Project), Some(_), None) => page(PageOf::Project)?,
        (Some(ContentKind::Request), _, None) => Named::Request {
            id: id16(row.try_get("request")?)?,
            words: row
                .try_get::<Option<Json<_>>, _>("request_words")?
                .map(|words| words.0),
        },
        _ => return Err(Failure::Internal("a stored case names its content wrongly")),
    };
    Ok(Content {
        author: author(row.try_get("author")?)?,
        named,
        picture: picture.map(id).transpose()?,
    })
}

/// What the case `case_id` names and what started it, without a lock, or
/// the refusal of an unknown case. Only the author and the words of a
/// profile ever change, when an account deletion clears them.
async fn case_content(
    conn: &mut PgConnection,
    case_id: [u8; 16],
) -> Result<(Content, StartedBy), Failure> {
    let row = sqlx::query(concat!(
        "SELECT ",
        content_columns!(),
        ", c.started_by FROM moderation.cases c WHERE c.case_id = $1"
    ))
    .bind(&case_id[..])
    .fetch_optional(conn)
    .await?
    .ok_or(Failure::refuse(Code::CaseNotFound, "No case has this id."))?;
    Ok((content(&row)?, started_by(&row)?))
}

/// The account a stored `author` names, `None` once it was deleted.
fn author(stored: Option<Vec<u8>>) -> Result<Option<AccountId>, Failure> {
    Ok(stored.map(id16).transpose()?.map(AccountId::from_bytes))
}

/// What started a case, from the column `started_by` of a row.
fn started_by(row: &PgRow) -> Result<StartedBy, Failure> {
    StartedBy::parse(row.try_get("started_by")?)
        .ok_or(Failure::Internal("a stored started_by is unknown"))
}
