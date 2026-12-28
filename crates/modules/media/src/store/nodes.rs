//! The records of the storage nodes people connect, behind
//! [`crate::nodes`]: the provider record, each account's upload target and
//! its connect attempts. See "Who may connect" in
//! `docs/decisions/0005-connect-a-node.md`.

use ws_core::NodeAddress;
use ws_fetch::{CheckedAddress, NODE_CHECK_TIME, check_address};
use ws_protocol::limits::MAX_CONNECTION_AGE_SECS;
use ws_protocol::{VerifiedConnectionStatement, decode_connect_code};

use super::*;

const DAY_SECS: u64 = 86_400;

/// How many failed attempts to connect a node an account has a day, so
/// that the hub is no tool to probe strangers' hosts.
const MAX_FAILED_ATTEMPTS: i32 = 3;

/// How long an account keeps to hosted storage after it last connected a
/// node, before it may connect again: one change an hour.
const CHANGE_INTERVAL_SECS: u64 = 3600;

/// How long a provider record outlives the statement it was made from:
/// until then the statement, or an older one, could be sent again.
const REPLAY_WINDOW_SECS: u64 = MAX_CONNECTION_AGE_SECS + SKEW;

/// How many nodes the hub checks at once. A node that never answers holds
/// its place for [`NODE_CHECK_TIME`], so 8 check over 30,000 such nodes a
/// day.
const CHECK_BATCH: i64 = 8;

/// The part of a day over which the daily checks spread.
const SPREAD_SECS: u64 = 3600;

/// A node as its own account sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConnectedNode {
    pub(crate) provider: ProviderId,
    pub(crate) base_url: String,
    pub(crate) connected_at: UnixTime,
    pub(crate) answered_at: UnixTime,
    /// Whether the last check passed. It does not say why one failed: that
    /// would tell whether a name leads into the hub's network.
    pub(crate) answering: bool,
    /// When the last photo of the account there ends, if the node refused to
    /// keep one at its last renewal.
    pub(crate) refused_until: Option<UnixTime>,
}

/// A connect attempt that passed every check that asks nobody.
#[derive(Debug)]
pub(crate) struct Attempt {
    pub(crate) account: AccountId,
    pub(crate) provider: ProviderId,
    pub(crate) address: CheckedAddress,
    pub(crate) started_at: UnixTime,
    identity_key: Vec<u8>,
    base_url: String,
    issued_at: UnixTime,
    /// The account's upload target when the attempt started.
    target: Option<Vec<u8>>,
}

impl Attempt {
    /// When the attempt no longer keeps another one out.
    fn until(&self) -> UnixTime {
        self.started_at.saturating_add(NODE_CHECK_TIME.as_secs())
    }
}

/// What [`start_connect`] found.
#[derive(Debug)]
pub(crate) enum Start {
    /// The statement is the one this account is connected by.
    Connected(ConnectedNode),
    /// The node is still to check.
    Check(Box<Attempt>),
}

/// Checks a connect code for the account `acting` names and the hub whose root key id is
/// `root`, and counts an attempt before anyone is contacted. Unless the hub is
/// `open`, only an account that has a node gets further, with a newer code of
/// it: at an address that no longer leads there, no lease would be renewed.
/// Once it returns it holds no lock and no connection.
pub(crate) async fn start_connect(
    acting: &Acting<'_>,
    directory: &dyn KeyDirectory,
    root: &KeyId,
    open: bool,
    code: &str,
) -> Result<Start, Failure> {
    let account = acting.account;
    let (signed, key) = decode_connect_code(code).map_err(Failure::connect_code)?;
    let mut tx = begin(acting.state.pool()).await?;
    acting.lock(&mut tx).await?;
    let now = directory.hub_clock(&mut tx).await?;
    // The age and the signature. Whether a newer statement was accepted
    // comes after the question whether this very one was.
    let started = match signed.verify(&key, &account, root, now, None) {
        Ok(verified) => admit(&mut tx, account, &verified, key.as_bytes(), open, now).await,
        Err(error) => Err(Failure::connect_code(error)),
    };
    // A refusal acted on the clock reading too, so it is stored.
    tx.commit().await?;
    started
}

/// The columns of `media.node_accounts` that decide about an attempt.
type AccountRow = (Option<Vec<u8>>, Option<i64>, i32, i64, i64);

