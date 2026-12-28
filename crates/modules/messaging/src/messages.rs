//! Application messages (messaging sections 8.3 and 8.4).

use tokio::sync::Semaphore;
use ws_core::{AppState, Caller};
use ws_mls::{HubError, HubGroup};
use ws_protocol::{AccountId, KeyId, TaggedFields};

use crate::error::{Code, Failure};
use crate::groups::{self, GroupId};
use crate::queues::{self, EntryKind};
use crate::{store, threads};

/// How many messages of one process use the database at once. Those of one
/// group wait for each other, each with a connection of the pool the whole
/// hub shares.
pub const AT_ONCE: usize = 3;

/// Puts `message` of `caller` into the queue of each other device in
/// `group`. Never reads the stored group. The row of the group is held to
/// the end, so its messages and commits get one order, the same in each
/// queue. The queues hand it out with the hub's tag, or the hub does not take
/// it: without one it could never be reported.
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
    let (epoch, direct, thread): (i64, _, Option<Vec<u8>>) = sqlx::query_as(
        "SELECT epoch, direct, thread FROM messaging.groups WHERE group_id = $1 FOR UPDATE",
    )
    .bind(&group[..])
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(HubError::NotAMember)?;
    // A statement of its own: the one above can wait for a commit, and sees
    // the members from before it.
    let fell_behind: bool = sqlx::query_scalar(
        "SELECT fell_behind FROM messaging.members \
         WHERE group_id = $1 AND device_key_id = $2 AND NOT leaving AND NOT followed",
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
    let commitment = HubGroup::check_application(&group, epoch, message)?;

    let blocks = state
        .block_check()
        .ok_or(Failure::Internal("the app has no block check"))?;
    let tagger = state
        .message_tagger()
        .ok_or(Failure::Internal("the app has no message tagger"))?;
    let account = caller.account();
    // Asked for each message: whoever belongs to the thread no more gets none
    // from here on, also before anything told this module of it.
    let mut people = None;
    if let Some(thread) = &thread {
        let now = threads::people(state, &mut tx, thread).await?;
        if !now.accounts.contains(&account) {
            return Err(HubError::NotAMember.into());
        }
        if !now.open {
            return Err(groups::thread_closed());
        }
        people = Some(now.accounts);
    }
    let direct: Option<Vec<Vec<u8>>> = direct;
    for other in direct.unwrap_or_default() {
        let other = <[u8; 16]>::try_from(&other[..]).map(AccountId::from_bytes);
        let other = other.map_err(|_| Failure::Internal("a stored account id is broken"))?;
        // Nobody blocks themselves, and `begin` refused a closed caller, so the
        // caller may be among the two.
        let blocked = blocks.blocked_between(&mut tx, &account, &other).await?;
        // A closed account cannot read its queue. The same answer keeps a
        // block from being the one reason for it.
        let hidden = store::standing(state)?.hidden(&mut tx, &[other]).await?;
        if blocked || !hidden.is_empty() {
            return Err(groups::not_reachable([other]));
        }
    }

    queues::lock_all(&mut tx, &[&group[..]], &[]).await?;
    let own = [caller.key_id().as_bytes().to_vec()];
    let kind = EntryKind::Message;
    let to = queues::recipients(&mut tx, &group, kind, &own, people.as_deref()).await?;
    let id = queues::put(&mut tx, &group, kind, message, None, Some(caller), &to).await?;
    let devices = to.iter().map(|id| <[u8; 32]>::try_from(&id[..]));
    let devices = devices.map(|id| id.map(KeyId::from_bytes));
    let devices = devices.collect::<Result<Vec<_>, _>>();
    let devices = devices.map_err(|_| Failure::Internal("a stored device key id is broken"))?;
    let pushes = store::pushes(state)?;
    pushes.arrived(&mut tx, &account, &devices).await?;
    let tag = |received_at| {
        let fields = TaggedFields {
            sender: caller.account(),
            sender_device: caller.key_id(),
            group_id: group,
            epoch,
            received_at,
        };
        tagger.tag(&fields, &commitment)
    };
    queues::stamp(&mut tx, store::directory(state)?, &[id], Some(&tag)).await?;
    Ok(tx.commit().await?)
}
