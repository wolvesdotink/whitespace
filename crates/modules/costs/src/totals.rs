//! The arithmetic of the totals: an event's entries summed per key, as the
//! store adds them.
//!
//! The store adds a [`Batch`] to the stored totals once per event id. Sums
//! are commutative, so the totals after any set of events are the sums of
//! their entries, in whatever order the events arrive, and a redelivered
//! event adds nothing. The tests below check that rule on a model of the
//! store, and `src/tests.rs` checks the store against the same model.

use std::collections::BTreeMap;

use time::Date;
use ws_core::{UsageKind, UsageRecorded};
use ws_protocol::AccountId;

/// The entries of one event, summed per key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Batch {
    /// Per account, day and kind, sorted, so that the store writes rows in
    /// one order and two handlers never wait for each other in a cycle.
    pub(crate) accounts: BTreeMap<(AccountId, Date, UsageKind), u128>,
    /// Per day and kind, sorted.
    pub(crate) platform: BTreeMap<(Date, UsageKind), u128>,
}

impl Batch {
    /// The entries of `event` summed per key, without zero amounts. A sum
    /// stops at [`MAX_AMOUNT`]. Refuses an event with an entry that does
    /// not parse.
    pub(crate) fn of(event: &UsageRecorded) -> Result<Self, &'static str> {
        let mut batch = Self::default();
        for entry in &event.entries {
            let (account, day, kind, amount) =
                entry.parts().ok_or("a usage entry does not parse")?;
            if amount == 0 {
                continue;
            }
            add(
                batch.accounts.entry((account, day, kind)).or_default(),
                amount,
            )?;
        }
        for entry in &event.platform {
            let (day, kind, amount) = entry.parts().ok_or("a platform entry does not parse")?;
            if amount == 0 {
                continue;
            }
            add(batch.platform.entry((day, kind)).or_default(), amount)?;
        }
        Ok(batch)
    }

    /// The accounts the batch charges, sorted, each once.
    pub(crate) fn accounts(&self) -> Vec<AccountId> {
        let mut accounts: Vec<AccountId> = self.accounts.keys().map(|(a, _, _)| *a).collect();
        accounts.dedup();
        accounts
    }
}

/// The largest amount a total holds: the largest `u128`. A sum that would
/// pass it stops there, here and in the store. A refusal instead would
/// leave the delivery failing for good, and an erasure of an account the
/// event names would wait for it forever.
pub(crate) const MAX_AMOUNT: u128 = u128::MAX;

fn add(total: &mut u128, amount: u128) -> Result<(), &'static str> {
    *total = total.saturating_add(amount);
    Ok(())
}

#[cfg(test)]
pub(crate) mod model {
    //! The store as a plain value: what its tables hold after a sequence
    //! of deliveries.

    use std::collections::{BTreeMap, BTreeSet};

    use time::Date;
    use uuid::Uuid;
    use ws_core::UsageKind;
    use ws_protocol::AccountId;

    use super::Batch;

    /// The three tables of the store.
    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub(crate) struct Ledger {
        pub(crate) applied: BTreeSet<Uuid>,
        pub(crate) accounts: BTreeMap<(AccountId, Date, UsageKind), u128>,
        pub(crate) platform: BTreeMap<(Date, UsageKind), u128>,
    }

    impl Ledger {
        /// Adds `batch` under `id`, once, leaving out `deleted` accounts,
        /// as the store's handler does.
        pub(crate) fn apply(&mut self, id: Uuid, batch: &Batch, deleted: &BTreeSet<AccountId>) {
            if !self.applied.insert(id) {
                return;
            }
            for (key, amount) in &batch.accounts {
                if !deleted.contains(&key.0) {
                    let total = self.accounts.entry(*key).or_default();
                    *total = total.saturating_add(*amount);
                }
            }
            for (key, amount) in &batch.platform {
                let total = self.platform.entry(*key).or_default();
                *total = total.saturating_add(*amount);
            }
        }

        /// Removes every row of `account`, as the erasure does.
        pub(crate) fn erase(&mut self, account: &AccountId) {
            self.accounts.retain(|key, _| key.0 != *account);
        }
    }
}

#[cfg(test)]
pub(crate) mod strategies {
    //! Events for property tests.

    use proptest::prelude::*;
    use ws_core::{PlatformEntry, UsageEntry, UsageKind, UsageRecorded};
    use ws_protocol::AccountId;

    /// One of four accounts.
    pub(crate) fn account() -> impl Strategy<Value = AccountId> {
        (1u8..=4).prop_map(|seed| AccountId::from_bytes([seed; 16]))
    }