async fn admit(
    conn: &mut PgConnection,
    account: AccountId,
    verified: &VerifiedConnectionStatement,
    identity_key: &[u8],
    open: bool,
    now: UnixTime,
) -> Result<Start, Failure> {
    let id = &account.as_bytes()[..];
    let provider = verified.provider_id();
    let issued_at = verified.contents().issued_at();
    let base_url = std::str::from_utf8(verified.contents().base_url())
        .map_err(|_| Failure::connect_code(ws_protocol::Error::Malformed))?;

    sqlx::query("INSERT INTO media.node_accounts (account) VALUES ($1) ON CONFLICT DO NOTHING")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    let (target, connected_at, attempts, attempts_since, running_until): AccountRow =
        sqlx::query_as(
            "SELECT provider_id, connected_at, attempts, attempts_since, running_until
             FROM media.node_accounts WHERE account = $1 FOR UPDATE",
        )
        .bind(id)
        .fetch_one(&mut *conn)
        .await?;
    let accepted: Option<(String, i64)> =
        sqlx::query_as("SELECT base_url, issued_at FROM media.nodes WHERE provider_id = $1")
            .bind(&provider.as_bytes()[..])
            .fetch_optional(&mut *conn)
            .await?;
    let is_target = target.as_deref() == Some(&provider.as_bytes()[..]);
    if let Some((url, last)) = accepted {
        let last = time(last)?;
        if is_target && last == issued_at && url == base_url {
            let node = connected(conn, &account).await?;
            return node
                .map(Start::Connected)
                .ok_or(Failure::Internal("an upload target without a record"));
        }
        if issued_at <= last {
            return Err(superseded());
        }
    }
    if target.is_some() && !is_target {
        return Err(target_differs());
    }
    if target.is_none() && !open {
        return Err(Failure::refuse(
            Code::NodesClosed,
            "This hub connects no new nodes now.",
        ));
    }
    let address = check_address(base_url).map_err(|_| {
        Failure::refuse(
            Code::AddressNotAllowed,
            "The node's address must be HTTPS with a public name on port 443.",
        )
    })?;

    let wait_until = |end: UnixTime, detail| {
        let secs = end.as_secs().saturating_sub(now.as_secs());
        (secs > 0).then_some(Failure::wait(detail, secs))
    };
    if let (None, Some(at)) = (&target, connected_at)
        && let Some(wait) = wait_until(
            time(at)?.saturating_add(CHANGE_INTERVAL_SECS),
            "The account may connect a node once an hour.",
        )
    {
        return Err(wait);
    }
    if let Some(wait) = wait_until(
        time(running_until)?,
        "The hub still checks a node for this account.",
    ) {
        return Err(wait);
    }
    let day_ends = time(attempts_since)?.saturating_add(DAY_SECS);
    let (attempts, since) = match wait_until(
        day_ends,
        "Too many attempts to connect a node failed. Check the node before the next one.",
    ) {
        Some(wait) if attempts >= MAX_FAILED_ATTEMPTS => return Err(wait),
        Some(_) if attempts > 0 => (attempts, attempts_since),
        // The day starts with the first attempt that counts.
        _ => (0, db_time(now)?),
    };
    let attempt = Attempt {
        account,
        provider,
        address,
        started_at: now,
        identity_key: identity_key.to_vec(),
        base_url: base_url.to_owned(),
        issued_at,
        target,
    };
    sqlx::query(
        "UPDATE media.node_accounts SET attempts = $2, attempts_since = $3, running_until = $4
         WHERE account = $1",
    )
    .bind(id)
    .bind(attempts + 1)
    .bind(since)
    .bind(db_time(attempt.until())?)
    .execute(&mut *conn)
    .await?;
    Ok(Start::Check(Box::new(attempt)))
}

fn superseded() -> Failure {
    Failure::refuse(
        Code::Expired,
        "The hub already took this code or a newer one of this node.",
    )
}

fn target_differs() -> Failure {
    Failure::refuse(
        Code::NodeConflict,
        "Another node is connected, or the account's node changed meanwhile.",
    )
}

