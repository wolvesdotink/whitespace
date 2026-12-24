//! The month totals of the ledger, summed from the entries each time they
//! are read, and the cost per account.
//!
//! The database sums the entries of a month per category, kind and the UTC
//! day of their take-in ([`Entered`]); this file adds those sums up to
//! the categories and the month. Sums are commutative, so the totals do not
//! depend on the order of the entries, nor on how they were split over
//! take-ins. The property tests below check that, with corrections, against
//! a plain sum; they also run [`plan`](super::plan::plan) over every split
//! of a set of entries into files and check that the ledger ends the same.

use std::collections::BTreeMap;

use time::Date;

use super::Category;
use super::Month;

/// What an entry is: a cost, or a correction of one.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    serde::Serialize,
    serde::Deserialize,
    utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EntryKind {
    /// A cost.
    Cost,
    /// A correction of a cost.
    Correction,
}

/// The entries of one month, category and kind that take-ins entered on
/// one UTC day, summed: one row of the public read's `entered`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entered {
    pub(crate) month: Month,
    pub(crate) category: Category,
    pub(crate) kind: EntryKind,
    pub(crate) entered_on: Date,
    /// The sum of their amounts, in minor units.
    pub(crate) amount: i128,
    /// How many entries the sum holds.
    pub(crate) entries: u64,
}

/// The totals of one month.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct MonthTotals {
    /// Each category with at least one entry in the month, with the sum of
    /// its entries, corrections included, in minor units.
    pub(crate) categories: BTreeMap<Category, i128>,
    /// Every entry of the month, summed per UTC day it was taken in, kind
    /// and category, in that order: oldest day first. Each value is the
    /// sum in minor units and the number of entries.
    pub(crate) entered: BTreeMap<(Date, EntryKind, Category), (i128, u64)>,
}

impl MonthTotals {
    /// The month's total cost in minor units: the sum of its categories.
    pub(crate) fn total(&self) -> i128 {
        self.categories.values().sum()
    }

    /// The latest UTC day an entry of the month was taken in.
    pub(crate) fn last_entered_on(&self) -> Option<Date> {
        self.entered.keys().next_back().map(|(day, _, _)| *day)
    }
}

/// The totals of every month that has a row in `rows`. Two rows with the
/// same month, category, kind and day add up.
pub(crate) fn month_totals<'a>(
    rows: impl IntoIterator<Item = &'a Entered>,
) -> BTreeMap<Month, MonthTotals> {
    let mut months: BTreeMap<Month, MonthTotals> = BTreeMap::new();
    for row in rows {
        let totals = months.entry(row.month).or_default();
        *totals.categories.entry(row.category).or_default() += row.amount;
        let (amount, entries) = totals
            .entered
            .entry((row.entered_on, row.kind, row.category))
            .or_default();
        *amount += row.amount;
        *entries = entries.saturating_add(row.entries);
    }
    months
}

/// `total` minor units divided by `accounts`, rounded to the nearest minor
/// unit, a half up. `None` without accounts.
pub(crate) fn cost_per_account(total: u128, accounts: u64) -> Option<u128> {
    if accounts == 0 {
        return None;
    }
    let accounts = u128::from(accounts);
    // (2t + a) / 2a is t/a rounded, a half up, in whole numbers only.
    total
        .checked_mul(2)?
        .checked_add(accounts)?
        .checked_div(accounts.checked_mul(2)?)
}

/// The fewest accounts a share may count on either side, unless it is none:
/// fewer could point at a person. The transparency report of the moderation
/// module leaves out the same small numbers.
const FEWEST_SHOWN: u64 = 5;

