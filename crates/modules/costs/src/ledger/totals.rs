//! The month totals of the ledger, summed from the entries each time they
//! are read, and the cost per account.
//!
//! Sums are commutative, so the totals do not depend on the order of the
//! entries, nor on how they were split over take-ins. The property tests
//! below check that, with corrections, against a plain sum; they also run
//! [`plan`](super::plan::plan) over every split of a set of entries into
//! files and check that the ledger ends the same.

use std::collections::BTreeMap;

use time::Date;

use super::Category;
use super::Month;
use super::plan::Booked;

/// The totals of one month.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct MonthTotals {
    /// Each category with at least one entry in the month, with the sum of
    /// its entries, corrections included, in minor units.
    pub(crate) categories: BTreeMap<Category, i128>,
    /// The corrections of the month, summed per category and the UTC day
    /// they were taken in.
    pub(crate) corrections: BTreeMap<(Category, Date), i128>,
    /// The latest UTC day an entry of the month was taken in.
    pub(crate) last_entered_on: Option<Date>,
}

impl MonthTotals {
    /// The month's total cost in minor units: the sum of its categories.
    pub(crate) fn total(&self) -> i128 {
        self.categories.values().sum()
    }
}

/// The totals of every month that has an entry in `entries`.
pub(crate) fn month_totals<'a>(
    entries: impl IntoIterator<Item = &'a Booked>,
) -> BTreeMap<Month, MonthTotals> {
    let mut months: BTreeMap<Month, MonthTotals> = BTreeMap::new();
    for booked in entries {
        let totals = months.entry(booked.month).or_default();
        let amount = i128::from(booked.amount);
        *totals.categories.entry(booked.category).or_default() += amount;
        if booked.corrects.is_some() {
            *totals
                .corrections
                .entry((booked.category, booked.entered_on))
                .or_default() += amount;
        }
        totals.last_entered_on = totals.last_entered_on.max(Some(booked.entered_on));
    }
    months
}

