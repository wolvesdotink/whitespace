//! The module's records: the follow graph and the counts of each account.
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
//! in the identity module, through [`ws_core::AccountStanding`] (step 0).
//! Then it takes exactly two locks of this module, in one global order:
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
//! | [`follow`], [`unfollow`], [`remove_follower`] | 0. standing of both accounts, shared; 1. the two rows of `accounts`, smaller id first |
//! | An account deletion (identity module) | the deleted account's standing, exclusive; then only tables of the identity module and the outbox |
//! | [`erase`], one batch | the rows of `accounts` of the deleted account and of up to [`ERASE_BATCH`] accounts it follows or that follow it, in one statement, in the order of their ids |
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
//! # Counts
//!
//! `following_count` and `follower_count` are stored on the account's
//! row, and only [`insert_edge`] and [`delete_edge`] change them, in the
//! same transaction as the edge, while the write holds both rows. So they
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
//! follow the order of the commits. A position says nothing about any
//! other account's lists, unlike a global sequence, whose gaps would show
//! how many follows happened elsewhere.

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{AccountStanding, Standing, publish};
use ws_protocol::AccountId;

use crate::env::Env;
use crate::error::{Code, Failure};
use crate::events::{Followed, FollowerRemoved, Unfollowed};
use crate::hooks::hook;
use crate::text;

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
}

/// One page of a list: the accounts, newest follow first, and the position
/// of the last one if the list goes on after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Page {
    pub(crate) accounts: Vec<AccountId>,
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

fn lookup_failure(error: ws_core::LookupError) -> Failure {
    match error {
        ws_core::LookupError::Database(err) => Failure::Database(err),
        ws_core::LookupError::Internal(what) => Failure::Internal(what),
        // The account standing signs nothing and has no work limit.
        ws_core::LookupError::HubKeyUnusable(_) => {
            Failure::Internal("an account standing lookup found a hub key unusable")
        }
        ws_core::LookupError::Busy => Failure::Internal("an account standing lookup was busy"),
    }
}

fn deleted() -> Failure {
    Failure::refuse(Code::AccountDeleted, "The hub deleted this account.")
}

