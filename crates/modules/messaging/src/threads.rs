//! The groups that carry the thread of a request to work together (messaging
//! section 7.9). The collaborations module says who belongs to one.

use std::collections::BTreeSet;

use sqlx::PgConnection;
use ws_core::{AppState, ThreadPeople};
use ws_protocol::{AccountId, KeyId};

use crate::error::Failure;
use crate::groups::drop_abandoned;
use crate::queues::{self, EntryKind, Of};
use crate::store::{self, ids};

/// How many threads one statement of [`settle_all`] reads.
const BATCH: i64 = 100;

/// Who belongs to the thread of `request` now.
pub async fn people(
    state: &AppState,
    conn: &mut PgConnection,
    request: &[u8],
) -> Result<ThreadPeople, Failure> {
    let requests = state
        .collaboration_requests()
        .ok_or(Failure::Internal("the app knows no requests"))?;
    let request = <[u8; 16]>::try_from(request)
        .map_err(|_| Failure::Internal("a stored request id is broken"))?;
    Ok(requests.thread_people(state, conn, &request).await?)
}

/// The devices of `keys` that no member may take out of the thread `group`:
/// the hub still delivers to them, and their account is one of `people`.
pub async fn held(
    conn: &mut PgConnection,
    group: &[u8],
    people: &[AccountId],
    keys: &BTreeSet<KeyId>,
) -> Result<BTreeSet<KeyId>, Failure> {
    let keys: Vec<_> = keys.iter().map(|key| key.as_bytes().to_vec()).collect();
    let held: Vec<[u8; 32]> = sqlx::query_scalar(
        "SELECT device_key_id FROM messaging.members \
         WHERE group_id = $1 AND device_key_id = ANY($2) AND account = ANY($3)",
    )
    .bind(group)
    .bind(&keys)
    .bind(ids(people))
    .fetch_all(conn)
    .await?;
    Ok(held.into_iter().map(KeyId::from_bytes).collect())
}

/// Settles the threads that a device of `account` is in.
pub async fn settle_of(state: &AppState, account: &AccountId) -> Result<(), Failure> {
    let groups: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT DISTINCT g.group_id FROM messaging.groups g \
         JOIN messaging.members m USING (group_id) \
         WHERE g.thread IS NOT NULL AND m.account = $1",
    )
    .bind(&account.as_bytes()[..])
    .fetch_all(state.pool())
    .await?;
    for group in groups {
        settle(state, &group).await?;
    }
    Ok(())
}

/// Settles the thread of `request`, in its group and in those that replaced it.
pub async fn settle_request(state: &AppState, request: &[u8; 16]) -> Result<(), Failure> {
    let groups: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT group_id FROM messaging.groups WHERE thread = $1")
            .bind(&request[..])
            .fetch_all(state.pool())
            .await?;
    for group in groups {
        settle(state, &group).await?;
    }
    Ok(())
}

/// Settles every thread, also after one that fails, and gives the last failure.
pub async fn settle_all(state: &AppState) -> Result<(), Failure> {
    let (mut after, mut failed) = (Vec::new(), Ok(()));
    loop {
        let groups: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT group_id FROM messaging.groups \
             WHERE thread IS NOT NULL AND group_id > $1 ORDER BY group_id LIMIT $2",
        )
        .bind(&after)
        .bind(BATCH)
        .fetch_all(state.pool())
        .await?;
        let Some(last) = groups.last() else {
            return failed;
        };
        after.clone_from(last);
        for group in &groups {
            failed = settle(state, group).await.and(failed);
        }
    }
}

/// Ends the delivery in the thread `group` to whoever belongs to it no more:
/// what waits for them there goes, and a notice tells every device, theirs too.
/// A second run finds nobody. Its transaction takes the locks that a handler of
/// a deletion takes.
async fn settle(state: &AppState, group: &[u8]) -> Result<(), Failure> {
    let mut tx = ws_core::begin_write(state.pool()).await?;
    let thread: Option<Option<Vec<u8>>> =
        sqlx::query_scalar("SELECT thread FROM messaging.groups WHERE group_id = $1 FOR UPDATE")
            .bind(group)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(thread) = thread.flatten() else {
        return Ok(());
    };
    let people = people(state, &mut tx, &thread).await?;
    let gone: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT DISTINCT account FROM messaging.members \
         WHERE group_id = $1 AND NOT account = ANY($2) ORDER BY account",
    )
    .bind(group)
    .bind(ids(&people.accounts))
    .fetch_all(&mut *tx)
    .await?;
    if gone.is_empty() {
        return Ok(());
    }
    queues::lock_all(&mut tx, &[group], &[]).await?;
    let devices: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT device_key_id FROM messaging.members WHERE group_id = $1 AND account = ANY($2)",
    )
    .bind(group)
    .bind(&gone)
    .fetch_all(&mut *tx)
    .await?;
    queues::remove(&mut tx, &devices, i64::MAX, Of::Group(group)).await?;
    sqlx::query("DELETE FROM messaging.members WHERE group_id = $1 AND account = ANY($2)")
        .bind(group)
        .bind(&gone)
        .execute(&mut *tx)
        .await?;
    let kind = EntryKind::AccountDeleted;
    let mut to = devices;
    if !drop_abandoned(&mut tx, group).await? {
        to.extend(queues::recipients(&mut tx, group, kind, &[], None).await?);
    }
    let mut notices = Vec::with_capacity(gone.len());
    for account in &gone {
        notices.push(queues::put(&mut tx, group, kind, account, None, None, &to).await?);
    }
    queues::stamp(&mut tx, store::directory(state)?, &notices, None).await?;
    Ok(tx.commit().await?)
}
