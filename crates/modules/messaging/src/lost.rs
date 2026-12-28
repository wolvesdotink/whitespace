//! The devices that cannot go on in a group, and who reads that they wait to
//! be added again (messaging section 7.7).

use sqlx::PgConnection;
use ws_core::{AppState, Caller, RateLimited};
use ws_mls::HubError;
use ws_protocol::{AccountId, KeyId};

use crate::error::Failure;
use crate::groups::{self, GroupId};
use crate::queues::{self, Of};
use crate::store;

/// Most devices that one read of a queue names.
const NAMED: i64 = 100;

/// Takes the word of the device of `caller` that it cannot go on in `group`:
/// what waits for it there goes, and it waits to be added again.
///
/// Nothing changes while it waits already, or while a welcome lies in its
/// queue that brings it back. So a repeat after a lost answer does not throw
/// away the way back.
pub async fn mark(state: &AppState, caller: Caller, group: &GroupId) -> Result<(), Failure> {
    let mut tx = groups::begin(state, caller, &[]).await?;
    let device = caller.key_id().as_bytes().to_vec();
    sqlx::query("SELECT 1 FROM messaging.groups WHERE group_id = $1 FOR UPDATE")
        .bind(&group[..])
        .execute(&mut *tx)
        .await?;
    queues::lock(&mut tx, &device).await?;
    let (waits, lost_day, welcome): (bool, Option<i64>, bool) = sqlx::query_as(
        "SELECT waits, lost_day, EXISTS (
             SELECT 1 FROM messaging.entries e JOIN messaging.messages m ON m.id = e.message_id
             WHERE e.device_key_id = $2 AND m.group_id = $1 AND m.kind = 'welcome')
         FROM messaging.members
         WHERE group_id = $1 AND device_key_id = $2 AND NOT leaving AND NOT followed",
    )
    .bind(&group[..])
    .bind(&device)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(HubError::NotAMember)?;
    if waits || welcome {
        return Ok(());
    }
    let (today, left) = store::today(state, &mut tx).await?;
    if lost_day.is_some_and(|day| day >= today) {
        return Err(Failure::Limited(RateLimited::new(left)));
    }
    let own = std::slice::from_ref(&device);
    queues::remove(&mut tx, own, i64::MAX, Of::Group(&group[..])).await?;
    sqlx::query(
        "UPDATE messaging.members SET fell_behind = TRUE, waits = TRUE, lost_day = $3 \
         WHERE group_id = $1 AND device_key_id = $2",
    )
    .bind(&group[..])
    .bind(&device)
    .bind(today)
    .execute(&mut *tx)
    .await?;
    Ok(tx.commit().await?)
}

/// A device that waits to be added to a group again.
pub struct Waiting {
    pub group_id: Vec<u8>,
    pub account: [u8; 16],
    pub device_key_id: Vec<u8>,
}

/// The devices that wait in the groups in which `device` can commit, at most
/// [`NAMED`]. Which ones is left to chance, so that some that nobody can add
/// do not hide the others. Those of a closed account are not among them.
pub async fn read(
    state: &AppState,
    conn: &mut PgConnection,
    device: &KeyId,
) -> Result<Vec<Waiting>, Failure> {
    let found: Vec<(Vec<u8>, [u8; 16], Vec<u8>)> = sqlx::query_as(
        "SELECT b.group_id, b.account, b.device_key_id
         FROM messaging.members own JOIN messaging.members b ON b.group_id = own.group_id
         WHERE own.device_key_id = $1
             AND NOT own.fell_behind AND NOT own.revoked AND NOT own.leaving
             AND NOT own.followed
             AND b.waits AND NOT b.revoked AND NOT b.leaving
         ORDER BY random() LIMIT $2",
    )
    .bind(&device.as_bytes()[..])
    .bind(NAMED)
    .fetch_all(&mut *conn)
    .await?;
    let found = found.into_iter();
    let mut found: Vec<_> = found
        .map(|(group_id, account, device_key_id)| Waiting {
            group_id,
            account,
            device_key_id,
        })
        .collect();
    let accounts = found.iter().map(|one| AccountId::from_bytes(one.account));
    let accounts: Vec<_> = accounts.collect();
    if !accounts.is_empty() {
        let hidden = store::standing(state)?.hidden(conn, &accounts).await?;
        found.retain(|one| !hidden.contains(&AccountId::from_bytes(one.account)));
    }
    Ok(found)
}
