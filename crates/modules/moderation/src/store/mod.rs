//! The module's reads and writes in the schema `moderation`.
//!
//! # Locking
//!
//! Every transaction runs at `READ COMMITTED`, so a statement after a wait
//! sees what the lock holder committed, and takes its locks in this order:
//!
//! 1. the post id, through [`ws_core::PublishedPosts`]: shared for a report and an
//!    upheld appeal, exclusive to withhold or lift;
//! 2. the standing of the accounts it acts for, shared, through
//!    [`AccountStanding::lock_standing`];
//! 3. the comment's row, through [`ws_core::PublishedComments`];
//! 4. the post's rows of the media module's delist list, through
//!    [`ws_core::MediaDelisting::delist_post_media`];
//! 5. the case row, and of several the one that opened first;
//! 6. the case's report rows, by report id;
//! 7. the complaint row;
//! 8. the staff log, last, held until the commit.
//!
//! | Transaction | Locks |
//! |---|---|
//! | [`report`] | 1; 2 the reporter and the post's author, and for a comment its writer; 5 the open case, by opening or finding it |
//! | [`appeal`] | 2 the writer; 3; 5 the appeal's case, by inserting it: an earlier one is read without a lock |
//! | [`decide`] a report's case | for a removal 1 or 3, and 4 when it delists; 5; 6; 8 |
//! | [`decide`] an appeal's case | 5; for an upheld one 1, 2 the writer and the post's author, then what a pass of the review takes: the switch, 3, the position and the hub clock; for a rejected one 3; 8 |
//! | [`complain`] | 2 the complainant; 7, by inserting it |
//! | [`decide_complaint`] | for a reversal that lifts 1 or 3; for one that removes 1 and 2 the author, or 2 the writer and 3, for a comment 5 the contested case, 4, 5 the removal's case, 6; 7; 8 |
//! | [`read_case`], [`read_case_comment`] | 8 |
//! | [`unlink`], one batch | 5, or 6, or 7 |
//!
//! # The author of a case after an account deletion
//!
//! [`unlink`] takes a deleted account off its cases, and no case gets the id
//! back: every insert of a case locks the author's standing first, so it
//! commits before the deletion does, and [`unlink`] finds its row, or it sees
//! the deletion and names nobody. A decision reads the author it tells from
//! the case row it has locked, so [`unlink`] came first and nobody is told,
//! or it waits for the decision and the erasure for the event's delivery.
//!
//! The decision of an appeal alone takes its case row before the others, so
//! that a closed case answers before anything is published. That closes no
//! cycle: only another decision of the same appeal and [`unlink`] wait for
//! that row. The decision holds nothing yet, and [`unlink`] holds only rows
//! of cases that opened earlier, which this decision never asks for. No other
//! module takes a lock of this one, but for the staff log, which every
//! transaction that writes it takes last.
//!
//! A comment has no lock like the post id, so [`report`] looks at it again
//! once it holds the case row, and two reversals that remove one comment
//! meet at the contested case's row, also when the comment is gone.

mod accounts;
mod appeals;
mod cases;
mod complaints;
mod decisions;
mod own;
mod reports;
mod reversal;

use sqlx::postgres::PgRow;
use sqlx::{PgConnection, PgPool, Postgres, Row, Transaction};
use ws_core::{AccountStanding, Standing};
use ws_protocol::{AccountId, ContentId};

use crate::error::{Code, Failure};
use crate::{ContentKind, StartedBy};

pub(crate) use accounts::{BATCH, export_appeals, export_complaints, export_page, unlink};
pub(crate) use appeals::appeal;
pub(crate) use cases::{Position, queue, read_case, read_case_comment};
pub(crate) use complaints::{
    ComplaintDecided, ComplaintRuling, Contested, complain, decide_complaint, open_complaints,
};
pub(crate) use decisions::{Basis, Decided, Decision, Restrictions, Ruling, decide};
pub(crate) use own::{OwnReport, Statement, TimePosition, Verdict, own_reports, statements};
pub(crate) use reports::{Report, Reporting, report};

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
    Ok((standings == [Standing::Active]).then_some(author))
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
    /// The post's author, or the comment's writer, `None` once their
    /// account was deleted.
    pub(crate) author: Option<AccountId>,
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

/// Cases a page of the queue holds.
pub(crate) const PAGE: i64 = 50;

/// What a case names, from the columns `kind`, `author`, `content_id` and
/// `post_id` of a row.
fn content(row: &PgRow) -> Result<Content, Failure> {
    let id = |bytes: &[u8]| {
        ContentId::from_bytes(bytes).map_err(|_| Failure::Internal("a stored id does not parse"))
    };
    let named = id(row.try_get("content_id")?)?;
    let post_id: Option<&[u8]> = row.try_get("post_id")?;
    let (post_id, comment_id) = match (ContentKind::parse(row.try_get("kind")?), post_id) {
        (Some(ContentKind::Post), None) => (named, None),
        (Some(ContentKind::Comment), Some(post_id)) => (id(post_id)?, Some(named)),
        _ => return Err(Failure::Internal("a stored case names its content wrongly")),
    };
    Ok(Content {
        author: author(row.try_get("author")?)?,
        post_id,
        comment_id,
    })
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
