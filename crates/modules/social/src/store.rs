//! The module's records: the follow graph, the blocks and the counts of
//! each account, and the likes of posts and stories with the total of each.
//! Every query of the module lives here.
//!
//! # Isolation
//!
//! Every transaction that writes runs at `READ COMMITTED`, set explicitly
//! by [`begin`], whatever the database's default is. The locking below
//! relies on it: after a statement waited for a row lock, the next
//! statement must see what the lock holder committed. Every read runs in a
//! `REPEATABLE READ READ ONLY` transaction, set by [`begin_read`], so a
//! read that takes more than one query sees one snapshot.
//!
//! # Locking
//!
//! A statement that waits for a row lock reads nothing but that row. At
//! `READ COMMITTED` a statement takes its snapshot when it starts. If it
//! then waits for a lock, Postgres reads the newest version of the locked
//! row once the wait ends, but it does not read joined rows, subqueries or
//! other rows again. So the edge between the two accounts is read in a
//! later statement, which takes a new snapshot after both locks are held.
//!
//! Every write touches exactly two accounts, the follower and the
//! followee. It first takes shared locks on the standing of both accounts
//! in the identity module, through [`ws_core::AccountStanding`] (step 0). A
//! follow of anything but a person then locks its page, shared, through
//! [`ws_core::Pages`]. Then it takes exactly two locks of this module, in one global order:
//! the rows of the two accounts in `accounts`, the smaller account id
//! first, see [`lock_accounts`]. A follow inserts a missing row just before it locks
//! it, and the insert, which waits for a concurrent insert of the same
//! row, comes in the same place of the order as the lock. Every change of
//! an edge and of the counts happens while the write holds both locks,
//! and needs no lock beyond them:
//!
//! - an edge is only ever written by a transaction that holds the rows of
//!   both its accounts, so the statement that reads or writes it never
//!   waits;
//! - a count is a column of a row the write already holds.
//!
//! So no two writes of this module wait for each other in a cycle: each
//! waits only for the row of a larger account id than any row it holds,
//! or, at step 0, for a deletion that holds no row of this module.
//! Two follows in opposite directions between the same two accounts both
//! ask for the smaller id first, and the second waits for the first
//! before it holds anything.
//!
//! An unfollow or a removal inserts nothing. If a row of the two is
//! missing, no edge between them exists, and it ends without changing
//! anything. A follow that is inserting that row at the same moment has
//! not committed, so the unfollow comes before it, which is a correct
//! order for two requests that overlap.
//!
//! The module needs no advisory lock. The only lock that must exist
//! before its row does is the one on a missing account row, and the
//! insert of that row is the lock: an `INSERT ... ON CONFLICT DO NOTHING`
//! waits for an uncommitted insert of the same id and then finds the row.
//!
//! # Account deletion
//!
//! The order of every transaction that takes a lock:
//!
//! | Transaction | Locks, in order |
//! |---|---|
//! | [`follow`], [`unfollow`], [`remove_follower`], [`block`], [`unblock`] | 0. standing of both accounts, shared, and for a follow of an organisation or a project its page, shared; 1. the two rows of `accounts`, smaller id first; then, for a block, the rows of `liked_posts` of the posts whose likes it removes, in the order of their ids. A block or a lift for an organisation takes at 0 also the standing of the caller and then the organisation's row, shared |
//! | An account deletion (identity module) | the deleted account's standing, exclusive; then only tables of the identity module and the outbox |
//! | The end of a page (organisations and projects modules) | an organisation's standing, exclusive; the page, exclusive; then nothing of this module |
//! | [`erase_blocks`], one batch | the rows of `accounts` of the deleted account and of up to [`ERASE_BATCH`] accounts at the other end of a block, in one statement, in the order of their ids |
//! | [`erase`], one batch | the rows of `accounts` of the deleted account and of up to [`ERASE_BATCH`] accounts it follows or that follow it, in one statement, in the order of their ids |
//! | [`like`] | 0. the post id, shared, through [`PublishedPosts::lock_post`], or the story's row, shared, through [`PublishedStories::lock_live`]; 1. standing of the liker and of the post's account, shared; 2. the rows of `accounts` of both, shared, smaller id first; 3. the post's row of `liked_posts`, inserted just before if it is missing |
//! | [`unlike`] | 1. standing of the liker, shared; 2. the post's row of `liked_posts` |
//! | A deletion of a post (posts module) | the post id, exclusive; the account's standing, shared; then only tables of the posts module and the outbox |
//! | [`erase_likes`], one batch, and [`remove_post_likes`], one batch | rows of `liked_posts`, in one statement, in the order of their post ids |
//!
//! No cycle: the deletion locks nothing of this module, so it waits only
//! for writes at step 0 or later, which wait for no deletion once they
//! hold their standing. A batch of [`erase`] locks rows of `accounts` in
//! the same ascending order as every write, takes no standing, and needs
//! no lock after its rows.
//!
//! Nothing lands after the deletion. A write locks the standing of both
//! accounts before it reads or changes anything of this module, and
//! refuses or does nothing if either account is deleted. The deletion's
//! exclusive lock waits for every write that holds a shared lock, so each
//! such write commits before the deletion and its event. A write that asks
//! for the standing after the deletion took it waits, and then reads the
//! committed deletion in its next statement. So once the deletion commits,
//! no edge with the deleted account is added, and the only transactions
//! that change its edges are the batches of [`erase`], which run after the
//! deletion's event, see every edge committed before it, and remove them
//! all. The handler is idempotent: a batch that finds the account's row
//! gone ends at once, and one that finds no edge left deletes the row.
//!
//! Reads lock nothing. They read the standing in their own snapshot, and
//! leave out every account that is deleted in it, also before [`erase`]
//! has run. A read whose snapshot comes before the deletion's commit
//! answers as a read before the deletion.
//!
//! # Pages
//!
//! A follow of an organisation or a project holds the lock of its page until
//! it commits, so it began while the page was public. Then the page ends
//! after it, and the handler of that event sees the follow and removes it, as
//! after an account deletion. While a page is not public its follows stay,
//! and every read leaves them out, see [`shown_kinds`].
//!
//! # Likes
//!
//! A like follows the order of the posts module, which takes a post id's
//! lock before an account's standing: first the post id, shared, then the
//! standing of both accounts, then their rows of `accounts`, shared, which a
//! block between them takes exclusively, then the post's row of
//! `liked_posts`. A block takes the last two in the same order, and no
//! transaction holds a row of this module and then waits for a post id or
//! a standing. So likes, follows, the handlers and the deletions of posts
//! and accounts never wait for each other in a cycle: each waits only for
//! a lock later in that order, or, in the batches of the handlers, for a
//! row of a larger post id than any it holds. No test fails when a like
//! takes these in another order: a like takes the post id and the
//! standings shared, a deletion of a post takes the post id exclusively
//! and the standing shared, and a deletion of an account takes the
//! standing exclusively and no post id, so no cycle forms today. The order
//! is for a writer that one day takes a post id exclusively and then a
//! standing exclusively: a like that took its standing first would then
//! wait for that writer's post id while the writer waits for the like's
//! standing.
//!
//! A like is only ever written by a transaction that holds its post's
//! row, and so is the total, so two likes of one account never add two
//! rows, the total never drifts from the rows, and a like and an unlike of
//! one account end as the one that took the row later. An unlike inserts
//! nothing: if the post has no row, no like of it exists, and a like that
//! is inserting the row at the same moment has not committed, so the
//! unlike comes before it.
//!
//! No like outlives its post. A deletion of the post takes the post id's
//! lock exclusively and publishes `posts.post_deleted` in its transaction.
//! A like either holds the shared lock first, and the deletion, its event
//! and so [`remove_post_likes`] come after the like's commit and see it,
//! or the like waits and then finds the post deleted. The hub never
//! publishes a deleted post id again. The same holds for the accounts: a
//! like holds the standing of the liker and of the author, so an account
//! deletion either comes after it, and [`erase_likes`] sees the like, or
//! before it, and the like is refused.
//!
//! A like of a story is a like of a post in all of this, with the story's row
//! in place of the post id's lock: a deletion of the story takes that row
//! before any standing, and `stories.story_ended` stands for
//! `posts.post_deleted`. A story also ends by the clock alone, and one that a
//! case still needs keeps its row then. A like that read the clock before the
//! end and took the row after that round can commit later than the handler.
//! Nothing shows it, and it goes with the event of the round that finds that no
//! case needs the story any more.
//!
//! Between a post's deletion and its handler, the post's likes are still
//! stored. Every read asks [`PublishedPosts`] in its snapshot and leaves
//! the post out, so no answer shows them.
//!
//! # Counts
//!
//! `following_count` and `follower_count` are stored on the account's
//! row, and only [`insert_edge`], [`delete_edge`] and [`erase`] change
//! them, in the same transaction as the edge, while the write holds both
//! rows. `block_count` is kept the same way with the blocks. So they
//! never drift from the rows of `follows`. Counting the rows on every read
//! would cost time in proportion to the count, and an account can have
//! millions of followers. A stored count costs one row update per follow
//! and makes every follow of one account wait for the one before it,
//! which the lock on the followee's row does anyway.
//!
//! # Order of the lists
//!
//! Each list is ordered by a position that only grows: the following list
//! of an account by `following_position`, its followers list by
//! `follower_position`. A position comes from a counter on the row of the
//! account whose list it orders, and is given out under that row's lock.
//! So in one list a later follow has a larger position, and positions
//! follow the order of the commits. The blocks of an account are ordered
//! the same way, by `position`. A position says nothing about any
//! other account's lists, unlike a global sequence, whose gaps would show
//! how many follows happened elsewhere.

