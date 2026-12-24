//! Usage metering: what the provider stores and serves, per account and
//! per UTC day, for the costs module.
//!
//! # Stored bytes
//!
//! Stored bytes come from the provider's own accounting (rule 1 to 6 of
//! the state store): an account keeps the bytes of each of its holds that
//! has a size, while the hold is live. Pending uploads, which the quota
//! counts, are not charged until they become holds. There is no second
//! accounting.
//!
//! A metering step takes a provider clock reading T. The reading of the
//! step before, the cursor, is stored in the state store and moves to T in
//! the transaction that hands the usage to the sink. The step charges
//! each hold with a size that was live at the cursor over `[cursor,
//! min(T, end))`, where `end` is the first reading at which the hold is no
//! longer live (its retain until plus the clock skew), split at UTC
//! midnight, in byte-seconds. It reads the holds as their rows stand at T.
//!
//! What is exact and what is not:
//!
//! - A hold whose row did not change between the cursor and T is charged
//!   exactly, also when it ended inside the interval: up to its end and
//!   not a second longer.
//! - A hold that started inside the interval is charged from the cursor,
//!   and a hold raised inside the interval (renewed after it ended, or
//!   given a new size) is charged at its new row over the whole interval:
//!   an error of at most one interval of that hold's bytes.
//! - A hold that ended and that the sweep removed before the step, or
//!   that the ending of an account removed, is not charged for its time in
//!   the interval: at most one interval of its bytes too.
//! - An object that ended and waits for a late renewal
//!   ([`PgStateStore::renewed_by`](crate::PgStateStore::renewed_by)) has no
//!   live hold: nobody is charged for it until the renewal, and the
//!   platform total misses its bytes.
//! - No second is charged twice, and none is lost to a crash: the cursor
//!   and the usage commit together.
//! - After a downtime, the hub runs one step before restart recovery and
//!   before it serves, renews leases or sweeps (see `ws_api::hosted`).
//!   Nothing else changes a hold while the hub is down, so a hold that
//!   ended during the downtime is charged up to its end and not a second
//!   longer, and a hold that recovery attaches or raises, or that a lease
//!   renews, after the restart is charged from that step on. What the
//!   worker's ending of an account removes during the downtime is not
//!   charged: those accounts are deleted, and the platform total misses
//!   their bytes for the time since the cursor.
//!   If that step fails every try, the hub starts without it, and the
//!   next step that succeeds charges the downtime after recovery changed
//!   holds: an error of at most the time from the last step before the
//!   downtime to the next step that succeeds, for each hold that changed.
//!
//! The first step of a state stores its reading and charges nothing.
//!
//! # Served bytes
//!
//! Served bytes are counted in memory as a download hands out each chunk
//! to the reader's connection, keyed by UTC day and content id, never by
//! requester. A download that ends early counts the chunks handed out
//! before it ended. Counting starts with the first metering step of the
//! provider, so a provider that never meters counts nothing.
//!
//! A step takes the counts and charges each object's bytes to one account
//! at most: the account of the attached generation, the uploader whose
//! bytes the provider serves, and only if
//!
//! - that account has a live hold with a size on the object at T, and
//! - no other account had a hold on the object, with a size or without,
//!   at any reading from the cursor to T.
//!
//! Otherwise the bytes count for the platform only. An account that only
//! leases the object is never charged for serving it, so no account can
//! learn how often someone else's object is read by naming it in a
//! manifest. An uploader is charged only while it is the only holder. So
//! an uploader never sees the reads of a post on this hub by another
//! account that holds the same bytes. The provider counts every request
//! for the content id, though: reads through a post elsewhere that names
//! this provider for the bytes, and requests by anyone who knows the
//! content id, count for the uploader. When a second account uploads the
//! same bytes while the first upload is attached, the provider keeps the
//! first and discards the second as a copy; the first uploader's charge
//! for serving then stops while the second account holds the bytes, also
//! if the first names the object in a new manifest later. The provider
//! cannot tell for which post a download is, so it cannot charge the
//! post's account instead.
//!
//! What the rule costs:
//!
//! - The uploader learns that another account holds its bytes: its served
//!   count stops. The quota already leaks the same kind of fact for holds
//!   without a size.
//! - Any account can switch the uploader's charge for serving off by
//!   leasing the object. That under-charges the uploader, and shows the
//!   leasing account nothing about readers.
//! - Anyone who knows the content id can raise the uploader's served
//!   bytes by requesting the object, and a post on another hub that names
//!   this provider shows its reads to the uploader. Nothing here tells
//!   those requests apart from reads of the uploader's own posts.
//!
//! What is not exact: the step reads the hold rows as they stand at T. A
//! second account's hold that ended, and that the sweep or the ending of
//! its account removed before the step, does not switch the charge off for
//! the interval it was removed in. The uploader is then charged for that
//! interval's reads, which may include reads of the other account's posts
//! while it still held the bytes: at most one interval of them. And the
//! counts know the day of a read, not its moment, so one other hold at any
//! moment of an interval switches the charge off for all of its reads.
//!
//! Bytes served count for the platform only also for:
//!
//! - the attachment of a private message, which the hub names
//!   ([`PgStateStore::attached_by`](crate::PgStateStore::attached_by)). Few
//!   people can load it, and the uploader knows them: the number would tell
//!   the uploader on which day somebody opened it. The media type does not
//!   decide: it is the word of the grant under which the bytes came first;
//! - an uploader whose account the hub deleted: the ending of the account
//!   clears the object's account. It stays cleared while the bytes stay
//!   attached: a later upload of the same bytes is discarded as a copy and
//!   does not make its account the uploader, so nobody is charged for
//!   serving them;
//! - an uploader whose own hold ended while another account's hold keeps
//!   the object;
//! - objects from before per-account accounting, which have no account.
//!
//! Counts stay in memory until a step commits them. A step that fails or
//! races puts them back. A crash loses the served bytes counted since the
//! last step that committed: one interval while steps succeed, more while
//! they fail. The counts keep at most 16,384 pairs of day and content id
//! in each of 16 shards, chosen by the first digest byte, 262,144 in all
//! ([`MAX_SERVED_KEYS`]); bytes of an object whose shard is full count for
//! the platform only, and are never charged to an account, until a step
//! commits and empties the counts. A read by the hub itself, such as the
//! media module's check of an upload, uses
//! [`Download::unmetered`](crate::Download::unmetered) and counts for
//! nobody.
//!
//! # An object that several accounts hold
//!
//! The provider charges each holder the full size of the object for its
//! quota, so metering does the same for stored bytes. Served bytes go to
//! the uploader only, and only while it is the only holder, see above. The
//! platform totals count each object with a live hold with a size, and
//! each served byte, once. Objects from before per-account accounting have
//! no holds, so the platform's stored totals miss their bytes.
//!
//! # Time limits
//!
//! The one statement that reads the holds runs under
//! [`ProviderOptions::meter_read_timeout`](crate::ProviderOptions), and
//! a sink may bound its own part, as the hub's does. A step that runs past
//! either, or that someone cancels, fails with
//! [`StorageError::MeteringTimedOut`] and commits nothing.
//!
//! # Which clock
//!
//! Stored bytes: UTC days of the provider clock (section 10.3), which
//! never goes back and decides whether a hold is live. Served bytes: the
//! UTC day of the hub's system time when the chunk was handed out. In the
//! hosted hub both run in the hub's process. A forward jump of the system
//! time moves the provider clock forward for good, so the next step
//! charges stored time up to the jumped reading, on days that may not
//! have come yet, and holds end early by that clock.
//!
//! # What metering never stores
//!
//! No requester: a download carries no identity, and the counts are keyed
//! by content id only, in memory, until a step commits them. The sink
//! receives totals per account and day. Nothing here logs a content id.

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use sqlx::{Postgres, Transaction};
use time::Date;
use ws_core::UsageKind;
use ws_protocol::{AccountId, ContentId, UnixTime};

