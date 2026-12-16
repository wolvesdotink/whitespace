//! Usage metering: what the provider stores and serves, per account and
//! per UTC day, for the costs module.
//!
//! # Two measurements
//!
//! - **Stored bytes** come from the provider's own accounting (rule 1 to
//!   6 of the state store): an account keeps the bytes of each of its live
//!   holds that has a size. A metering step reads those levels at its
//!   provider clock reading T and charges each account its level times
//!   the seconds since the step before, split at UTC midnight, in
//!   byte-seconds. The reading of the step before is stored in the state
//!   store and moves forward in the transaction that hands the usage to
//!   the sink, so a crash or a restart loses no stored time and counts
//!   none twice: the first step after a restart charges the whole gap.
//!   The level at T stands for the whole interval, so a hold that started
//!   or ended inside the interval is charged as if it had started or ended
//!   at the step before T. The error per change is at most one interval
//!   of that change's bytes. The first step of a state stores its reading
//!   and charges nothing.
//! - **Served bytes** are counted in memory as a download hands out each
//!   chunk, keyed by UTC day and content id, never by requester. A
//!   metering step takes the counts and charges them to the accounts that
//!   hold a live hold with a size on the object at T. Counts of a step
//!   that fails go back into memory for the next step. A crash loses the
//!   counts of at most one metering interval; a clean shutdown runs one
//!   last step and loses none.
//!   A read by the hub itself, such as the media module's check of an
//!   upload, uses [`Download::unmetered`](crate::Download::unmetered)
//!   and counts for nobody.
//!
//! # An object that several accounts hold
//!
//! The provider charges each holder the full size of the object for its
//! quota, so metering does the same: each holder is charged the object's
//! full stored byte-seconds and every byte served of it. The platform
//! totals count each object and each served byte once. Served bytes of an
//! object that no live hold with a size keeps at T count for the platform
//! only.
//!
//! # Which clock
//!
//! Days are UTC days of the provider clock (section 10.3), which never
//! goes back. Stored bytes are measured against the provider clock, since
//! it is the clock that decides whether a hold is live, so the same clock
//! cuts the days. Served bytes take the day of the provider's system time
//! when the chunk was handed out. In the hosted hub both clocks run in the
//! hub's process.
//!
//! # What metering never stores
//!
//! No requester: a download carries no identity, and the counts are keyed
//! by content id only, in memory, for at most one interval. The sink
//! receives totals per account and day. Nothing here logs a content id.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;

use sqlx::{Postgres, Transaction};
use time::Date;
use ws_core::UsageKind;
use ws_protocol::{AccountId, ContentId, UnixTime};

use crate::StorageError;

/// The source name of the provider's usage, as the costs module sees it.
pub const METERING_SOURCE: &str = "hosted_storage";

/// Bytes handed out per UTC day and content id, since the last metering
/// step took them. Shared by every clone of a provider.
#[derive(Debug, Default)]
pub(crate) struct ServedCounts {
    counts: Mutex<HashMap<(Date, ContentId), u64>>,
}

/// Served bytes taken from memory by a metering step.
pub type ServedTotals = HashMap<(Date, ContentId), u64>;

impl ServedCounts {
    /// Adds `bytes` served of `content_id` on `day`.
    pub(crate) fn add(&self, day: Date, content_id: ContentId, bytes: u64) {
        let mut counts = self.counts.lock().unwrap_or_else(|e| e.into_inner());
        let entry = counts.entry((day, content_id)).or_default();
        *entry = entry.saturating_add(bytes);
    }