/// Records the node of an attempt that passed its check, after it checked
/// again under the locks what may have changed meanwhile: that the account
/// exists, that its upload target is the one the attempt started from, and
/// that no newer statement of the node was accepted. The node's delist list
/// opens in the same transaction, so it is there before any grant.
pub(crate) async fn finish_connect(
    acting: &Acting<'_>,
    directory: &dyn KeyDirectory,
    attempt: &Attempt,
) -> Result<ConnectedNode, Failure> {
    let id = &attempt.account.as_bytes()[..];
    let provider = &attempt.provider.as_bytes()[..];
    let mut tx = begin(acting.state.pool()).await?;
    acting.lock(&mut tx).await?;
    let now = directory.hub_clock(&mut tx).await?;
    let target: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT provider_id FROM media.node_accounts WHERE account = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if target != attempt.target {
        return Err(target_differs());
    }
    sqlx::query("INSERT INTO media.delist_feeds (provider_id) VALUES ($1) ON CONFLICT DO NOTHING")
        .bind(provider)
        .execute(&mut *tx)
        .await?;
    let written = sqlx::query(
        "INSERT INTO media.nodes AS n
             (provider_id, identity_key, base_url, issued_at, answered_at, check_at)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (provider_id) DO UPDATE
         SET base_url = excluded.base_url, issued_at = excluded.issued_at, suspended = false,
             answered_at = excluded.answered_at, check_at = excluded.check_at, failures = 0
         WHERE n.issued_at < excluded.issued_at",
    )
    .bind(provider)
    .bind(&attempt.identity_key)
    .bind(&attempt.base_url)
    .bind(db_time(attempt.issued_at)?)
    .bind(db_time(now)?)
    .bind(db_time(next_check(&attempt.provider, now, 0))?)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if written == 0 {
        return Err(superseded());
    }
    sqlx::query(
        "UPDATE media.node_accounts
         SET provider_id = $2,
             connected_at = CASE WHEN provider_id IS NULL THEN $3 ELSE connected_at END
         WHERE account = $1",
    )
    .bind(id)
    .bind(provider)
    .bind(db_time(now)?)
    .execute(&mut *tx)
    .await?;
    // The node just served the account, so what it refused is due again now,
    // and the answer to an attempt from before counts no more.
    sqlx::query(
        "UPDATE media.leases l SET refused = false, attempt = attempt + 1,
             next_attempt_at = least(next_attempt_at, $3)
         FROM media.manifests m
         WHERE l.refused AND l.provider_id = $2
           AND m.manifest_id = l.manifest_id AND m.account = $1",
    )
    .bind(id)
    .bind(provider)
    .bind(db_time(now)?)
    .execute(&mut *tx)
    .await?;
    release(&mut tx, attempt, false).await?;
    let node = connected(&mut tx, &attempt.account).await?;
    tx.commit().await?;
    node.ok_or(Failure::Internal("an upload target without a record"))
}

/// Ends an attempt that connected nothing. With `counts` it stays in the
/// daily limit.
pub(crate) async fn end_connect(
    pool: &PgPool,
    attempt: &Attempt,
    counts: bool,
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    release(&mut tx, attempt, counts).await?;
    tx.commit().await?;
    Ok(())
}

