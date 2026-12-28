//! The groups and the commits that change them.
//!
//! A change loads the state and checks it without a lock, which takes tens
//! of milliseconds for a large group. Then it takes its locks, and stores
//! the result only if the group is still at the revision it loaded. The
//! README lists the lock order and why each pair of requests ends in one of
//! its two orders.

use std::collections::BTreeSet;

use sqlx::PgConnection;
use ws_core::{AppState, Caller, Conversations, LookupFuture, Standing, ThreadGroup};
use ws_mls::{CheckedCommit, CommitChange, DeviceKeyAnswer, HubError, HubGroup};
use ws_protocol::{AccountId, KeyId, UnixTime, post::KeyStatus};

use crate::error::{Code, Failure};
use crate::founder::{self, Origin};
use crate::queues::{self, EntryKind, Of};
use crate::replacements::{self, Old, Replaces};
use crate::store::{self, Tx};
use crate::threads;

/// Largest `GroupInfo` and tree of epoch 0. Each holds one leaf at most, so
/// it is smaller than a key package.
const MAX_SINGLE_LEAF_SIZE: usize = store::MAX_KEY_PACKAGE_SIZE;

/// Largest tree a device that joins has to fetch (messaging section 13.2).
const MAX_TREE_LEN: usize = 2 << 20;

/// A group id, 32 bytes that the creating device chose.
pub type GroupId = [u8; 32];

/// A commit and its welcome, serialized.
pub struct Commit {
    pub commit: Vec<u8>,
    pub welcome: Option<Vec<u8>>,
}

/// A device key the directory knows and has not revoked.
struct ActiveKey {
    id: KeyId,
    key: ws_crypto::VerifyingKey,
    account: AccountId,
}

impl ActiveKey {
    fn answer(&self) -> DeviceKeyAnswer<'_> {
        DeviceKeyAnswer {
            key: &self.key,
            account: self.account,
            status: KeyStatus::Active,
        }
    }
}

/// The refusal of whatever would reach `accounts` behind a block, or unknown
/// ones.
pub fn not_reachable(accounts: impl IntoIterator<Item = AccountId>) -> Failure {
    let accounts = accounts.into_iter().collect();
    Failure::About(
        Code::NotReachable,
        accounts,
        "The account cannot be reached.",
    )
}

/// The refusal to bring back `accounts`, which left.
pub fn account_left(accounts: impl IntoIterator<Item = AccountId>) -> Failure {
    let accounts = accounts.into_iter().collect();
    Failure::About(
        Code::AccountLeft,
        accounts,
        "The account left, and nobody brings it back.",
    )
}

/// The refusal of a message in a thread, or of a new one, while its people
/// cannot write to each other. It gives no reason.
pub fn thread_closed() -> Failure {
    Failure::refuse(
        Code::ThreadClosed,
        "Nobody writes in this thread at the moment.",
    )
}

/// The keys in `ids` that are active now. Locks nothing: the transaction
/// that acts on them locks them in [`begin`].
async fn active_keys(state: &AppState, ids: &[KeyId]) -> Result<Vec<ActiveKey>, Failure> {
    let mut conn = state.pool().acquire().await?;
    let records = store::directory(state)?.device_keys(&mut conn, ids).await?;
    let active = records.into_iter().filter(|(_, r)| r.revoked_at.is_none());
    active
        .map(|(id, record)| {
            let key = ws_crypto::VerifyingKey::from_bytes(&record.key)
                .map_err(|_| Failure::Internal("the directory holds an unusable device key"))?;
            let account = record.account;
            Ok(ActiveKey { id, key, account })
        })
        .collect()
}

/// Runs `work`, which reads or checks a group, off the threads that answer
/// requests.
async fn off_thread<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, HubError> + Send + 'static,
) -> Result<T, Failure> {
    let done = tokio::task::spawn_blocking(work).await;
    let done = done.map_err(|_| Failure::Internal("the check of a group stopped"))?;
    Ok(done?)
}

/// The revision and the state of a group that `device` is in, unless it goes on
/// in a replacement.
async fn load(state: &AppState, group: &GroupId, device: KeyId) -> Result<(i64, Vec<u8>), Failure> {
    sqlx::query_as(
        "SELECT revision, state FROM messaging.groups g WHERE group_id = $1 AND EXISTS \
         (SELECT 1 FROM messaging.members m WHERE m.group_id = g.group_id \
              AND device_key_id = $2 AND NOT followed)",
    )
    .bind(&group[..])
    .bind(&device.as_bytes()[..])
    .fetch_optional(state.pool())
    .await?
    .ok_or_else(|| HubError::NotAMember.into())
}

