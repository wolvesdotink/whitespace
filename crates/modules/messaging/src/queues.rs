//! The queue of each device (messaging sections 8.3 and 8.5).
//!
//! A message that several devices get is stored once, and each queue holds
//! an entry that points to it. Whoever writes or removes entries holds the
//! row of the queue, so the numbers and the times of a queue only rise, and
//! what the memberships of its device say about its size holds.

use sqlx::PgConnection;
use ws_core::{AppState, Caller, KeyDirectory};
use ws_protocol::{AccountId, KeyId, UnixTime};

use crate::error::Failure;
use crate::groups::columns;
use crate::lost::{self, Waiting};
use crate::store::{self, Tx};

/// How long an entry waits (messaging section 8.5).
const RETENTION_SECS: i64 = 30 * 24 * 3600;
/// Most entries of one answer, and the bytes after which it takes no more.
const PAGE_ENTRIES: i64 = 100;
const PAGE_BYTES: i64 = 2 * 1024 * 1024;
/// Most entries of one group in a queue, and the most bytes of their data
/// (messaging section 13.2).
const GROUP_ENTRIES: i64 = 10_000;
const GROUP_BYTES: i64 = 50 * 1024 * 1024;

/// What an entry holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
// The costs have an `EntryKind` too, and a schema name is one for the hub.
#[schema(as = QueueEntryKind)]
pub enum EntryKind {
    /// An application message.
    Message,
    /// A commit that leads the group to its next epoch.
    Commit,
    /// A proposal by which an account leaves.
    Leave,
    /// The welcome of a group the device was added to.
    Welcome,
    /// The hub recorded the revocation of a device with a leaf in the group.
    DeviceRevoked,
    /// The hub took an account with a leaf off the group: it deleted the
    /// account, or the account belongs no more to the thread that the group
    /// carries. In that case it is told too.
    AccountDeleted,
    /// A group was started in place of this one, without the account that
    /// reads this (messaging section 8.10).
    Replaced,
}

impl EntryKind {
    const ALL: [Self; 7] = [
        Self::Message,
        Self::Commit,
        Self::Leave,
        Self::Welcome,
        Self::DeviceRevoked,
        Self::AccountDeleted,
        Self::Replaced,
    ];

    const fn as_str(self) -> &'static str {
        match self {
            Self::Message => "message",
            Self::Commit => "commit",
            Self::Leave => "leave",
            Self::Welcome => "welcome",
            Self::DeviceRevoked => "device_revoked",
            Self::AccountDeleted => "account_deleted",
            Self::Replaced => "replaced",
        }
    }

    /// Whether the entry is dropped when its group has no room. A welcome
    /// is the way back into a group, and a notice makes a device remove
    /// somebody who still holds the keys, or says that the others went on
    /// elsewhere, so both always get in.
    const fn needs_room(self) -> bool {
        match self {
            Self::Message | Self::Commit | Self::Leave => true,
            Self::Welcome | Self::DeviceRevoked | Self::AccountDeleted | Self::Replaced => false,
        }
    }
}

/// Makes the queues that `devices` do not have yet, and locks theirs and
/// those of the members of `groups`, in the order of the ids. All queues of a
/// request come from one statement, so two people who write to each other for
/// the first time at the same moment do not wait for each other in a circle.
pub async fn lock_all(
    conn: &mut PgConnection,
    groups: &[&[u8]],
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
         (SELECT device_key_id FROM messaging.members WHERE group_id = ANY($1)) \
         ORDER BY device_key_id FOR UPDATE",
    )
    .bind(groups)
    .bind(&keys)
    .execute(conn)
    .await?;
    Ok(())
}

