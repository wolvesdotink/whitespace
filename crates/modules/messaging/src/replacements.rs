//! The group that takes the place of one that cannot go on (messaging section
//! 8.10).

use std::collections::{BTreeMap, BTreeSet};

use sqlx::PgConnection;
use ws_core::{AppState, Caller, hex};
use ws_mls::HubError;
use ws_protocol::AccountId;

use crate::error::{Code, Failure};
use crate::founder::Origin;
use crate::groups::{self, GroupId, drop_abandoned, not_reachable, thread_closed};
use crate::queues::{self, Of};
use crate::threads;

/// Most groups before it that a group names.
const CHAIN: usize = 100;

/// What a creation says of the group that it replaces.
pub struct Replaces {
    pub group: GroupId,
    /// The account whose commit the device refused.
    pub without: Option<AccountId>,
}

/// What a new group takes over from the one it replaces.
pub struct Old {
    /// The one it replaces.
    pub group: GroupId,
    pub origin: Origin,
    /// The ids of the groups it replaces, that one first, at most [`CHAIN`].
    pub chain: Vec<Vec<u8>>,
    /// Who was in the old group or is one of the two of a direct chat, and
    /// whether they left it.
    people: BTreeMap<AccountId, bool>,
    pub left_out: Option<LeftOut>,
}

/// The two of a direct chat, the founder, the request of a thread, and what the
/// group replaces.
type Row = (
    Option<Vec<[u8; 16]>>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<Vec<Vec<u8>>>,
);

/// The account that a replacement leaves out, and what tells it.
pub struct LeftOut {
    pub account: AccountId,
    /// The key ids of its devices in the old group.
    pub devices: Vec<Vec<u8>>,
}

fn malformed(detail: &str) -> Failure {
    Failure::refuse(Code::Malformed, detail)
}

/// Checks that `caller` may start a replacement with `accounts` in it, and
/// reads what it takes over. Holds the row of the old group from here on, so
/// two replacements of one group go one after the other.
///
/// A deletion of one of its accounts that is under way finds the new group:
/// its handler waits for the same row, and looks for groups again after it.
pub async fn take_over(
    state: &AppState,
    conn: &mut PgConnection,
    caller: Caller,
    replaces: &Replaces,
    accounts: &[AccountId],
) -> Result<Old, Failure> {
    let (own, without) = (caller.account(), replaces.without);
    let others: BTreeSet<_> = accounts.iter().filter(|one| **one != own).collect();
    if without == Some(own) || others.is_empty() {
        return Err(malformed(
            "A replacement has somebody else in it, and leaves out nobody or somebody else.",
        ));
    }
    let group = &replaces.group[..];
    let row: Option<Row> = sqlx::query_as(
        "SELECT direct, founder, thread, replaces FROM messaging.groups \
         WHERE group_id = $1 FOR UPDATE",
    )
    .bind(group)
    .fetch_optional(&mut *conn)
    .await?;
    let (direct, founder, thread, before) = row.ok_or(HubError::NotAMember)?;
    let is_direct = direct.is_some();
    let two = direct.unwrap_or_default().into_iter();
    let two: Vec<_> = two.map(AccountId::from_bytes).collect();
    let people = people(conn, group, &two).await?;
    let list = match &thread {
        Some(thread) => Some(threads::people(state, conn, thread).await?),
        None => None,
    };
    let belongs = |account: &AccountId| match &list {
        Some(list) => list.accounts.contains(account),
        None => people.contains_key(account),
    };
    if people.get(&own) == Some(&true) || !belongs(&own) {
        return Err(HubError::NotAMember.into());
    }

    if is_direct && !others.iter().all(|one| two.contains(one)) {
        return Err(malformed(
            "In a direct chat it is for the same two accounts.",
        ));
    }
    if let Some(without) = &without {
        let nobody = is_direct || thread.is_some();
        if nobody || !people.contains_key(without) || others.contains(without) {
            return Err(malformed(
                "It leaves out somebody of the old group, whom it does not add, and nobody of a direct chat or a thread.",
            ));
        }
    }
    if list.as_ref().is_some_and(|list| !list.open) {
        return Err(thread_closed());
    }
    let blocks = state
        .block_check()
        .ok_or(Failure::Internal("the app has no block check"))?;
    for other in two.iter().filter(|one| **one != own) {
        if people.get(other) == Some(&true) {
            return Err(left(other));
        }
        // The creation adds a device of theirs, and no closed account has one.
        if blocks.blocked_between(conn, &own, other).await? {
            return Err(not_reachable(other));
        }
    }
    // A thread goes on in one group, so a later one counts there as well.
    let known: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM messaging.groups \
         WHERE replaces @> ARRAY[$1] AND (thread IS NOT NULL OR (replaces[1] = $1 \
             AND left_out IS NOT DISTINCT FROM $2 AND leaves_out = ($2 IS NOT NULL))))",
    )
    .bind(group)
    .bind(without.map(|one| one.as_bytes().to_vec()))
    .fetch_one(&mut *conn)
    .await?;
    if known {
        return Err(Failure::refuse(
            Code::AlreadyReplaced,
            "Another device started this replacement. It adds the others.",
        ));
    }
    // Whoever left is refused with the commit, by what [`Old::hand_over`] keeps.
    if let Some(stranger) = others.into_iter().find(|account| !belongs(account)) {
        return Err(not_reachable(stranger));
    }

    let left_out = match without {
        Some(account) => Some(LeftOut {
            account,
            devices: devices(conn, group, account).await?,
        }),
        None => None,
    };
    let founder = founder.filter(|one| without.is_none_or(|out| one[..] != out.as_bytes()[..]));
    let two = two.iter().map(|one| one.as_bytes().to_vec()).collect();
    let mut chain = [vec![group.to_vec()], before.unwrap_or_default()].concat();
    chain.truncate(CHAIN);
    Ok(Old {
        group: replaces.group,
        origin: Origin {
            direct: is_direct.then_some(two),
            founder,
            thread,
        },
        chain,
        people,
        left_out,
    })
}

