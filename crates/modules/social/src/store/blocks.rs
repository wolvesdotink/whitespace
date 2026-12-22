//! The blocks. A block ends the follows between its two accounts, in the
//! transaction and under the locks of a follow, see the module above.

use sqlx::{PgConnection, PgPool};
use ws_core::AccountStanding;
use ws_protocol::AccountId;

use super::{
    ERASE_BATCH, begin, begin_read, delete_edge, deleted, deleted_among, id, lock_accounts,
    lock_ends, lock_standing, record, refuse_deleted_caller,
};
use crate::env::Env;
use crate::error::{Code, Failure};
use crate::events::{Blocked, FollowerRemoved, Unblocked, Unfollowed};
use crate::hooks::hook;
use crate::text;

/// The block limit: same as the following limit.
pub const BLOCK_LIMIT: u32 = 5_000;

/// What [`block`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Block {
    /// The block began and both follows ended where they existed.
    Started,
    /// The block existed already. Nothing changed.
    Already,
}

/// Whether `blocker` blocks `blocked`.
async fn block_exists(
    conn: &mut PgConnection,
    blocker: &AccountId,
    blocked: &AccountId,
) -> Result<bool, Failure> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM social.blocks WHERE blocker = $1 AND blocked = $2)",
    )
    .bind(id(blocker))
    .bind(id(blocked))
    .fetch_one(&mut *conn)
    .await?)
}

/// The accounts of `others` that `account` blocks or that block
/// `account`. Locks nothing.
pub(crate) async fn blocked_among(
    conn: &mut PgConnection,
    account: &AccountId,
    others: &[AccountId],
) -> Result<Vec<AccountId>, Failure> {
    let others: Vec<&[u8]> = others.iter().map(id).collect();
    let rows: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT blocked FROM social.blocks WHERE blocker = $1 AND blocked = ANY($2)
         UNION
         SELECT blocker FROM social.blocks WHERE blocked = $1 AND blocker = ANY($2)",
    )
    .bind(id(account))
    .bind(&others)
    .fetch_all(&mut *conn)
    .await?;
    rows.iter().map(|row| text::account_from_db(row)).collect()
}

/// `blocker` blocks `blocked`. The two differ: the route refuses a block
/// of oneself before it calls this. In the same transaction, removes both
/// follows (blocker of blocked and blocked of blocker) if they exist, with
/// their counts and events. Publishes `social.blocked`.
///
/// Refuses with `account_deleted` if either account is deleted.
pub(crate) async fn block(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    blocker: &AccountId,
    blocked: &AccountId,
    env: &Env,
) -> Result<Block, Failure> {
    let mut tx = begin(pool).await?;
    if lock_standing(&mut tx, standing, blocker, blocked, env).await? {
        return Err(deleted());
    }
    let counts = lock_accounts(&mut tx, blocker, blocked, true, env)
        .await?
        .ok_or(Failure::Internal(
            "an account row vanished after its insert",
        ))?;
    if block_exists(&mut tx, blocker, blocked).await? {
        tx.rollback().await?;
        return Ok(Block::Already);
    }
    if counts.blocks >= BLOCK_LIMIT {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::BlockLimitReached,
            "This account has 5,000 blocks, the most it may.",
        ));
    }
    // Remove both follows in this transaction.
    let removed_outbound = delete_edge(&mut tx, blocker, blocked).await?;
    if removed_outbound {
        record(
            &mut tx,
            &Unfollowed {
                follower: text::hex(blocker.as_bytes()),
                followee: text::hex(blocked.as_bytes()),
            },
        )
        .await?;
    }
    let removed_inbound = delete_edge(&mut tx, blocked, blocker).await?;
    if removed_inbound {
        record(
            &mut tx,
            &FollowerRemoved {
                follower: text::hex(blocked.as_bytes()),
                followee: text::hex(blocker.as_bytes()),
            },
        )
        .await?;
    }
    // Insert the block and update the count.
    let position: i64 = sqlx::query_scalar(
        "UPDATE social.accounts
         SET block_count = block_count + 1, blocks_issued = blocks_issued + 1
         WHERE account = $1
         RETURNING blocks_issued",
    )
    .bind(id(blocker))
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO social.blocks (blocker, blocked, position) VALUES ($1, $2, $3)")
        .bind(id(blocker))
        .bind(id(blocked))
        .bind(position)
        .execute(&mut *tx)
        .await?;
    record(
        &mut tx,
        &Blocked {
            blocker: text::hex(blocker.as_bytes()),
            blocked: text::hex(blocked.as_bytes()),
        },
    )
    .await?;
    hook!(env, ChangeRecorded);
    tx.commit().await?;
    Ok(Block::Started)
}