/// Lets the account's next attempt start. An attempt that outran its
/// deadline does not end the one that started after it.
async fn release(conn: &mut PgConnection, attempt: &Attempt, counts: bool) -> Result<(), Failure> {
    sqlx::query(
        "UPDATE media.node_accounts
         SET attempts = greatest(attempts - $2, 0),
             running_until = CASE WHEN running_until = $3 THEN 0 ELSE running_until END
         WHERE account = $1",
    )
    .bind(&attempt.account.as_bytes()[..])
    .bind(i32::from(!counts))
    .bind(db_time(attempt.until())?)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Ends the upload target of the account `acting` names, if it has one, and
/// what the hub keeps for its way there.
pub(crate) async fn disconnect(acting: &Acting<'_>) -> Result<(), Failure> {
    let mut tx = begin(acting.state.pool()).await?;
    acting.lock(&mut tx).await?;
    sqlx::query("UPDATE media.node_accounts SET provider_id = NULL WHERE account = $1")
        .bind(&acting.account.as_bytes()[..])
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    end_uploads(acting.state.pool(), &acting.account, None).await
}

/// The node `account` uploads to. Locks nothing.
pub(crate) async fn connected(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<ConnectedNode>, Failure> {
    type Row = (Vec<u8>, String, i64, i64, bool, Option<i64>);
    let row: Option<Row> = sqlx::query_as(
        "SELECT provider_id, base_url, connected_at, answered_at, failures = 0,
             (SELECT max(l.retain_until)
              FROM media.leases l JOIN media.manifests m USING (manifest_id)
              WHERE l.renew AND l.provider_id = n.provider_id AND m.account = a.account
              HAVING bool_or(l.refused))
         FROM media.node_accounts a JOIN media.nodes n USING (provider_id) WHERE account = $1",
    )
    .bind(&account.as_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    row.map(
        |(provider, base_url, connected_at, answered_at, answering, refused_until)| {
            Ok(ConnectedNode {
                provider: text::provider_from_db(&provider)?,
                base_url,
                connected_at: time(connected_at)?,
                answered_at: time(answered_at)?,
                answering,
                refused_until: refused_until.map(time).transpose()?,
            })
        },
    )
    .transpose()
}

/// The node `account` uploads to: its provider id and address, and whether it
/// is suspended. The record of the node stays until the transaction on `conn`
/// ends, so that a lease recorded in it finds one.
pub(crate) async fn target(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<(ProviderId, String, bool)>, Failure> {
    let row: Option<(Vec<u8>, String, bool)> = sqlx::query_as(
        "SELECT provider_id, n.base_url, n.suspended
         FROM media.node_accounts a JOIN media.nodes n USING (provider_id)
         WHERE a.account = $1 FOR SHARE OF n",
    )
    .bind(&account.as_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    row.map(|(provider, base_url, suspended)| {
        Ok((text::provider_from_db(&provider)?, base_url, suspended))
    })
    .transpose()
}

/// The node that the lease of `manifest_id` is at, as [`target`] says, for
/// [`crate::nodes::holder`]. Locks nothing.
pub(crate) async fn holder(
    pool: &PgPool,
    manifest_id: &ContentId,
    waiting: bool,
) -> Result<Option<(ProviderId, String, bool)>, Failure> {
    let row: Option<(Vec<u8>, String, bool)> = sqlx::query_as(
        "SELECT n.provider_id, n.base_url, n.suspended
         FROM media.leases l JOIN media.nodes n USING (provider_id)
         WHERE manifest_id = $1 AND (NOT $2 OR EXISTS (
             SELECT 1 FROM media.manifest_objects o
             WHERE o.manifest_id = $1 AND o.role = 1 AND o.media_type IN (16, 20)
               AND o.derivation IS NULL))",
    )
    .bind(&manifest_id.to_bytes()[..])
    .bind(waiting)
    .fetch_optional(pool)
    .await?;
    row.map(|(provider, base_url, suspended)| {
        Ok((text::provider_from_db(&provider)?, base_url, suspended))
    })
    .transpose()
}

/// The address of the node `provider`, unless it is suspended. Locks
/// nothing.
pub(crate) async fn address(
    conn: &mut PgConnection,
    provider: &ProviderId,
) -> Result<Option<NodeAddress>, Failure> {
    let row: Option<(Vec<u8>, String)> = sqlx::query_as(
        "SELECT identity_key, base_url FROM media.nodes WHERE provider_id = $1 AND NOT suspended",
    )
    .bind(&provider.as_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row.map(|(identity_key, base_url)| NodeAddress {
        identity_key,
        base_url,
    }))
}

/// The accounts that upload to a node. Locks nothing.
pub(crate) async fn uploading_accounts(conn: &mut PgConnection) -> Result<Vec<AccountId>, Failure> {
    let rows: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT account FROM media.node_accounts WHERE provider_id IS NOT NULL")
            .fetch_all(conn)
            .await?;
    rows.iter().map(|b| text::account_from_db(b)).collect()
}

/// The attempts of an account, for its export: when it last connected a
/// node, how many attempts count against the daily limit, and since when.
pub(crate) type Attempts = (Option<i64>, i32, i64);

/// The [`Attempts`] of `account`, if it ever tried. Locks nothing.
pub(crate) async fn attempts(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<Attempts>, Failure> {
    let row = sqlx::query_as(
        "SELECT connected_at, attempts, attempts_since FROM media.node_accounts WHERE account = $1",
    );
    let row = row.bind(&account.as_bytes()[..]);
    Ok(row.fetch_optional(&mut *conn).await?)
}

/// The condition for a record `n` that nothing needs any more, at the hub
/// clock `$1` with the replay window `$2`.
macro_rules! unused {
    () => {
        "n.issued_at < $1 - $2
         AND NOT EXISTS (SELECT 1 FROM media.node_accounts a WHERE a.provider_id = n.provider_id)
         AND NOT EXISTS (SELECT 1 FROM media.leases l JOIN media.manifests m USING (manifest_id)
                         WHERE l.provider_id = n.provider_id AND m.deleted_at IS NULL
                           AND (m.expires_at IS NULL OR m.expires_at > $1))"
    };
}

/// Removes the records of nodes that nothing needs any more.
pub(crate) async fn drop_unused(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    let now = db_time(directory.hub_clock(&mut tx).await?)?;
    let window = text::u64_to_db(REPLAY_WINDOW_SECS)?;
    let found: Vec<Vec<u8>> = sqlx::query_scalar(concat!(
        "SELECT provider_id FROM media.nodes n WHERE ",
        unused!(),
        " FOR UPDATE OF n SKIP LOCKED"
    ))
    .bind(now)
    .bind(window)
    .fetch_all(&mut *tx)
    .await?;
    // A second statement, under the row locks: it sees what committed
    // before the first one got them.
    sqlx::query(concat!(
        "DELETE FROM media.nodes n WHERE provider_id = ANY($3) AND ",
        unused!()
    ))
    .bind(now)
    .bind(window)
    .bind(&found)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// A node whose daily check is due.
pub(crate) struct DueNode {
    pub(crate) provider: ProviderId,
    pub(crate) base_url: String,
    issued_at: i64,
    failures: i32,
}

/// Up to [`CHECK_BATCH`] nodes to check now, each taken off the schedule
/// for [`RENEW_RETRY_MIN_SECS`], so that no other process checks it too and
/// one whose check never ends comes back.
pub(crate) async fn take_due(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
) -> Result<Vec<DueNode>, Failure> {
    let mut tx = begin(pool).await?;
    let now = directory.hub_clock(&mut tx).await?;
    let rows: Vec<(Vec<u8>, String, i64, i32)> = sqlx::query_as(
        "UPDATE media.nodes SET check_at = $2 WHERE provider_id IN (
             SELECT provider_id FROM media.nodes WHERE check_at <= $1
             ORDER BY check_at LIMIT $3 FOR UPDATE SKIP LOCKED)
         RETURNING provider_id, base_url, issued_at, failures",
    )
    .bind(db_time(now)?)
    .bind(db_time(now.saturating_add(RENEW_RETRY_MIN_SECS))?)
    .bind(CHECK_BATCH)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    rows.into_iter()
        .map(|(provider, base_url, issued_at, failures)| {
            Ok(DueNode {
                provider: text::provider_from_db(&provider)?,
                base_url,
                issued_at,
                failures,
            })
        })
        .collect()
}

/// The nodes that hold objects of a lease to renew now, those that passed
/// their last check first, then by when the first lease was due. A suspended
/// one is left out until a check passes.
pub(crate) async fn due_leases(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
) -> Result<Vec<(ProviderId, String)>, Failure> {
    let mut conn = pool.acquire().await?;
    let now = directory.peek_hub_clock(&mut conn).await?;
    let rows: Vec<(Vec<u8>, String)> = sqlx::query_as(
        "SELECT n.provider_id, n.base_url
         FROM media.leases l JOIN media.nodes n ON n.provider_id = l.provider_id
         WHERE l.renew AND l.next_attempt_at <= $1 AND NOT n.suspended
         GROUP BY n.provider_id ORDER BY n.failures, min(l.next_attempt_at)",
    )
    .bind(db_time(now)?)
    .fetch_all(&mut *conn)
    .await?;
    rows.into_iter()
        .map(|(provider, base_url)| Ok((text::provider_from_db(&provider)?, base_url)))
        .collect()
}

/// What a check of a connected node found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Found {
    /// The node answered as its provider.
    Answered,
    /// It did not.
    Silent,
    /// Its name leads to an address the hub does not fetch from.
    Forbidden,
}

/// Records what the check of `node` found, unless a newer statement gave
/// the node another record meanwhile.
pub(crate) async fn record_check(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    node: &DueNode,
    found: Found,
) -> Result<(), Failure> {
    let answered = found == Found::Answered;
    let failures = if answered {
        0
    } else {
        node.failures.saturating_add(1)
    };
    let mut tx = begin(pool).await?;
    let now = directory.hub_clock(&mut tx).await?;
    sqlx::query(
        "UPDATE media.nodes
         SET check_at = $3, failures = $4,
             answered_at = CASE WHEN $5 THEN $6 ELSE answered_at END,
             suspended = $7 OR (suspended AND NOT $5)
         WHERE provider_id = $1 AND issued_at = $2",
    )
    .bind(&node.provider.as_bytes()[..])
    .bind(node.issued_at)
    .bind(db_time(next_check(
        &node.provider,
        now,
        failures.unsigned_abs(),
    ))?)
    .bind(failures)
    .bind(answered)
    .bind(db_time(now)?)
    .bind(found == Found::Forbidden)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// When to check `provider` again after `failures` failed checks in a row:
/// 10 minutes after the first, doubling up to the daily check. The daily
/// one comes up to [`SPREAD_SECS`] early, by the provider id, so nodes that
/// were due together, such as after the hub was down, drift apart.
fn next_check(provider: &ProviderId, now: UnixTime, failures: u32) -> UnixTime {
    let [high, low, ..] = provider.as_bytes();
    let early = u64::from(u16::from_be_bytes([*high, *low])) % SPREAD_SECS;
    let daily = DAY_SECS - early;
    now.saturating_add(match failures {
        0 => daily,
        n => (RENEW_RETRY_MIN_SECS << (n - 1).min(16)).min(daily),
    })
}