/// `total` minor units divided by `accounts`, rounded to the nearest minor
/// unit, a half up. `None` without accounts or for a negative total, which
/// the ledger's rules exclude.
pub(crate) fn cost_per_account(total: i128, accounts: u64) -> Option<i128> {
    if accounts == 0 || total < 0 {
        return None;
    }
    let accounts = i128::from(accounts);
    // (2t + a) / 2a is t/a rounded, a half up, in whole numbers only.
    total
        .checked_mul(2)?
        .checked_add(accounts)?
        .checked_div(accounts.checked_mul(2)?)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use proptest::prelude::*;

    use super::*;
    use crate::ledger::plan::plan;
    use crate::ledger::{Currency, Entry, EntryId, Note, Sourced};

    #[test]
    fn cost_per_account_rounds_to_the_nearest_minor_unit_a_half_up() {
        assert_eq!(cost_per_account(10, 4), Some(3)); // 2.5
        assert_eq!(cost_per_account(9, 4), Some(2)); // 2.25
        assert_eq!(cost_per_account(11, 4), Some(3)); // 2.75
        assert_eq!(cost_per_account(1, 3), Some(0)); // 0.33
        assert_eq!(cost_per_account(2, 3), Some(1)); // 0.67
        assert_eq!(cost_per_account(0, 3), Some(0));
        assert_eq!(cost_per_account(12, 0), None);
        assert_eq!(cost_per_account(-1, 3), None);
        assert_eq!(cost_per_account(i128::from(i64::MAX), u64::MAX), Some(0));
    }

    const TODAY: &str = "2026-12-17";

    /// One cost, its month and category from small ranges, and the
    /// corrections of it, each a rise or a fall that keeps the running sum
    /// at zero or more.
    fn cost_with_corrections() -> impl Strategy<Value = (u8, u8, i64, Vec<i64>)> {
        (0u8..3, 0u8..6, 1i64..1_000_000)
            .prop_flat_map(|(month, category, amount)| {
                (
                    Just(month),
                    Just(category),
                    Just(amount),
                    prop::collection::vec((any::<bool>(), 1i64..1_000_000), 0..4),
                )
            })
            .prop_map(|(month, category, amount, steps)| {
                // A fall never takes more than all falls together leave,
                // so the sum is never negative in any order of the steps.
                let mut room = amount;
                let corrections = steps
                    .into_iter()
                    .filter_map(|(up, size)| {
                        if up {
                            Some(size)
                        } else {
                            let fall = size.min(room);
                            room -= fall;
                            (fall > 0).then_some(-fall)
                        }
                    })
                    .collect();
                (month, category, amount, corrections)
            })
    }

    /// Costs with their corrections, as sourced entries, each with the
    /// file it goes into: a correction never into an earlier file than its
    /// cost. Then the order of the entries within each file, shuffled.
    fn files() -> impl Strategy<Value = Vec<Vec<Sourced>>> {
        prop::collection::vec(
            (
                cost_with_corrections(),
                0usize..3,
                prop::collection::vec(0usize..3, 4),
            ),
            1..8,
        )
        .prop_flat_map(|costs| {
            let mut files: Vec<Vec<Sourced>> = vec![Vec::new(); 3];
            for (n, ((month, category, amount, corrections), file, later)) in
                costs.into_iter().enumerate()
            {
                let cost = Sourced {
                    place: format!("cost {n}"),
                    entry: Entry::cost(
                        id(&format!("c{n}")),
                        Currency::Eur,
                        Month::parse(&format!("2026-{:02}", 9 + month))
                            .unwrap_or_else(|| panic!("a month")),
                        Category::ALL[usize::from(category)],
                        amount,
                        Note::default(),
                    )
                    .unwrap_or_else(|err| panic!("{err}")),
                };
                files[file].push(cost);
                for (k, amount) in corrections.into_iter().enumerate() {
                    let into = file.max(later[k]);
                    files[into].push(Sourced {
                        place: format!("correction {n}.{k}"),
                        entry: Entry::correction(
                            id(&format!("c{n}.{k}")),
                            Currency::Eur,
                            id(&format!("c{n}")),
                            amount,
                            Note::default(),
                        )
                        .unwrap_or_else(|err| panic!("{err}")),
                    });
                }
            }
            files
                .into_iter()
                .map(|file| Just(file).prop_shuffle())
                .collect::<Vec<_>>()
        })
    }

    fn id(text: &str) -> EntryId {
        EntryId::parse(text).unwrap_or_else(|| panic!("{text}"))
    }

    fn day(text: &str) -> Date {
        ws_core::parse_day(text).unwrap_or_else(|| panic!("{text}"))
    }

    /// The totals by a plain sum of the entries' amounts per month and
    /// category, the model the store's totals must equal.
    fn model(files: &[Vec<Sourced>]) -> BTreeMap<(Month, Category), i128> {
        let costs: BTreeMap<EntryId, (Month, Category)> = files
            .iter()
            .flatten()
            .filter_map(|s| match s.entry.change() {
                crate::ledger::Change::Cost {
                    month, category, ..
                } => Some((s.entry.id().clone(), (*month, *category))),
                crate::ledger::Change::Correction { .. } => None,
            })
            .collect();
        let mut sums = BTreeMap::new();
        for sourced in files.iter().flatten() {
            let (key, amount) = match sourced.entry.change() {
                crate::ledger::Change::Cost {
                    month,
                    category,
                    amount,
                } => ((*month, *category), *amount),
                crate::ledger::Change::Correction { corrects, amount } => {
                    (costs[corrects], *amount)
                }
            };
            *sums.entry(key).or_default() += i128::from(amount);
        }
        sums
    }

    fn flat(totals: &BTreeMap<Month, MonthTotals>) -> BTreeMap<(Month, Category), i128> {
        totals
            .iter()
            .flat_map(|(month, t)| t.categories.iter().map(|(c, n)| ((*month, *c), *n)))
            .collect()
    }

    /// Takes in each file in turn, as the store does, and every file a
    /// second time at the end, which must add nothing.
    fn take_in_all(files: &[Vec<Sourced>]) -> Vec<Booked> {
        let mut ledger: Vec<Booked> = Vec::new();
        for (round, file) in files.iter().chain(files).enumerate() {
            if file.is_empty() {
                continue;
            }
            let plan = plan(&ledger, Some(Currency::Eur), file, day(TODAY))
                .unwrap_or_else(|err| panic!("file {round}: {err:?}"));
            if round >= files.len() {
                assert!(plan.new.is_empty(), "a second take-in added {:?}", plan.new);
            }
            ledger.extend(plan.new);
        }
        ledger
    }

    proptest! {
        #[test]
        fn the_totals_are_the_sums_for_any_split_and_order(files in files()) {
            let ledger = take_in_all(&files);
            let totals = month_totals(&ledger);
            prop_assert_eq!(flat(&totals), model(&files));
            // The total is the sum of the categories, and never negative.
            for month in totals.values() {
                prop_assert_eq!(month.total(), month.categories.values().sum::<i128>());
                prop_assert!(month.categories.values().all(|n| *n >= 0));
            }
            // All in one file, in reverse order, ends the same.
            let mut one: Vec<Sourced> = files.iter().flatten().cloned().collect();
            one.reverse();
            let single = take_in_all(&[one]);
            prop_assert_eq!(month_totals(&single), totals);
        }

        #[test]
        fn the_totals_do_not_depend_on_the_order_of_the_entries(
            files in files(),
            seed in any::<u64>(),
        ) {
            let ledger = take_in_all(&files);
            let mut shuffled = ledger.clone();
            // A deterministic shuffle by the seed.
            shuffled.sort_by_key(|b| {
                let mut h = seed;
                for byte in b.id.as_str().bytes() {
                    h = h.wrapping_mul(31).wrapping_add(u64::from(byte));
                }
                h
            });
            prop_assert_eq!(month_totals(&shuffled), month_totals(&ledger));
        }

        #[test]
        fn corrections_show_in_their_month_and_category(files in files()) {
            let ledger = take_in_all(&files);
            let totals = month_totals(&ledger);
            let corrected: BTreeSet<(Month, Category)> = ledger
                .iter()
                .filter(|b| b.corrects.is_some())
                .map(|b| (b.month, b.category))
                .collect();
            let shown: BTreeSet<(Month, Category)> = totals
                .iter()
                .flat_map(|(m, t)| t.corrections.keys().map(|(c, _)| (*m, *c)))
                .collect();
            prop_assert_eq!(shown, corrected);
            for (month, t) in &totals {
                let sum: i128 = ledger
                    .iter()
                    .filter(|b| b.month == *month && b.corrects.is_some())
                    .map(|b| i128::from(b.amount))
                    .sum();
                prop_assert_eq!(t.corrections.values().sum::<i128>(), sum);
            }
        }
    }
}
