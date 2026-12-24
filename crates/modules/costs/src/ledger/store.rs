//! The ledger's tables: `ledger_currency`, `ledger_entries` and
//! `month_accounts`.
//!
//! # Taking entries in
//!
//! One transaction at `READ COMMITTED`:
//!
//! 1. `LOCK TABLE ledger_entries IN SHARE ROW EXCLUSIVE MODE`, which a
//!    second take-in waits for and a read does not. So two take-ins at once
//!    run one after the other, and the second sees what the first stored.
//! 2. The day of the take-in, the currency, the stored entries the source
//!    names (as an entry or in `corrects`) and the sum of each cost it
//!    corrects, read under the lock. No other entry is read.
//! 3. [`plan`] decides what to store, or refuses the whole source.
//! 4. The currency, if the ledger had none, and the new entries, costs
//!    before corrections. Then the commit.
//!
//! Taking the same entries in again finds them all and stores nothing. A
//! take-in whose answer was lost can be run again for the same reason.
//!
//! # The day of a take-in
//!
//! The database decides it, under the lock: the later of `ledger_today()`,
//! the UTC day by the database's clock, and the latest `entered_on` the
//! ledger holds. So no take-in lands on a day before an earlier one, also
//! when it waited for the lock across midnight, and the rows up to a day
//! are the month as it stood at the end of that day. The caller's clock
//! plays no part. A cost's month may be at most the month of that day.
//!
//! # Closing a month
//!
//! [`close_month`] stores the number of accounts for the month before the
//! current one, once. The month is the table's primary key, and the insert
//! does nothing on a conflict: of two closings at once, the one that
//! commits first stores its count, and the other stores nothing, also when
//! it counted differently. The triggers of the migration keep a stored
//! count from changing. A closing that finds the month's row skips the
//! count; that saves a read and holds no rule.

use std::num::TryFromIntError;

use sqlx::{PgPool, Postgres, Transaction};
use time::Date;
use ws_core::{AccountCount, ConnectedNodes};

use super::plan::{Booked, Plan, Stored, plan};
use super::totals::{Entered, EntryKind};
use super::{
    Category, Change, CostSource, Currency, EntryId, Month, Note, Refusal, Source, Sourced,
};
use crate::commission::{self, CommissionInForce, MonthPayments};
use crate::error::Failure;

/// What a take-in did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TakenIn {
    /// Entries the ledger did not hold before.
    pub added: usize,
    /// Entries the ledger held already with the same values.
    pub already: usize,
}

/// Why a take-in stored nothing.
#[derive(Debug)]
pub enum TakeInError {
    /// The source holds entries the ledger refuses, each with its place.
    Refused(Vec<Refusal>),
    /// The database failed.
    Database(sqlx::Error),
    /// The ledger holds a value this code cannot read.
    Internal(&'static str),
}

impl std::fmt::Display for TakeInError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(refusals) => {
                for (n, refusal) in refusals.iter().enumerate() {
                    if n > 0 {
                        writeln!(f)?;
                    }
                    write!(f, "{refusal}")?;
                }
                Ok(())
            }
            Self::Database(err) => write!(f, "database: {err}"),
            Self::Internal(what) => write!(f, "{what}"),
        }
    }
}

impl std::error::Error for TakeInError {}

impl From<Failure> for TakeInError {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Database(err) => Self::Database(err),
            Failure::Internal(what) => Self::Internal(what),
            Failure::Refused { detail, .. } => Self::Internal(detail),
            Failure::RefusedEntry { .. } | Failure::Problem(_) => {
                Self::Internal("a take-in was refused")
            }
        }
    }
}

impl From<sqlx::Error> for TakeInError {
    fn from(err: sqlx::Error) -> Self {
        Self::Database(err)
    }
}

/// A row of `ledger_entries` as text and numbers.
type Row = (String, Date, String, i64, Option<String>, String, Date);

fn booked(
    (id, month, category, amount, corrects, note, entered_on): Row,
) -> Result<Booked, Failure> {
    let bad = Failure::Internal("a ledger entry the code cannot read");
    let corrects = match corrects {
        Some(id) => Some(EntryId::parse(&id).ok_or(bad)?),
        None => None,
    };
    Ok(Booked {
        id: EntryId::parse(&id).ok_or(Failure::Internal("a ledger id the code cannot read"))?,
        month: Month::of(month),
        category: Category::parse(&category)
            .ok_or(Failure::Internal("a ledger category the code cannot read"))?,
        amount,
        corrects,
        note: Note::parse(&note).ok_or(Failure::Internal("a ledger note the code cannot read"))?,
        entered_on,
    })
}

