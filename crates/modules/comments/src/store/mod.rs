//! The module's records: comments in their states and the positions of
//! the published comments of each post. Every query of the module's
//! schema lives here. Another module's records are read only through the
//! [`KeyDirectory`], [`ws_core::PublishedPosts`], [`AccountStanding`],
//! [`ws_core::BlockCheck`] and [`ws_core::HubDirectory`] of `ws-core`, on the same connection.
//!
//! # Isolation
//!
//! A write runs at `READ COMMITTED`, set by [`begin`]: after a statement
//! waited for a lock, the next statement sees what the lock holder
//! committed, such as a deletion of the post. A read runs in one
//! `REPEATABLE READ READ ONLY` transaction, set by [`begin_read`], so the
//! comments, the post and the key standings of one answer come from one
//! snapshot.
//!
//! # Locking
//!
//! Every transaction takes its locks in this order, and holds each until
//! it commits:
//!
//! 1. the post id, shared, through [`ws_core::PublishedPosts::lock_post`], which a
//!    deletion of the post takes exclusively;
//! 2. the standing of the accounts it acts for, shared, through
//!    [`AccountStanding::lock_standing`], which an account deletion takes
//!    exclusively;
//!    2b. whether a block stands between the writer and the post's account,
//!    through [`ws_core::BlockCheck::lock_blocked_between`], which a block
//!    or a lift between them waits for;
//! 3. the switch lock of the post, an advisory lock of class
//!    [`SWITCH_LOCK_CLASS`]: exclusive for a close or open, shared for a
//!    send or a verdict, so that after a close answers 204 no send or
//!    verdict that read "open" before the close can still commit;
//! 4. the directory's configuration row, shared, through
//!    [`ws_core::HubDirectory::check_configuration`], for a send, which signs;
//! 5. the writer's sending lock, an advisory lock of class
//!    [`write::WRITER_LOCK_CLASS`], for a send;
//! 6. rows of `comments`, with `SELECT ... FOR UPDATE` or by inserting
//!    them;
//!    6b. the post's row of `pins`, which a comment that leaves the post's
//!    list takes with it;
//! 7. the signing key's record, shared, through
//!    [`KeyDirectory::lock_device_key`], which a revocation takes
//!    exclusively;
//! 8. the post's row of `commented_posts`, for a publication;
//! 9. the hub clock row, through [`KeyDirectory::hub_clock_at_least`] or
//!    [`KeyDirectory::hub_clock`].
//!
//! | Transaction | Locks |
//! |---|---|
//! | [`send`] | 1; 2 writer and post's account; 2b; 3 shared; 4; 5; 6 the comment it replaces, then its own row by inserting it; 7; 9 |
//! | [`apply`] of a verdict | 1; 2 writer and post's account; 2b; 3 shared; 6; 8 for a pass; 9 for a pass |
//! | [`set_commenters`] | 1; 2 the author, and for an organisation also the caller and then its row, shared; 3 exclusive |
//! | [`claim`], [`fail`], [`defer`] in the review | 6, with `SKIP LOCKED` for a claim |
//! | [`record_health`] in the review | the row of its minute, by inserting or updating it |
//! | [`delete`] | 2 the writer; 6 |
//! | [`set_hidden`] | 2 the post's author, and for an organisation also the caller and then its row, shared; 6 |
//! | [`set_pinned`] | 2 as for [`set_hidden`]; 6; 6b |
//! | [`hide_blocked`] in the handler of a block, one batch | 2 both accounts; 2b; 6, in the order of their ids |
//! | [`appealable`], in a writer's appeal | 6, after the appeal took 2 |
//! | [`publish_appealed`], in the decision of an appeal | 3 shared; 6; 8; 9, after the decision took 1, 2 and 2b |
//! | [`withhold`], [`lift`] and [`set_appeal`], in a moderation decision | 6 |
//! | [`published`], in a report | 6 shared, after the report took 1 and 2 |
//! | [`held`], in a moderator's read of a case | nothing |
//! | [`erase`], [`remove_post`], one batch, [`release`] and [`clear_decisions`] | the rows they delete or keep, nothing else |
//!
//! The posts module takes the post id first and then the account's
//! standing; the identity module takes an account's standing, then its
//! device keys, then the clock; a revocation takes the key, then the
//! clock; the directory takes the configuration row before device keys.
//! None of them takes a lock of this module. The moderation module takes
//! them through the calls in the table, in this order; the rows of its own
//! schema that it holds before or takes after them are ones no transaction
//! here takes. The switch lock (3) sits between the standing and the
//! directory, so it goes forward in every transaction that takes it. So
//! every chain of waits goes forward in the order above and never closes
//! into a cycle.
//!
//! The receipt time comes from [`KeyDirectory::peek_hub_clock`], which
//! holds no lock, and the send stores a reading at least as late with
//! [`KeyDirectory::hub_clock_at_least`] as its last step, so it waits for
//! the clock row holding nothing another transaction waits for while it
//! holds the clock row.
//!
//! # What lands after a deletion
//!
//! - A send and a pass hold the post id shared until they commit. A
//!   deletion of the post waits for them, and its event's handler
//!   ([`remove_post`]) then sees their rows. A send or pass that comes
//!   after the deletion finds no post and writes nothing.
//! - The same holds for the standing of the writer and of the post's
//!   account against an account deletion, whose handler ([`erase`])
//!   removes the comments of the account and the comments on its posts.
//!
//! # Positions
//!
//! A pass takes the post's row of `commented_posts`, gives the next
//! position and holds the row until it commits. So the published comments
//! of one post commit in the order of their positions, and a reader that
//! sees position n sees every position below it: a walk oldest first never
//! skips a comment that was published while it walked.