/// A commit that passed the checks of `ws-mls`, and what to store for it.
struct Checked {
    group: GroupId,
    epoch: i64,
    state: Vec<u8>,
    /// The accounts with a leaf after the commit.
    accounts: Vec<AccountId>,
    /// The devices without a leaf after it.
    gone: Vec<Vec<u8>>,
    change: CommitChange,
    /// The tree after it, if it adds a device.
    tree: Option<Vec<u8>>,
    sent: Commit,
}

/// Checks `sent` on the group that `base` gives.
async fn check(
    state: &AppState,
    caller: Caller,
    base: impl FnOnce(&DeviceKeyAnswer<'_>) -> Result<HubGroup, HubError> + Send + 'static,
    sent: Commit,
    now: UnixTime,
) -> Result<Checked, Failure> {
    let sender = active_keys(state, &[caller.key_id()]).await?.pop();
    let sender = sender.ok_or(HubError::NotAMember)?;
    let (commit, sent) = off_thread(move || {
        let answer = sender.answer();
        let welcome = sent.welcome.as_deref();
        let commit = base(&answer)?.check_commit(&answer, &sent.commit, welcome, now)?;
        Ok((commit, sent))
    })
    .await?;
    let signers = active_keys(state, &commit.signers().collect::<Vec<_>>()).await?;
    off_thread(move || {
        let CheckedCommit { next, change } = commit.certify(&|id| {
            let signer = signers.iter().find(|signer| signer.id == *id);
            signer.map(ActiveKey::answer)
        })?;
        let devices = next.devices()?;
        let kept = |id| devices.iter().any(|device| device.key_id == id);
        let removed = change.removed.iter().map(|device| device.key_id);
        let accounts: BTreeSet<_> = devices.iter().map(|device| device.account).collect();
        let tree = match change.added[..] {
            [] => None,
            _ => Some(next.tree()?),
        };
        if tree.as_ref().is_some_and(|tree| tree.len() > MAX_TREE_LEN) {
            return Err(HubError::OverLimit);
        }
        Ok(Checked {
            group: next
                .group_id()
                .try_into()
                .map_err(|_| HubError::BrokenState)?,
            epoch: i64::try_from(next.epoch()).map_err(|_| HubError::BrokenState)?,
            state: next.to_bytes()?,
            accounts: accounts.into_iter().collect(),
            gone: removed
                .filter(|id| !kept(*id))
                .map(|id| id.as_bytes().to_vec())
                .collect(),
            tree,
            change,
            sent,
        })
    })
    .await
}

/// Begins the transaction of a request of `caller` that adds devices, with
/// the accounts locked against a deletion and the device keys against a
/// revocation. Refuses a device of an account that is deleted or closed.
pub async fn begin(
    state: &AppState,
    caller: Caller,
    added: &[ws_mls::GroupDevice],
) -> Result<Tx, Failure> {
    let mut accounts = vec![caller.account()];
    accounts.extend(added.iter().map(|device| device.account));
    let (mut tx, standings) = store::begin(state, &accounts).await?;
    let hidden = store::standing(state)?.hidden(&mut tx, &accounts).await?;
    let all = accounts.iter().zip(standings);
    let away = all.filter(|(one, standing)| *standing != Standing::Active || hidden.contains(one));
    let away: BTreeSet<_> = away.map(|(account, _)| *account).collect();
    if !away.is_empty() {
        return Err(not_reachable(away));
    }
    let directory = store::directory(state)?;
    let mut active = async |id: KeyId| -> Result<bool, Failure> {
        let record = directory.lock_device_key(&mut tx, &id).await?;
        Ok(record.is_some_and(|record| record.revoked_at.is_none()))
    };
    if !active(caller.key_id()).await? {
        return Err(HubError::NotAMember.into());
    }
    for device in added {
        if !active(device.key_id).await? {
            return Err(HubError::Protocol(ws_protocol::Error::WrongSigner).into());
        }
    }
    Ok(tx)
}

/// Locks `group`, which must still be at `revision`, until the transaction
/// ends, so that its commits and leaves go one after the other.
async fn lock_at(
    conn: &mut PgConnection,
    group: &GroupId,
    revision: i64,
) -> Result<Origin, Failure> {
    let (now_at, direct, founder, thread): (i64, _, _, _) = sqlx::query_as(
        "SELECT revision, direct, founder, thread FROM messaging.groups \
         WHERE group_id = $1 FOR UPDATE",
    )
    .bind(&group[..])
    .fetch_optional(conn)
    .await?
    .ok_or(HubError::NotAMember)?;
    if revision != now_at {
        return Err(HubError::EpochConflict.into());
    }
    Ok(Origin {
        direct,
        founder,
        thread,
    })
}

/// What a new group is for.
pub enum Purpose {
    /// The people in it.
    Own,
    /// The thread of this request to work together (messaging section 7.9).
    Thread([u8; 16]),
    /// The place of a group that cannot go on (section 8.10).
    Replacement(Replaces),
}

/// Creates a group from its epoch 0 and its first commit (messaging section
/// 7.3), and returns its id and its epoch.
///
/// A group id it knows ends in `epoch_conflict` before any other check of the
/// group, so a creator that got no answer learns that the first try counted.
pub async fn create(
    state: &AppState,
    caller: Caller,
    group_info: Vec<u8>,
    tree: Vec<u8>,
    sent: Commit,
    purpose: Purpose,
    now: UnixTime,
) -> Result<(GroupId, i64), Failure> {
    if group_info.len().max(tree.len()) > MAX_SINGLE_LEAF_SIZE {
        return Err(HubError::OverLimit.into());
    }
    let id = HubGroup::id_in(&group_info)?;
    let known = || {
        let known = "SELECT EXISTS (SELECT 1 FROM messaging.groups WHERE group_id = $1)";
        sqlx::query_scalar(known).bind(id.clone())
    };
    if known().fetch_one(state.pool()).await? {
        return Err(HubError::EpochConflict.into());
    }
    let base =
        move |sender: &DeviceKeyAnswer<'_>| HubGroup::create(sender, &group_info, &tree, now);
    let checked = check(state, caller, base, sent, now).await?;
    let mut tx = begin(state, caller, &checked.change.added).await?;
    let (origin, old) = match &purpose {
        Purpose::Own => (own_origin(caller, &checked.accounts), None),
        Purpose::Thread(thread) => {
            let people = threads::people(state, &mut tx, thread).await?;
            if !people.accounts.contains(&caller.account()) {
                return Err(HubError::NotAMember.into());
            }
            if !people.open {
                return Err(thread_closed());
            }
            // Alone it would keep the others from a group of their own.
            if checked.accounts.len() < 2 {
                return Err(HubError::Malformed.into());
            }
            let thread = Some(thread.to_vec());
            (
                Origin {
                    direct: None,
                    founder: None,
                    thread,
                },
                None,
            )
        }
        Purpose::Replacement(replaces) => {
            let accounts = &checked.accounts;
            match replacements::take_over(state, &mut tx, caller, replaces, accounts).await {
                Ok(old) => (old.origin.clone(), Some(old)),
                // Of two tries at once, the second waited for the first.
                Err(refused) => {
                    let same = known().fetch_one(&mut *tx).await?;
                    return Err(if same {
                        HubError::EpochConflict.into()
                    } else {
                        refused
                    });
                }
            }
        }
    };
    let left_out = old.as_ref().and_then(|old| old.left_out.as_ref());
    let day = match left_out {
        Some(_) => Some(store::today(state, &mut tx).await?.0),
        None => None,
    };
    // The first group of a thread can be gone while a replacement goes on.
    let created = sqlx::query(
        "INSERT INTO messaging.groups \
             (group_id, epoch, direct, founder, thread, state, replaces, left_out, leaves_out, \
              left_out_day) \
         SELECT $1, $2, $3, $4, $5, $6, $7::bytea[], $8::bytea, $8 IS NOT NULL, $9::bigint \
         WHERE $5::bytea IS NULL OR $7 IS NOT NULL \
             OR NOT EXISTS (SELECT 1 FROM messaging.groups WHERE thread = $5) \
         ON CONFLICT DO NOTHING",
    )
    .bind(&checked.group[..])
    .bind(checked.epoch)
    .bind(&origin.direct)
    .bind(&origin.founder)
    .bind(&origin.thread)
    .bind(&checked.state)
    .bind(old.as_ref().map(|old| &old.chain))
    .bind(left_out.map(|out| out.account.as_bytes().to_vec()))
    .bind(day)
    .execute(&mut *tx)
    .await?;
    if created.rows_affected() == 0 {
        // Of two that create at once, the second waited for the first.
        let same = known().fetch_one(&mut *tx).await?;
        return Err(if same {
            HubError::EpochConflict.into()
        } else {
            Failure::refuse(
                Code::ThreadExists,
                "Another device created the group of this thread. It adds the others.",
            )
        });
    }
    let creator = [(caller.key_id(), caller.account())];
    add_members(&mut tx, &checked.group, &creator, &BTreeSet::new()).await?;
    if let Some(old) = &old {
        old.hand_over(&mut tx, &checked.group, caller).await?;
    }
    deliver_commit(state, tx, caller, &checked, &origin, old.as_ref()).await?;
    Ok((checked.group, checked.epoch))
}

/// What a group is that `caller` starts with these `accounts` in it.
fn own_origin(caller: Caller, accounts: &[AccountId]) -> Origin {
    let (direct, founder) = match accounts {
        [a, b] => (
            Some(vec![a.as_bytes().to_vec(), b.as_bytes().to_vec()]),
            None,
        ),
        _ => (None, Some(caller.account().as_bytes().to_vec())),
    };
    Origin {
        direct,
        founder,
        thread: None,
    }
}

/// Takes a commit with its welcome as the transition of `group` to its next
/// epoch, which it returns (messaging section 8.2).
pub async fn commit(
    state: &AppState,
    caller: Caller,
    group: GroupId,
    sent: Commit,
    now: UnixTime,
) -> Result<i64, Failure> {
    let (revision, stored) = load(state, &group, caller.key_id()).await?;
    let base = move |_: &DeviceKeyAnswer<'_>| HubGroup::from_bytes(&stored);
    let checked = check(state, caller, base, sent, now).await?;
    if !checked.change.new_accounts.is_empty() {
        caller.refuse_suspended()?;
    }
    let mut tx = begin(state, caller, &checked.change.added).await?;
    let origin = lock_at(&mut tx, &group, revision).await?;
    sqlx::query(
        "UPDATE messaging.groups SET epoch = $2, state = $3, revision = revision + 1 \
         WHERE group_id = $1",
    )
    .bind(&group[..])
    .bind(checked.epoch)
    .bind(&checked.state)
    .execute(&mut *tx)
    .await?;
    deliver_commit(state, tx, caller, &checked, &origin, None).await?;
    Ok(checked.epoch)
}

/// Holds the proposals by which the account of `caller` leaves `group`, and
/// puts them into the queues of the other devices (messaging section 7.8). The
/// account leaves the whole conversation of the group (section 8.10), whatever
/// its devices do there, or `only` this group.
pub async fn leave(
    state: &AppState,
    caller: Caller,
    group: GroupId,
    proposals: Vec<Vec<u8>>,
    only: bool,
) -> Result<(), Failure> {
    let device = caller.key_id();
    let (revision, stored) = load(state, &group, device).await?;
    let (stored, proposals) = off_thread(move || {
        let messages: Vec<&[u8]> = proposals.iter().map(Vec::as_slice).collect();
        let mut group = HubGroup::from_bytes(&stored)?;
        group.leave(&device, &messages)?;
        Ok((group.to_bytes()?, proposals))
    })
    .await?;

    let mut tx = begin(state, caller, &[]).await?;
    let account = caller.account();
    let all = if only {
        vec![group.to_vec()]
    } else {
        replacements::leave_all(&mut tx, &group, &account).await?
    };
    lock_at(&mut tx, &group, revision).await?;
    let groups: Vec<_> = all.iter().map(Vec::as_slice).collect();
    queues::lock_all(&mut tx, &groups, &[]).await?;
    sqlx::query(
        "UPDATE messaging.groups SET state = $2, revision = revision + 1 WHERE group_id = $1",
    )
    .bind(&group[..])
    .bind(&stored)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE messaging.members SET leaving = TRUE \
         WHERE group_id = ANY($1) AND account = $2",
    )
    .bind(&all)
    .bind(&account.as_bytes()[..])
    .execute(&mut *tx)
    .await?;
    for other in all.iter().filter(|other| other[..] != group[..]) {
        drop_abandoned(&mut tx, other).await?;
    }
    if !drop_abandoned(&mut tx, &group).await? {
        let (kind, own) = (EntryKind::Leave, [device.as_bytes().to_vec()]);
        let to = queues::recipients(&mut tx, &group, kind, &own, None).await?;
        let mut ids = Vec::with_capacity(proposals.len());
        for proposal in &proposals {
            ids.push(queues::put(&mut tx, &group, kind, proposal, None, None, &to).await?);
        }
        queues::stamp(&mut tx, store::directory(state)?, &ids, None).await?;
    }
    Ok(tx.commit().await?)
}