/// The refusal of an account that left the old group.
fn left(account: &AccountId) -> Failure {
    let account = hex(account.as_bytes());
    Failure::refuse(
        Code::AccountLeft,
        format!("The account {account} left. It does not come into the replacement."),
    )
}

/// Everybody who was in `group` or is one of the `two` of a direct chat, and
/// whether they left. Not in it are those whom the founder took out.
async fn people(
    conn: &mut PgConnection,
    group: &[u8],
    two: &[AccountId],
) -> Result<BTreeMap<AccountId, bool>, sqlx::Error> {
    let rows: Vec<([u8; 16], bool)> = sqlx::query_as(
        "SELECT account, bool_or(by_itself) FROM ( \
             SELECT account, by_itself FROM messaging.former WHERE group_id = $1 \
             UNION ALL SELECT account, leaving FROM messaging.members WHERE group_id = $1 \
         ) there GROUP BY account",
    )
    .bind(group)
    .fetch_all(conn)
    .await?;
    let mut people: BTreeMap<_, _> = two.iter().map(|one| (*one, false)).collect();
    let rows = rows.into_iter();
    people.extend(rows.map(|(account, left)| (AccountId::from_bytes(account), left)));
    Ok(people)
}

/// The devices of `account` in `group` that still have a queue.
async fn devices(
    conn: &mut PgConnection,
    group: &[u8],
    account: AccountId,
) -> Result<Vec<Vec<u8>>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT device_key_id FROM messaging.members \
         WHERE group_id = $1 AND account = $2 AND NOT revoked",
    )
    .bind(group)
    .bind(&account.as_bytes()[..])
    .fetch_all(conn)
    .await
}

/// Takes the word of the device of `caller` that it goes on in a replacement of
/// `group`. A repeat changes nothing, also once `group` is gone.
pub async fn follow(state: &AppState, caller: Caller, group: &GroupId) -> Result<(), Failure> {
    let mut tx = groups::begin(state, caller, &[]).await?;
    sqlx::query("SELECT 1 FROM messaging.groups WHERE group_id = $1 FOR UPDATE")
        .bind(&group[..])
        .execute(&mut *tx)
        .await?;
    let follows: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM messaging.groups JOIN messaging.members USING (group_id) \
         WHERE replaces @> ARRAY[$1] AND device_key_id = $2)",
    )
    .bind(&group[..])
    .bind(&caller.key_id().as_bytes()[..])
    .fetch_one(&mut *tx)
    .await?;
    if !follows {
        return Err(HubError::NotAMember.into());
    }
    let own = [(caller.key_id(), caller.account())];
    queues::lock_all(&mut tx, &[&group[..]], &own).await?;
    go_on(&mut tx, group, caller).await?;
    Ok(tx.commit().await?)
}