/// The columns of a comment as its writer sees it, in the order [`own`]
/// reads them, as a literal that `concat!` can join into a query. One that
/// only a case keeps is a deleted one.
macro_rules! own_columns {
    () => {
        "comment_id, post_id, CASE WHEN kept_as IS NULL THEN state ELSE 'deleted' END, reason, received_at, published_at, replaces, envelope, signer_key_id, record, appeal"
    };
}

mod accounts;
mod moderation;
mod queue;
mod read;
mod write;

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{
    AccountStanding, ActingRole, AppState, CommentDecided, CommentPublished, KeyDirectory,
    ReviewReason, Standing,
};
use ws_protocol::{AccountId, ContentId, KeyId, UnixTime};

use crate::error::{Code, Failure};
use crate::text;

pub(crate) use accounts::{Exported, erase, export_page, limits_page, remove_post};
pub(crate) use moderation::{
    appealable, clear_decisions, decided, held, lift, publish_appealed, published, recent_writers,
    release, review_decisions, set_appeal, withhold,
};
pub(crate) use queue::{
    Applied, Due, Failed, MAX_REVIEW_DELAY, apply, claim, clock, defer, fail, may_publish,
    record_health, review_counts,
};
pub(crate) use read::{
    Listed, MinePlace, Page, Readers, Shown, before_withheld, may_serve, mine, page, read_own,
    read_withheld,
};
pub(crate) use write::{
    Collaborators, Sent, delete, hide_blocked, send, set_commenters, set_hidden, set_pinned,
    write_commenters,
};

/// The state of a comment. Section 11 of `docs/protocol/comments.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    Waiting,
    Published,
    Rephrase,
    Held,
    Unreviewable,
    /// Published, then taken out of the post's list by the post's author,
    /// one by one or by blocking the writer.
    /// It keeps its position and publication time.
    Hidden,
    /// Withheld by a moderator's removal. It keeps its position and
    /// publication time, and only its writer reads it, at
    /// [`read_withheld`].
    Withheld,
    Deleted,
}

impl State {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Published => "published",
            Self::Rephrase => "rephrase",
            Self::Held => "held",
            Self::Unreviewable => "unreviewable",
            Self::Hidden => "hidden",
            Self::Withheld => "withheld",
            Self::Deleted => "deleted",
        }
    }

    fn from_db(text: &str) -> Result<Self, Failure> {
        Ok(match text {
            "waiting" => Self::Waiting,
            "published" => Self::Published,
            "rephrase" => Self::Rephrase,
            "held" => Self::Held,
            "unreviewable" => Self::Unreviewable,
            "hidden" => Self::Hidden,
            "withheld" => Self::Withheld,
            "deleted" => Self::Deleted,
            _ => {
                return Err(Failure::Internal(
                    "an unknown comment state in the database",
                ));
            }
        })
    }
}

/// A comment as its writer sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Own {
    pub(crate) comment_id: ContentId,
    pub(crate) post_id: ContentId,
    pub(crate) state: State,
    pub(crate) reason: Option<ReviewReason>,
    pub(crate) received_at: UnixTime,
    pub(crate) published_at: Option<UnixTime>,
    pub(crate) replaces: Option<ContentId>,
    pub(crate) envelope: Vec<u8>,
    pub(crate) signer_key_id: KeyId,
    /// The record, only once the comment is published.
    pub(crate) record: Option<Vec<u8>>,
    /// The appeal state: `open` or `rejected`, or `None` when no appeal
    /// was lodged.
    pub(crate) appeal: Option<String>,
}

