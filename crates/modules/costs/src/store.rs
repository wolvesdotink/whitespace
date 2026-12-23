//! The module's tables: usage totals per account and day, per day for the
//! platform, and the ids of the events already added.
//!
//! # Adding an event
//!
//! One transaction at `READ COMMITTED`:
//!
//! 1. The standing of every account the event charges, locked through
//!    [`AccountStanding::lock_standing`], before any lock of this schema.
//!    A deletion then either committed before, and the account counts as
//!    deleted here, or waits until this transaction commits, and the
//!    erasure handler removes what it wrote. So usage that arrives after a
//!    deletion never brings a row back.
//! 2. The event id into `applied_events`. If it is there already, the
//!    event was added before: the transaction commits and adds nothing.
//!    Two deliveries of one event at once wait for each other on that
//!    row, and the second finds it.
//! 3. The amounts of the active accounts, then the platform amounts, each
//!    in one statement that adds to the existing row. The rows come in key
//!    order (see [`Batch`]), so two handlers that add to the same rows take
//!    their locks in the same order. A total stops at the largest `u128`
//!    rather than fail (see `MAX_AMOUNT` in `totals.rs`): a delivery that
//!    failed for good would block the erasure of every account it names.
//!
//! Every platform amount of a day touches the same row, so handlers that
//! add to one day run one after the other from that statement to their
//! commit. A deadlock between handlers cannot come from this schema's
//! rows; if the database still reports one, the dispatcher retries the
//! delivery.
//!
//! # Account deletion
//!
//! The erasure removes every row of the account in one statement. The
//! platform totals stay: they name no account, and they record what the
//! platform used on a day, which the deletion does not change.

use std::collections::BTreeSet;

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use time::Date;
use uuid::Uuid;
use ws_core::{AccountStanding, Standing, UsageKind};
use ws_protocol::AccountId;

use crate::error::{Code, Failure};
use crate::text;
use crate::totals::{Batch, MAX_AMOUNT};

/// What [`record`] did with an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Recorded {
    /// The event was added.
    Added,
    /// The event was added before. Nothing changed.
    Again,
}