use std::collections::HashMap;

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{
    AccountStanding, Event, FollowerBand, LiveStory, PageKind, PageStanding, Pages, PublishedPosts,
    PublishedStories, Standing, publish, read_as_member,
};
use ws_protocol::{AccountId, ContentId};

use crate::env::Env;
use crate::error::{Code, Failure};
use crate::events::{Followed, FollowerRemoved, Unfollowed};
use crate::hooks::hook;
use crate::text;

mod blocks;

pub use blocks::BLOCK_LIMIT;
pub(crate) use blocks::{
    Block, block, blocked_among, blocks, erase_blocks, lock_blocked_between, unblock,
};

/// How many accounts one account may follow at most: 5,000.
pub const FOLLOWING_LIMIT: u32 = 5_000;

/// What [`follow`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Follow {
    /// The follow began.
    Started,
    /// The caller already followed the account. Nothing changed.
    Already,
}

/// Which list of an account a page is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum List {
    /// The accounts it follows.
    Following,
    /// The accounts that follow it.
    Followers,
    /// The accounts it blocks.
    Blocks,
}

/// One page of a list: the accounts, newest entry first, each with what a
/// follow of it is of, and the position of the last one if the list goes on
/// after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Page {
    pub(crate) accounts: Vec<(AccountId, PageKind)>,
    pub(crate) next: Option<u64>,
}

/// The counts of an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Counts {
    pub(crate) following: u32,
    pub(crate) followers: u64,
}

fn id(account: &AccountId) -> &[u8] {
    &account.as_bytes()[..]
}

fn position_to_db(position: u64) -> Result<i64, Failure> {
    i64::try_from(position).map_err(|_| Failure::Internal("a position beyond the database"))
}

fn position_from_db(position: i64) -> Result<u64, Failure> {
    u64::try_from(position).map_err(|_| Failure::Internal("a negative position in the database"))
}

pub(crate) fn lookup_failure(error: ws_core::LookupError) -> Failure {
    match error {
        ws_core::LookupError::Database(err) => Failure::Database(err),
        ws_core::LookupError::Internal(what) => Failure::Internal(what),
        // The account standing and the published posts sign nothing and
        // have no work limit.
        ws_core::LookupError::HubKeyUnusable(_) => {
            Failure::Internal("a lookup of another module found a hub key unusable")
        }
        ws_core::LookupError::Busy => Failure::Internal("a lookup of another module was busy"),
    }
}

fn deleted() -> Failure {
    Failure::refuse(Code::AccountDeleted, "The hub deleted this account.")
}

fn not_allowed() -> Failure {
    Failure::refuse(
        Code::FollowNotAllowed,
        "This account cannot follow that account.",
    )
}

fn page_not_found() -> Failure {
    Failure::refuse(
        Code::PageNotFound,
        "No person, public organisation or public project has this id.",
    )
}

const fn kind_to_db(kind: PageKind) -> i16 {
    match kind {
        PageKind::Person => 0,
        PageKind::Organisation => 1,
        PageKind::Project => 2,
    }
}

/// The kind that `stored` stands for.
fn kind_from_db(stored: i16) -> Option<PageKind> {
    let mut kinds = [PageKind::Person, PageKind::Organisation, PageKind::Project].into_iter();
    kinds.find(|kind| kind_to_db(*kind) == stored)
}

/// What each of `follows`, given as the page and its stored kind, is shown as
/// a follow of: `None` while its page is not public. A follow from before the
/// kind was recorded is of the page that has its id by now, or of a person.
/// Locks nothing.
async fn shown_kinds(
    conn: &mut PgConnection,
    pages: &[&dyn Pages],
    follows: &[(AccountId, Option<i16>)],
) -> Result<Vec<Option<PageKind>>, Failure> {
    let person = Some(kind_to_db(PageKind::Person));
    let others = follows.iter().filter(|(_, kind)| *kind != person);
    let ids: Vec<AccountId> = others.map(|(page, _)| *page).collect();
    let mut found = HashMap::new();
    if !ids.is_empty() {
        for pages in pages {
            let known = pages.known(conn, &ids).await.map_err(lookup_failure)?;
            let known = known.into_iter();
            found.extend(known.map(|(page, standing)| {
                let public = standing == PageStanding::Shown;
                (page, public.then_some(pages.kind()))
            }));
        }
    }
    let shown = |(page, kind): &(AccountId, Option<i16>)| match found.get(page) {
        Some(shown) => *shown,
        None => (kind.is_none() || *kind == person).then_some(PageKind::Person),
    };
    Ok(follows.iter().map(shown).collect())
}

/// Step 0 of the lock order: locks the standing of `caller` and `other`.
/// Refuses if the caller is deleted. Returns the standing of `other`.
async fn lock_standing(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    other: &AccountId,
    env: &Env,
) -> Result<Standing, Failure> {
    let standings = standing
        .lock_standing(conn, &[*caller, *other])
        .await
        .map_err(lookup_failure)?;
    hook!(env, StandingLocked);
    match standings.as_slice() {
        [Standing::Deleted, _] => Err(deleted()),
        [_, other] => Ok(*other),
        _ => Err(Failure::Internal("the standing of two accounts is not two")),
    }
}

/// The accounts of `accounts` that are deleted in the caller's snapshot.
/// Locks nothing.
async fn deleted_among(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    accounts: &[AccountId],
) -> Result<Vec<AccountId>, Failure> {
    standing
        .deleted(conn, accounts)
        .await
        .map_err(lookup_failure)
}

/// Whether nobody is shown what `account` publishes: the hub deleted it, or
/// a moderator's decision closed it. Locks nothing.
async fn is_hidden(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    account: &AccountId,
) -> Result<bool, Failure> {
    let hidden = standing.hidden(conn, std::slice::from_ref(account)).await;
    Ok(!hidden.map_err(lookup_failure)?.is_empty())
}

/// Refuses a read by a deleted `caller`.
async fn refuse_deleted_caller(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    caller: &AccountId,
) -> Result<(), Failure> {
    if deleted_among(conn, standing, std::slice::from_ref(caller))
        .await?
        .is_empty()
    {
        Ok(())
    } else {
        Err(deleted())
    }
}

