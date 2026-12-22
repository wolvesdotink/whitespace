//! The queue of each device (messaging sections 8.3 and 8.5).
//!
//! A message that several devices get is stored once, and each queue holds
//! an entry that points to it. Whoever writes or removes entries holds the
//! row of the queue, so the numbers and the times of a queue only rise.

use sqlx::PgConnection;
use ws_core::{AppState, KeyDirectory};
use ws_protocol::{AccountId, KeyId};

use crate::error::Failure;
use crate::groups::columns;
use crate::store::{self, Tx};

/// How long an entry waits (messaging section 8.5).
const RETENTION_SECS: i64 = 30 * 24 * 3600;
/// Most entries of one answer, and the bytes after which it takes no more.
const PAGE_ENTRIES: i64 = 100;
const PAGE_BYTES: i64 = 2 * 1024 * 1024;

/// What an entry holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    /// A commit that leads the group to its next epoch.
    Commit,
    /// A proposal by which an account leaves.
    Leave,
    /// The welcome of a group the device was added to.
    Welcome,
    /// The hub recorded the revocation of a device with a leaf in the group.
    DeviceRevoked,
    /// The hub deleted an account with a leaf in the group.
    AccountDeleted,
}

impl EntryKind {
    const ALL: [Self; 5] = [
        Self::Commit,
        Self::Leave,
        Self::Welcome,
        Self::DeviceRevoked,
        Self::AccountDeleted,
    ];

    const fn as_str(self) -> &'static str {
        match self {
            Self::Commit => "commit",
            Self::Leave => "leave",
            Self::Welcome => "welcome",
            Self::DeviceRevoked => "device_revoked",
            Self::AccountDeleted => "account_deleted",
        }
    }
}

/// Makes the queues that `devices` do not have yet, and locks theirs and
/// those of the members of `group`, in the order of the ids. All queues of a
/// request come from one statement, so two people who write to each other for
/// the first time at the same moment do not wait for each other in a circle.
pub async fn lock_all(
    conn: &mut PgConnection,
    group: &[u8],
    devices: &[(KeyId, AccountId)],
) -> Result<(), sqlx::Error> {
    let (keys, accounts) = columns(devices);
    sqlx::query(
        "INSERT INTO messaging.queues (device_key_id, account) \
         SELECT DISTINCT device, account FROM unnest($1::bytea[], $2::bytea[]) AS d (device, account) \
         ORDER BY device ON CONFLICT DO NOTHING",
    )
    .bind(&keys)
    .bind(&accounts)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "SELECT 1 FROM messaging.queues WHERE device_key_id = ANY($2) OR device_key_id IN \
         (SELECT device_key_id FROM messaging.members WHERE group_id = $1) \
         ORDER BY device_key_id FOR UPDATE",
    )
    .bind(group)
    .bind(&keys)
    .execute(conn)
    .await?;
    Ok(())
}

/// The devices that get what `group` receives, without those in `except`. A
/// revoked one among them loses its queue in the end.
pub async fn recipients(
    conn: &mut PgConnection,
    group: &[u8],
    except: &[Vec<u8>],
) -> Result<Vec<Vec<u8>>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT device_key_id FROM messaging.members \
         WHERE group_id = $1 AND NOT fell_behind AND NOT device_key_id = ANY($2)",
    )
    .bind(group)
    .bind(except)
    .fetch_all(conn)
    .await
}

/// Puts `data`, an MLS message or the id a notice names, into the queue of
/// each device in `to`, whose rows the caller holds. A welcome brings the
/// `tree` of its epoch, which goes with it (messaging section 8.6). Returns the id of the message, for [`stamp`].
pub async fn put(
    conn: &mut PgConnection,
    group: &[u8],
    kind: EntryKind,
    data: &[u8],
    tree: Option<&[u8]>,
    to: &[Vec<u8>],
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "WITH message AS (
             INSERT INTO messaging.messages (group_id, kind, data, tree)
             VALUES ($1, $2, $3, $5) RETURNING id
         ), taken AS (
             UPDATE messaging.queues SET last_number = last_number + 1
             WHERE device_key_id = ANY($4) RETURNING device_key_id, last_number
         ), put AS (
             INSERT INTO messaging.entries (device_key_id, number, message_id)
             SELECT device_key_id, last_number, id FROM taken, message
         )
         SELECT id FROM message",
    )
    .bind(group)
    .bind(kind.as_str())
    .bind(data)
    .bind(to)
    .bind(tree)
    .fetch_one(conn)
    .await
}