async fn currency(tx: &mut Transaction<'static, Postgres>) -> Result<Option<Currency>, Failure> {
    let code: Option<String> = sqlx::query_scalar("SELECT currency FROM costs.ledger_currency")
        .fetch_optional(&mut **tx)
        .await?;
    code.map(|code| {
        Currency::parse(&code).ok_or(Failure::Internal("a ledger currency the code cannot read"))
    })
    .transpose()
}

async fn insert(
    tx: &mut Transaction<'static, Postgres>,
    source: Source,
    rows: &[&Booked],
) -> Result<(), Failure> {
    if rows.is_empty() {
        return Ok(());
    }
    let ids: Vec<&str> = rows.iter().map(|b| b.id.as_str()).collect();
    let months: Vec<Date> = rows.iter().map(|b| b.month.first_day()).collect();
    let categories: Vec<&str> = rows.iter().map(|b| b.category.as_str()).collect();
    let amounts: Vec<i64> = rows.iter().map(|b| b.amount).collect();
    let corrects: Vec<Option<&str>> = rows
        .iter()
        .map(|b| b.corrects.as_ref().map(EntryId::as_str))
        .collect();
    let notes: Vec<&str> = rows.iter().map(|b| b.note.as_str()).collect();
    let days: Vec<Date> = rows.iter().map(|b| b.entered_on).collect();
    sqlx::query(
        "INSERT INTO costs.ledger_entries \
             (source, id, month, category, amount, corrects, note, entered_on) \
         SELECT $1, i, m, c, a, r, n, d \
         FROM unnest($2::text[], $3::date[], $4::text[], $5::bigint[], $6::text[], $7::text[], \
                     $8::date[]) AS u (i, m, c, a, r, n, d)",
    )
    .bind(source.as_str())
    .bind(&ids)
    .bind(&months)
    .bind(&categories)
    .bind(&amounts)
    .bind(&corrects)
    .bind(&notes)
    .bind(&days)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// What the rules look at of the ledger for `entries` of `source`: the
/// stored entries whose ids the entries name, as an entry or in
/// `corrects`, and for each id named in `corrects` the sum of that cost and
/// all its stored corrections. A take-in reads no other entry, so its cost
/// grows with the file, not with the ledger.
async fn stored(
    tx: &mut Transaction<'static, Postgres>,
    source: Source,
    entries: &[Sourced],
) -> Result<Stored, Failure> {
    let corrected: Vec<&str> = entries
        .iter()
        .filter_map(|s| match s.entry.change() {
            Change::Correction { corrects, .. } => Some(corrects.as_str()),
            Change::Cost { .. } => None,
        })
        .collect();
    let named: Vec<&str> = entries
        .iter()
        .map(|s| s.entry.id().as_str())
        .chain(corrected.iter().copied())
        .collect();
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, month, category, amount, corrects, note, entered_on \
         FROM costs.ledger_entries WHERE source = $1 AND id = ANY($2)",
    )
    .bind(source.as_str())
    .bind(&named)
    .fetch_all(&mut **tx)
    .await?;
    let sums: Vec<(String, String)> = sqlx::query_as(
        "SELECT coalesce(corrects, id), sum(amount)::text FROM costs.ledger_entries \
         WHERE source = $1 AND (id = ANY($2) OR corrects = ANY($2)) GROUP BY 1",
    )
    .bind(source.as_str())
    .bind(&corrected)
    .fetch_all(&mut **tx)
    .await?;
    let bad = || Failure::Internal("a ledger sum the code cannot read");
    Ok(Stored {
        entries: rows
            .into_iter()
            .map(booked)
            .collect::<Result<Vec<_>, _>>()?,
        sums: sums
            .into_iter()
            .map(|(id, sum)| {
                Ok((
                    EntryId::parse(&id).ok_or_else(bad)?,
                    sum.parse().map_err(|_| bad())?,
                ))
            })
            .collect::<Result<_, Failure>>()?,
    })
}

/// The day of a take-in that holds the lock: see the module docs.
async fn day(tx: &mut Transaction<'static, Postgres>) -> Result<Date, Failure> {
    Ok(sqlx::query_scalar(
        "SELECT greatest(costs.ledger_today(), \
                         (SELECT max(entered_on) FROM costs.ledger_entries))",
    )
    .fetch_one(&mut **tx)
    .await?)
}

