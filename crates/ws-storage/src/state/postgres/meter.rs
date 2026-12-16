//! The metering step on Postgres, see `crate::meter` for the rules.
//!
//! # The transaction
//!
//! One transaction at `READ COMMITTED`:
//!
//! 1. The ownership fence, as every step takes it.
//! 2. Plain reads, which lock nothing: the stored provider clock (the
//!    reading T is the later of it and the system time, as a usage read
//!    takes it, and is not stored), the metering cursor, the levels of
//!    the live holds with a size at T, and the holders of each object
//!    served since the last step.
//! 3. The sink, which may lock account standings and writes the outbox.
//! 4. The cursor moves from the value step 2 read to T, by a statement
//!    that changes the row only if it still holds that value, or inserts
//!    it if there was none. If another step moved it first, nothing
//!    commits and the step reports [`StorageError::MeteringRaced`].
//!
//! Step 4 is the only lock of the provider's schema the step takes after
//! the fence, and only metering steps take it, so the step adds no edge to
//! the lock order of the state store. A sink that locks account standings
//! takes them before it, so the standing locks come before every lock of
//! the provider's schema except the fence. The fence is taken exclusively
//! only by a claim, which holds no other lock.

use std::collections::{BTreeMap, BTreeSet};

use sqlx::{Postgres, Transaction};
use time::Date;
use ws_core::UsageKind;
use ws_protocol::{AccountId, ContentId, UnixTime};

use super::{
    PgStateStore, decode_account, decode_content_id, decode_time, encode_time, peek_clock,
};
use crate::meter::{Metered, ServedTotals, UsageReport, UsageSink, overflow, split_days};
use crate::{StorageError, rules};

impl PgStateStore {
    /// Runs one metering step at the system time `now`: charges stored
    /// bytes since the last step and `served`, and hands the usage to
    /// `sink` in the step's transaction. See `crate::meter`.
    ///
    /// # Errors
    ///
    /// A [`StorageError`] if the database or the sink fails, or
    /// [`StorageError::MeteringRaced`] if another step moved the cursor
    /// meanwhile. Nothing commits then, and the caller keeps `served`.
    pub async fn meter(
        &self,
        now: UnixTime,
        served: &ServedTotals,
        sink: &dyn UsageSink,
    ) -> Result<Metered, StorageError> {
        let mut tx = self.begin().await?;
        let clock = peek_clock(&mut tx, now).await?;
        let cursor: Option<i64> = sqlx::query_scalar("SELECT sampled_at FROM storage.metering")
            .fetch_optional(&mut *tx)
            .await?;
        let cursor = cursor.map(decode_time);
        let interval = cursor
            .filter(|&from| from < clock)
            .map(|from| (from, clock));

        let mut accounts: BTreeMap<(AccountId, Date, UsageKind), u128> = BTreeMap::new();
        let mut platform: BTreeMap<(Date, UsageKind), u128> = BTreeMap::new();
        let mut add =
            |key: (AccountId, Date, UsageKind), amount: u128| -> Result<(), StorageError> {
                if amount > 0 {
                    let total = accounts.entry(key).or_default();
                    *total = total.checked_add(amount).ok_or_else(overflow)?;
                }
                Ok(())
            };
        let mut add_platform = |key: (Date, UsageKind), amount: u128| -> Result<(), StorageError> {
            if amount > 0 {
                let total = platform.entry(key).or_default();
                *total = total.checked_add(amount).ok_or_else(overflow)?;
            }
            Ok(())
        };

        let passed = rules::passed_bound(clock).map(encode_time);
        let never = encode_time(UnixTime::NEVER);
        let levels = live_levels(&mut tx, passed, never).await?;
        let stored_accounts = levels.len();
        if let Some((from, to)) = interval {
            let physical = physical_level(&mut tx, passed, never).await?;
            for (day, secs) in split_days(from, to) {
                let secs = u128::from(secs);
                for (account, level) in &levels {
                    let amount = level.checked_mul(secs).ok_or_else(overflow)?;
                    add((*account, day, UsageKind::StoredByteSeconds), amount)?;
                }
                let amount = physical.checked_mul(secs).ok_or_else(overflow)?;
                add_platform((day, UsageKind::StoredByteSeconds), amount)?;
            }
        }

        let mut served_bytes: u128 = 0;
        if !served.is_empty() {
            let ids: BTreeSet<ContentId> = served.keys().map(|(_, id)| *id).collect();
            let holders = holders(&mut tx, &ids, passed, never).await?;
            for (&(day, id), &bytes) in served {
                let bytes = u128::from(bytes);
                served_bytes = served_bytes.checked_add(bytes).ok_or_else(overflow)?;
                add_platform((day, UsageKind::ServedBytes), bytes)?;
                for account in holders.get(&id).into_iter().flatten() {
                    add((*account, day, UsageKind::ServedBytes), bytes)?;
                }
            }
        }

        let report = UsageReport {
            accounts: accounts
                .into_iter()
                .map(|((account, day, kind), amount)| (account, day, kind, amount))
                .collect(),
            platform: platform
                .into_iter()
                .map(|((day, kind), amount)| (day, kind, amount))
                .collect(),
        };
        if !report.is_empty() {
            sink.record(&mut tx, &report)
                .await
                .map_err(|err| StorageError::Metering(err.to_string()))?;
        }
        move_cursor(&mut tx, cursor, clock).await?;
        tx.commit().await?;
        Ok(Metered {
            interval,
            stored_accounts,
            served_bytes,
        })
    }