/// Sets the time of the messages in `ids`, and drops those that no queue
/// took. It reads the hub clock, so it is the last step of a transaction.
pub async fn stamp(
    conn: &mut PgConnection,
    directory: &dyn KeyDirectory,
    ids: &[i64],
) -> Result<(), Failure> {
    drop_unread(conn, ids).await?;
    let now = directory.hub_clock(conn).await?;
    sqlx::query("UPDATE messaging.messages SET received_at = $2 WHERE id = ANY($1)")
        .bind(ids)
        .bind(i64::try_from(now.as_secs()).unwrap_or(i64::MAX))
        .execute(conn)
        .await?;
    Ok(())
}

/// Removes the messages in `ids` that wait in no queue any more. The lock
/// makes two devices that remove the last two entries at once see each other.
async fn drop_unread(conn: &mut PgConnection, ids: &[i64]) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT 1 FROM messaging.messages WHERE id = ANY($1) ORDER BY id FOR UPDATE")
        .bind(ids)
        .execute(&mut *conn)
        .await?;
    sqlx::query(
        "DELETE FROM messaging.messages m WHERE id = ANY($1) \
         AND NOT EXISTS (SELECT 1 FROM messaging.entries WHERE message_id = m.id)",
    )
    .bind(ids)
    .execute(conn)
    .await?;
    Ok(())
}

/// Removes the entries up to the number `up_to` from the queues of
/// `devices`, whose rows the caller holds: all of them, or only the welcomes
/// of the group `welcomes_of`.
pub async fn remove(
    conn: &mut PgConnection,
    devices: &[Vec<u8>],
    up_to: i64,
    welcomes_of: Option<&[u8]>,
) -> Result<(), Failure> {
    let ids: Vec<i64> = sqlx::query_scalar(
        "DELETE FROM messaging.entries e USING messaging.messages m \
         WHERE m.id = e.message_id AND e.device_key_id = ANY($1) AND e.number <= $2 \
             AND ($3::bytea IS NULL OR (m.group_id = $3 AND m.kind = 'welcome')) \
         RETURNING e.message_id",
    )
    .bind(devices)
    .bind(up_to)
    .bind(welcomes_of)
    .fetch_all(&mut *conn)
    .await?;
    Ok(drop_unread(conn, &ids).await?)
}

/// Locks the queue of `device` until the transaction ends.
async fn lock(conn: &mut PgConnection, device: &[u8]) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT 1 FROM messaging.queues WHERE device_key_id = $1 FOR UPDATE")
        .bind(device)
        .execute(conn)
        .await?;
    Ok(())
}

type Row = (i64, String, Vec<u8>, Vec<u8>, i64);

/// An entry of a queue as the device reads it.
pub struct Entry {
    pub number: i64,
    pub kind: EntryKind,
    pub group_id: Vec<u8>,
    pub data: Vec<u8>,
    pub received_at: i64,
}

/// The oldest entries of the queue of `device`, and the groups in which it
/// fell behind.
pub async fn read(
    state: &AppState,
    account: AccountId,
    device: KeyId,
) -> Result<(Vec<Entry>, Vec<Vec<u8>>), Failure> {
    let (mut tx, _) = store::begin(state, &[account]).await?;
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT number, kind, group_id, data, received_at FROM (
             SELECT e.number, m.kind, m.group_id, m.data, m.received_at,
                 sum(octet_length(m.data)) OVER (ORDER BY e.number) - octet_length(m.data) AS before
             FROM messaging.entries e JOIN messaging.messages m ON m.id = e.message_id
             WHERE e.device_key_id = $1 ORDER BY e.number LIMIT $2
         ) page WHERE before < $3 ORDER BY number",
    )
    .bind(&device.as_bytes()[..])
    .bind(PAGE_ENTRIES)
    .bind(PAGE_BYTES)
    .fetch_all(&mut *tx)
    .await?;
    let behind = sqlx::query_scalar(
        "SELECT group_id FROM messaging.members WHERE device_key_id = $1 AND fell_behind \
         ORDER BY group_id",
    )
    .bind(&device.as_bytes()[..])
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let entry = |(number, kind, group_id, data, received_at): Row| {
        let kind = EntryKind::ALL.into_iter().find(|k| k.as_str() == kind);
        Ok(Entry {
            number,
            kind: kind.ok_or(Failure::Internal("an entry of an unknown kind"))?,
            group_id,
            data,
            received_at,
        })
    };
    let entries = rows
        .into_iter()
        .map(entry)
        .collect::<Result<_, Failure>>()?;
    Ok((entries, behind))
}