/// Begins a writing transaction at `READ COMMITTED`, see the module docs.
async fn begin(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// Begins a reading transaction: one snapshot for every query in it.
async fn begin_read(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// The counts of the first account after [`lock_accounts`] locked both
/// rows.
struct LockedCounts {
    following: u32,
    blocks: u32,
}

/// How [`lock_accounts`] locks the two rows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lock {
    /// Exclusively, to take away what stands between two rows that exist.
    Existing,
    /// Exclusively, after inserting a missing row.
    Insert,
    /// Shared, after inserting a missing row: only to read what stands
    /// between the two.
    Shared,
}

/// Locks the rows of `first_account` and `second_account` as `lock` says,
/// the smaller id first, see the module docs. A missing row is inserted
/// just before it is locked, except with [`Lock::Existing`]: that answers
/// `None`, which means that no edge between the two exists, and may hold the
/// lock of the first row. Returns the counts of `first_account`.
///
/// Each `SELECT` reads only the row it locks.
async fn lock_accounts(
    conn: &mut PgConnection,
    first_account: &AccountId,
    second_account: &AccountId,
    lock: Lock,
    env: &Env,
) -> Result<Option<LockedCounts>, Failure> {
    let (first, second) = if id(first_account) < id(second_account) {
        (first_account, second_account)
    } else {
        (second_account, first_account)
    };
    let select = match lock {
        Lock::Existing | Lock::Insert => {
            "SELECT following_count, block_count FROM social.accounts WHERE account = $1 FOR UPDATE"
        }
        Lock::Shared => {
            "SELECT following_count, block_count FROM social.accounts WHERE account = $1 FOR SHARE"
        }
    };
    let mut counts = None;
    for (index, account) in [first, second].into_iter().enumerate() {
        if lock != Lock::Existing {
            sqlx::query("INSERT INTO social.accounts (account) VALUES ($1) ON CONFLICT DO NOTHING")
                .bind(id(account))
                .execute(&mut *conn)
                .await?;
        }
        let row: Option<(i32, i32)> = sqlx::query_as(select)
            .bind(id(account))
            .fetch_optional(&mut *conn)
            .await?;
        let Some((following, blocks)) = row else {
            return Ok(None);
        };
        if account == first_account {
            counts = Some(LockedCounts {
                following: u32::try_from(following)
                    .map_err(|_| Failure::Internal("a negative count in the database"))?,
                blocks: u32::try_from(blocks)
                    .map_err(|_| Failure::Internal("a negative block count in the database"))?,
            });
        }
        if index == 0 {
            hook!(env, FirstAccountLocked);
        }
    }
    hook!(env, AccountsLocked);
    Ok(counts)
}

/// Whether `follower` follows `followee`, in a statement of its own.
async fn edge_exists(
    conn: &mut PgConnection,
    follower: &AccountId,
    followee: &AccountId,
) -> Result<bool, Failure> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM social.follows WHERE follower = $1 AND followee = $2)",
    )
    .bind(id(follower))
    .bind(id(followee))
    .fetch_one(&mut *conn)
    .await?)
}

/// Inserts the edge from `follower` to `followee` and adds it to both
/// counts. The caller holds both account rows and knows the edge is
/// missing. With [`delete_edge`], the only code that changes a count.
async fn insert_edge(
    conn: &mut PgConnection,
    follower: &AccountId,
    followee: &AccountId,
    kind: PageKind,
) -> Result<(), Failure> {
    let following_position: i64 = sqlx::query_scalar(
        "UPDATE social.accounts
         SET following_count = following_count + 1, following_issued = following_issued + 1
         WHERE account = $1
         RETURNING following_issued",
    )
    .bind(id(follower))
    .fetch_one(&mut *conn)
    .await?;
    let follower_position: i64 = sqlx::query_scalar(
        "UPDATE social.accounts
         SET follower_count = follower_count + 1, follower_issued = follower_issued + 1
         WHERE account = $1
         RETURNING follower_issued",
    )
    .bind(id(followee))
    .fetch_one(&mut *conn)
    .await?;
    sqlx::query(
        "INSERT INTO social.follows
             (follower, followee, following_position, follower_position, kind)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(id(follower))
    .bind(id(followee))
    .bind(following_position)
    .bind(follower_position)
    .bind(kind_to_db(kind))
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Deletes the edge from `follower` to `followee` if it exists, and takes
/// it from both counts. The caller holds both account rows. Returns
/// whether an edge was deleted.
async fn delete_edge(
    conn: &mut PgConnection,
    follower: &AccountId,
    followee: &AccountId,
) -> Result<bool, Failure> {
    let deleted = sqlx::query("DELETE FROM social.follows WHERE follower = $1 AND followee = $2")
        .bind(id(follower))
        .bind(id(followee))
        .execute(&mut *conn)
        .await?
        .rows_affected();
    if deleted == 0 {
        return Ok(false);
    }
    sqlx::query(
        "UPDATE social.accounts SET following_count = following_count - 1 WHERE account = $1",
    )
    .bind(id(follower))
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "UPDATE social.accounts SET follower_count = follower_count - 1 WHERE account = $1",
    )
    .bind(id(followee))
    .execute(&mut *conn)
    .await?;
    Ok(true)
}

/// Publishes `event` in the caller's transaction.
async fn record<E: Event>(
    tx: &mut Transaction<'static, Postgres>,
    event: &E,
) -> Result<(), Failure> {
    match publish(tx, event).await {
        Ok(_) => Ok(()),
        Err(ws_core::Error::Database(err)) => Err(Failure::Database(err)),
        Err(_) => Err(Failure::Internal("an event could not be published")),
    }
}

/// `follower` follows `followee`. The two differ: the route refuses a
/// follow of oneself before it calls this. Publishes `social.followed` in
/// the same transaction if the follow began.
///
/// An account that follows [`FOLLOWING_LIMIT`] accounts can follow no
/// more. The check reads the count from the follower's locked row, so two
/// follows of one account at once never pass it together. A follow that
/// exists already succeeds even at the limit, and changes nothing.
///
/// Refuses with `account_deleted` if either account is deleted, or if a
/// decision closed the followee's, and with `page_not_found` if `followee` is
/// neither a person's account nor one of `pages` that is public now. That is
/// asked first and answers one way, so nobody learns of a page they may not
/// read, a former follower included.
pub(crate) async fn follow(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    pages: &[&dyn Pages],
    follower: &AccountId,
    followee: &AccountId,
    env: &Env,
) -> Result<Follow, Failure> {
    let mut tx = begin(pool).await?;
    let followed = lock_standing(&mut tx, standing, follower, followee, env).await?;
    if followed == Standing::Deleted || is_hidden(&mut tx, standing, followee).await? {
        return Err(deleted());
    }
    let mut kind = (followed == Standing::Active).then_some(PageKind::Person);
    for pages in pages {
        if kind.is_none() {
            let public = pages.lock_public(&mut tx, followee).await;
            kind = public.map_err(lookup_failure)?.then_some(pages.kind());
        }
    }
    let kind = kind.ok_or_else(page_not_found)?;
    let counts = lock_accounts(&mut tx, follower, followee, Lock::Insert, env)
        .await?
        .ok_or(Failure::Internal(
            "an account row vanished after its insert",
        ))?;
    if edge_exists(&mut tx, follower, followee).await? {
        tx.rollback().await?;
        return Ok(Follow::Already);
    }
    if counts.following >= FOLLOWING_LIMIT {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::FollowingLimitReached,
            "This account follows 5,000 accounts, the most it may.",
        ));
    }
    // A blocked account cannot follow its blocker, and the blocker cannot
    // follow the account they blocked.
    if !blocked_among(&mut tx, follower, std::slice::from_ref(followee))
        .await?
        .is_empty()
    {
        tx.rollback().await?;
        return Err(not_allowed());
    }
    insert_edge(&mut tx, follower, followee, kind).await?;
    record(
        &mut tx,
        &Followed {
            follower: text::hex(follower.as_bytes()),
            followee: text::hex(followee.as_bytes()),
        },
    )
    .await?;
    hook!(env, ChangeRecorded);
    tx.commit().await?;
    Ok(Follow::Started)
}

/// `follower` stops following `followee`. Publishes `social.unfollowed`
/// in the same transaction if it followed. Returns whether it did.
///
/// Refuses with `account_deleted` if the follower is deleted. If the
/// followee is, changes nothing: the deletion handler removes the edge.
pub(crate) async fn unfollow(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    follower: &AccountId,
    followee: &AccountId,
    env: &Env,
) -> Result<bool, Failure> {
    let mut tx = begin(pool).await?;
    if lock_standing(&mut tx, standing, follower, followee, env).await? == Standing::Deleted {
        tx.rollback().await?;
        return Ok(false);
    }
    if lock_accounts(&mut tx, follower, followee, Lock::Existing, env)
        .await?
        .is_none()
        || !delete_edge(&mut tx, follower, followee).await?
    {
        tx.rollback().await?;
        return Ok(false);
    }
    record(
        &mut tx,
        &Unfollowed {
            follower: text::hex(follower.as_bytes()),
            followee: text::hex(followee.as_bytes()),
        },
    )
    .await?;
    hook!(env, ChangeRecorded);
    tx.commit().await?;
    Ok(true)
}

/// `account` removes `follower` from its followers. Publishes
/// `social.follower_removed` in the same transaction if `follower`
/// followed it. Returns whether it did.
///
/// Refuses with `account_deleted` if `account` is deleted. If the
/// follower is, changes nothing: the deletion handler removes the edge.
pub(crate) async fn remove_follower(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    account: &AccountId,
    follower: &AccountId,
    env: &Env,
) -> Result<bool, Failure> {
    let mut tx = begin(pool).await?;
    if lock_standing(&mut tx, standing, account, follower, env).await? == Standing::Deleted {
        tx.rollback().await?;
        return Ok(false);
    }
    if lock_accounts(&mut tx, follower, account, Lock::Existing, env)
        .await?
        .is_none()
        || !delete_edge(&mut tx, follower, account).await?
    {
        tx.rollback().await?;
        return Ok(false);
    }
    record(
        &mut tx,
        &FollowerRemoved {
            follower: text::hex(follower.as_bytes()),
            followee: text::hex(account.as_bytes()),
        },
    )
    .await?;
    hook!(env, ChangeRecorded);
    tx.commit().await?;
    Ok(true)
}