/// Makes `devices` members of `group`, also those that were and come back. What
/// still waits for one from an earlier membership counts from the start.
async fn add_members(
    conn: &mut PgConnection,
    group: &GroupId,
    devices: &[(KeyId, AccountId)],
    first: &BTreeSet<AccountId>,
) -> Result<(), sqlx::Error> {
    let (keys, accounts) = columns(devices);
    let invited = devices.iter().map(|(_, account)| first.contains(account));
    sqlx::query(
        "INSERT INTO messaging.members \
             (group_id, device_key_id, account, invited, waiting, waiting_bytes) \
         SELECT DISTINCT $1::bytea, d.*, w.* \
         FROM unnest($2::bytea[], $3::bytea[], $4::bool[]) AS d (device, account, invited), \
             LATERAL (SELECT count(*), coalesce(sum(octet_length(m.data)), 0) \
                 FROM messaging.entries e JOIN messaging.messages m ON m.id = e.message_id \
                 WHERE e.device_key_id = d.device AND m.group_id = $1) AS w \
         ON CONFLICT (group_id, device_key_id) \
         DO UPDATE SET fell_behind = FALSE, waits = FALSE, leaving = FALSE, followed = FALSE, \
             invited = EXCLUDED.invited",
    )
    .bind(&group[..])
    .bind(&keys)
    .bind(&accounts)
    .bind(invited.collect::<Vec<_>>())
    .execute(conn)
    .await?;
    Ok(())
}