/// The tree for the welcome with this number in the queue of `device`, if
/// it waits there.
pub async fn tree(
    state: &AppState,
    account: AccountId,
    device: KeyId,
    number: i64,
) -> Result<Option<Vec<u8>>, Failure> {
    let (mut tx, _) = store::begin(state, &[account]).await?;
    let tree = sqlx::query_scalar(
        "SELECT m.tree FROM messaging.entries e JOIN messaging.messages m ON m.id = e.message_id \
         WHERE e.device_key_id = $1 AND e.number = $2 AND m.tree IS NOT NULL",
    )
    .bind(&device.as_bytes()[..])
    .bind(number)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(tree)
}

/// Removes the entries of `device` up to the number `up_to`.
pub async fn acknowledge(
    state: &AppState,
    account: AccountId,
    device: KeyId,
    up_to: i64,
) -> Result<(), Failure> {
    let (mut tx, _) = store::begin(state, &[account]).await?;
    let device = device.as_bytes().to_vec();
    lock(&mut tx, &device).await?;
    remove(&mut tx, &[device], up_to, None).await?;
    Ok(tx.commit().await?)
}

/// Removes the queues of a deleted account, or that of its revoked `device`,
/// one per transaction. The caller took the devices off the groups, so
/// nothing makes the queue again.
pub async fn end(
    state: &AppState,
    account: &AccountId,
    device: Option<&KeyId>,
) -> Result<(), Failure> {
    let devices: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT device_key_id FROM messaging.queues \
         WHERE account = $1 AND ($2::bytea IS NULL OR device_key_id = $2)",
    )
    .bind(&account.as_bytes()[..])
    .bind(device.map(|device| &device.as_bytes()[..]))
    .fetch_all(state.pool())
    .await?;
    for device in devices {
        let mut tx: Tx = ws_core::begin_write(state.pool()).await?;
        lock(&mut tx, &device).await?;
        remove(&mut tx, std::slice::from_ref(&device), i64::MAX, None).await?;
        sqlx::query("DELETE FROM messaging.queues WHERE device_key_id = $1")
            .bind(&device)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
    }
    Ok(())
}

/// Removes every entry that waited 30 days by the hub clock. Its device
/// falls behind in the group of the entry, unless a later welcome waits that
/// brings it back. One transaction per device, so a crash loses nothing.
pub async fn expire(state: &AppState) -> Result<(), Failure> {
    let mut tx: Tx = ws_core::begin_write(state.pool()).await?;
    let now = store::directory(state)?.hub_clock(&mut tx).await?;
    tx.commit().await?;
    let now = i64::try_from(now.as_secs()).unwrap_or(i64::MAX);
    loop {
        let due: Vec<(Vec<u8>, i64)> = sqlx::query_as(
            "SELECT e.device_key_id, max(e.number) \
             FROM messaging.messages m JOIN messaging.entries e ON e.message_id = m.id \
             WHERE m.received_at <= $1 GROUP BY e.device_key_id LIMIT 100",
        )
        .bind(now.saturating_sub(RETENTION_SECS))
        .fetch_all(state.pool())
        .await?;
        if due.is_empty() {
            return Ok(());
        }
        for (device, up_to) in due {
            let mut tx: Tx = ws_core::begin_write(state.pool()).await?;
            lock(&mut tx, &device).await?;
            sqlx::query(
                "WITH waiting AS (
                     SELECT e.number, m.group_id, m.kind
                     FROM messaging.entries e JOIN messaging.messages m ON m.id = e.message_id
                     WHERE e.device_key_id = $1
                 )
                 UPDATE messaging.members SET fell_behind = TRUE
                 WHERE device_key_id = $1 AND group_id IN (
                     SELECT group_id FROM waiting
                     WHERE number <= $2
                     EXCEPT
                     SELECT group_id FROM waiting WHERE number > $2 AND kind = 'welcome')",
            )
            .bind(&device)
            .bind(up_to)
            .execute(&mut *tx)
            .await?;
            remove(&mut tx, std::slice::from_ref(&device), up_to, None).await?;
            tx.commit().await?;
        }
    }
}