/// Whether `follower` follows `followee`: never a deleted followee, nor a
/// page that is not public. Refuses a deleted follower.
pub(crate) async fn follows(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    pages: &[&dyn Pages],
    follower: &AccountId,
    followee: &AccountId,
) -> Result<bool, Failure> {
    let mut tx = begin_read(pool).await?;
    refuse_deleted_caller(&mut tx, standing, follower).await?;
    let kind: Option<Option<i16>> =
        sqlx::query_scalar("SELECT kind FROM social.follows WHERE follower = $1 AND followee = $2")
            .bind(id(follower))
            .bind(id(followee))
            .fetch_optional(&mut *tx)
            .await?;
    let follows = match kind {
        Some(kind) => {
            shown_kinds(&mut tx, pages, &[(*followee, kind)]).await? != [None]
                && deleted_among(&mut tx, standing, std::slice::from_ref(followee))
                    .await?
                    .is_empty()
        }
        None => false,
    };
    tx.commit().await?;
    Ok(follows)
}

/// A list that a page reads.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Rows<'a> {
    /// The list `List` of the account.
    OfAccount(&'a AccountId, List),
    /// The accounts that like the post.
    Likes(&'a ContentId),
}

/// Up to `fetch` rows of `rows` with a position of at most `upto`, newest
/// first, as (other account, position, the stored kind of a follow of it,
/// which is a person's in every list but the followed).
async fn list_rows(
    conn: &mut PgConnection,
    rows: Rows<'_>,
    upto: i64,
    fetch: i64,
) -> Result<Vec<(Vec<u8>, i64, Option<i16>)>, Failure> {
    let (sql, key) = match rows {
        Rows::OfAccount(account, List::Following) => (
            "SELECT followee, following_position, kind FROM social.follows
             WHERE follower = $1 AND following_position <= $2
             ORDER BY following_position DESC
             LIMIT $3",
            id(account).to_vec(),
        ),
        Rows::OfAccount(account, List::Followers) => (
            "SELECT follower, follower_position, 0::smallint FROM social.follows
             WHERE followee = $1 AND follower_position <= $2
             ORDER BY follower_position DESC
             LIMIT $3",
            id(account).to_vec(),
        ),
        Rows::OfAccount(account, List::Blocks) => (
            "SELECT blocked, position, 0::smallint FROM social.blocks
             WHERE blocker = $1 AND position <= $2
             ORDER BY position DESC
             LIMIT $3",
            id(account).to_vec(),
        ),
        Rows::Likes(post_id) => (
            "SELECT liker, position, 0::smallint FROM social.post_likes
             WHERE post_id = $1 AND position <= $2
             ORDER BY position DESC
             LIMIT $3",
            post_id.to_bytes().to_vec(),
        ),
    };
    Ok(sqlx::query_as(sql)
        .bind(key)
        .bind(upto)
        .bind(fetch)
        .fetch_all(&mut *conn)
        .await?)
}

/// The most rows one batch of [`page`] reads.
const MAX_PAGE_BATCH: i64 = 1024;

/// One page of a list of `account`: at most `limit` accounts with a
/// position below `before`, or from the newest if `before` is `None`,
/// newest first, in one read snapshot. Refuses a deleted `account`. See
/// [`visible_page`].
pub(crate) async fn page(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    pages: &[&dyn Pages],
    account: &AccountId,
    list: List,
    before: Option<u64>,
    limit: u32,
) -> Result<Page, Failure> {
    let mut tx = begin_read(pool).await?;
    refuse_deleted_caller(&mut tx, standing, account).await?;
    let page = visible_page(
        &mut tx,
        standing,
        pages,
        Rows::OfAccount(account, list),
        before,
        limit,
    )
    .await?;
    tx.commit().await?;
    Ok(page)
}

/// One page of `rows`: at most `limit` accounts with a position below
/// `before`, or from the newest if `before` is `None`, newest first, in
/// the caller's read snapshot.
///
/// Leaves out the accounts that are deleted and the followed pages that are
/// not public, before it chooses the page:
/// it reads the list in batches, drops those of each, and
/// goes on until it holds `limit + 1` visible accounts or the list ends.
/// The first `limit` are the page, the extra one tells that the list goes
/// on, and the cursor is the position of the page's last account. So the
/// page size and the cursor depend only on visible rows, and a page is
/// short only at the end of the list.
///
/// The first batch reads `limit + 1` rows and each further batch twice as
/// many, up to [`MAX_PAGE_BATCH`]. Rows of a deleted account stay until
/// the social erasure removes them, so a run of them costs a page that
/// passes it more batches until then.
async fn visible_page(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    pages: &[&dyn Pages],
    rows: Rows<'_>,
    before: Option<u64>,
    limit: u32,
) -> Result<Page, Failure> {
    // The largest position of the page. A cursor is at least 1, so the
    // position below it is at least 0. Without a cursor the page starts at
    // the largest position the database holds, and includes a row there.
    let mut upto = match before {
        Some(position) => position_to_db(position)?.saturating_sub(1),
        None => i64::MAX,
    };
    let take = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut batch = i64::from(limit) + 1;
    let mut visible: Vec<((AccountId, PageKind), u64)> = Vec::with_capacity(take + 1);
    loop {
        let found = list_rows(conn, rows, upto, batch).await?;
        let ended = i64::try_from(found.len()).unwrap_or(i64::MAX) < batch;
        let mut read = Vec::with_capacity(found.len());
        let mut positions = Vec::with_capacity(found.len());
        for (other, position, kind) in found {
            read.push((text::account_from_db(&other)?, kind));
            positions.push(position);
        }
        if let Some(position) = positions.last() {
            upto = position.saturating_sub(1);
        }
        let others: Vec<AccountId> = read.iter().map(|(other, _)| *other).collect();
        let gone = deleted_among(conn, standing, &others).await?;
        let kinds = shown_kinds(conn, pages, &read).await?;
        for ((other, kind), position) in others.into_iter().zip(kinds).zip(positions) {
            if let Some(kind) = kind.filter(|_| !gone.contains(&other)) {
                visible.push(((other, kind), position_from_db(position)?));
            }
        }
        if visible.len() > take || ended {
            break;
        }
        batch = (batch * 2).min(MAX_PAGE_BATCH);
    }
    let more = visible.len() > take;
    visible.truncate(take);
    let next = if more {
        visible.last().map(|(_, position)| *position)
    } else {
        None
    };
    Ok(Page {
        accounts: visible.into_iter().map(|(other, _)| other).collect(),
        next,
    })
}

/// Every account `account` follows, in no particular order, on the
/// caller's connection. At most [`FOLLOWING_LIMIT`] rows.
pub(crate) async fn following_all(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Vec<AccountId>, Failure> {
    let rows: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT followee FROM social.follows WHERE follower = $1")
            .bind(id(account))
            .fetch_all(&mut *conn)
            .await?;
    rows.iter().map(|row| text::account_from_db(row)).collect()
}

/// The accounts of `others` that follow `account`. Locks nothing.
pub(crate) async fn followers_among(
    conn: &mut PgConnection,
    account: &AccountId,
    others: &[AccountId],
) -> Result<Vec<AccountId>, Failure> {
    let others: Vec<&[u8]> = others.iter().map(id).collect();
    let rows: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT follower FROM social.follows WHERE followee = $1 AND follower = ANY($2)",
    )
    .bind(id(account))
    .bind(&others)
    .fetch_all(&mut *conn)
    .await?;
    rows.iter().map(|row| text::account_from_db(row)).collect()
}

/// The band of each of `accounts`, in the same order, as
/// [`FollowGraph::follower_bands`](ws_core::FollowGraph::follower_bands) says.
/// The two first bytes of a keyed hash of the account say how far above each
/// round number its next band begins. They stay the same for good: one drawn
/// anew each month would tell the number after enough months. Locks nothing.
pub(crate) async fn follower_bands(
    conn: &mut PgConnection,
    accounts: &[AccountId],
) -> Result<Vec<FollowerBand>, Failure> {
    let ids: Vec<&[u8]> = accounts.iter().map(id).collect();
    let reached: Vec<i64> = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM UNNEST(ARRAY[1000, 10000, 100000, 1000000]) round
                 WHERE coalesce(a.follower_count, 0) * 655360 >= round::bigint
                     * (655360 + get_byte(h.hash, 0) * 256 + get_byte(h.hash, 1)))
         FROM UNNEST($1::bytea[]) WITH ORDINALITY asked (account, place)
         CROSS JOIN social.band_key k
         CROSS JOIN LATERAL (SELECT sha256(uuid_send(k.key) || asked.account)) h (hash)
         LEFT JOIN social.accounts a ON a.account = asked.account
         ORDER BY asked.place",
    )
    .bind(&ids)
    .fetch_all(conn)
    .await?;
    let band = |reached: i64| {
        let at = usize::try_from(reached).ok();
        at.and_then(|at| FollowerBand::ALL.get(at).copied())
            .ok_or(Failure::Internal("more bands than there are"))
    };
    reached.into_iter().map(band).collect()
}