/// The keys and the accounts of `devices`, as two arrays.
pub fn columns(devices: &[(KeyId, AccountId)]) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let bytes = |(key, account): &(KeyId, AccountId)| {
        (key.as_bytes().to_vec(), account.as_bytes().to_vec())
    };
    devices.iter().map(bytes).unzip()
}

/// Applies the rules for the accounts a commit brings in and takes out
/// (messaging sections 7.2 and 7.4 to 7.8), moves the members along, and puts
/// the commit and its welcome into the queues. A replacement of `old` tells whom
/// it leaves out, and `caller` goes on in it. The caller of this function stored
/// the state. Commits `tx`.
async fn deliver_commit(
    state: &AppState,
    mut tx: Tx,
    caller: Caller,
    checked: &Checked,
    origin: &Origin,
    old: Option<&Old>,
) -> Result<(), Failure> {
    let group = &checked.group;
    let (change, after) = (&checked.change, &checked.accounts);
    if let Some(two) = &origin.direct {
        let third = |account: &AccountId| two.iter().all(|id| id != account.as_bytes());
        if change.new_accounts.iter().any(third) {
            return Err(Failure::refuse(
                Code::DirectChatFull,
                "Nobody joins the two accounts of a direct chat.",
            ));
        }
    }
    // Before the blocks, of which a member that brings nobody in learns nothing.
    let first = founder::apply(
        state,
        &mut tx,
        caller.account(),
        group,
        origin,
        change,
        after,
    )
    .await?;
    let blocks = state
        .block_check()
        .ok_or(Failure::Internal("the app has no block check"))?;
    for account in &first {
        // Nobody blocks themselves, so the account may stand among the others.
        // The refusal names one alone, as naming both says who blocks whom.
        let blocked = blocks.blocked_among(&mut tx, account, after);
        if !blocked.await?.is_empty() {
            return Err(not_reachable([*account]));
        }
    }

    let added = checked.change.added.iter();
    let added: Vec<_> = added.map(|d| (d.key_id, d.account)).collect();
    let (added_keys, _) = columns(&added);
    let own = [(caller.key_id(), caller.account())];
    let mut groups = vec![&group[..]];
    groups.extend(old.map(|old| &old.group[..]));
    queues::lock_all(&mut tx, &groups, &[&added[..], &own].concat()).await?;
    // A device that comes back starts from its welcome.
    let to = queues::recipients(&mut tx, group, EntryKind::Commit, &added_keys, None).await?;
    sqlx::query("DELETE FROM messaging.members WHERE group_id = $1 AND device_key_id = ANY($2)")
        .bind(&group[..])
        .bind(&checked.gone)
        .execute(&mut *tx)
        .await?;
    add_members(&mut tx, group, &added, &first).await?;

    // An older welcome is of no use to a device that is gone or gets a new one.
    let overtaken = [&checked.gone[..], &added_keys[..]].concat();
    queues::remove(&mut tx, &overtaken, i64::MAX, Of::Welcomes(&group[..])).await?;
    let commit = &checked.sent.commit;
    let mut ids =
        vec![queues::put(&mut tx, group, EntryKind::Commit, commit, None, None, &to).await?];
    if let Some(welcome) = &checked.sent.welcome {
        let (kind, tree) = (EntryKind::Welcome, checked.tree.as_deref());
        ids.push(queues::put(&mut tx, group, kind, welcome, tree, None, &added_keys).await?);
    }
    if let Some(old) = old {
        if let Some(out) = &old.left_out {
            let (kind, account) = (EntryKind::Replaced, out.account.as_bytes());
            let (group, to) = (&old.group, &out.devices);
            ids.push(queues::put(&mut tx, group, kind, account, None, None, to).await?);
        }
        replacements::go_on(&mut tx, &old.group, caller).await?;
    }
    queues::stamp(&mut tx, store::directory(state)?, &ids, None).await?;
    Ok(tx.commit().await?)
}

