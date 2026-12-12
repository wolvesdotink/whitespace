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
//! followee, and takes exactly two locks, in one global order: the rows of
//! the two accounts in `accounts`, the smaller account id first, see
//! [`lock_accounts`]. A follow inserts a missing row just before it locks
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
//! waits only for the row of a larger account id than any row it holds.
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
use ws_core::publish;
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
pub(crate) async fn follow(
    pool: &PgPool,
    follower: &AccountId,
    followee: &AccountId,
    env: &Env,
) -> Result<Follow, Failure> {
    let mut tx = begin(pool).await?;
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
pub(crate) async fn unfollow(
    pool: &PgPool,
    follower: &AccountId,
    followee: &AccountId,
    env: &Env,
) -> Result<bool, Failure> {
    let mut tx = begin(pool).await?;
    if lock_accounts(&mut tx, follower, followee, false, env)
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
pub(crate) async fn remove_follower(
    pool: &PgPool,
    account: &AccountId,
    follower: &AccountId,
    env: &Env,
) -> Result<bool, Failure> {
    let mut tx = begin(pool).await?;
    if lock_accounts(&mut tx, follower, account, false, env)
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

/// Whether `follower` follows `followee`.
pub(crate) async fn follows(
    pool: &PgPool,
    follower: &AccountId,
    followee: &AccountId,
) -> Result<bool, Failure> {
    let mut tx = begin_read(pool).await?;
    let follows = edge_exists(&mut tx, follower, followee).await?;
    tx.commit().await?;
    Ok(follows)
}

/// One page of a list of `account`: at most `limit` accounts with a
/// position below `before`, or from the newest if `before` is `None`,
/// newest first. `limit` is at most 100, so the query is bounded.
pub(crate) async fn page(
    pool: &PgPool,
    account: &AccountId,
    list: List,
    before: Option<u64>,
    limit: u32,
) -> Result<Page, Failure> {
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
    // The largest position of the page. A cursor is at least 1, so the
    // position below it is at least 0. Without a cursor the page starts at
    // the largest position the database holds, and includes a follow there.
    let upto = match before {
        Some(position) => position_to_db(position)?.saturating_sub(1),
        None => i64::MAX,
    };
    // One row more than the page, to know whether the list goes on.
    let fetch = i64::from(limit) + 1;
    let mut tx = begin_read(pool).await?;
    let rows: Vec<(Vec<u8>, i64)> = sqlx::query_as(sql)
        .bind(id(account))
        .bind(upto)
        .bind(fetch)
        .fetch_all(&mut *tx)
        .await?;
    tx.commit().await?;
    let more = rows.len() > usize::try_from(limit).unwrap_or(usize::MAX);
    let mut accounts = Vec::with_capacity(rows.len());
    let mut last = None;
    for (other, position) in rows
        .into_iter()
        .take(usize::try_from(limit).unwrap_or(usize::MAX))
    {
        accounts.push(text::account_from_db(&other)?);
        last = Some(position_from_db(position)?);
    }
    Ok(Page {
        accounts,
        next: if more { last } else { None },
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

/// The counts of `account`. An account without a row has none.
pub(crate) async fn counts(pool: &PgPool, account: &AccountId) -> Result<Counts, Failure> {
    let mut tx = begin_read(pool).await?;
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