/// A transaction at `READ COMMITTED` that holds the ledger's lock.
pub(crate) async fn begin_take_in(
    pool: &PgPool,
) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    sqlx::query("LOCK TABLE costs.ledger_entries IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// Checks and stores entries on a transaction of [`begin_take_in`]. The
/// caller commits.
pub(crate) async fn take_in_on(
    tx: &mut Transaction<'static, Postgres>,
    source_kind: Source,
    entries: &[Sourced],
) -> Result<TakenIn, TakeInError> {
    let today = day(tx).await?;
    let ledger_currency = currency(tx).await?;
    let stored = stored(tx, source_kind, entries).await?;
    let Plan {
        currency: planned,
        new,
        already,
    } = plan(&stored, ledger_currency, entries, today).map_err(TakeInError::Refused)?;
    if ledger_currency.is_none() && !new.is_empty() {
        sqlx::query("INSERT INTO costs.ledger_currency (currency) VALUES ($1)")
            .bind(planned.code())
            .execute(&mut **tx)
            .await?;
    }
    let (costs, corrections): (Vec<&Booked>, Vec<&Booked>) =
        new.iter().partition(|b| b.corrects.is_none());
    insert(tx, source_kind, &costs).await?;
    insert(tx, source_kind, &corrections).await?;
    Ok(TakenIn {
        added: new.len(),
        already,
    })
}

/// How many entries a page of a month holds, as many as one of the staff
/// log. A file can take 10,000 entries into one month, each with a note.
pub(crate) const ENTRIES_PER_PAGE: usize = 100;

/// The ledger's currency and a page of the entries of `month`, the latest
/// day of a take-in first, then by id downwards; those after the entry with
/// the id `after`, unless it is empty. An entry never goes, so its id stays
/// a position.
pub(crate) async fn entries(
    pool: &PgPool,
    month: Month,
    after: &str,
) -> Result<(Option<Currency>, Vec<Booked>), Failure> {
    let mut tx = crate::store::begin_read(pool).await?;
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, month, category, amount, corrects, note, entered_on \
         FROM costs.ledger_entries WHERE source = $1 AND month = $2 \
             AND ($3 = '' OR (entered_on, id) < \
                 (SELECT entered_on, id FROM costs.ledger_entries WHERE source = $1 AND id = $3)) \
         ORDER BY entered_on DESC, id DESC LIMIT $4",
    )
    .bind(Source::Manual.as_str())
    .bind(month.first_day())
    .bind(after)
    .bind(i64::try_from(ENTRIES_PER_PAGE).unwrap_or(i64::MAX))
    .fetch_all(&mut *tx)
    .await?;
    let entries = rows.into_iter().map(booked).collect::<Result<_, _>>()?;
    Ok((currency(&mut tx).await?, entries))
}

/// Takes in the entries of `source`: all of them or none. See the module
/// docs.
pub(crate) async fn take_in(
    pool: &PgPool,
    source: &dyn CostSource,
) -> Result<TakenIn, TakeInError> {
    let entries = source.entries().await.map_err(TakeInError::Refused)?;
    let mut tx = begin_take_in(pool).await?;
    let result = take_in_on(&mut tx, source.source(), &entries).await?;
    tx.commit().await?;
    Ok(result)
}

/// The accounts the hub counted when it closed a month.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Counted {
    pub(crate) accounts: u64,
    /// How many of them had a node connected, if the hub counted those.
    pub(crate) with_node: Option<u64>,
    pub(crate) on: Date,
}

/// One month of the public read: its entries summed per category, kind and
/// day, its accounts, if the hub closed the month, and its payments, if the
/// hub took any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LedgerMonth {
    pub(crate) month: Month,
    pub(crate) entered: Vec<Entered>,
    pub(crate) accounts: Option<Counted>,
    pub(crate) payments: Option<MonthPayments>,
}

/// The months of a page of the public read, newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MonthsPage {
    /// The ledger's currency, or `None` while it holds no entry.
    pub(crate) currency: Option<Currency>,
    /// The months with entries, newest first.
    pub(crate) months: Vec<LedgerMonth>,
    /// The `before` of the next page, or `None` on the last one.
    pub(crate) next: Option<Month>,
    /// The commission rate, if the hub ever took payments.
    pub(crate) commission: Option<CommissionInForce>,
}

/// A row of the public read's sums: month, category, UTC day, whether the
/// entries are corrections, the sum as decimal digits and the number of
/// entries.
type SumRow = (Date, String, Date, bool, String, i64);

fn entered(
    (month, category, entered_on, correction, sum, entries): SumRow,
) -> Result<Entered, Failure> {
    Ok(Entered {
        month: Month::of(month),
        category: Category::parse(&category)
            .ok_or(Failure::Internal("a ledger category the code cannot read"))?,
        kind: if correction {
            EntryKind::Correction
        } else {
            EntryKind::Cost
        },
        entered_on,
        amount: sum
            .parse()
            .map_err(|_| Failure::Internal("a ledger sum the code cannot read"))?,
        entries: u64::try_from(entries)
            .map_err(|_| Failure::Internal("a negative number of ledger entries"))?,
    })
}

