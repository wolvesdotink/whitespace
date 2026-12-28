//! Who may bring an account into a group and take one out (messaging sections
//! 7.4, 7.6, 7.8 and 7.9).

use std::collections::{BTreeMap, BTreeSet};

use sqlx::PgConnection;
use ws_core::{AppState, hex};
use ws_mls::{CommitChange, GroupDevice, HubError};
use ws_protocol::{AccountId, KeyId};

use crate::error::{Code, Failure};
use crate::groups::{GroupId, not_reachable};
use crate::{store, threads};

/// What a group is since its creation.
#[derive(Clone)]
pub struct Origin {
    /// The two accounts of a direct chat.
    pub direct: Option<Vec<Vec<u8>>>,
    /// Who created a group of more than two. A replacement keeps the one of the
    /// group before it, unless it leaves them out.
    pub founder: Option<Vec<u8>>,
    /// The request whose thread the group carries. Such a group has neither of
    /// the others: the hub names its people.
    pub thread: Option<Vec<u8>>,
}

/// Refuses a commit of `caller` that only the founder may send, and one that
/// brings back an account that left. Else it keeps why each account went that
/// is not in `after`, and gives the accounts that come for the first time. The
/// caller holds the row of the group.
///
/// In a thread every member is as a founder for whom the hub names, and for
/// nobody else. So nobody comes there for the first time, and no block between
/// two of its people makes a device leave.
pub async fn apply(
    state: &AppState,
    conn: &mut PgConnection,
    caller: AccountId,
    group: &GroupId,
    origin: &Origin,
    change: &CommitChange,
    after: &[AccountId],
) -> Result<BTreeSet<AccountId>, Failure> {
    // Whoever left another group of the conversation can have a leaf here.
    let former: Vec<(Vec<u8>, bool)> = sqlx::query_as(
        "SELECT account, bool_or(by_itself) FROM ( \
             SELECT account, by_itself FROM messaging.former WHERE group_id = $1 \
             UNION ALL SELECT account, TRUE FROM messaging.members \
             WHERE group_id = $1 AND leaving \
         ) there GROUP BY account",
    )
    .bind(&group[..])
    .fetch_all(&mut *conn)
    .await?;
    let former: BTreeMap<_, _> = former.into_iter().collect();
    let leaves = |account: &AccountId| {
        let mut removed = change.removed.iter();
        former.get(&account.as_bytes()[..]) == Some(&true)
            || removed.any(|device| device.leaving && device.account == *account)
    };
    if leaves(&caller) {
        return Err(HubError::NotAMember.into());
    }
    for account in change.added.iter().map(|device| &device.account) {
        if leaves(account) {
            let account = hex(account.as_bytes());
            return Err(Failure::refuse(
                Code::AccountLeft,
                format!("The account {account} left. It does not come back into this group."),
            ));
        }
    }
    let new = change.new_accounts.iter().copied();
    let first = new.filter(|account| !former.contains_key(&account.as_bytes()[..]));
    let first: BTreeSet<_> = first.collect();
    let active = active(state, conn, &change.removed).await?;
    let list = match &origin.thread {
        Some(thread) => Some(threads::people(state, conn, thread).await?.accounts),
        None => None,
    };
    if let Some(list) = &list {
        if !list.contains(&caller) {
            return Err(HubError::NotAMember.into());
        }
        let mut added = change.added.iter();
        if let Some(device) = added.find(|device| !list.contains(&device.account)) {
            return Err(not_reachable(&device.account));
        }
    }
    if origin.founder.as_deref() != Some(&caller.as_bytes()[..]) {
        let stay = match &list {
            Some(list) => &threads::held(conn, group, list, &active).await?,
            None => &active,
        };
        // The rules of a direct chat bound who joins it.
        let invites = origin.direct.is_none() && list.is_none() && !first.is_empty();
        let returns = |key: &KeyId| change.added.iter().any(|device| device.key_id == *key);
        let expelled = |device: &GroupDevice| {
            let key = &device.key_id;
            device.account != caller && stay.contains(key) && !returns(key)
        };
        if invites || change.removed.iter().any(expelled) {
            return Err(Failure::refuse(
                Code::NotFounder,
                "Only the account that started the group brings people in and takes them out, and in the thread of a collaboration nobody takes out who belongs to it.",
            ));
        }
    }

    let gone = change.removed.iter().map(|device| device.account);
    let gone: BTreeSet<_> = gone.filter(|account| !after.contains(account)).collect();
    let gone: Vec<_> = gone.into_iter().collect();
    let deleted = store::standing(state)?.deleted(conn, &gone).await?;
    let expelled = |account: &AccountId| {
        let mut removed = change.removed.iter();
        removed.any(|device| device.account == *account && active.contains(&device.key_id))
    };
    let kept = gone
        .iter()
        .filter(|account| !deleted.contains(account) && (leaves(account) || !expelled(account)));
    let (accounts, by_itself): (Vec<_>, Vec<_>) = kept
        .map(|account| (account.as_bytes().to_vec(), leaves(account)))
        .unzip();
    let back = change.new_accounts.iter();
    let back: Vec<_> = back.map(|account| account.as_bytes().to_vec()).collect();
    sqlx::query("DELETE FROM messaging.former WHERE group_id = $1 AND account = ANY($2)")
        .bind(&group[..])
        .bind(&back)
        .execute(&mut *conn)
        .await?;
    sqlx::query(
        "INSERT INTO messaging.former (group_id, account, by_itself) \
         SELECT $1, * FROM unnest($2::bytea[], $3::bool[])",
    )
    .bind(&group[..])
    .bind(&accounts)
    .bind(&by_itself)
    .execute(conn)
    .await?;
    Ok(if list.is_some() {
        BTreeSet::new()
    } else {
        first
    })
}

/// The devices in `removed` that could stay: neither leaving nor revoked, of
/// an account that is neither deleted nor closed.
async fn active(
    state: &AppState,
    conn: &mut PgConnection,
    removed: &[GroupDevice],
) -> Result<BTreeSet<KeyId>, Failure> {
    let stay = removed.iter().filter(|device| !device.leaving);
    let (keys, accounts): (Vec<_>, Vec<_>) = stay.map(|d| (d.key_id, d.account)).unzip();
    let records = store::directory(state)?.device_keys(conn, &keys).await?;
    let hidden = store::standing(state)?.hidden(conn, &accounts).await?;
    let active = records
        .into_iter()
        .filter(|(_, record)| record.revoked_at.is_none() && !hidden.contains(&record.account));
    Ok(active.map(|(key, _)| key).collect())
}

/// Takes a deleted `account` out of what stands here of `group`.
pub async fn forget(
    conn: &mut PgConnection,
    group: &[u8],
    account: &[u8],
) -> Result<(), sqlx::Error> {
    for statement in [
        "UPDATE messaging.groups SET founder = NULL WHERE group_id = $1 AND founder = $2",
        "UPDATE messaging.groups SET left_out = NULL, left_out_day = NULL \
         WHERE group_id = $1 AND left_out = $2",
        "DELETE FROM messaging.former WHERE group_id = $1 AND account = $2",
    ] {
        let statement = sqlx::query(statement).bind(group).bind(account);
        statement.execute(&mut *conn).await?;
    }
    Ok(())
}
