//! Application messages (messaging sections 8.3 and 8.4).

use tokio::sync::Semaphore;
use ws_core::{AppState, Caller};
use ws_mls::{HubError, HubGroup};
use ws_protocol::AccountId;

use crate::error::{Code, Failure};
use crate::groups::{self, GroupId};
use crate::queues::{self, EntryKind};
use crate::store;

/// How many messages of one process use the database at once. Those of one
/// group wait for each other, each with a connection of the pool the whole
/// hub shares.
pub const AT_ONCE: usize = 3;

/// Puts `message` of `caller` into the queue of each other device in
/// `group`. Never reads the stored group. The row of the group is held to
/// the end, so its messages and commits get one order, the same in each
/// queue.
pub async fn send(
    state: &AppState,
    turns: &Semaphore,
    caller: Caller,
    group: GroupId,
    message: &[u8],
) -> Result<(), Failure> {
    let turn = turns.acquire().await;
    let _turn = turn.map_err(|_| Failure::Internal("the turns to send are closed"))?;
    let mut tx = groups::begin(state, caller, &[]).await?;
    let (epoch, direct): (i64, Option<Vec<Vec<u8>>>) =
        sqlx::query_as("SELECT epoch, direct FROM messaging.groups WHERE group_id = $1 FOR UPDATE")
            .bind(&group[..])
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(HubError::NotAMember)?;
    // A statement of its own: the one above can wait for a commit, and sees
    // the members from before it.
    let fell_behind: bool = sqlx::query_scalar(
        "SELECT fell_behind FROM messaging.members \
         WHERE group_id = $1 AND device_key_id = $2 AND NOT leaving",
    )
    .bind(&group[..])
    .bind(&caller.key_id().as_bytes()[..])
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(HubError::NotAMember)?;
    // It may have missed that a member's device was revoked.
    if fell_behind {
        return Err(Failure::refuse(
            Code::FellBehind,
            "The device missed entries of this group and has to be added again.",
        ));
    }
    let epoch = u64::try_from(epoch).map_err(|_| HubError::BrokenState)?;
    HubGroup::check_application(&group, epoch, message)?;

    let blocks = state
        .block_check()
        .ok_or(Failure::Internal("the app has no block check"))?;
    let account = caller.account();
    for other in direct.unwrap_or_default() {
        let other = <[u8; 16]>::try_from(&other[..]).map(AccountId::from_bytes);
        let other = other.map_err(|_| Failure::Internal("a stored account id is broken"))?;
        // Nobody blocks themselves, so the caller may be among the two.
        if blocks.blocked_between(&mut tx, &account, &other).await? {
            return Err(groups::not_reachable(&other));
        }
    }

    queues::lock_all(&mut tx, &group, &[]).await?;
    let own = [caller.key_id().as_bytes().to_vec()];
    let kind = EntryKind::Message;
    let to = queues::recipients(&mut tx, &group, kind, &own).await?;
    let id = queues::put(&mut tx, &group, kind, message, None, Some(caller), &to).await?;
    queues::stamp(&mut tx, store::directory(state)?, &[id]).await?;
    Ok(tx.commit().await?)
}
