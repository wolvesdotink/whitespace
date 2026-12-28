//! The metering step on Postgres, see `crate::meter` for the rules.
//!
//! # The transaction
//!
//! One transaction at `READ COMMITTED`:
//!
//! 1. The ownership fence, as every step takes it.
//! 2. Plain reads, which lock nothing: the stored provider clock (the
//!    reading T is the later of it and the system time, as a usage read
//!    takes it, and is not stored) and the metering cursor. Then one
//!    statement, so one snapshot, under the read's time limit
//!    ([`ProviderOptions::meter_read_timeout`](crate::ProviderOptions)),
//!    reads everything the step charges: the
//!    holds with a size that were live at the cursor, grouped by account
//!    and by the reading at which they ended, the platform's bytes grouped
//!    the same way, and the uploader of each object served since the last
//!    step if it has a live hold with a size at T and no other account
//!    held the object between the cursor and T. So the account totals,
//!    the platform totals and the served bytes of a step all see the same
//!    holds.
//! 3. The sink, which may lock account standings and writes the outbox.
//!    It may set a time limit for the rest of the transaction; a server
//!    time limit that ends a statement from here on is reported as the
//!    sink's, [`MeteringPart::Sink`].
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
//!
//! # The platform's bytes
//!
//! An object keeps, at each moment, the largest size among its holds that
//! are live then; the holds of one object normally record the same size.
//! Its holds,
//! grouped by the reading at which they end and taken from the latest end
//! to the earliest, each add what their size is above the largest size of
//! the groups that end later. Each such increment is kept from the cursor
//! to the end of its group, so the sum over the groups is the object's
//! bytes at each moment of the interval.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use sqlx::{Postgres, Transaction};
use time::Date;
use ws_core::UsageKind;
use ws_protocol::{AccountId, ContentId, UnixTime};

use super::{
    PgStateStore, decode_account, decode_content_id, decode_time, encode_time, peek_clock,
};
use crate::meter::{
    Metered, ServedTotals, SinkTimedOut, UsageReport, UsageSink, overflow, split_days,
};
use crate::{MeteringPart, StorageError, rules};