/// Begins a writing transaction at `READ COMMITTED`, see the module docs.
pub(crate) async fn begin(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// Begins a reading transaction with one snapshot, see the module docs.
async fn begin_read(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

fn account_deleted() -> Failure {
    Failure::refuse(Code::AccountDeleted, "The hub deleted this account.")
}

fn post_not_found() -> Failure {
    Failure::refuse(Code::PostNotFound, "The hub serves no post with this id.")
}

fn comment_not_found() -> Failure {
    Failure::refuse(
        Code::CommentNotFound,
        "The caller has no comment with this id.",
    )
}

type OwnRow = (
    Vec<u8>,
    Vec<u8>,
    String,
    Option<String>,
    i64,
    Option<i64>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<String>,
);

/// The writer's view of a row read with `own_columns!`. A deleted row
/// has no view.
fn own(row: OwnRow) -> Result<Option<Own>, Failure> {
    let (
        comment_id,
        post_id,
        state,
        reason,
        received_at,
        published_at,
        replaces,
        envelope,
        signer,
        record,
        appeal,
    ) = row;
    let state = State::from_db(&state)?;
    let (Some(envelope), Some(signer)) = (envelope, signer) else {
        return Ok(None);
    };
    if state == State::Deleted {
        return Ok(None);
    }
    let reason = reason
        .map(|code| {
            ReviewReason::from_code(&code)
                .ok_or(Failure::Internal("an unknown reason in the database"))
        })
        .transpose()?;
    Ok(Some(Own {
        comment_id: text::id_from_db(&comment_id)?,
        post_id: text::id_from_db(&post_id)?,
        state,
        reason,
        received_at: UnixTime::from_secs(text::u64_from_db(received_at)?),
        published_at: published_at
            .map(|at| text::u64_from_db(at).map(UnixTime::from_secs))
            .transpose()?,
        replaces: replaces.map(|id| text::id_from_db(&id)).transpose()?,
        envelope,
        signer_key_id: text::key_id_from_db(&signer)?,
        record: record.filter(|_| state == State::Published),
        appeal,
    }))
}

/// The writer's view of the comment `id` of `account`, read on `conn`.
async fn own_of(
    conn: &mut PgConnection,
    account: &AccountId,
    id: &ContentId,
) -> Result<Option<Own>, Failure> {
    let row: Option<OwnRow> = sqlx::query_as(concat!(
        "SELECT ",
        own_columns!(),
        " FROM comments.comments WHERE comment_id = $1 AND account = $2"
    ))
    .bind(&id.to_bytes()[..])
    .bind(&account.as_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    row.map(own).transpose().map(Option::flatten)
}

/// Locks the standing of `writer` and of the post's account `author`.
/// Refuses if the writer is deleted. Returns whether nobody is shown the
/// author's posts: the hub deleted that account, or a decision closed it.
async fn lock_standing(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    writer: &AccountId,
    author: &AccountId,
) -> Result<bool, Failure> {
    let standings = standing.lock_standing(conn, &[*writer, *author]).await?;
    if standings.first() == Some(&Standing::Deleted) {
        return Err(account_deleted());
    }
    let hidden = standing.hidden(conn, std::slice::from_ref(author)).await?;
    Ok(!hidden.is_empty())
}

/// The first key of the advisory lock that orders a close or open of a
/// post's comments against a send or a verdict under the same post. See
/// [`lock_switch`] and [`lock_switch_shared`]. Two post ids whose first
/// four digest bytes collide only wait for each other for a moment;
/// nothing else depends on the lock.
const SWITCH_LOCK_CLASS: i32 = 0x636d_7377;

/// The second key of the switch lock: the first four bytes of the post
/// id's digest, after the byte that names the hash, which every id
/// shares.
fn switch_key(post_id: &ContentId) -> i32 {
    let bytes = post_id.to_bytes();
    i32::from_be_bytes([bytes[1], bytes[2], bytes[3], bytes[4]])
}

/// Takes the switch lock of `post_id` exclusively, for a close or open.
async fn lock_switch(conn: &mut PgConnection, post_id: &ContentId) -> Result<(), Failure> {
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(SWITCH_LOCK_CLASS)
        .bind(switch_key(post_id))
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Takes the switch lock of `post_id` shared, for a send or a verdict.
async fn lock_switch_shared(conn: &mut PgConnection, post_id: &ContentId) -> Result<(), Failure> {
    sqlx::query("SELECT pg_advisory_xact_lock_shared($1, $2)")
        .bind(SWITCH_LOCK_CLASS)
        .bind(switch_key(post_id))
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Whose new comments a post takes, as its author set it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Commenters {
    #[default]
    Everyone,
    /// The followers of the post's account, its members if it is an
    /// organisation, and the account itself.
    Followers,
    Nobody,
}

/// Whose new comments `post_id` takes, from one read with no lock.
pub(crate) async fn commenters(
    conn: &mut PgConnection,
    post_id: &ContentId,
) -> Result<Commenters, Failure> {
    let row: Option<bool> = sqlx::query_scalar(
        "SELECT open_to_followers FROM comments.closed_posts WHERE post_id = $1",
    )
    .bind(&post_id.to_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    Ok(match row {
        None => Commenters::Everyone,
        Some(true) => Commenters::Followers,
        Some(false) => Commenters::Nobody,
    })
}

/// The code that refuses a comment of `writer` under `post_id` of `author`
/// for what the author set, or `None` if the post takes it. Whether they
/// follow or belong to the organisation is read with no lock, so an unfollow
/// at the same moment counts as one after the comment.
pub(crate) async fn not_taken(
    conn: &mut PgConnection,
    state: &AppState,
    post_id: &ContentId,
    author: &AccountId,
    writer: &AccountId,
) -> Result<Option<Code>, Failure> {
    match commenters(conn, post_id).await? {
        Commenters::Everyone => return Ok(None),
        Commenters::Nobody => return Ok(Some(Code::CommentsClosed)),
        Commenters::Followers if writer == author => return Ok(None),
        Commenters::Followers => {}
    }
    let follows = state
        .follow_graph()
        .ok_or(Failure::Internal("the app has no follow graph"))?
        .followers_among(conn, author, std::slice::from_ref(writer))
        .await?;
    if !follows.is_empty() {
        return Ok(None);
    }
    let member = match state.acts_for() {
        Some(members) => {
            let role = ActingRole::Member;
            members.holds_role(conn, writer, author, role).await?
        }
        None => false,
    };
    Ok((!member).then_some(Code::FollowersOnly))
}

/// Takes the next position of the comment's post, reads the hub clock,
/// and sets the comment to `published` with that position and the clock
/// reading, clearing `reason` and `appeal`. Both the review's pass and
/// an upheld appeal call it, so the publish step cannot drift between
/// the two. The caller holds the switch lock shared and the comment row
/// locked, and checked that the post, the standings and the switch allow
/// a publication. Publishes `comments.comment_published` for a comment
/// under another account's post.
async fn publish_comment(
    conn: &mut Transaction<'static, Postgres>,
    directory: &dyn KeyDirectory,
    id: &ContentId,
    received_at: UnixTime,
) -> Result<(), Failure> {
    let position: i64 = sqlx::query_scalar(
        "INSERT INTO comments.commented_posts (post_id, post_account, last_position)
         SELECT post_id, post_account, 1 FROM comments.comments WHERE comment_id = $1
         ON CONFLICT (post_id)
         DO UPDATE SET last_position = comments.commented_posts.last_position + 1
         RETURNING last_position",
    )
    .bind(&id.to_bytes()[..])
    .fetch_one(&mut **conn)
    .await?;
    let now = directory
        .hub_clock_at_least(&mut *conn, received_at)
        .await?;
    let (post_id, author, writer): (Vec<u8>, Vec<u8>, Vec<u8>) = sqlx::query_as(
        "UPDATE comments.comments
         SET state = 'published', reason = NULL, position = $2,
             published_at = $3, appeal = NULL
         WHERE comment_id = $1
         RETURNING post_id, post_account, account",
    )
    .bind(&id.to_bytes()[..])
    .bind(position)
    .bind(text::u64_to_db(now.as_secs())?)
    .fetch_one(&mut **conn)
    .await?;
    if writer != author {
        let event = CommentPublished {
            post_id: ws_core::hex(&post_id),
            author: ws_core::hex(&author),
        };
        ws_core::publish(conn, &event).await?;
    }
    Ok(())
}

/// Publishes `comments.comment_decided` for the comment `id` of `writer`,
/// whose row the caller changed in this transaction. The erasure of the
/// writer waits for that row, so the event is there for it to remove.
async fn publish_decided(
    tx: &mut Transaction<'static, Postgres>,
    id: &ContentId,
    writer: &[u8],
) -> Result<(), Failure> {
    let event = CommentDecided {
        comment_id: id.to_text(),
        writer: ws_core::hex(writer),
    };
    ws_core::publish(tx, &event).await?;
    Ok(())
}