use crate::StorageError;

/// The source name of the provider's usage, as the costs module sees it.
pub const METERING_SOURCE: &str = "hosted_storage";

/// How many pairs of day and content id the served counts keep in memory
/// at most, 262,144, about 30 MB. The counts keep at most 16,384 pairs of
/// day and content id in each of 16 shards, chosen by the first digest
/// byte, 262,144 in all; bytes of an object whose shard is full count for
/// the platform only, and are never charged to an account, until a step
/// commits and empties the counts.
pub const MAX_SERVED_KEYS: usize = 1 << 18;

/// The counts are split over this many locks, by content id, so that
/// downloads of different objects rarely wait for each other.
const SHARDS: usize = 16;

/// One lock's part of the served counts.
#[derive(Debug, Default)]
struct Shard {
    objects: HashMap<(Date, ContentId), u64>,
    platform_only: BTreeMap<Date, u64>,
}

/// Bytes handed out per UTC day and content id, since the last metering
/// step took them. Shared by every clone of a provider. It counts nothing
/// until the first metering step turns it on.
#[derive(Debug, Default)]
pub(crate) struct ServedCounts {
    on: AtomicBool,
    shards: [Mutex<Shard>; SHARDS],
}

/// Served bytes taken from memory by a metering step.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServedTotals {
    /// Bytes per UTC day and content id.
    pub objects: HashMap<(Date, ContentId), u64>,
    /// Bytes per UTC day that count for the platform only: of
    /// [unattributed](crate::Download::unattributed) downloads, and those that
    /// the counts had no room to key by content id.
    pub platform_only: BTreeMap<Date, u64>,
}

impl ServedTotals {
    /// Whether no byte was served.
    pub fn is_empty(&self) -> bool {
        self.objects.is_empty() && self.platform_only.is_empty()
    }
}

fn add_to(total: &mut u64, bytes: u64) {
    *total = total.saturating_add(bytes);
}