/// The share `with_node` of `accounts` in hundredths of a percent, rounded up
/// so that some never read as none. `None` without accounts, and when fewer
/// than five accounts are the share or the rest.
pub(crate) fn node_share(with_node: u64, accounts: u64) -> Option<u16> {
    let shown = |count| count == 0 || count >= FEWEST_SHOWN;
    if !shown(with_node) || !shown(accounts.checked_sub(with_node)?) {
        return None;
    }
    let part = u128::from(with_node).checked_mul(10_000)?;
    let share = part
        .checked_add(u128::from(accounts.checked_sub(1)?))?
        .checked_div(u128::from(accounts))?;
    u16::try_from(share).ok()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use proptest::prelude::*;

    use super::*;
    use crate::ledger::plan::{Booked, Stored, plan};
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
        assert_eq!(cost_per_account(u128::from(u64::MAX), u64::MAX), Some(1));
        assert_eq!(
            cost_per_account(u128::from(i64::MAX.unsigned_abs()), u64::MAX),
            Some(0)
        );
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

    #[test]
    fn a_share_that_few_accounts_make_up_is_left_out() {
        for (with_node, accounts, share) in [
            (0, 0, None),
            (0, 3, None),
            (0, 12, Some(0)),
            (1, 1000, None),
            (4, 1000, None),
            (5, 1000, Some(50)),
            (5, 12, Some(4167)), // 41.666
            (5, 1_000_000, Some(1)),
            (8, 12, None),
            (7, 12, Some(5834)), // 58.333
            (12, 12, Some(10_000)),
        ] {
            assert_eq!(
                node_share(with_node, accounts),
                share,
                "{with_node}/{accounts}"
            );
        }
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
    /// second time at the end, which must add nothing. Take-in `n` comes
    /// `days[n % days.len()]` days after the one before it (files may share
    /// a day), starting on [`TODAY`]. The days never go back, because the
    /// store's never do: it takes no day before the latest one the ledger
    /// holds.
    fn take_in_all(files: &[Vec<Sourced>], days: &[u8]) -> Vec<Booked> {
        let mut ledger: Vec<Booked> = Vec::new();
        let mut on = day(TODAY);
        for (round, file) in files.iter().chain(files).enumerate() {
            let later = days
                .get(round.checked_rem(days.len()).unwrap_or_default())
                .copied()
                .unwrap_or_default();
            on += time::Duration::days(i64::from(later));
            if file.is_empty() {
                continue;
            }
            let plan = plan(&Stored::whole(&ledger), Some(Currency::Eur), file, on)
                .unwrap_or_else(|err| panic!("file {round}: {err:?}"));
            if round >= files.len() {
                assert!(plan.new.is_empty(), "a second take-in added {:?}", plan.new);
            }
            ledger.extend(plan.new);
        }
        ledger
    }

    fn kind(booked: &Booked) -> EntryKind {
        if booked.corrects.is_some() {
            EntryKind::Correction
        } else {
            EntryKind::Cost
        }
    }

    /// The rows the database reads: the entries summed per month,
    /// category, kind and day.
    fn grouped(ledger: &[Booked]) -> Vec<Entered> {
        let mut sums: BTreeMap<(Month, Category, EntryKind, Date), (i128, u64)> = BTreeMap::new();
        for booked in ledger {
            let (amount, entries) = sums
                .entry((
                    booked.month,
                    booked.category,
                    kind(booked),
                    booked.entered_on,
                ))
                .or_default();
            *amount += i128::from(booked.amount);
            *entries += 1;
        }
        sums.into_iter()
            .map(
                |((month, category, kind, entered_on), (amount, entries))| Entered {
                    month,
                    category,
                    kind,
                    entered_on,
                    amount,
                    entries,
                },
            )
            .collect()
    }

    /// Each entry as a row of its own.
    fn single_rows(ledger: &[Booked]) -> Vec<Entered> {
        ledger
            .iter()
            .map(|booked| Entered {
                month: booked.month,
                category: booked.category,
                kind: kind(booked),
                entered_on: booked.entered_on,
                amount: i128::from(booked.amount),
                entries: 1,
            })
            .collect()
    }

    /// A deterministic shuffle of `items` by `seed`.
    fn shuffle<T>(items: &mut [T], seed: u64) {
        let mut state = seed | 1;
        for n in (1..items.len()).rev() {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let bound = u64::try_from(n + 1).unwrap_or(u64::MAX);
            let k = usize::try_from(state % bound).unwrap_or_default();
            items.swap(n, k);
        }
    }

    proptest! {
        #[test]
        fn the_totals_are_the_sums_of_entered_for_any_split_and_order(
            files in files(),
            days in prop::collection::vec(0u8..3, 3),
        ) {
            let ledger = take_in_all(&files, &days);
            let totals = month_totals(&grouped(&ledger));
            prop_assert_eq!(flat(&totals), model(&files));
            for (month, t) in &totals {
                // The total is the sum of the categories, and never negative.
                prop_assert_eq!(t.total(), t.categories.values().sum::<i128>());
                prop_assert!(t.categories.values().all(|n| *n >= 0));
                // The total and each category are the sums of `entered`.
                prop_assert_eq!(t.total(), t.entered.values().map(|(n, _)| n).sum::<i128>());
                for (category, sum) in &t.categories {
                    let of_category: i128 = t
                        .entered
                        .iter()
                        .filter(|((_, _, c), _)| c == category)
                        .map(|(_, (n, _))| n)
                        .sum();
                    prop_assert_eq!(*sum, of_category);
                }
                // `entered` counts every entry of the month once.
                let count = ledger.iter().filter(|b| b.month == *month).count();
                prop_assert_eq!(
                    t.entered.values().map(|(_, n)| *n).sum::<u64>(),
                    u64::try_from(count).unwrap_or_default()
                );
            }
            // All in one file, in reverse order, ends with the same sums.
            let mut one: Vec<Sourced> = files.iter().flatten().cloned().collect();
            one.reverse();
            let single = take_in_all(&[one], &[0]);
            prop_assert_eq!(flat(&month_totals(&grouped(&single))), flat(&totals));
        }

        #[test]
        fn the_totals_do_not_depend_on_the_order_or_split_of_the_rows(
            files in files(),
            days in prop::collection::vec(0u8..3, 3),
            seed in any::<u64>(),
        ) {
            let ledger = take_in_all(&files, &days);
            let totals = month_totals(&grouped(&ledger));
            let mut rows = grouped(&ledger);
            shuffle(&mut rows, seed);
            prop_assert_eq!(&month_totals(&rows), &totals);
            // One row per entry, in any order, sums to the same rows.
            let mut singles = single_rows(&ledger);
            shuffle(&mut singles, seed);
            prop_assert_eq!(&month_totals(&singles), &totals);
        }

        #[test]
        fn every_entry_shows_in_entered_on_its_day(
            files in files(),
            days in prop::collection::vec(0u8..3, 3),
        ) {
            let ledger = take_in_all(&files, &days);
            let totals = month_totals(&grouped(&ledger));
            for (month, t) in &totals {
                let of_month: Vec<&Booked> = ledger.iter().filter(|b| b.month == *month).collect();
                let keys: BTreeSet<(Date, EntryKind, Category)> = of_month
                    .iter()
                    .map(|b| (b.entered_on, kind(b), b.category))
                    .collect();
                prop_assert_eq!(t.entered.keys().copied().collect::<BTreeSet<_>>(), keys);
                for ((on, k, category), (sum, entries)) in &t.entered {
                    let these: Vec<&&Booked> = of_month
                        .iter()
                        .filter(|b| b.entered_on == *on && kind(b) == *k && b.category == *category)
                        .collect();
                    prop_assert_eq!(*sum, these.iter().map(|b| i128::from(b.amount)).sum::<i128>());
                    prop_assert_eq!(*entries, u64::try_from(these.len()).unwrap_or_default());
                }
                prop_assert_eq!(
                    t.last_entered_on(),
                    of_month.iter().map(|b| b.entered_on).max()
                );
            }
        }
    }
}