/// The counts of `account`. An account without a row has none. Refuses a
/// deleted `account`.
///
/// Until the deletion handler of another account has run, a count still
/// includes a follow with that account.
///
/// Leaves out the followed pages that are not public.
pub(crate) async fn counts(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    pages: &[&dyn Pages],
    account: &AccountId,
) -> Result<Counts, Failure> {
    let mut tx = begin_read(pool).await?;
    refuse_deleted_caller(&mut tx, standing, account).await?;
    let row: Option<(i32, i64)> = sqlx::query_as(
        "SELECT following_count, follower_count FROM social.accounts WHERE account = $1",
    )
    .bind(id(account))
    .fetch_optional(&mut *tx)
    .await?;
    let others: Vec<([u8; 16], Option<i16>)> = sqlx::query_as(
        "SELECT followee, kind FROM social.follows
         WHERE follower = $1 AND kind IS DISTINCT FROM 0",
    )
    .bind(id(account))
    .fetch_all(&mut *tx)
    .await?;
    let others: Vec<_> = others
        .iter()
        .map(|(page, kind)| (AccountId::from_bytes(*page), *kind))
        .collect();
    let shown = shown_kinds(&mut tx, pages, &others).await?;
    tx.commit().await?;
    let hidden = shown.iter().filter(|kind| kind.is_none()).count();
    let (following, followers) = row.unwrap_or((0, 0));
    Ok(Counts {
        following: usize::try_from(following)
            .ok()
            .and_then(|following| u32::try_from(following.checked_sub(hidden)?).ok())
            .ok_or(Failure::Internal("a negative count in the database"))?,
        followers: u64::try_from(followers)
            .map_err(|_| Failure::Internal("a negative count in the database"))?,
    })
}

/// How many accounts follow the organisation or project `page`, for `member`,
/// who belongs to it. Refuses with `page_not_found` anyone else, whatever
/// exists, and a deleted `member` with `account_deleted`.
pub(crate) async fn page_followers(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    pages: &[&dyn Pages],
    member: &AccountId,
    page: &AccountId,
) -> Result<u64, Failure> {
    let mut tx = begin_read(pool).await?;
    refuse_deleted_caller(&mut tx, standing, member).await?;
    let mut belongs = false;
    for pages in pages {
        let member = pages.has_member(&mut tx, page, member).await;
        belongs |= member.map_err(lookup_failure)?;
    }
    if !belongs {
        return Err(page_not_found());
    }
    let followers = follower_count(&mut tx, page).await?;
    tx.commit().await?;
    Ok(followers)
}

/// How many accounts follow `account`, for a caller that checked who asks.
pub(crate) async fn follower_count(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<u64, Failure> {
    let followers: Option<i64> =
        sqlx::query_scalar("SELECT follower_count FROM social.accounts WHERE account = $1")
            .bind(id(account))
            .fetch_optional(conn)
            .await?;
    u64::try_from(followers.unwrap_or(0))
        .map_err(|_| Failure::Internal("a negative count in the database"))
}

// Likes of posts and stories.

/// What a like is of, with the module that publishes it. Where a name below
/// says post, it means either.
#[derive(Clone, Copy)]
pub(crate) enum Work<'a> {
    /// A post.
    Post(&'a dyn PublishedPosts),
    /// A story, which has likes only while it is live, and the pages that say
    /// who is in a project.
    Story(&'a dyn PublishedStories, &'a [&'a dyn Pages]),
}

impl Work<'_> {
    const fn is_story(self) -> bool {
        matches!(self, Self::Story(..))
    }

    /// The account of `id` if the hub publishes it where `reader` reads it. Then
    /// it stays published until the caller's transaction ends.
    async fn lock(
        self,
        conn: &mut PgConnection,
        id: &ContentId,
        reader: &AccountId,
    ) -> Result<Option<AccountId>, Failure> {
        match self {
            Self::Post(posts) => {
                let author = posts.lock_post(conn, id, Some(reader)).await;
                author.map_err(lookup_failure)
            }
            Self::Story(stories, pages) => {
                let story = stories.lock_live(conn, id).await.map_err(lookup_failure)?;
                let story = story.map(|story| (*id, story));
                let read = read_by(conn, pages, reader, story.into_iter().collect()).await?;
                Ok(read.first().map(|(_, author)| *author))
            }
        }
    }

    /// The accounts of those of `ids` that the hub publishes where `reader`
    /// reads them. Locks nothing.
    async fn accounts(
        self,
        conn: &mut PgConnection,
        ids: &[ContentId],
        reader: &AccountId,
    ) -> Result<Vec<(ContentId, AccountId)>, Failure> {
        match self {
            Self::Post(posts) => {
                let accounts = posts.post_accounts(conn, ids, Some(reader)).await;
                accounts.map_err(lookup_failure)
            }
            Self::Story(stories, pages) => {
                let live = stories.live_among(conn, ids).await;
                read_by(conn, pages, reader, live.map_err(lookup_failure)?).await
            }
        }
    }

    const fn not_found(self) -> Failure {
        match self {
            Self::Post(_) => Failure::refuse(
                Code::PostNotFound,
                "No post the hub publishes has this id, or the caller may not read its likes.",
            ),
            Self::Story(..) => Failure::refuse(
                Code::StoryNotFound,
                "No live story has this id, or the caller may not read its likes.",
            ),
        }
    }
}

/// Those of `stories` that `reader` reads, each with its account: one for the
/// members of a project only as one of them.
async fn read_by(
    conn: &mut PgConnection,
    pages: &[&dyn Pages],
    reader: &AccountId,
    stories: Vec<(ContentId, LiveStory)>,
) -> Result<Vec<(ContentId, AccountId)>, Failure> {
    let projects: Vec<AccountId> = stories.iter().filter_map(|(_, s)| s.project).collect();
    let read = read_as_member(pages, conn, Some(reader), &projects).await;
    let read = read.map_err(lookup_failure)?;
    let stories = stories
        .into_iter()
        .filter(|(_, story)| story.project.is_none_or(|project| read.contains(&project)));
    Ok(stories.map(|(id, story)| (id, story.author)).collect())
}

/// The page of a post's likes, for its author: the total and one page of
/// the accounts that like it, newest like first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LikesPage {
    pub(crate) total: u64,
    pub(crate) page: Page,
}

/// `liker` likes `post_id`. Changes nothing if it did already.
///
/// The locks, in this order, see the module docs: the post, shared, through
/// [`Work::lock`]; the standing of the liker and of the post's account, shared;
/// whether a block stands between the two ([`lock_blocked_between`]); the
/// post's row in `liked_posts`, inserted
/// just before it is locked if it is missing. The like and the total
/// change only while the row is held.
///
/// Refuses with `post_not_found` or `story_not_found` if the hub never
/// published the post, or deleted it, or deleted or closed its account, or the
/// story ended, with `account_deleted` if the hub deleted the liker, and with
/// `like_not_allowed` if a block stands between the liker and the post's
/// account. Publishes nothing.
pub(crate) async fn like(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    work: Work<'_>,
    liker: &AccountId,
    post_id: &ContentId,
    env: &Env,
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    let Some(author) = work.lock(&mut tx, post_id, liker).await? else {
        tx.rollback().await?;
        return Err(work.not_found());
    };
    hook!(env, PostLocked);
    let author_standing = lock_standing(&mut tx, standing, liker, &author, env).await?;
    if author_standing == Standing::Deleted || is_hidden(&mut tx, standing, &author).await? {
        tx.rollback().await?;
        return Err(work.not_found());
    }
    if lock_blocked_between(&mut tx, liker, &author)
        .await?
        .contains(&true)
    {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::LikeNotAllowed,
            match work {
                Work::Post(_) => "This account cannot like this post.",
                Work::Story(..) => "This account cannot like this story.",
            },
        ));
    }
    let post = &post_id.to_bytes()[..];
    sqlx::query(
        "INSERT INTO social.liked_posts (post_id, author) VALUES ($1, $2)
         ON CONFLICT DO NOTHING",
    )
    .bind(post)
    .bind(id(&author))
    .execute(&mut *tx)
    .await?;
    // A statement of its own that reads only the row it locks, see the
    // module docs.
    let recorded: Vec<u8> =
        sqlx::query_scalar("SELECT author FROM social.liked_posts WHERE post_id = $1 FOR UPDATE")
            .bind(post)
            .fetch_one(&mut *tx)
            .await?;
    if recorded != id(&author) {
        return Err(Failure::Internal("a liked post with another author"));
    }
    hook!(env, LikedPostLocked);
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM social.post_likes WHERE liker = $1 AND post_id = $2)",
    )
    .bind(id(liker))
    .bind(post)
    .fetch_one(&mut *tx)
    .await?;
    if exists {
        tx.rollback().await?;
        return Ok(());
    }
    let position: i64 = sqlx::query_scalar(
        "UPDATE social.liked_posts
         SET like_total = like_total + 1, likes_issued = likes_issued + 1
         WHERE post_id = $1
         RETURNING likes_issued",
    )
    .bind(post)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO social.post_likes (liker, post_id, position, story) VALUES ($1, $2, $3, $4)",
    )
    .bind(id(liker))
    .bind(post)
    .bind(position)
    .bind(work.is_story())
    .execute(&mut *tx)
    .await?;
    hook!(env, ChangeRecorded);
    tx.commit().await?;
    Ok(())
}