/// Ends the delivery to a deleted account, or to its revoked `device`
/// (messaging section 5.5): takes it off its groups, puts a notice into the
/// queues of the devices that stay, and removes its own. Each group is a
/// transaction that reads no group state, and a second run finds nothing to
/// do.
///
/// It looks for groups until it finds none. A replacement that was under way
/// took over the account from a group whose row this waits for, and is there
/// after it.
pub async fn end_delivery(
    state: &AppState,
    account: &AccountId,
    device: Option<&KeyId>,
) -> Result<(), Failure> {
    let id = &account.as_bytes()[..];
    let key = device.map(|device| &device.as_bytes()[..]);
    loop {
        let groups: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT group_id FROM messaging.members \
             WHERE account = $1 AND ($2::bytea IS NULL OR (device_key_id = $2 AND NOT revoked)) \
             UNION SELECT group_id FROM messaging.groups \
             WHERE $2 IS NULL AND (direct @> ARRAY[$1] OR founder = $1 OR left_out = $1) \
             UNION SELECT group_id FROM messaging.former WHERE $2 IS NULL AND account = $1",
        )
        .bind(id)
        .bind(key)
        .fetch_all(state.pool())
        .await?;
        if groups.is_empty() {
            break;
        }
        for group in groups {
            if !end_in(state, &group, account, key).await? {
                return Ok(());
            }
        }
    }
    queues::end(state, account, device).await
}