/// The devices that get an entry of this `kind` that `group` receives,
/// without those in `except`, and only those of the accounts `among`, if there
/// are any named. An account that left gets no message (messaging section 7.8),
/// and a device that goes on in a replacement gets nothing (section 8.10).
/// A revoked device among them loses its queue in the end.
pub async fn recipients(
    conn: &mut PgConnection,
    group: &[u8],
    kind: EntryKind,
    except: &[Vec<u8>],
    among: Option<&[AccountId]>,
) -> Result<Vec<Vec<u8>>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT device_key_id FROM messaging.members \
         WHERE group_id = $1 AND NOT fell_behind AND NOT followed AND NOT device_key_id = ANY($2) \
             AND NOT (leaving AND $3) AND ($4::bytea[] IS NULL OR account = ANY($4))",
    )
    .bind(group)
    .bind(except)
    .bind(kind == EntryKind::Message)
    .bind(among.map(store::ids))
    .fetch_all(conn)
    .await
}

/// Puts `data`, an MLS message or the id a notice names, into the queue of
/// each device in `to`, whose rows the caller holds. A welcome brings the
/// `tree` of its epoch, which goes with it (messaging section 8.6), and a
/// message its `sender`. Returns the id of the message, for [`stamp`].
///
/// An entry for which its group has no room left in a queue is dropped, and
/// the device falls behind in the group. What waits for another group never
/// plays a part. A device that this commit takes off the group has no row left
/// that could say so, and it gets the commit: nothing else would tell it.
pub async fn put(
    conn: &mut PgConnection,
    group: &[u8],
    kind: EntryKind,
    data: &[u8],
    tree: Option<&[u8]>,
    sender: Option<Caller>,
    to: &[Vec<u8>],
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "WITH message AS (
             INSERT INTO messaging.messages
                 (group_id, kind, data, tree, sender_account, sender_device)
             VALUES ($1, $2, $3, $5, $6, $7) RETURNING id
         ), behind AS (
             SELECT device_key_id FROM messaging.members
             WHERE group_id = $1 AND device_key_id = ANY($4) AND $8
                 AND (waiting >= $9 OR waiting_bytes + octet_length($3) > $10)
         ), dropped AS (
             UPDATE messaging.members SET fell_behind = TRUE
             WHERE group_id = $1 AND device_key_id IN (SELECT device_key_id FROM behind)
         ), counted AS (
             UPDATE messaging.members SET waiting = waiting + 1,
                 waiting_bytes = waiting_bytes + octet_length($3)
             WHERE group_id = $1 AND device_key_id = ANY($4)
                 AND device_key_id NOT IN (SELECT device_key_id FROM behind)
         ), taken AS (
             UPDATE messaging.queues SET last_number = last_number + 1
             WHERE device_key_id = ANY($4)
                 AND device_key_id NOT IN (SELECT device_key_id FROM behind)
             RETURNING device_key_id, last_number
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
    .bind(sender.map(|sender| sender.account().as_bytes().to_vec()))
    .bind(sender.map(|sender| sender.key_id().as_bytes().to_vec()))
    .bind(kind.needs_room())
    .bind(GROUP_ENTRIES)
    .bind(GROUP_BYTES)
    .fetch_one(conn)
    .await
}

/// Makes the hub's tag on an application message received at a time.
pub type Tag<'a> = &'a (dyn Fn(UnixTime) -> [u8; 32] + Sync);