    /// The metering cursor, the provider clock reading up to which stored
    /// bytes were charged, or `None` before the first step. For tests and
    /// operational queries.
    ///
    /// # Errors
    ///
    /// A [`StorageError`] if the database fails.
    pub async fn metering_cursor(&self) -> Result<Option<UnixTime>, StorageError> {
        let cursor: Option<i64> = sqlx::query_scalar("SELECT sampled_at FROM storage.metering")
            .fetch_optional(self.pool())
            .await?;
        Ok(cursor.map(decode_time))
    }
}

/// The predicate of a live hold with a size at a reading whose passed
/// bound is `$1`, with `$2` the encoding of no end. The same rule as the
/// accounting's usage count.
const LIVE: &str =
    "size IS NOT NULL AND (retain_until = $2 OR $1::bigint IS NULL OR retain_until > $1)";

/// Each account with a live hold with a size, and the sum of those sizes.
async fn live_levels(
    tx: &mut Transaction<'static, Postgres>,
    passed: Option<i64>,
    never: i64,
) -> Result<Vec<(AccountId, u128)>, StorageError> {
    let sql = format!(
        "SELECT account, SUM(size)::text FROM storage.account_holds WHERE {LIVE} \
         GROUP BY account ORDER BY account"
    );
    let rows: Vec<(Vec<u8>, String)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(passed)
        .bind(never)
        .fetch_all(&mut **tx)
        .await?;
    rows.into_iter()
        .map(|(account, level)| Ok((decode_account(&account)?, parse_sum(&level)?)))
        .collect()
}

/// The bytes of the objects that a live hold with a size keeps, each
/// object once, at the largest size a hold of it records.
async fn physical_level(
    tx: &mut Transaction<'static, Postgres>,
    passed: Option<i64>,
    never: i64,
) -> Result<u128, StorageError> {
    let sql = format!(
        "SELECT COALESCE(SUM(s), 0)::text FROM ( \
             SELECT MAX(size) AS s FROM storage.account_holds WHERE {LIVE} GROUP BY content_id \
         ) o"
    );
    let level: String = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(passed)
        .bind(never)
        .fetch_one(&mut **tx)
        .await?;
    parse_sum(&level)
}

/// The accounts with a live hold with a size on each of `ids`.
async fn holders(
    tx: &mut Transaction<'static, Postgres>,
    ids: &BTreeSet<ContentId>,
    passed: Option<i64>,
    never: i64,
) -> Result<BTreeMap<ContentId, Vec<AccountId>>, StorageError> {
    let keys: Vec<Vec<u8>> = ids.iter().map(|id| id.to_bytes().to_vec()).collect();
    let sql = format!(
        "SELECT content_id, account FROM storage.account_holds \
         WHERE {LIVE} AND content_id = ANY($3::bytea[]) ORDER BY content_id, account"
    );
    let rows: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(passed)
        .bind(never)
        .bind(&keys)
        .fetch_all(&mut **tx)
        .await?;
    let mut holders: BTreeMap<ContentId, Vec<AccountId>> = BTreeMap::new();
    for (id, account) in rows {
        holders
            .entry(decode_content_id(&id)?)
            .or_default()
            .push(decode_account(&account)?);
    }
    Ok(holders)
}

/// Moves the cursor from `read`, the value the step read, to `clock`, or
/// inserts it if the step read none. A cursor at or after `clock` stays.
async fn move_cursor(
    tx: &mut Transaction<'static, Postgres>,
    read: Option<UnixTime>,
    clock: UnixTime,
) -> Result<(), StorageError> {
    let moved = match read {
        None => sqlx::query(
            "INSERT INTO storage.metering (sampled_at) VALUES ($1) ON CONFLICT DO NOTHING",
        )
        .bind(encode_time(clock))
        .execute(&mut **tx)
        .await?
        .rows_affected(),
        Some(read) if read < clock => {
            sqlx::query("UPDATE storage.metering SET sampled_at = $2 WHERE sampled_at = $1")
                .bind(encode_time(read))
                .bind(encode_time(clock))
                .execute(&mut **tx)
                .await?
                .rows_affected()
        }
        // The clock has not moved past the cursor: no stored time was
        // charged, so there is nothing to move.
        Some(_) => 1,
    };
    if moved == 1 {
        Ok(())
    } else {
        Err(StorageError::MeteringRaced)
    }
}

fn parse_sum(text: &str) -> Result<u128, StorageError> {
    ws_core::parse_amount(text).ok_or(StorageError::Corrupt("a sum of sizes"))
}