/// Ends the delivery in `group` to a deleted `account`, or to its revoked
/// device `key`. Tells whether it did: the deletion of the account ends the
/// delivery to all of it.
async fn end_in(
    state: &AppState,
    group: &[u8],
    account: &AccountId,
    key: Option<&[u8]>,
) -> Result<bool, Failure> {
    let id = &account.as_bytes()[..];
    let mut tx = ws_core::begin_write(state.pool()).await?;
    if key.is_some() {
        let standing = store::standing(state)?;
        let standing = standing.lock_standing(&mut tx, &[*account]).await?;
        if standing != [Standing::Active] {
            return Ok(false);
        }
    }
    sqlx::query("SELECT 1 FROM messaging.groups WHERE group_id = $1 FOR UPDATE")
        .bind(group)
        .execute(&mut *tx)
        .await?;
    queues::lock_all(&mut tx, &[group], &[]).await?;
    let (kind, named, end) = match key {
        Some(key) => (
            EntryKind::DeviceRevoked,
            key,
            "UPDATE messaging.members SET revoked = TRUE \
             WHERE group_id = $1 AND device_key_id = $2 AND NOT revoked",
        ),
        None => {
            sqlx::query(
                "UPDATE messaging.groups SET direct = array_remove(direct, $2) \
                 WHERE group_id = $1 AND direct @> ARRAY[$2]",
            )
            .bind(group)
            .bind(id)
            .execute(&mut *tx)
            .await?;
            founder::forget(&mut tx, group, id).await?;
            let end = "DELETE FROM messaging.members WHERE group_id = $1 AND account = $2";
            (EntryKind::AccountDeleted, id, end)
        }
    };
    let ended = sqlx::query(end).bind(group).bind(named).execute(&mut *tx);
    if ended.await?.rows_affected() > 0 && !drop_abandoned(&mut tx, group).await? {
        let to = queues::recipients(&mut tx, group, kind, &[], None).await?;
        let notice = queues::put(&mut tx, group, kind, named, None, None, &to).await?;
        queues::stamp(&mut tx, store::directory(state)?, &[notice], None).await?;
    }
    tx.commit().await?;
    Ok(true)
}