/// `liker` takes back its like of the post `post_id`, or with `story` of the
/// story, if it has one. Whether it exists makes no difference.
///
/// Locks the liker's standing, shared, then the post's row in
/// `liked_posts`. Refuses with `account_deleted` if the hub deleted the
/// liker. Publishes nothing.
pub(crate) async fn unlike(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    story: bool,
    liker: &AccountId,
    post_id: &ContentId,
    env: &Env,
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    let standings = standing
        .lock_standing(&mut tx, std::slice::from_ref(liker))
        .await
        .map_err(lookup_failure)?;
    if standings.contains(&Standing::Deleted) {
        tx.rollback().await?;
        return Err(deleted());
    }
    hook!(env, StandingLocked);
    let post = &post_id.to_bytes()[..];
    let held: Option<i32> =
        sqlx::query_scalar("SELECT 1 FROM social.liked_posts WHERE post_id = $1 FOR UPDATE")
            .bind(post)
            .fetch_optional(&mut *tx)
            .await?;
    hook!(env, LikedPostLocked);
    let removed = match held {
        Some(_) => sqlx::query(
            "DELETE FROM social.post_likes WHERE liker = $1 AND post_id = $2 AND story = $3",
        )
        .bind(id(liker))
        .bind(post)
        .bind(story)
        .execute(&mut *tx)
        .await?
        .rows_affected(),
        None => 0,
    };
    if removed == 0 {
        tx.rollback().await?;
        return Ok(());
    }
    sqlx::query("UPDATE social.liked_posts SET like_total = like_total - 1 WHERE post_id = $1")
        .bind(post)
        .execute(&mut *tx)
        .await?;
    hook!(env, ChangeRecorded);
    tx.commit().await?;
    Ok(())
}

/// Whether `liker` likes each post of `post_ids`, in the same order, in
/// one read snapshot. A post the hub never published, deleted, or whose
/// account it deleted is not liked, also before the handlers that remove
/// its likes have run. Refuses a deleted `liker`.
pub(crate) async fn liked(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    posts: &dyn PublishedPosts,
    liker: &AccountId,
    post_ids: &[ContentId],
) -> Result<Vec<bool>, Failure> {
    let mut tx = begin_read(pool).await?;
    refuse_deleted_caller(&mut tx, standing, liker).await?;
    let ids: Vec<Vec<u8>> = post_ids
        .iter()
        .map(|post| post.to_bytes().to_vec())
        .collect();
    let rows: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT post_id FROM social.post_likes WHERE liker = $1 AND post_id = ANY($2)",
    )
    .bind(id(liker))
    .bind(&ids)
    .fetch_all(&mut *tx)
    .await?;
    let mut found = Vec::with_capacity(rows.len());
    for row in rows {
        found.push(text::post_id_from_db(&row)?);
    }
    let live = published_among(&mut tx, standing, Work::Post(posts), &found, liker).await?;
    tx.commit().await?;
    Ok(post_ids.iter().map(|post| live.contains(post)).collect())
}

/// Those of `ids` that the hub publishes, where `reader` reads them, for an
/// account it did not delete, in the caller's snapshot.
async fn published_among(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    work: Work<'_>,
    ids: &[ContentId],
    reader: &AccountId,
) -> Result<Vec<ContentId>, Failure> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let published = work.accounts(&mut *conn, ids, reader).await?;
    let authors: Vec<AccountId> = published.iter().map(|(_, author)| *author).collect();
    let gone = deleted_among(conn, standing, &authors).await?;
    let live = published
        .into_iter()
        .filter(|(_, author)| !gone.contains(author));
    Ok(live.map(|(id, _)| id).collect())
}

/// How many likes one page of [`liked_stories`] reads.
const LIKED_STORIES_PAGE: i64 = 100;

/// The live stories that `liker` likes and reads after the id `after`, in the
/// order of their ids, in one read snapshot, and the id to read on after, or
/// `None` on the last page. A page can hold fewer than it read, also none: the likes of
/// a story that just ended go later. Refuses a deleted `liker`.
pub(crate) async fn liked_stories(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    stories: Work<'_>,
    liker: &AccountId,
    after: Option<ContentId>,
) -> Result<(Vec<ContentId>, Option<ContentId>), Failure> {
    let mut tx = begin_read(pool).await?;
    refuse_deleted_caller(&mut tx, standing, liker).await?;
    let after = after.map(|story| story.to_bytes().to_vec());
    let rows: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT post_id FROM social.post_likes WHERE liker = $1 AND story AND post_id > $2
         ORDER BY post_id LIMIT $3",
    )
    .bind(id(liker))
    .bind(after.unwrap_or_default())
    .bind(LIKED_STORIES_PAGE)
    .fetch_all(&mut *tx)
    .await?;
    let read = rows.iter().map(|row| text::post_id_from_db(row));
    let mut found = read.collect::<Result<Vec<_>, _>>()?;
    let full = i64::try_from(found.len()) == Ok(LIKED_STORIES_PAGE);
    let next = found.last().copied().filter(|_| full);
    let live = published_among(&mut tx, standing, stories, &found, liker).await?;
    tx.commit().await?;
    found.retain(|story| live.contains(story));
    Ok((found, next))
}

/// The total of `post_id`'s likes and one page of the accounts that like
/// it, newest like first, in one read snapshot, for `author`. See
/// [`visible_page`] for the page.
///
/// Refuses a deleted `author` with `account_deleted`. Refuses with
/// `post_not_found` or `story_not_found` if the hub never published the post,
/// deleted it, or published it for another account than `author` or in a
/// private project that `author` left, or the story ended: the answers are
/// the same, so nobody but the author learns anything of the post's
/// likes, not even whether it has any.
///
/// The total counts every stored like. Until the deletion handler of a
/// liker has run, it still includes that liker's like, which the page
/// leaves out.
pub(crate) async fn likes_page(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    work: Work<'_>,
    author: &AccountId,
    post_id: &ContentId,
    before: Option<u64>,
    limit: u32,
) -> Result<LikesPage, Failure> {
    let mut tx = begin_read(pool).await?;
    let total = own_total(&mut tx, standing, work, (author, author), post_id).await?;
    let page = visible_page(&mut tx, standing, &[], Rows::Likes(post_id), before, limit).await?;
    tx.commit().await?;
    Ok(LikesPage { total, page })
}

/// The total of [`likes_page`] alone, with its refusals: for the members of
/// the organisation `author`, who do not learn who liked. The `member` asks: of
/// a post in a project that is not public, one who reads it there.
pub(crate) async fn likes_total(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    work: Work<'_>,
    (author, member): (&AccountId, &AccountId),
    post_id: &ContentId,
) -> Result<u64, Failure> {
    let mut tx = begin_read(pool).await?;
    own_total(&mut tx, standing, work, (author, member), post_id).await
}