/// Step 0 of the lock order: locks the standing of `caller` and `other`.
/// Refuses if the caller is deleted. Returns whether `other` is.
async fn lock_standing(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    other: &AccountId,
    env: &Env,
) -> Result<bool, Failure> {
    let standings = standing
        .lock_standing(conn, &[*caller, *other])
        .await
        .map_err(lookup_failure)?;
    hook!(env, StandingLocked);
    match standings.as_slice() {
        [Standing::Deleted, _] => Err(deleted()),
        [_, other] => Ok(*other == Standing::Deleted),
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

/// Locks the rows of `follower` and `followee`, the smaller id first, see
/// the module docs. With `insert`, inserts a missing row just before it
/// locks it. Returns the follower's `following_count`, or `None` if a row
/// is missing, which without `insert` means that no edge between the two
/// exists. Then it may hold the lock of the first row.
///
/// Each `SELECT ... FOR UPDATE` reads only the row it locks.
async fn lock_accounts(
    conn: &mut PgConnection,
    follower: &AccountId,
    followee: &AccountId,
    insert: bool,
    env: &Env,
) -> Result<Option<u32>, Failure> {
    let (first, second) = if id(follower) < id(followee) {
        (follower, followee)
    } else {
        (followee, follower)
    };
    let mut following = None;
    for (index, account) in [first, second].into_iter().enumerate() {
        if insert {
            sqlx::query("INSERT INTO social.accounts (account) VALUES ($1) ON CONFLICT DO NOTHING")
                .bind(id(account))
                .execute(&mut *conn)
                .await?;
        }
        let count: Option<i32> = sqlx::query_scalar(
            "SELECT following_count FROM social.accounts WHERE account = $1 FOR UPDATE",
        )
        .bind(id(account))
        .fetch_optional(&mut *conn)
        .await?;
        let Some(count) = count else {
            return Ok(None);
        };
        if account == follower {
            following = Some(
                u32::try_from(count)
                    .map_err(|_| Failure::Internal("a negative count in the database"))?,
            );
        }
        if index == 0 {
            hook!(env, FirstAccountLocked);
        }
    }
    hook!(env, AccountsLocked);
    Ok(following)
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
        "INSERT INTO social.follows (follower, followee, following_position, follower_position)
         VALUES ($1, $2, $3, $4)",
    )
    .bind(id(follower))
    .bind(id(followee))
    .bind(following_position)
    .bind(follower_position)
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

fn publish_failed(error: ws_core::Error) -> Failure {
    match error {
        ws_core::Error::Database(err) => Failure::Database(err),
        _ => Failure::Internal("an event could not be published"),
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
/// Refuses with `account_deleted` if either account is deleted.
pub(crate) async fn follow(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    follower: &AccountId,
    followee: &AccountId,
    env: &Env,
) -> Result<Follow, Failure> {
    let mut tx = begin(pool).await?;
    if lock_standing(&mut tx, standing, follower, followee, env).await? {
        return Err(deleted());
    }
    let following = lock_accounts(&mut tx, follower, followee, true, env)
        .await?
        .ok_or(Failure::Internal(
            "an account row vanished after its insert",
        ))?;
    if edge_exists(&mut tx, follower, followee).await? {
        tx.rollback().await?;
        return Ok(Follow::Already);
    }
    if following >= FOLLOWING_LIMIT {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::FollowingLimitReached,
            "This account follows 5,000 accounts, the most it may.",
        ));
    }
    insert_edge(&mut tx, follower, followee).await?;
    publish(
        &mut tx,
        &Followed {
            follower: text::hex(follower.as_bytes()),
            followee: text::hex(followee.as_bytes()),
        },
    )
    .await
    .map_err(publish_failed)?;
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
    if lock_standing(&mut tx, standing, follower, followee, env).await?
        || lock_accounts(&mut tx, follower, followee, false, env)
            .await?
            .is_none()
        || !delete_edge(&mut tx, follower, followee).await?
    {
        tx.rollback().await?;
        return Ok(false);
    }
    publish(
        &mut tx,
        &Unfollowed {
            follower: text::hex(follower.as_bytes()),
            followee: text::hex(followee.as_bytes()),
        },
    )
    .await
    .map_err(publish_failed)?;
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
    if lock_standing(&mut tx, standing, account, follower, env).await?
        || lock_accounts(&mut tx, follower, account, false, env)
            .await?
            .is_none()
        || !delete_edge(&mut tx, follower, account).await?
    {
        tx.rollback().await?;
        return Ok(false);
    }
    publish(
        &mut tx,
        &FollowerRemoved {
            follower: text::hex(follower.as_bytes()),
            followee: text::hex(account.as_bytes()),
        },
    )
    .await
    .map_err(publish_failed)?;
    hook!(env, ChangeRecorded);
    tx.commit().await?;
    Ok(true)
}

/// Whether `follower` follows `followee`: never a deleted followee.
/// Refuses a deleted follower.
pub(crate) async fn follows(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    follower: &AccountId,
    followee: &AccountId,
) -> Result<bool, Failure> {
    let mut tx = begin_read(pool).await?;
    refuse_deleted_caller(&mut tx, standing, follower).await?;
    let follows = edge_exists(&mut tx, follower, followee).await?
        && deleted_among(&mut tx, standing, std::slice::from_ref(followee))
            .await?
            .is_empty();
    tx.commit().await?;
    Ok(follows)
}

/// Up to `fetch` rows of a list of `account` with a position of at most
/// `upto`, newest first, as (other account, position).
async fn list_rows(
    conn: &mut PgConnection,
    account: &AccountId,
    list: List,
    upto: i64,
    fetch: i64,
) -> Result<Vec<(Vec<u8>, i64)>, Failure> {
    let sql = match list {
        List::Following => {
            "SELECT followee, following_position FROM social.follows
             WHERE follower = $1 AND following_position <= $2
             ORDER BY following_position DESC
             LIMIT $3"
        }
        List::Followers => {
            "SELECT follower, follower_position FROM social.follows
             WHERE followee = $1 AND follower_position <= $2
             ORDER BY follower_position DESC
             LIMIT $3"
        }
    };
    Ok(sqlx::query_as(sql)
        .bind(id(account))
        .bind(upto)
        .bind(fetch)
        .fetch_all(&mut *conn)
        .await?)
}

/// The most rows one batch of [`page`] reads.
const MAX_PAGE_BATCH: i64 = 1024;

/// One page of a list of `account`: at most `limit` accounts with a
/// position below `before`, or from the newest if `before` is `None`,
/// newest first, in one read snapshot.
///
/// Refuses a deleted `account`. Leaves out the accounts that are deleted,
/// before it chooses the page: it reads the list in batches, drops the
/// deleted accounts of each, and goes on until it holds `limit + 1`
/// visible accounts or the list ends. The first `limit` are the page, the
/// extra one tells that the list goes on, and the cursor is the position
/// of the page's last account. So the page size and the cursor depend only
/// on visible follows, and a page is short only at the end of the list.
///
/// The first batch reads `limit + 1` rows and each further batch twice as
/// many, up to [`MAX_PAGE_BATCH`]. Edges of a deleted account stay until
/// the social erasure removes them, so a run of them costs a page that
/// passes it more batches until then.
pub(crate) async fn page(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    account: &AccountId,
    list: List,
    before: Option<u64>,
    limit: u32,
) -> Result<Page, Failure> {
    // The largest position of the page. A cursor is at least 1, so the
    // position below it is at least 0. Without a cursor the page starts at
    // the largest position the database holds, and includes a follow there.
    let mut upto = match before {
        Some(position) => position_to_db(position)?.saturating_sub(1),
        None => i64::MAX,
    };
    let take = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut batch = i64::from(limit) + 1;
    let mut tx = begin_read(pool).await?;
    refuse_deleted_caller(&mut tx, standing, account).await?;
    let mut visible: Vec<(AccountId, u64)> = Vec::with_capacity(take + 1);
    loop {
        let rows = list_rows(&mut tx, account, list, upto, batch).await?;
        let ended = i64::try_from(rows.len()).unwrap_or(i64::MAX) < batch;
        let mut read = Vec::with_capacity(rows.len());
        for (other, position) in rows {
            read.push((text::account_from_db(&other)?, position));
        }
        if let Some((_, position)) = read.last() {
            upto = position.saturating_sub(1);
        }
        let others: Vec<AccountId> = read.iter().map(|(other, _)| *other).collect();
        let gone = deleted_among(&mut tx, standing, &others).await?;
        for (other, position) in read {
            if !gone.contains(&other) {
                visible.push((other, position_from_db(position)?));
            }
        }
        if visible.len() > take || ended {
            break;
        }
        batch = (batch * 2).min(MAX_PAGE_BATCH);
    }
    tx.commit().await?;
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

/// The counts of `account`. An account without a row has none. Refuses a
/// deleted `account`.
///
/// Until the deletion handler of another account has run, a count still
/// includes a follow with that account.
pub(crate) async fn counts(
    pool: &PgPool,
    standing: &dyn AccountStanding,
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
    tx.commit().await?;
    let (following, followers) = row.unwrap_or((0, 0));
    Ok(Counts {
        following: u32::try_from(following)
            .map_err(|_| Failure::Internal("a negative count in the database"))?,
        followers: u64::try_from(followers)
            .map_err(|_| Failure::Internal("a negative count in the database"))?,
    })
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

/// Removes every follow of and to `account`, which the hub deleted, and
/// then its row in `accounts`. Publishes nothing.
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
        let mut rows = others.clone();
        rows.push(me.to_vec());
        rows.sort_unstable();
        rows.dedup();
        let locked: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT account FROM social.accounts WHERE account = ANY($1)
             ORDER BY account FOR UPDATE",
        )
        .bind(&rows)
        .fetch_all(&mut *tx)
        .await?;
        hook!(env, ErasureLocked);
        if !locked.iter().any(|row| row == me) {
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
/// accounts that are deleted. Returns the accounts and the position to
/// read on from, or `None` after the last page.
pub(crate) async fn export_page(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    account: &AccountId,
    list: List,
    before: Option<u64>,
) -> Result<(Vec<AccountId>, Option<u64>), Failure> {
    let upto = match before {
        Some(position) => position_to_db(position)?.saturating_sub(1),
        None => i64::MAX,
    };
    let rows = list_rows(conn, account, list, upto, EXPORT_PAGE).await?;
    let full = rows.len() == usize::try_from(EXPORT_PAGE).unwrap_or(usize::MAX);
    let mut accounts = Vec::with_capacity(rows.len());
    let mut last = None;
    for (other, position) in rows {
        accounts.push(text::account_from_db(&other)?);
        last = Some(position_from_db(position)?);
    }
    let gone = deleted_among(conn, standing, &accounts).await?;
    accounts.retain(|other| !gone.contains(other));
    Ok((accounts, if full { last } else { None }))
}