/// Sets the time of the messages in `ids`, and the `tag` of an application
/// message, and drops those that no queue took. It reads the hub clock, so it
/// is the last step of a transaction. The time the tag covers is the one the
/// row gets.
pub async fn stamp(
    conn: &mut PgConnection,
    directory: &dyn KeyDirectory,
    ids: &[i64],
    tag: Option<Tag<'_>>,
) -> Result<(), Failure> {
    drop_unread(conn, ids).await?;
    let now = directory.hub_clock(conn).await?;
    let received_at = i64::try_from(now.as_secs());
    sqlx::query("UPDATE messaging.messages SET received_at = $2, tag = $3 WHERE id = ANY($1)")
        .bind(ids)
        .bind(received_at.map_err(|_| Failure::Internal("the hub clock is past every time"))?)
        .bind(tag.map(|tag| tag(now).to_vec()))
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

/// Which entries of a queue.
#[derive(Clone, Copy)]
pub enum Of<'a> {
    /// All of them.
    Every,
    /// Those of a group, without the notice that a replacement leaves the
    /// account out: nothing later would tell it.
    Group(&'a [u8]),
    /// The welcomes of a group.
    Welcomes(&'a [u8]),
}

/// Removes the entries `of` this kind up to the number `up_to` from the queues
/// of `devices`, whose rows the caller holds.
pub async fn remove(
    conn: &mut PgConnection,
    devices: &[Vec<u8>],
    up_to: i64,
    of: Of<'_>,
) -> Result<(), Failure> {
    let (group, welcomes) = match of {
        Of::Every => (None, false),
        Of::Group(group) => (Some(group), false),
        Of::Welcomes(group) => (Some(group), true),
    };
    let ids: Vec<i64> = sqlx::query_scalar(
        "WITH gone AS (
             DELETE FROM messaging.entries e USING messaging.messages m
             WHERE m.id = e.message_id AND e.device_key_id = ANY($1) AND e.number <= $2
                 AND ($3::bytea IS NULL OR (m.group_id = $3 AND m.kind <> 'replaced'
                     AND (m.kind = 'welcome' OR NOT $4)))
             RETURNING e.device_key_id, e.message_id, m.group_id, octet_length(m.data) AS bytes
         ), room AS (
             UPDATE messaging.members b
             SET waiting = waiting - g.entries, waiting_bytes = waiting_bytes - g.bytes
             FROM (SELECT group_id, device_key_id, count(*) AS entries, sum(bytes) AS bytes
                   FROM gone GROUP BY group_id, device_key_id) g
             WHERE b.group_id = g.group_id AND b.device_key_id = g.device_key_id
         )
         SELECT message_id FROM gone",
    )
    .bind(devices)
    .bind(up_to)
    .bind(group)
    .bind(welcomes)
    .fetch_all(&mut *conn)
    .await?;
    Ok(drop_unread(conn, &ids).await?)
}

/// Locks the queue of `device` until the transaction ends.
pub async fn lock(conn: &mut PgConnection, device: &[u8]) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT 1 FROM messaging.queues WHERE device_key_id = $1 FOR UPDATE")
        .bind(device)
        .execute(conn)
        .await?;
    Ok(())
}

type Row = (
    i64,
    String,
    Vec<u8>,
    Vec<u8>,
    i64,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    bool,
    Option<Vec<u8>>,
    bool,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
);

/// An entry of a queue as the device reads it.
pub struct Entry {
    pub number: i64,
    pub kind: EntryKind,
    pub group_id: Vec<u8>,
    pub data: Vec<u8>,
    pub received_at: i64,
    /// The account and the device key id that sent a message.
    pub sender: Option<(Vec<u8>, Vec<u8>)>,
    /// The hub's tag on a message.
    pub tag: Option<Vec<u8>>,
    /// Whether it is the welcome of a group that is no direct chat, and the
    /// account that started the group, unless that was deleted.
    pub of_group: bool,
    pub founder: Option<Vec<u8>>,
    /// The request whose thread that group carries.
    pub thread: Option<Vec<u8>>,
    /// Whether the account of the device came into the group with it, and none
    /// of its devices took a welcome since.
    pub invited: bool,
    /// The group that its group replaces, and the account that it leaves out,
    /// for a welcome only.
    pub replaces: Option<(Vec<u8>, Option<Vec<u8>>)>,
}

/// What a device reads of its queue.
pub struct Page {
    /// The oldest entries.
    pub entries: Vec<Entry>,
    /// The groups in which the device fell behind.
    pub behind: Vec<Vec<u8>>,
    /// The devices that wait to be added to one of its groups again.
    pub waiting: Vec<Waiting>,
}