async fn own_total(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    work: Work<'_>,
    (author, reader): (&AccountId, &AccountId),
    post_id: &ContentId,
) -> Result<u64, Failure> {
    refuse_deleted_caller(&mut *conn, standing, author).await?;
    let published = work
        .accounts(&mut *conn, std::slice::from_ref(post_id), reader)
        .await?;
    if !published
        .iter()
        .any(|(post, owner)| post == post_id && owner == author)
    {
        return Err(work.not_found());
    }
    let total: Option<i64> =
        sqlx::query_scalar("SELECT like_total FROM social.liked_posts WHERE post_id = $1")
            .bind(&post_id.to_bytes()[..])
            .fetch_optional(&mut *conn)
            .await?;
    u64::try_from(total.unwrap_or(0))
        .map_err(|_| Failure::Internal("a negative total in the database"))
}

/// How many accounts like each of `post_ids` that is a post of `author`, for a
/// caller that checked who asks. One that nobody ever liked is left out.
pub(crate) async fn like_totals(
    conn: &mut PgConnection,
    author: &AccountId,
    post_ids: &[ContentId],
) -> Result<Vec<(ContentId, u64)>, Failure> {
    let ids: Vec<_> = post_ids.iter().map(|id| id.to_bytes().to_vec()).collect();
    let rows: Vec<(Vec<u8>, i64)> = sqlx::query_as(
        "SELECT post_id, like_total FROM social.liked_posts
         WHERE post_id = ANY($1) AND author = $2",
    )
    .bind(ids)
    .bind(id(author))
    .fetch_all(conn)
    .await?;
    let total = |(post, total): (Vec<u8>, i64)| {
        let total = u64::try_from(total)
            .map_err(|_| Failure::Internal("a negative total in the database"))?;
        Ok((text::post_id_from_db(&post)?, total))
    };
    rows.into_iter().map(total).collect()
}

/// How many likes one batch of [`remove_post_likes`] deletes at most.
pub(crate) const LIKES_BATCH: i64 = 100;

/// Removes every like of `post_id` and then its row in `liked_posts`.
/// Publishes nothing.
///
/// Runs for a post whose account deleted it, from the handler of
/// `posts.post_deleted`, for a story that is over, from the one of
/// `stories.story_ended`, and for each post of a deleted account, from the
/// handler of `identity.account_deleted`. In both cases no like of the post
/// can be added any more: [`like`] holds the post id's lock and the
/// account's standing, so a like either committed before the deletion,
/// and this sees it, or finds the post or its account deleted.
///
/// Works in batches of at most [`LIKES_BATCH`] likes, each its own
/// transaction at `READ COMMITTED` that first locks the post's row. A
/// batch that finds the row gone ends: the work was done before. So the
/// handler is idempotent, and after a crash between batches the next
/// delivery goes on where the last committed batch stopped.
pub(crate) async fn remove_post_likes(
    pool: &PgPool,
    post_id: &ContentId,
    env: &Env,
) -> Result<(), Failure> {
    let post = &post_id.to_bytes()[..];
    loop {
        let mut tx = begin(pool).await?;
        let held: Option<i32> =
            sqlx::query_scalar("SELECT 1 FROM social.liked_posts WHERE post_id = $1 FOR UPDATE")
                .bind(post)
                .fetch_optional(&mut *tx)
                .await?;
        if held.is_none() {
            tx.rollback().await?;
            return Ok(());
        }
        hook!(env, ErasureLocked);
        let removed = sqlx::query(
            "DELETE FROM social.post_likes WHERE post_id = $1 AND position IN (
                 SELECT position FROM social.post_likes WHERE post_id = $1
                 ORDER BY position DESC LIMIT $2)",
        )
        .bind(post)
        .bind(LIKES_BATCH)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if removed < LIKES_BATCH.unsigned_abs() {
            sqlx::query("DELETE FROM social.liked_posts WHERE post_id = $1")
                .bind(post)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            return Ok(());
        }
        sqlx::query(
            "UPDATE social.liked_posts SET like_total = like_total - $2 WHERE post_id = $1",
        )
        .bind(post)
        .bind(i64::try_from(removed).map_err(|_| Failure::Internal("a batch beyond i64"))?)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
    }
}

/// Removes every like `account`, which the hub deleted, gave, and then
/// every like of its posts. Publishes nothing.
///
/// The likes it gave go in batches of at most [`LIKES_BATCH`], each its
/// own transaction at `READ COMMITTED`: it picks up to that many posts the
/// account likes, locks their rows in `liked_posts` in one statement in
/// the order of their ids, deletes the account's likes of them and takes
/// each from its post's total. Then [`remove_post_likes`] runs for each of
/// the account's posts that has a row. Every batch only deletes, so the
/// handler is idempotent and goes on after a crash with what is left.
///
/// No like of or by the account is added after the deletion: [`like`]
/// locks the standing of the liker and of the post's account before it
/// writes, see the module docs.
pub(crate) async fn erase_likes(
    pool: &PgPool,
    account: &AccountId,
    env: &Env,
) -> Result<(), Failure> {
    let me = id(account);
    loop {
        let mut tx = begin(pool).await?;
        let posts: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT post_id FROM social.post_likes WHERE liker = $1 ORDER BY post_id LIMIT $2",
        )
        .bind(me)
        .bind(LIKES_BATCH)
        .fetch_all(&mut *tx)
        .await?;
        if posts.is_empty() {
            tx.rollback().await?;
            break;
        }
        sqlx::query(
            "SELECT 1 FROM social.liked_posts WHERE post_id = ANY($1)
             ORDER BY post_id FOR UPDATE",
        )
        .bind(&posts)
        .execute(&mut *tx)
        .await?;
        hook!(env, ErasureLocked);
        // Each like's post has a row, so each deleted like updates exactly
        // one row.
        sqlx::query(
            "WITH gone AS (
                 DELETE FROM social.post_likes WHERE liker = $1 AND post_id = ANY($2)
                 RETURNING post_id)
             UPDATE social.liked_posts SET like_total = like_total - 1
             WHERE post_id IN (SELECT post_id FROM gone)",
        )
        .bind(me)
        .bind(&posts)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
    }
    loop {
        let posts: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT post_id FROM social.liked_posts WHERE author = $1 ORDER BY post_id LIMIT $2",
        )
        .bind(me)
        .bind(LIKES_BATCH)
        .fetch_all(pool)
        .await?;
        if posts.is_empty() {
            return Ok(());
        }
        for post in posts {
            remove_post_likes(pool, &text::post_id_from_db(&post)?, env).await?;
        }
    }
}

// Account deletion.

/// How many other accounts one batch of [`erase`] handles at most.
pub(crate) const ERASE_BATCH: i64 = 100;

/// The accounts at the other end of up to `$2` edges of `$1`, in the order
/// of their ids. Each side reads at most `$2` rows of an index that starts
/// with `$1` and is ordered by the other end: the primary key for the
/// accounts `$1` follows, `follows_by_followee_follower` for its followers.
/// So a batch costs the same for an account with millions of followers.
pub(crate) const ERASE_ENDS: &str = "SELECT other FROM (
         (SELECT followee AS other FROM social.follows WHERE follower = $1
          ORDER BY followee LIMIT $2)
         UNION
         (SELECT follower FROM social.follows WHERE followee = $1
          ORDER BY follower LIMIT $2)
     ) AS ends ORDER BY other LIMIT $2";

/// Locks the rows of `accounts` of the deleted `account` and of `others`,
/// in one statement in the order of their ids: the lock step of a batch of
/// [`erase`] and of [`erase_blocks`]. So two erasures at once never
/// deadlock. Returns whether `account` still has its row.
async fn lock_ends(
    conn: &mut PgConnection,
    account: &AccountId,
    others: &[Vec<u8>],
    env: &Env,
) -> Result<bool, Failure> {
    let me = id(account);
    let mut rows: Vec<&[u8]> = others.iter().map(Vec::as_slice).collect();
    rows.push(me);
    let locked: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT account FROM social.accounts WHERE account = ANY($1)
         ORDER BY account FOR UPDATE",
    )
    .bind(&rows)
    .fetch_all(&mut *conn)
    .await?;
    hook!(env, ErasureLocked);
    Ok(locked.iter().any(|row| row == me))
}