impl Shard {
    fn add(&mut self, day: Date, content_id: ContentId, bytes: u64) {
        let room = MAX_SERVED_KEYS / SHARDS;
        if let Some(total) = self.objects.get_mut(&(day, content_id)) {
            add_to(total, bytes);
        } else if self.objects.len() < room {
            self.objects.insert((day, content_id), bytes);
        } else {
            add_to(self.platform_only.entry(day).or_default(), bytes);
        }
    }
}

impl ServedCounts {
    fn shard(&self, content_id: &ContentId) -> &Mutex<Shard> {
        // The second byte is the first byte of the digest; the first one
        // names the hash algorithm.
        let index = usize::from(content_id.to_bytes()[1]) % SHARDS;
        &self.shards[index]
    }

    /// Starts counting. The first metering step calls it.
    pub(crate) fn start(&self) {
        self.on.store(true, Ordering::Relaxed);
    }

    /// Adds `bytes` served of `content_id` on `day`, if counting started.
    pub(crate) fn add(&self, day: Date, content_id: ContentId, bytes: u64) {
        if !self.on.load(Ordering::Relaxed) {
            return;
        }
        let mut shard = self
            .shard(&content_id)
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        shard.add(day, content_id, bytes);
    }

    /// Adds `bytes` served on `day` that count for no account, if counting
    /// started.
    pub(crate) fn add_unattributed(&self, day: Date, bytes: u64) {
        if !self.on.load(Ordering::Relaxed) {
            return;
        }
        let mut shard = self.shards[0].lock().unwrap_or_else(|e| e.into_inner());
        add_to(shard.platform_only.entry(day).or_default(), bytes);
    }

    /// Takes every count, leaving none.
    pub(crate) fn take(&self) -> ServedTotals {
        let mut totals = ServedTotals::default();
        for shard in &self.shards {
            let shard = std::mem::take(&mut *shard.lock().unwrap_or_else(|e| e.into_inner()));
            totals.objects.extend(shard.objects);
            for (day, bytes) in shard.platform_only {
                add_to(totals.platform_only.entry(day).or_default(), bytes);
            }
        }
        totals
    }

    /// Puts counts back that a failed step took.
    pub(crate) fn restore(&self, totals: ServedTotals) {
        for ((day, content_id), bytes) in totals.objects {
            let mut shard = self
                .shard(&content_id)
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            shard.add(day, content_id, bytes);
        }
        for (day, bytes) in totals.platform_only {
            self.add_unattributed(day, bytes);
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

/// The error a sink returns when its part of the step ran past the time
/// limit it set. The step reports it as
/// [`StorageError::MeteringTimedOut`] with
/// [`MeteringPart::Sink`](crate::MeteringPart::Sink), so the caller can
/// tell it from other failures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the sink ran past its time limit")]
pub struct SinkTimedOut;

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
    ///
    /// A sink that limits its own time returns [`SinkTimedOut`] when the
    /// limit ends it. A statement of the step after the sink that fails on
    /// a server time limit counts as the sink's too.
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
        counts.start();
        let day = ws_core::day_of(UnixTime::from_secs(0));
        let id = ContentId::of(b"x");
        counts.add(day, id, 3);
        counts.add(day, id, 4);
        let taken = counts.take();
        assert_eq!(taken.objects.get(&(day, id)), Some(&7));
        assert!(counts.take().is_empty());
        counts.add(day, id, 1);
        counts.restore(taken);
        assert_eq!(counts.take().objects.get(&(day, id)), Some(&8));
    }

    #[test]
    fn nothing_counts_before_the_first_step() {
        let counts = ServedCounts::default();
        let day = ws_core::day_of(UnixTime::from_secs(0));
        counts.add(day, ContentId::of(b"x"), 3);
        assert!(counts.take().is_empty());
    }

    #[test]
    fn counts_past_the_bound_go_to_the_platform_only() {
        let counts = ServedCounts::default();
        counts.start();
        let day = ws_core::day_of(UnixTime::from_secs(0));
        let ids: Vec<ContentId> = (0..MAX_SERVED_KEYS + 1_000)
            .map(|i| ContentId::of(&i.to_le_bytes()))
            .collect();
        for id in &ids {
            counts.add(day, *id, 2);
        }
        let taken = counts.take();
        assert!(taken.objects.len() <= MAX_SERVED_KEYS);
        let keyed: u64 = taken.objects.values().sum();
        let rest = taken.platform_only.get(&day).copied().unwrap_or(0);
        assert_eq!(keyed + rest, 2 * ids.len() as u64, "no byte is lost");
        assert!(rest >= 2_000);
        // A failed step puts them back, within the bound again.
        counts.restore(taken.clone());
        let again = counts.take();
        assert!(again.objects.len() <= MAX_SERVED_KEYS);
        let total: u64 =
            again.objects.values().sum::<u64>() + again.platform_only.values().sum::<u64>();
        assert_eq!(total, 2 * ids.len() as u64);
    }
}