    /// Takes every count, leaving none.
    pub(crate) fn take(&self) -> ServedTotals {
        std::mem::take(&mut *self.counts.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Puts counts back that a failed step took.
    pub(crate) fn restore(&self, totals: ServedTotals) {
        let mut counts = self.counts.lock().unwrap_or_else(|e| e.into_inner());
        for (key, bytes) in totals {
            let entry = counts.entry(key).or_default();
            *entry = entry.saturating_add(bytes);
        }
    }
}

/// Usage measured by one metering step, for the sink.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UsageReport {
    /// Amounts charged to accounts, at most one per account, day and kind,
    /// sorted by account, day and kind, none of them zero.
    pub accounts: Vec<(AccountId, Date, UsageKind, u128)>,
    /// Amounts of the platform as a whole, at most one per day and kind,
    /// sorted, none of them zero.
    pub platform: Vec<(Date, UsageKind, u128)>,
}

impl UsageReport {
    /// Whether the report holds nothing.
    pub fn is_empty(&self) -> bool {
        self.accounts.is_empty() && self.platform.is_empty()
    }
}

/// The future [`UsageSink::record`] returns.
pub type SinkFuture<'a> = Pin<Box<dyn Future<Output = Result<(), SinkError>> + Send + 'a>>;

/// Why a sink refused a report. The metering step rolls back and keeps the
/// served counts for the next step.
pub type SinkError = Box<dyn std::error::Error + Send + Sync + 'static>;

/// Where a metering step hands its usage: in the hub, the outbox, through
/// `ws_core::publish`. The provider is not a module, so this is how its
/// usage reaches the costs module.
pub trait UsageSink: Send + Sync + 'static {
    /// Records `report` inside `tx`, the step's transaction, which commits
    /// the provider's metering cursor too. Either both commit or neither
    /// does. The transaction runs at `READ COMMITTED` and holds only the
    /// provider's ownership fence when this is called, so a sink may lock
    /// the standing of accounts first, as `ws_core::AccountStanding`
    /// requires, and leave out the accounts the hub deleted.
    fn record<'a>(
        &'a self,
        tx: &'a mut Transaction<'static, Postgres>,
        report: &'a UsageReport,
    ) -> SinkFuture<'a>;
}

/// What a metering step did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Metered {
    /// The interval of stored time charged, from the previous step's
    /// reading to this one's, or `None` for a first step or a clock that
    /// has not moved.
    pub interval: Option<(UnixTime, UnixTime)>,
    /// How many accounts had stored bytes at this step's reading.
    pub stored_accounts: usize,
    /// The bytes served since the previous step.
    pub served_bytes: u128,
}

/// The seconds of `[from, to)` on each UTC day it touches, in day order.
pub(crate) fn split_days(from: UnixTime, to: UnixTime) -> Vec<(Date, u64)> {
    let mut parts = Vec::new();
    let mut start = from;
    while start < to {
        let day = ws_core::day_of(start);
        let next = day
            .next_day()
            .map_or(to, |next| ws_core::day_start(next).min(to));
        let next = if next <= start { to } else { next };
        parts.push((day, next.as_secs() - start.as_secs()));
        start = next;
    }
    parts
}

/// Error for an amount that does not fit, which a sum of stored sizes
/// never reaches.
pub(crate) fn overflow() -> StorageError {
    StorageError::Corrupt("a usage amount above the u128 range")
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn an_interval_splits_at_midnight() {
        let midnight = 86_400 * 20_000;
        let parts = split_days(
            UnixTime::from_secs(midnight - 100),
            UnixTime::from_secs(midnight + 86_400 + 50),
        );
        let days: Vec<u64> = parts.iter().map(|(_, secs)| *secs).collect();
        assert_eq!(days, [100, 86_400, 50]);
        assert!(split_days(UnixTime::from_secs(5), UnixTime::from_secs(5)).is_empty());
    }

    proptest! {
        #[test]
        fn the_parts_of_an_interval_add_up(from in 0u64..4_000_000_000, len in 0u64..1_000_000) {
            let parts = split_days(UnixTime::from_secs(from), UnixTime::from_secs(from + len));
            prop_assert_eq!(parts.iter().map(|(_, secs)| secs).sum::<u64>(), len);
            prop_assert!(parts.iter().all(|(_, secs)| *secs > 0 && *secs <= 86_400));
            prop_assert!(parts.windows(2).all(|w| w[0].0 < w[1].0));
        }
    }

    #[test]
    fn counts_taken_and_restored_add_up() {
        let counts = ServedCounts::default();
        let day = ws_core::day_of(UnixTime::from_secs(0));
        let id = ContentId::of(b"x");
        counts.add(day, id, 3);
        counts.add(day, id, 4);
        let taken = counts.take();
        assert_eq!(taken.get(&(day, id)), Some(&7));
        assert!(counts.take().is_empty());
        counts.add(day, id, 1);
        counts.restore(taken);
        assert_eq!(counts.take().get(&(day, id)), Some(&8));
    }
}