/// The oldest entries of the queue of `device`, and who waits in its groups.
/// A message may wake the device again from here on.
pub async fn read(state: &AppState, account: AccountId, device: KeyId) -> Result<Page, Failure> {
    let (mut tx, _) = store::begin(state, &[account]).await?;
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT number, kind, group_id, data, received_at, sender_account, sender_device, tag,
             of_group, founder, invited, thread, replaces, left_out FROM (
             SELECT e.number, m.kind, m.group_id, m.data, m.received_at,
                 m.sender_account, m.sender_device, m.tag,
                 g.group_id IS NOT NULL AND g.direct IS NULL AS of_group, g.founder, g.thread,
                 g.replaces[1] AS replaces, g.left_out,
                 coalesce(b.invited, FALSE) AS invited,
                 sum(octet_length(m.data)) OVER (ORDER BY e.number) - octet_length(m.data) AS before
             FROM messaging.entries e JOIN messaging.messages m ON m.id = e.message_id
                 LEFT JOIN messaging.groups g ON g.group_id = m.group_id AND m.kind = 'welcome'
                 LEFT JOIN messaging.members b
                     ON b.group_id = g.group_id AND b.device_key_id = e.device_key_id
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
             AND NOT followed ORDER BY group_id",
    )
    .bind(&device.as_bytes()[..])
    .fetch_all(&mut *tx)
    .await?;
    let waiting = lost::read(state, &mut tx, &device).await?;
    store::pushes(state)?.read(&mut tx, &device).await?;
    tx.commit().await?;
    let entry = |row: Row| {
        let (
            number,
            kind,
            group_id,
            data,
            received_at,
            account,
            device,
            tag,
            of_group,
            founder,
            invited,
            thread,
            replaces,
            left_out,
        ) = row;
        let kind = EntryKind::ALL.into_iter().find(|k| k.as_str() == kind);
        Ok(Entry {
            number,
            kind: kind.ok_or(Failure::Internal("an entry of an unknown kind"))?,
            group_id,
            data,
            received_at,
            sender: account.zip(device),
            tag,
            of_group,
            founder,
            thread,
            invited,
            replaces: replaces.map(|group| (group, left_out)),
        })
    };
    let entries = rows
        .into_iter()
        .map(entry)
        .collect::<Result<_, Failure>>()?;
    Ok(Page {
        entries,
        behind,
        waiting,
    })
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

/// Removes the entries of `device` up to the number `up_to`. A welcome among
/// them makes the account a member that is in the group: its other devices are
/// not `invited` any more, or one that comes later would leave for a block that
/// was made since.
pub async fn acknowledge(
    state: &AppState,
    account: AccountId,
    device: KeyId,
    up_to: i64,
) -> Result<(), Failure> {
    let (mut tx, _) = store::begin(state, &[account]).await?;
    let device = device.as_bytes().to_vec();
    sqlx::query(
        "SELECT 1 FROM messaging.queues WHERE account = $1 ORDER BY device_key_id FOR UPDATE",
    )
    .bind(&account.as_bytes()[..])
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE messaging.members SET invited = FALSE
         WHERE account = $1 AND invited AND group_id IN (
             SELECT m.group_id
             FROM messaging.entries e JOIN messaging.messages m ON m.id = e.message_id
             WHERE e.device_key_id = $2 AND e.number <= $3 AND m.kind = 'welcome')",
    )
    .bind(&account.as_bytes()[..])
    .bind(&device)
    .bind(up_to)
    .execute(&mut *tx)
    .await?;
    remove(&mut tx, &[device], up_to, Of::Every).await?;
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
        remove(&mut tx, std::slice::from_ref(&device), i64::MAX, Of::Every).await?;
        sqlx::query("DELETE FROM messaging.queues WHERE device_key_id = $1")
            .bind(&device)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
    }
    Ok(())
}

/// Removes the counts of fetches of past days, and every entry that waited 30
/// days by the hub clock. The device of such an entry falls behind in its
/// group, unless a later welcome waits that brings it back. One transaction
/// per device, so a crash loses nothing.
pub async fn expire(state: &AppState) -> Result<(), Failure> {
    let mut tx: Tx = ws_core::begin_write(state.pool()).await?;
    let now = store::directory(state)?.hub_clock(&mut tx).await?;
    tx.commit().await?;
    let now = i64::try_from(now.as_secs()).unwrap_or(i64::MAX);
    store::forget_fetches(state.pool(), now).await?;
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
            remove(&mut tx, std::slice::from_ref(&device), up_to, Of::Every).await?;
            tx.commit().await?;
        }
    }
}