/// `blocker` lifts its block of `blocked`. Publishes `social.unblocked`
/// if the block existed. Lifting restores no follow.
///
/// Refuses with `account_deleted` if `blocker` is deleted. If `blocked`
/// is deleted, changes nothing: the deletion handler removes the block.
pub(crate) async fn unblock(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    blocker: &AccountId,
    blocked: &AccountId,
    env: &Env,
) -> Result<bool, Failure> {
    let mut tx = begin(pool).await?;
    if lock_standing(&mut tx, standing, blocker, blocked, env).await? {
        tx.rollback().await?;
        return Ok(false);
    }
    if lock_accounts(&mut tx, blocker, blocked, false, env)
        .await?
        .is_none()
        || !block_exists(&mut tx, blocker, blocked).await?
    {
        tx.rollback().await?;
        return Ok(false);
    }
    sqlx::query("DELETE FROM social.blocks WHERE blocker = $1 AND blocked = $2")
        .bind(id(blocker))
        .bind(id(blocked))
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE social.accounts SET block_count = block_count - 1 WHERE account = $1")
        .bind(id(blocker))
        .execute(&mut *tx)
        .await?;
    record(
        &mut tx,
        &Unblocked {
            blocker: text::hex(blocker.as_bytes()),
            blocked: text::hex(blocked.as_bytes()),
        },
    )
    .await?;
    hook!(env, ChangeRecorded);
    tx.commit().await?;
    Ok(true)
}

/// Whether `blocker` blocks `blocked`: never a deleted blocked account.
/// Refuses a deleted blocker.
pub(crate) async fn blocks(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    blocker: &AccountId,
    blocked: &AccountId,
) -> Result<bool, Failure> {
    let mut tx = begin_read(pool).await?;
    refuse_deleted_caller(&mut tx, standing, blocker).await?;
    let is_blocked = block_exists(&mut tx, blocker, blocked).await?
        && deleted_among(&mut tx, standing, std::slice::from_ref(blocked))
            .await?
            .is_empty();
    tx.commit().await?;
    Ok(is_blocked)
}

/// Removes all blocks of and naming `account` (which the hub deleted), in
/// batches. Takes block counts from the other end and from the account
/// itself. Runs before [`erase`] so the foreign keys from `blocks` to
/// `accounts` are gone when `erase` deletes the account's row. Locks as
/// [`erase`] does, see [`lock_ends`].
pub(crate) async fn erase_blocks(
    pool: &PgPool,
    account: &AccountId,
    env: &Env,
) -> Result<(), Failure> {
    let me = id(account);
    loop {
        let mut tx = begin(pool).await?;
        let others: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT other FROM (
                 (SELECT blocked AS other FROM social.blocks WHERE blocker = $1
                  ORDER BY blocked LIMIT $2)
                 UNION
                 (SELECT blocker FROM social.blocks WHERE blocked = $1
                  ORDER BY blocker LIMIT $2)
             ) AS ends ORDER BY other LIMIT $2",
        )
        .bind(me)
        .bind(ERASE_BATCH)
        .fetch_all(&mut *tx)
        .await?;
        if others.is_empty() {
            tx.rollback().await?;
            return Ok(());
        }
        if !lock_ends(&mut tx, account, &others, env).await? {
            tx.rollback().await?;
            return Ok(());
        }
        // Delete blocks where we are the blocker and take from our count.
        let outbound =
            sqlx::query("DELETE FROM social.blocks WHERE blocker = $1 AND blocked = ANY($2)")
                .bind(me)
                .bind(&others)
                .execute(&mut *tx)
                .await?
                .rows_affected();
        // Delete blocks where we are the blocked and take from their counts.
        sqlx::query(
            "WITH gone AS (
                 DELETE FROM social.blocks WHERE blocked = $1 AND blocker = ANY($2)
                 RETURNING blocker)
             UPDATE social.accounts SET block_count = block_count - 1
             WHERE account IN (SELECT blocker FROM gone)",
        )
        .bind(me)
        .bind(&others)
        .execute(&mut *tx)
        .await?;
        if outbound > 0 {
            sqlx::query(
                "UPDATE social.accounts SET block_count = block_count - $2 WHERE account = $1",
            )
            .bind(me)
            .bind(i32::try_from(outbound).map_err(|_| Failure::Internal("a batch beyond i32"))?)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
    }
}