/// Deletes `group` if no device in it can commit any more, also because each
/// goes on in a replacement, and tells whether it did. Then nobody can act on
/// another entry, so the caller queues none.
pub async fn drop_abandoned(conn: &mut PgConnection, group: &[u8]) -> Result<bool, sqlx::Error> {
    let dropped = sqlx::query(
        "DELETE FROM messaging.groups g WHERE group_id = $1 AND NOT EXISTS \
         (SELECT 1 FROM messaging.members m \
          WHERE m.group_id = g.group_id AND NOT revoked AND NOT leaving AND NOT followed)",
    )
    .bind(group)
    .execute(conn)
    .await?;
    Ok(dropped.rows_affected() > 0)
}

/// Who is in a conversation, for other modules.
#[derive(Debug, Clone, Copy)]
pub struct ConversationRecords;

impl Conversations for ConversationRecords {
    fn is_member<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        group_id: &'a GroupId,
        account: &'a AccountId,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            Ok(sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM messaging.groups g
                     WHERE (group_id = $1 OR replaces @> ARRAY[$1])
                         AND (direct @> ARRAY[$2] OR EXISTS (
                             SELECT 1 FROM messaging.members m
                             WHERE m.group_id = g.group_id AND account = $2)))",
            )
            .bind(&group_id[..])
            .bind(&account.as_bytes()[..])
            .fetch_one(conn)
            .await?)
        })
    }
    fn can_send<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        group_id: &'a GroupId,
        key_id: &'a KeyId,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            Ok(sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM messaging.members WHERE group_id = $1
                                AND device_key_id = $2 AND NOT revoked AND NOT leaving
                                AND NOT followed)",
            )
            .bind(&group_id[..])
            .bind(&key_id.as_bytes()[..])
            .fetch_one(conn)
            .await?)
        })
    }

    // Whatever takes the last such device deletes the group ([`drop_abandoned`]).
    fn goes_on<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        group_id: &'a GroupId,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            Ok(sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM messaging.groups
                                WHERE group_id = $1 OR replaces @> ARRAY[$1])",
            )
            .bind(&group_id[..])
            .fetch_one(conn)
            .await?)
        })
    }

    // Nobody replaces a group of a thread that a later one names, so the last is
    // the one that none names. After more than a hundred, one that is still there
    // can be named no more, and this gives either.
    fn thread<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        request: &'a [u8; 16],
    ) -> LookupFuture<'a, Option<ThreadGroup>> {
        Box::pin(async move {
            let found: Option<(GroupId, Vec<[u8; 16]>)> = sqlx::query_as(
                "SELECT group_id, ARRAY( \
                     SELECT account FROM messaging.former f \
                     WHERE f.group_id = g.group_id AND by_itself \
                     UNION SELECT account FROM messaging.members m \
                     WHERE m.group_id = g.group_id AND leaving) \
                 FROM messaging.groups g WHERE thread = $1 AND NOT EXISTS ( \
                     SELECT 1 FROM messaging.groups later \
                     WHERE later.replaces @> ARRAY[g.group_id]) LIMIT 1",
            )
            .bind(&request[..])
            .fetch_optional(conn)
            .await?;
            Ok(found.map(|(group_id, left)| ThreadGroup {
                group_id,
                left: left.into_iter().map(AccountId::from_bytes).collect(),
            }))
        })
    }
}