impl PgStateStore {
    /// Runs one metering step at the system time `now`: charges stored
    /// bytes since the last step and `served`, and hands the usage to
    /// `sink` in the step's transaction. The read of the holds may run for
    /// `read_timeout`, or for a shorter statement timeout the session
    /// inherits. See `crate::meter`.
    ///
    /// # Errors
    ///
    /// A [`StorageError`] if the database or the sink fails,
    /// [`StorageError::MeteringTimedOut`] if the read of the holds or the
    /// sink's part ran past its time limit, or
    /// [`StorageError::MeteringRaced`] if another step moved the cursor
    /// meanwhile. Nothing commits then, and the caller keeps `served`.
    pub async fn meter(
        &self,
        now: UnixTime,
        served: &ServedTotals,
        sink: &dyn UsageSink,
        read_timeout: Duration,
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

        // Without an interval the read covers the holds live at T, for the
        // count of accounts and the uploaders.
        let from = interval.map_or(clock, |(from, _)| from);
        let ids: BTreeSet<ContentId> = served.objects.keys().map(|(_, id)| *id).collect();
        let mut read = read_holds_within(&mut tx, from, clock, &ids, read_timeout).await?;
        if let Some(attached) = self.attached
            && !read.uploaders.is_empty()
        {
            let uploaded: Vec<ContentId> = read.uploaders.keys().copied().collect();
            for id in attached(&mut tx, &uploaded).await? {
                read.uploaders.remove(&id);
            }
        }
        // The reading at which a group of holds stops being charged.
        let end = |ended: Option<UnixTime>| {
            ended
                .map_or(clock, |ended| rules::live_until(ended).min(clock))
                .max(from)
        };
        let stored_accounts = read
            .accounts
            .iter()
            .filter(|(_, ended, _)| ended.is_none())
            .count();
        if interval.is_some() {
            for (account, ended, level) in &read.accounts {
                for (day, secs) in split_days(from, end(*ended)) {
                    let amount = level.checked_mul(u128::from(secs)).ok_or_else(overflow)?;
                    add((*account, day, UsageKind::StoredByteSeconds), amount)?;
                }
            }
            for (ended, level) in &read.platform {
                for (day, secs) in split_days(from, end(*ended)) {
                    let amount = level.checked_mul(u128::from(secs)).ok_or_else(overflow)?;
                    add_platform((day, UsageKind::StoredByteSeconds), amount)?;
                }
            }
        }

        let mut served_bytes: u128 = 0;
        for (&(day, id), &bytes) in &served.objects {
            let bytes = u128::from(bytes);
            served_bytes = served_bytes.checked_add(bytes).ok_or_else(overflow)?;
            add_platform((day, UsageKind::ServedBytes), bytes)?;
            if let Some(uploader) = read.uploaders.get(&id) {
                add((*uploader, day, UsageKind::ServedBytes), bytes)?;
            }
        }
        for (&day, &bytes) in &served.platform_only {
            let bytes = u128::from(bytes);
            served_bytes = served_bytes.checked_add(bytes).ok_or_else(overflow)?;
            add_platform((day, UsageKind::ServedBytes), bytes)?;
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
        let sank = !report.is_empty();
        if sank {
            sink.record(&mut tx, &report).await.map_err(|err| {
                if err.is::<SinkTimedOut>() {
                    StorageError::MeteringTimedOut(MeteringPart::Sink)
                } else {
                    StorageError::Metering(err.to_string())
                }
            })?;
        }
        // After the sink, a server time limit is the one the sink set.
        let sink_limit = |err: StorageError| match err {
            StorageError::Database(db) if sank && is_timeout(&db) => {
                StorageError::MeteringTimedOut(MeteringPart::Sink)
            }
            other => other,
        };
        move_cursor(&mut tx, cursor, clock)
            .await
            .map_err(sink_limit)?;
        tx.commit()
            .await
            .map_err(|err| sink_limit(StorageError::Database(err)))?;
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

/// What one step reads, in one snapshot.
#[derive(Debug, Default)]
struct HoldRead {
    /// Per account and end: the sum of the sizes of its holds that were
    /// live at the cursor and end at that retain until, or `None` for the
    /// holds still live at T.
    accounts: Vec<(AccountId, Option<UnixTime>, u128)>,
    /// The platform's bytes per end, see the module docs.
    platform: Vec<(Option<UnixTime>, u128)>,
    /// The uploader of each served object that has a live hold with a size
    /// on it at T, if no other account held the object between the cursor
    /// and T.
    uploaders: BTreeMap<ContentId, AccountId>,
}

/// The SQLSTATEs of the server's time limits: `query_canceled`, which a
/// statement timeout raises, an idle transaction timeout and a transaction
/// timeout.
const TIMEOUT_STATES: [&str; 3] = ["57014", "25P03", "25P04"];

/// Whether `error` is one of the server's time limits ending a statement
/// or the session.
fn is_timeout(error: &sqlx::Error) -> bool {
    match error {
        sqlx::Error::Database(db) => db
            .code()
            .is_some_and(|code| TIMEOUT_STATES.contains(&code.as_ref())),
        _ => false,
    }
}

/// [`read_holds`] under a statement timeout of `limit`, or of a shorter
/// one the session inherits. The statement timeout is back at its value
/// before for the rest of the step.
async fn read_holds_within(
    tx: &mut Transaction<'static, Postgres>,
    from: UnixTime,
    clock: UnixTime,
    ids: &BTreeSet<ContentId>,
    limit: Duration,
) -> Result<HoldRead, StorageError> {
    let millis = i64::try_from(limit.as_millis().clamp(1, i32::MAX as u128)).unwrap_or(1);
    // The inherited value is in milliseconds; zero means no limit.
    let (previous, _): (String, String) = sqlx::query_as(
        "SELECT s.setting, set_config('statement_timeout', \
             CASE WHEN s.setting::bigint = 0 OR s.setting::bigint > $1 \
                 THEN $1::text ELSE s.setting END, true) \
         FROM (SELECT setting FROM pg_settings WHERE name = 'statement_timeout') s",
    )
    .bind(millis)
    .fetch_one(&mut **tx)
    .await?;
    let read = match read_holds(tx, from, clock, ids).await {
        Err(StorageError::Database(err)) if is_timeout(&err) => {
            return Err(StorageError::MeteringTimedOut(MeteringPart::Read));
        }
        other => other?,
    };
    sqlx::query("SELECT set_config('statement_timeout', $1, true)")
        .bind(previous)
        .execute(&mut **tx)
        .await?;
    Ok(read)
}

/// One row of [`read_holds`]: a tag, then the columns that tag uses.
type HoldRow = (
    String,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<i64>,
    Option<String>,
);

/// Reads the holds with a size that are live at `from`, and the uploaders
/// of `ids`, in one statement. A hold's retain until is reported as its
/// end if it is no longer live at `clock`. The platform's part has the objects
/// that no hold keeps at `clock` too, for as long as they are there.
///
/// An object of `ids` gets an uploader only if its attached generation's
/// account has a live hold with a size on it at `clock`, and no other
/// account has a hold on it, with a size or without, that was live at any
/// reading from `from` to `clock`: a row whose retain until has not passed
/// at `from`. That covers holds that started, ended or were raised inside
/// the interval, as long as their row is still there; see `crate::meter`
/// for the rows that are not.
///
/// `$1` is the passed bound at `from`, `$2` the encoding of no end, `$3`
/// the passed bound at `clock`. The predicates are the accounting's rule
/// of a live hold, as `raise_hold` and the usage count apply it.
async fn read_holds(
    tx: &mut Transaction<'static, Postgres>,
    from: UnixTime,
    clock: UnixTime,
    ids: &BTreeSet<ContentId>,
) -> Result<HoldRead, StorageError> {
    let keys: Vec<Vec<u8>> = ids.iter().map(|id| id.to_bytes().to_vec()).collect();
    let rows: Vec<HoldRow> = sqlx::query_as(
        "WITH h AS ( \
             SELECT content_id, account, size, \
                 CASE WHEN retain_until = $2 OR $3::bigint IS NULL OR retain_until > $3 \
                     THEN NULL ELSE retain_until END AS ended \
             FROM storage.account_holds \
             WHERE size IS NOT NULL \
                 AND (retain_until = $2 OR $1::bigint IS NULL OR retain_until > $1) \
         ), g AS ( \
             SELECT content_id, ended, MAX(size) AS s FROM h GROUP BY content_id, ended \
             UNION ALL \
             SELECT content_id, NULL, size FROM storage.objects \
             WHERE size IS NOT NULL AND retain_until <= $3 AND retain_until <> $2 \
         ), d AS ( \
             SELECT ended, GREATEST(s - COALESCE(MAX(s) OVER ( \
                 PARTITION BY content_id ORDER BY ended DESC NULLS FIRST \
                 ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING), 0), 0) AS delta \
             FROM g \
         ) \
         SELECT 'a', account, NULL::bytea, ended, SUM(size)::text \
             FROM h GROUP BY account, ended \
         UNION ALL \
         SELECT 'p', NULL::bytea, NULL::bytea, ended, SUM(delta)::text \
             FROM d GROUP BY ended HAVING SUM(delta) > 0 \
         UNION ALL \
         SELECT 'u', o.account, o.content_id, NULL::bigint, NULL::text \
             FROM storage.objects o \
             WHERE o.content_id = ANY($4::bytea[]) AND o.generation IS NOT NULL \
                 AND EXISTS (SELECT 1 FROM storage.account_holds k \
                     WHERE k.content_id = o.content_id AND k.account = o.account \
                         AND k.size IS NOT NULL \
                         AND (k.retain_until = $2 OR $3::bigint IS NULL \
                             OR k.retain_until > $3)) \
                 AND NOT EXISTS (SELECT 1 FROM storage.account_holds x \
                     WHERE x.content_id = o.content_id AND x.account <> o.account \
                         AND (x.retain_until = $2 OR $1::bigint IS NULL \
                             OR x.retain_until > $1))",
    )
    .bind(rules::passed_bound(from).map(encode_time))
    .bind(encode_time(UnixTime::NEVER))
    .bind(rules::passed_bound(clock).map(encode_time))
    .bind(&keys)
    .fetch_all(&mut **tx)
    .await?;
    let corrupt = || StorageError::Corrupt("a metering row");
    let mut read = HoldRead::default();
    for (tag, account, content_id, ended, amount) in rows {
        let ended = ended.map(decode_time);
        match tag.as_str() {
            "a" => read.accounts.push((
                decode_account(&account.ok_or_else(corrupt)?)?,
                ended,
                parse_sum(&amount.ok_or_else(corrupt)?)?,
            )),
            "p" => read
                .platform
                .push((ended, parse_sum(&amount.ok_or_else(corrupt)?)?)),
            "u" => {
                read.uploaders.insert(
                    decode_content_id(&content_id.ok_or_else(corrupt)?)?,
                    decode_account(&account.ok_or_else(corrupt)?)?,
                );
            }
            _ => return Err(corrupt()),
        }
    }
    Ok(read)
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