/// Ends the delivery in `group` to the device of `caller`, which goes on in a
/// replacement, and `group` itself if that was the last one in it. The caller of
/// this function holds the row of the group and the queues of its members.
pub async fn go_on(
    conn: &mut PgConnection,
    group: &GroupId,
    caller: Caller,
) -> Result<(), Failure> {
    let own = [caller.key_id().as_bytes().to_vec()];
    queues::remove(conn, &own, i64::MAX, Of::Group(&group[..])).await?;
    sqlx::query(
        "UPDATE messaging.members SET followed = TRUE, waits = FALSE \
         WHERE group_id = $1 AND device_key_id = $2",
    )
    .bind(&group[..])
    .bind(&own[0])
    .execute(&mut *conn)
    .await?;
    drop_abandoned(conn, group).await?;
    Ok(())
}

/// Locks every group of the conversation of `group`, itself among them, and
/// gives their ids: those that it replaces, and every one that replaces it or
/// one of them. Whoever locks more than one takes them in the order of the ids.
/// Then nobody brings `account` into one where it has no device, if it was
/// there or could come: it left.
pub async fn leave_all(
    conn: &mut PgConnection,
    group: &GroupId,
    account: &AccountId,
) -> Result<Vec<Vec<u8>>, sqlx::Error> {
    sqlx::query(
        "WITH named AS ( \
             SELECT array_append(replaces, group_id) AS ids FROM messaging.groups \
             WHERE group_id = $1) \
         SELECT 1 FROM messaging.groups \
         WHERE group_id = ANY ((SELECT ids FROM named)::bytea[]) \
             OR replaces && (SELECT ids FROM named) \
         ORDER BY group_id FOR UPDATE",
    )
    .bind(&group[..])
    .execute(&mut *conn)
    .await?;
    // Once more, for a replacement that was under way.
    let all: Vec<Vec<u8>> = sqlx::query_scalar(
        "WITH named AS ( \
             SELECT array_append(replaces, group_id) AS ids FROM messaging.groups \
             WHERE group_id = $1) \
         SELECT group_id FROM messaging.groups \
         WHERE group_id = ANY ((SELECT ids FROM named)::bytea[]) \
             OR replaces && (SELECT ids FROM named)",
    )
    .bind(&group[..])
    .fetch_all(&mut *conn)
    .await?;
    // In a thread the list names people who never were in one of its groups.
    sqlx::query(
        "INSERT INTO messaging.former (group_id, account, by_itself) \
         SELECT group_id, $2, TRUE FROM messaging.groups g WHERE group_id = ANY($1) \
             AND NOT EXISTS (SELECT 1 FROM messaging.members m \
                 WHERE m.group_id = g.group_id AND account = $2) \
             AND (thread IS NOT NULL OR EXISTS (SELECT 1 FROM messaging.former f \
                 WHERE f.group_id = g.group_id AND account = $2)) \
         ON CONFLICT (group_id, account) DO UPDATE SET by_itself = TRUE",
    )
    .bind(&all)
    .bind(&account.as_bytes()[..])
    .execute(conn)
    .await?;
    Ok(all)
}

impl Old {
    /// Keeps with the new `group` who left, so that nobody brings them in, and
    /// who may still come. The one left out is in neither, as somebody whom
    /// the founder took out, and in a thread the list says who may come.
    pub async fn hand_over(
        &self,
        conn: &mut PgConnection,
        group: &GroupId,
        caller: Caller,
    ) -> Result<(), sqlx::Error> {
        let out = self.left_out.as_ref().map(|out| out.account);
        let comes = |account: &AccountId| self.origin.thread.is_none() && out != Some(*account);
        let kept = self.people.iter();
        let kept = kept.filter(|(one, left)| **one != caller.account() && (**left || comes(one)));
        let (accounts, by_itself): (Vec<_>, Vec<_>) = kept
            .map(|(account, left)| (account.as_bytes().to_vec(), *left))
            .unzip();
        sqlx::query(
            "INSERT INTO messaging.former (group_id, account, by_itself) \
             SELECT $1, * FROM unnest($2::bytea[], $3::bool[])",
        )
        .bind(&group[..])
        .bind(&accounts)
        .bind(&by_itself)
        .execute(conn)
        .await?;
        Ok(())
    }
}