    /// One of three days around a year boundary.
    pub(crate) fn day() -> impl Strategy<Value = time::Date> {
        (0i64..3).prop_map(|n| {
            time::Date::from_calendar_date(2026, time::Month::December, 31)
                .ok()
                .and_then(|d| d.checked_add(time::Duration::days(n)))
                .unwrap_or(time::Date::MIN)
        })
    }

    pub(crate) fn kind() -> impl Strategy<Value = UsageKind> {
        prop::sample::select(UsageKind::ALL.to_vec())
    }

    /// An event with up to six account entries and two platform entries,
    /// amounts up to 2^70 so that sums pass the u64 range.
    pub(crate) fn event() -> impl Strategy<Value = UsageRecorded> {
        let amount = 0u128..(1u128 << 70);
        let entry = (account(), day(), kind(), amount.clone())
            .prop_map(|(a, d, k, n)| UsageEntry::new(&a, d, k, n));
        let platform = (day(), kind(), amount).prop_map(|(d, k, n)| PlatformEntry::new(d, k, n));
        (
            prop::collection::vec(entry, 0..6),
            prop::collection::vec(platform, 0..2),
        )
            .prop_map(|(entries, platform)| UsageRecorded {
                source: "test".to_owned(),
                entries,
                platform,
            })
    }

    /// Up to eight events, and a delivery order: indices into the events,
    /// each event at least once, some more than once, in any order.
    pub(crate) fn deliveries() -> impl Strategy<Value = (Vec<UsageRecorded>, Vec<usize>)> {
        prop::collection::vec(event(), 1..8).prop_flat_map(|events| {
            let n = events.len();
            let extra = prop::collection::vec(0..n, 0..n * 2);
            (Just(events), extra).prop_flat_map(move |(events, extra)| {
                let mut order: Vec<usize> = (0..n).collect();
                order.extend(extra);
                (Just(events), Just(order).prop_shuffle())
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use proptest::prelude::*;
    use uuid::Uuid;

    use super::model::Ledger;
    use super::strategies::deliveries;
    use super::*;

    fn ids(n: usize) -> Vec<Uuid> {
        (0..n).map(|i| Uuid::from_u128(i as u128 + 1)).collect()
    }

    proptest! {
        /// Totals equal the sum of the entries of every distinct event,
        /// in any order and with any redelivery.
        #[test]
        fn totals_are_the_sums_of_the_events((events, order) in deliveries()) {
            let ids = ids(events.len());
            let mut ledger = Ledger::default();
            for &i in &order {
                let batch = Batch::of(&events[i]).map_err(TestCaseError::fail)?;
                ledger.apply(ids[i], &batch, &BTreeSet::new());
            }
            let mut accounts = BTreeMap::new();
            let mut platform = BTreeMap::new();
            for event in &events {
                for entry in &event.entries {
                    let (a, d, k, n) = entry.parts().ok_or_else(|| TestCaseError::fail("parse"))?;
                    if n > 0 {
                        *accounts.entry((a, d, k)).or_default() += n;
                    }
                }
                for entry in &event.platform {
                    let (d, k, n) = entry.parts().ok_or_else(|| TestCaseError::fail("parse"))?;
                    if n > 0 {
                        *platform.entry((d, k)).or_default() += n;
                    }
                }
            }
            prop_assert_eq!(&ledger.accounts, &accounts);
            prop_assert_eq!(&ledger.platform, &platform);
            prop_assert_eq!(ledger.applied.len(), events.len());
        }

        /// A deleted account gets nothing, whenever its usage arrives, and
        /// the platform totals do not change with it.
        #[test]
        fn a_deleted_account_gets_nothing((events, order) in deliveries()) {
            let ids = ids(events.len());
            let gone = ws_protocol::AccountId::from_bytes([1; 16]);
            let deleted = BTreeSet::from([gone]);
            let mut with = Ledger::default();
            let mut without = Ledger::default();
            for &i in &order {
                let batch = Batch::of(&events[i]).map_err(TestCaseError::fail)?;
                with.apply(ids[i], &batch, &deleted);
                without.apply(ids[i], &batch, &BTreeSet::new());
            }
            prop_assert!(with.accounts.keys().all(|key| key.0 != gone));
            prop_assert_eq!(&with.platform, &without.platform);
            without.erase(&gone);
            prop_assert_eq!(with.accounts, without.accounts);
        }
    }

    #[test]
    fn an_entry_that_does_not_parse_refuses_the_event() {
        let mut event = UsageRecorded {
            source: "test".to_owned(),
            entries: Vec::new(),
            platform: Vec::new(),
        };
        event.platform.push(ws_core::PlatformEntry {
            day: "2026-02-30".to_owned(),
            kind: UsageKind::ServedBytes,
            amount: "1".to_owned(),
        });
        assert!(Batch::of(&event).is_err());
    }
}