async fn begin(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

pub(crate) async fn begin_read(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// Adds `batch`, the entries of the event `event_id`, once. See the module
/// docs.
pub(crate) async fn record(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    event_id: Uuid,
    batch: &Batch,
) -> Result<Recorded, Failure> {
    let mut tx = begin(pool).await?;
    let accounts = batch.accounts();
    let standings = if accounts.is_empty() {
        Vec::new()
    } else {
        standing.lock_standing(&mut tx, &accounts).await?
    };
    if standings.len() != accounts.len() {
        return Err(Failure::Internal(
            "the account standing answered for other accounts",
        ));
    }
    let added = sqlx::query(
        "INSERT INTO costs.applied_events (event_id) VALUES ($1) ON CONFLICT DO NOTHING",
    )
    .bind(event_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if added == 0 {
        tx.commit().await?;
        return Ok(Recorded::Again);
    }
    // Only the accounts of people and organisations are charged: a deleted one
    // keeps no row, and an id the hub never gave out has nobody to show it to.
    let charged = [Standing::Active, Standing::Organisation];
    let active: BTreeSet<AccountId> = accounts
        .iter()
        .zip(&standings)
        .filter(|(_, standing)| charged.contains(standing))
        .map(|(account, _)| *account)
        .collect();
    let mut ids = Vec::new();
    let mut days = Vec::new();
    let mut kinds = Vec::new();
    let mut amounts = Vec::new();
    for ((account, day, kind), amount) in &batch.accounts {
        if active.contains(account) {
            ids.push(account.as_bytes().to_vec());
            days.push(*day);
            kinds.push(kind.as_str());
            amounts.push(amount.to_string());
        }
    }
    if !ids.is_empty() {
        sqlx::query(
            "INSERT INTO costs.account_days AS t (account, day, kind, amount) \
             SELECT a, d, k, n::numeric \
             FROM unnest($1::bytea[], $2::date[], $3::text[], $4::text[]) \
                 WITH ORDINALITY AS u (a, d, k, n, i) \
             ORDER BY i \
             ON CONFLICT (account, day, kind) \
                 DO UPDATE SET amount = LEAST(t.amount + EXCLUDED.amount, $5::numeric)",
        )
        .bind(&ids)
        .bind(&days)
        .bind(&kinds)
        .bind(&amounts)
        .bind(MAX_AMOUNT.to_string())
        .execute(&mut *tx)
        .await?;
    }
    if !batch.platform.is_empty() {
        let days: Vec<Date> = batch.platform.keys().map(|(day, _)| *day).collect();
        let kinds: Vec<&str> = batch
            .platform
            .keys()
            .map(|(_, kind)| kind.as_str())
            .collect();
        let amounts: Vec<String> = batch.platform.values().map(u128::to_string).collect();
        sqlx::query(
            "INSERT INTO costs.platform_days AS t (day, kind, amount) \
             SELECT d, k, n::numeric \
             FROM unnest($1::date[], $2::text[], $3::text[]) WITH ORDINALITY AS u (d, k, n, i) \
             ORDER BY i \
             ON CONFLICT (day, kind) \
                 DO UPDATE SET amount = LEAST(t.amount + EXCLUDED.amount, $4::numeric)",
        )
        .bind(&days)
        .bind(&kinds)
        .bind(&amounts)
        .bind(MAX_AMOUNT.to_string())
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(Recorded::Added)
}

/// Removes every row of `account`. Idempotent.
pub(crate) async fn erase(pool: &PgPool, account: &AccountId) -> Result<(), Failure> {
    sqlx::query("DELETE FROM costs.account_days WHERE account = $1")
        .bind(&account.as_bytes()[..])
        .execute(pool)
        .await?;
    Ok(())
}

/// The usage of one day: an amount per kind, zero where nothing was
/// recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Day {
    pub(crate) day: Date,
    pub(crate) stored_byte_seconds: u128,
    pub(crate) served_bytes: u128,
    pub(crate) transcode_milliseconds: u128,
}

impl Day {
    fn new(day: Date) -> Self {
        Self {
            day,
            stored_byte_seconds: 0,
            served_bytes: 0,
            transcode_milliseconds: 0,
        }
    }

    fn set(&mut self, kind: UsageKind, amount: u128) {
        match kind {
            UsageKind::StoredByteSeconds => self.stored_byte_seconds = amount,
            UsageKind::ServedBytes => self.served_bytes = amount,
            UsageKind::TranscodeMilliseconds => self.transcode_milliseconds = amount,
        }
    }
}

/// A page of days, newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Page {
    pub(crate) days: Vec<Day>,
    /// The `before` of the next page, or `None` on the last one.
    pub(crate) next: Option<Date>,
}

/// The days of `account` that have usage, before `before` if it is given,
/// newest first, at most `limit` of them, in one snapshot. Refuses a
/// deleted caller.
pub(crate) async fn days(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    account: &AccountId,
    before: Option<Date>,
    limit: u32,
) -> Result<Page, Failure> {
    let mut tx = begin_read(pool).await?;
    if !standing
        .deleted(&mut tx, std::slice::from_ref(account))
        .await?
        .is_empty()
    {
        return Err(Failure::refuse(
            Code::AccountDeleted,
            "The hub deleted this account.",
        ));
    }
    let id = &account.as_bytes()[..];
    let found: Vec<Date> = sqlx::query_scalar(
        "SELECT DISTINCT day FROM costs.account_days \
         WHERE account = $1 AND ($2::date IS NULL OR day < $2) \
         ORDER BY day DESC LIMIT $3",
    )
    .bind(id)
    .bind(before)
    .bind(i64::from(limit) + 1)
    .fetch_all(&mut *tx)
    .await?;
    let take = usize::try_from(limit).unwrap_or(usize::MAX);
    let more = found.len() > take;
    let days: Vec<Date> = found.into_iter().take(take).collect();
    let mut page: Vec<Day> = days.iter().map(|day| Day::new(*day)).collect();
    if let (Some(newest), Some(oldest)) = (days.first(), days.last()) {
        let rows: Vec<(Date, String, String)> = sqlx::query_as(
            "SELECT day, kind, amount::text FROM costs.account_days \
             WHERE account = $1 AND day BETWEEN $2 AND $3",
        )
        .bind(id)
        .bind(oldest)
        .bind(newest)
        .fetch_all(&mut *tx)
        .await?;
        for (day, kind, amount) in rows {
            let kind = UsageKind::parse(&kind)
                .ok_or(Failure::Internal("an unknown usage kind in the database"))?;
            let amount = text::amount_from_db(&amount)?;
            if let Some(entry) = page.iter_mut().find(|entry| entry.day == day) {
                entry.set(kind, amount);
            }
        }
    }
    tx.commit().await?;
    let next = if more { days.last().copied() } else { None };
    Ok(Page { days: page, next })
}

/// How many rows one page of the export reads.
pub(crate) const EXPORT_PAGE: i64 = 500;

/// One page of the rows of `account` of the days before `before`, in day
/// and kind order, after `after`, on the caller's connection.
pub(crate) async fn export_page(
    conn: &mut PgConnection,
    account: &AccountId,
    before: Date,
    after: Option<(Date, UsageKind)>,
) -> Result<Vec<(Date, UsageKind, u128)>, Failure> {
    let (after_day, after_kind) = match after {
        Some((day, kind)) => (Some(day), Some(kind.as_str())),
        None => (None, None),
    };
    let rows: Vec<(Date, String, String)> = sqlx::query_as(
        "SELECT day, kind, amount::text FROM costs.account_days \
         WHERE account = $1 AND day < $5 \
             AND ($2::date IS NULL OR (day, kind) > ($2, $3)) \
         ORDER BY day, kind LIMIT $4",
    )
    .bind(&account.as_bytes()[..])
    .bind(after_day)
    .bind(after_kind)
    .bind(EXPORT_PAGE)
    .bind(before)
    .fetch_all(conn)
    .await?;
    rows.into_iter()
        .map(|(day, kind, amount)| {
            let kind = UsageKind::parse(&kind)
                .ok_or(Failure::Internal("an unknown usage kind in the database"))?;
            Ok((day, kind, text::amount_from_db(&amount)?))
        })
        .collect()
}

/// The platform totals of every day from `from` to `to`, both included,
/// as `(day, kind, amount)` in day and kind order. For the later cost
/// page and for tests.
pub(crate) async fn platform_days(
    pool: &PgPool,
    from: Date,
    to: Date,
) -> Result<Vec<(Date, UsageKind, u128)>, Failure> {
    let rows: Vec<(Date, String, String)> = sqlx::query_as(
        "SELECT day, kind, amount::text FROM costs.platform_days \
         WHERE day BETWEEN $1 AND $2 ORDER BY day, kind",
    )
    .bind(from)
    .bind(to)
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(|(day, kind, amount)| {
            let kind = UsageKind::parse(&kind)
                .ok_or(Failure::Internal("an unknown usage kind in the database"))?;
            Ok((day, kind, text::amount_from_db(&amount)?))
        })
        .collect()
}