/// Removes every follow of and to `account`, which the hub deleted, or which
/// was a project that is gone, and then its row in `accounts`. Publishes nothing.
///
/// Works in batches, each its own transaction at `READ COMMITTED`: it
/// picks up to [`ERASE_BATCH`] accounts at the other end of an edge,
/// locks their rows and the deleted account's row in one statement in the
/// order of their ids, and in later statements deletes the edges between
/// them and takes each from the counts on both ends. A batch that finds
/// no edge left deletes the account's row. A batch that finds that row
/// gone ends: the work was done before. So the handler is idempotent, and
/// after a crash between batches the next delivery goes on where the last
/// committed batch stopped. See the module docs for the lock order.
pub(crate) async fn erase(pool: &PgPool, account: &AccountId, env: &Env) -> Result<(), Failure> {
    let me = id(account);
    loop {
        let mut tx = begin(pool).await?;
        let others: Vec<Vec<u8>> = sqlx::query_scalar(ERASE_ENDS)
            .bind(me)
            .bind(ERASE_BATCH)
            .fetch_all(&mut *tx)
            .await?;
        if !lock_ends(&mut tx, account, &others, env).await? {
            tx.rollback().await?;
            return Ok(());
        }
        if others.is_empty() {
            sqlx::query("DELETE FROM social.accounts WHERE account = $1")
                .bind(me)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            return Ok(());
        }
        // Each edge's other end has a row, so each deleted edge updates
        // exactly one row, and the counts of updated rows are the numbers
        // of deleted edges.
        let followed = sqlx::query(
            "WITH gone AS (
                 DELETE FROM social.follows WHERE follower = $1 AND followee = ANY($2)
                 RETURNING followee)
             UPDATE social.accounts SET follower_count = follower_count - 1
             WHERE account IN (SELECT followee FROM gone)",
        )
        .bind(me)
        .bind(&others)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        let followers = sqlx::query(
            "WITH gone AS (
                 DELETE FROM social.follows WHERE followee = $1 AND follower = ANY($2)
                 RETURNING follower)
             UPDATE social.accounts SET following_count = following_count - 1
             WHERE account IN (SELECT follower FROM gone)",
        )
        .bind(me)
        .bind(&others)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        sqlx::query(
            "UPDATE social.accounts
             SET following_count = following_count - $2, follower_count = follower_count - $3
             WHERE account = $1",
        )
        .bind(me)
        .bind(i32::try_from(followed).map_err(|_| Failure::Internal("a batch beyond i32"))?)
        .bind(i64::try_from(followers).map_err(|_| Failure::Internal("a batch beyond i64"))?)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
    }
}

// The account export.

/// How many rows one export query reads at most.
pub(crate) const EXPORT_PAGE: i64 = 100;

/// One page of a list of `account` for the export: up to [`EXPORT_PAGE`]
/// accounts with a position below `before`, newest first, without the
/// accounts that are deleted, each with the stored kind of a follow of it,
/// and the position to read on from, or `None` after the last page.
pub(crate) async fn export_page(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    account: &AccountId,
    list: List,
    before: Option<u64>,
) -> Result<(Vec<(AccountId, Option<PageKind>)>, Option<u64>), Failure> {
    let upto = match before {
        Some(position) => position_to_db(position)?.saturating_sub(1),
        None => i64::MAX,
    };
    let rows = list_rows(conn, Rows::OfAccount(account, list), upto, EXPORT_PAGE).await?;
    let full = rows.len() == usize::try_from(EXPORT_PAGE).unwrap_or(usize::MAX);
    let mut accounts = Vec::with_capacity(rows.len());
    let mut kinds = Vec::with_capacity(rows.len());
    let mut last = None;
    for (other, position, kind) in rows {
        accounts.push(text::account_from_db(&other)?);
        kinds.push(kind.and_then(kind_from_db));
        last = Some(position_from_db(position)?);
    }
    let gone = deleted_among(conn, standing, &accounts).await?;
    let mut found: Vec<_> = accounts.into_iter().zip(kinds).collect();
    found.retain(|(other, _)| !gone.contains(other));
    Ok((found, if full { last } else { None }))
}

/// A post in the export, and whether it is a story.
pub(crate) type ExportedWork = (ContentId, bool);

/// One page of the posts and stories `account` likes, for the export: up to
/// [`EXPORT_PAGE`] after `after`, in the order of their ids. Returns them and
/// the id to read on after, or `None` after the last page.
pub(crate) async fn export_likes_given(
    conn: &mut PgConnection,
    account: &AccountId,
    after: Option<ContentId>,
) -> Result<(Vec<ExportedWork>, Option<ContentId>), Failure> {
    let after = after
        .map(|post| post.to_bytes().to_vec())
        .unwrap_or_default();
    let rows: Vec<(Vec<u8>, bool)> = sqlx::query_as(
        "SELECT post_id, story FROM social.post_likes WHERE liker = $1 AND post_id > $2
         ORDER BY post_id LIMIT $3",
    )
    .bind(id(account))
    .bind(after)
    .bind(EXPORT_PAGE)
    .fetch_all(&mut *conn)
    .await?;
    let full = rows.len() == usize::try_from(EXPORT_PAGE).unwrap_or(usize::MAX);
    let mut posts = Vec::with_capacity(rows.len());
    for (row, story) in rows {
        posts.push((text::post_id_from_db(&row)?, story));
    }
    let next = posts.last().filter(|_| full).map(|(post, _)| *post);
    Ok((posts, next))
}

/// One page of how many like each post and story of the organisation `account`,
/// for the export: up to [`EXPORT_PAGE`] liked ones after `after`, by their id,
/// and the one to read on after, or `None` after the last page.
pub(crate) async fn export_like_totals(
    conn: &mut PgConnection,
    account: &AccountId,
    after: Option<ContentId>,
) -> Result<(Vec<(ExportedWork, i64)>, Option<ContentId>), Failure> {
    let rows: Vec<(Vec<u8>, bool, i64)> = sqlx::query_as(
        "SELECT post_id, EXISTS (SELECT 1 FROM social.post_likes l
                                 WHERE l.post_id = p.post_id AND l.story), like_total
         FROM social.liked_posts p
         WHERE author = $1 AND post_id > $2 AND like_total > 0 ORDER BY post_id LIMIT $3",
    )
    .bind(id(account))
    .bind(after.map_or_else(Vec::new, |post| post.to_bytes().to_vec()))
    .bind(EXPORT_PAGE)
    .fetch_all(conn)
    .await?;
    let full = rows.len() == usize::try_from(EXPORT_PAGE).unwrap_or(usize::MAX);
    let totals = rows
        .into_iter()
        .map(|(post, story, total)| Ok(((text::post_id_from_db(&post)?, story), total)))
        .collect::<Result<Vec<_>, Failure>>()?;
    let next = totals.last().filter(|_| full).map(|((post, _), _)| *post);
    Ok((totals, next))
}

/// Where a page of [`export_likes_received`] starts: after this post, or
/// in this post below this position.
pub(crate) type ReceivedPlace = (ContentId, u64);

/// One page of the likes of `account`'s posts and stories, for the export: up to
/// [`EXPORT_PAGE`] likes after `after`, by post id and in each post newest
/// like first, without the likes of deleted accounts. Returns the post ids
/// with their likers and the place to read on from, or `None` after the
/// last page.
pub(crate) async fn export_likes_received(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    account: &AccountId,
    after: Option<ReceivedPlace>,
) -> Result<(Vec<(ExportedWork, AccountId)>, Option<ReceivedPlace>), Failure> {
    let (post, below) = match after {
        Some((post, position)) => (post.to_bytes().to_vec(), position_to_db(position)?),
        None => (Vec::new(), i64::MAX),
    };
    let rows: Vec<(Vec<u8>, Vec<u8>, i64, bool)> = sqlx::query_as(
        "SELECT l.post_id, l.liker, l.position, l.story
         FROM social.liked_posts p JOIN social.post_likes l ON l.post_id = p.post_id
         WHERE p.author = $1
             AND (l.post_id > $2 OR (l.post_id = $2 AND l.position < $3))
         ORDER BY l.post_id, l.position DESC
         LIMIT $4",
    )
    .bind(id(account))
    .bind(post)
    .bind(below)
    .bind(EXPORT_PAGE)
    .fetch_all(&mut *conn)
    .await?;
    let full = rows.len() == usize::try_from(EXPORT_PAGE).unwrap_or(usize::MAX);
    let mut likes = Vec::with_capacity(rows.len());
    let mut last = None;
    for (post, liker, position, story) in rows {
        let post = text::post_id_from_db(&post)?;
        likes.push(((post, story), text::account_from_db(&liker)?));
        last = Some((post, position_from_db(position)?));
    }
    let likers: Vec<AccountId> = likes.iter().map(|(_, liker)| *liker).collect();
    let gone = deleted_among(conn, standing, &likers).await?;
    likes.retain(|(_, liker)| !gone.contains(liker));
    Ok((likes, if full { last } else { None }))
}