/// At most `limit` months with at least one entry, before `before`, newest
/// first, read in one snapshot. The database sums the entries: the read
/// selects no id and no note, and gets one row per month, category, day and
/// kind.
pub(crate) async fn months(
    pool: &PgPool,
    before: Month,
    limit: u32,
) -> Result<MonthsPage, Failure> {
    let mut tx = crate::store::begin_read(pool).await?;
    let currency = currency(&mut tx).await?;
    let found: Vec<Date> = sqlx::query_scalar(
        "SELECT DISTINCT month FROM costs.ledger_entries WHERE month < $1 \
         ORDER BY month DESC LIMIT $2",
    )
    .bind(before.first_day())
    .bind(i64::from(limit) + 1)
    .fetch_all(&mut *tx)
    .await?;
    let take = usize::try_from(limit).unwrap_or(usize::MAX);
    let more = found.len() > take;
    let found: Vec<Date> = found.into_iter().take(take).collect();
    let mut months = Vec::new();
    if let (Some(newest), Some(oldest)) = (found.first(), found.last()) {
        let rows: Vec<SumRow> = sqlx::query_as(
            "SELECT month, category, entered_on, corrects IS NOT NULL, sum(amount)::text, \
                    count(*) \
             FROM costs.ledger_entries WHERE month BETWEEN $1 AND $2 \
             GROUP BY 1, 2, 3, 4",
        )
        .bind(oldest)
        .bind(newest)
        .fetch_all(&mut *tx)
        .await?;
        let counts: Vec<(Date, i64, Date, Option<i64>)> = sqlx::query_as(
            "SELECT month, accounts, counted_on, with_node FROM costs.month_accounts \
             WHERE month BETWEEN $1 AND $2",
        )
        .bind(oldest)
        .bind(newest)
        .fetch_all(&mut *tx)
        .await?;
        let payments = commission::month_payments(&mut tx, *oldest, *newest).await?;
        let rows = rows
            .into_iter()
            .map(entered)
            .collect::<Result<Vec<_>, _>>()?;
        for day in &found {
            let month = Month::of(*day);
            let count = counts
                .iter()
                .find(|(counted, ..)| counted == day)
                .map(|(_, accounts, on, with_node)| {
                    Ok(Counted {
                        accounts: u64::try_from(*accounts)?,
                        with_node: with_node.map(u64::try_from).transpose()?,
                        on: *on,
                    })
                })
                .transpose()
                .map_err(|_: TryFromIntError| Failure::Internal("a negative count of accounts"))?;
            months.push(LedgerMonth {
                month,
                entered: rows
                    .iter()
                    .filter(|row| row.month == month)
                    .cloned()
                    .collect(),
                accounts: count,
                payments: payments
                    .iter()
                    .find(|(month, _)| month == day)
                    .map(|(_, paid)| paid.0.clone()),
            });
        }
    }
    let commission = commission::in_force(&mut tx).await?;
    tx.commit().await?;
    let next = if more {
        found.last().map(|day| Month::of(*day))
    } else {
        None
    };
    Ok(MonthsPage {
        currency,
        months,
        next,
        commission,
    })
}

/// What [`close_month`](crate::close_month) did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closing {
    /// It stored `accounts` for `month`.
    Closed {
        /// The month it closed.
        month: Month,
        /// The number of accounts it stored.
        accounts: u64,
    },
    /// The month was closed before. Nothing changed.
    Already,
}

/// Stores the number of accounts and of those with one of `nodes` for the
/// month before the month of `today`, as `counter` reads them now, unless the
/// month has them.
pub(crate) async fn close_month(
    pool: &PgPool,
    counter: &dyn AccountCount,
    nodes: &dyn ConnectedNodes,
    today: Date,
) -> Result<Closing, Failure> {
    let Some(month) = Month::of(today).previous() else {
        return Ok(Closing::Already);
    };
    let mut tx = pool.begin().await?;
    let closed: Option<i32> =
        sqlx::query_scalar("SELECT 1 FROM costs.month_accounts WHERE month = $1")
            .bind(month.first_day())
            .fetch_optional(&mut *tx)
            .await?;
    if closed.is_some() {
        tx.commit().await?;
        return Ok(Closing::Already);
    }
    let accounts = counter.count_accounts(&mut tx).await?;
    let with_node = nodes.uploading_accounts(&mut tx).await?;
    let with_node = counter.count_among(&mut tx, &with_node).await?;
    let stored = |count| i64::try_from(count).map_err(|_| Failure::Internal("too many accounts"));
    let added = sqlx::query(
        "INSERT INTO costs.month_accounts (month, accounts, counted_on, with_node) \
         VALUES ($1, $2, $3, $4) ON CONFLICT (month) DO NOTHING",
    )
    .bind(month.first_day())
    .bind(stored(accounts)?)
    .bind(today)
    .bind(stored(with_node)?)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    tx.commit().await?;
    Ok(if added == 0 {
        Closing::Already
    } else {
        Closing::Closed { month, accounts }
    })
}
