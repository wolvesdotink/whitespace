//! The check of a source's entries against the ledger: what a take-in
//! stores, or every reason it stores nothing. A pure function, so the
//! rules are tested without a database; `store.rs` runs it under the
//! ledger's lock.
//!
//! The rules:
//!
//! - Every entry is in the ledger's currency. A ledger without one takes
//!   the currency of the source's entries, which must agree.
//! - An id names one entry. An entry already in the ledger with the same
//!   values is taken in again as nothing; with other values it is refused,
//!   because an entry cannot change. The same holds for an id twice in one
//!   source.
//! - A cost's month is not after the month of the take-in's day.
//! - A correction names a cost, not a correction, of the same source,
//!   stored or in the same source, in any order. It takes that cost's
//!   month and category.
//! - A cost and its corrections never sum to less than zero.

use std::collections::{BTreeMap, btree_map};

use time::Date;

use super::{
    Category, Change, Currency, Entry, EntryId, MAX_REFUSALS, Month, Note, Refusal, RefusalKind,
    Sourced, format_amount,
};

/// An entry as the ledger holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Booked {
    pub(crate) id: EntryId,
    pub(crate) month: Month,
    pub(crate) category: Category,
    /// Minor units of the ledger's currency.
    pub(crate) amount: i64,
    /// The cost this entry corrects, if it is a correction.
    pub(crate) corrects: Option<EntryId>,
    pub(crate) note: Note,
    /// The UTC day the entry was taken in.
    pub(crate) entered_on: Date,
}

impl Booked {
    /// Whether `self` holds what `other` would hold, apart from the day it
    /// was taken in.
    fn same_as(&self, other: &Self) -> bool {
        (
            &self.id,
            self.month,
            self.category,
            self.amount,
            &self.corrects,
            &self.note,
        ) == (
            &other.id,
            other.month,
            other.category,
            other.amount,
            &other.corrects,
            &other.note,
        )
    }
}

/// What a take-in stores.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Plan {
    /// The ledger's currency after the take-in.
    pub(crate) currency: Currency,
    /// The new entries, costs before corrections, each in the order the
    /// source gave them.
    pub(crate) new: Vec<Booked>,
    /// How many entries the ledger held already, with the same values.
    pub(crate) already: usize,
}

fn refusal(kind: RefusalKind, place: &str, reason: String) -> Refusal {
    Refusal::of(kind, place, reason)
}

/// What a take-in reads of the ledger for one source: not every entry, only
/// what the rules look at.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Stored {
    /// The stored entries whose ids the source names, as an entry or in
    /// `corrects`.
    pub(crate) entries: Vec<Booked>,
    /// For each stored cost the source names in `corrects`, the sum of the
    /// cost and all its stored corrections, in minor units.
    pub(crate) sums: BTreeMap<EntryId, i128>,
}

impl Stored {
    /// What a take-in would read from a ledger of `entries`: all of them,
    /// and the sum of every cost with its corrections. For tests.
    #[cfg(test)]
    pub(crate) fn whole(entries: &[Booked]) -> Self {
        let mut sums: BTreeMap<EntryId, i128> = BTreeMap::new();
        for booked in entries {
            let target = booked.corrects.as_ref().unwrap_or(&booked.id);
            *sums.entry(target.clone()).or_default() += i128::from(booked.amount);
        }
        Self {
            entries: entries.to_vec(),
            sums,
        }
    }
}

/// Checks `entries` against `stored`, what the ledger holds of the same
/// source, and `currency`, the ledger's currency if it has one. `today` is
/// the UTC day of the take-in; its month is the latest a cost may be for.
/// The refusals are the first [`MAX_REFUSALS`] in the order of the source.
pub(crate) fn plan(
    stored: &Stored,
    currency: Option<Currency>,
    entries: &[Sourced],
    today: Date,
) -> Result<Plan, Vec<Refusal>> {
    let mut refusals = Vec::new();
    let Some(currency) = currency.or_else(|| entries.first().map(|e| e.entry.currency())) else {
        return Err(vec![Refusal::new("source", "it holds no entry")]);
    };
    let current = Month::of(today);
    let stored_by_id: BTreeMap<&EntryId, &Booked> = stored
        .entries
        .iter()
        .map(|booked| (&booked.id, booked))
        .collect();

    // The first entry of each id, by its place; a later one with the same
    // values is the same entry, with other values it is refused.
    let mut unique: BTreeMap<&EntryId, &Sourced> = BTreeMap::new();
    let mut order: Vec<&Sourced> = Vec::new();
    for sourced in entries {
        let entry = &sourced.entry;
        if entry.currency() != currency {
            refusals.push(refusal(
                RefusalKind::WrongCurrency,
                &sourced.place,
                format!(
                    "the ledger keeps its amounts in {}, and this entry is in {}. Convert it \
                     at the rate of the payment, and give the original amount in the note",
                    currency.code(),
                    entry.currency().code()
                ),
            ));
            continue;
        }
        match unique.entry(entry.id()) {
            btree_map::Entry::Vacant(slot) => {
                slot.insert(sourced);
                order.push(sourced);
            }
            btree_map::Entry::Occupied(first) => {
                if first.get().entry != *entry {
                    refusals.push(refusal(
                        RefusalKind::DuplicateId,
                        &sourced.place,
                        format!(
                            "the id {} is on {} too, with other values. Give each entry an id \
                             of its own",
                            entry.id().as_str(),
                            first.get().place
                        ),
                    ));
                }
            }
        }
    }

    // Each entry as the ledger would hold it.
    let mut new_costs = Vec::new();
    let mut new_corrections = Vec::new();
    let mut already = 0;
    for sourced in &order {
        let entry = &sourced.entry;
        let booked = match entry.change() {
            Change::Cost {
                month,
                category,
                amount,
            } => {
                if *month > current {
                    refusals.push(refusal(
                        RefusalKind::FutureMonth,
                        &sourced.place,
                        format!(
                            "the month {month} has not begun yet. Enter a cost once its month \
                             has begun"
                        ),
                    ));
                    continue;
                }
                booked(entry, *month, *category, *amount, None, today)
            }
            Change::Correction { corrects, amount } => {
                let target = stored_by_id
                    .get(corrects)
                    .map(|booked| (booked.month, booked.category, booked.corrects.is_some()))
                    .or_else(|| {
                        unique
                            .get(corrects)
                            .map(|other| match other.entry.change() {
                                Change::Cost {
                                    month, category, ..
                                } => (*month, *category, false),
                                Change::Correction { .. } => (current, Category::Other, true),
                            })
                    });
                match target {
                    None => {
                        refusals.push(refusal(
                            RefusalKind::UnknownCorrects,
                            &sourced.place,
                            format!(
                                "it corrects {}, which is no entry of this source, in the \
                                 ledger or in this file",
                                corrects.as_str()
                            ),
                        ));
                        continue;
                    }
                    Some((_, _, true)) => {
                        refusals.push(refusal(
                            RefusalKind::CorrectsCorrection,
                            &sourced.place,
                            format!(
                                "it corrects {}, which is a correction itself. Correct the \
                                 cost that one corrects",
                                corrects.as_str()
                            ),
                        ));
                        continue;
                    }
                    Some((month, category, false)) => booked(
                        entry,
                        month,
                        category,
                        *amount,
                        Some(corrects.clone()),
                        today,
                    ),
                }
            }
        };
        match stored_by_id.get(entry.id()) {
            Some(existing) if existing.same_as(&booked) => already += 1,
            Some(_) => refusals.push(refusal(
                RefusalKind::Conflict,
                &sourced.place,
                format!(
                    "the ledger holds an entry {} with other values. An entry cannot change: \
                     write a correction that names it in corrects",
                    entry.id().as_str()
                ),
            )),
            None if booked.corrects.is_some() => new_corrections.push((sourced, booked)),
            None => new_costs.push((sourced, booked)),
        }
    }

    // A cost and its corrections never sum to less than zero.
    let mut sums: BTreeMap<&EntryId, i128> = stored.sums.iter().map(|(id, n)| (id, *n)).collect();
    for (_, booked) in &new_costs {
        *sums.entry(&booked.id).or_default() += i128::from(booked.amount);
    }
    for (_, booked) in &new_corrections {
        if let Some(target) = &booked.corrects {
            *sums.entry(target).or_default() += i128::from(booked.amount);
        }
    }
    for (sourced, booked) in &new_corrections {
        let Some(target) = &booked.corrects else {
            continue;
        };
        let sum = sums.get(target).copied().unwrap_or_default();
        if sum < 0 {
            refusals.push(refusal(
                RefusalKind::SumBelowZero,
                &sourced.place,
                format!(
                    "with its corrections, {} would sum to {} {}. A cost and its corrections \
                     never sum to less than zero",
                    target.as_str(),
                    format_amount(sum, currency.digits()),
                    currency.code()
                ),
            ));
        }
    }

    if !refusals.is_empty() {
        let place_of = |place: &str| entries.iter().position(|s| s.place == place);
        refusals.sort_by_key(|refusal| place_of(&refusal.place));
        refusals.truncate(MAX_REFUSALS);
        return Err(refusals);
    }
    let new = new_costs
        .into_iter()
        .chain(new_corrections)
        .map(|(_, booked)| booked)
        .collect();
    Ok(Plan {
        currency,
        new,
        already,
    })
}

fn booked(
    entry: &Entry,
    month: Month,
    category: Category,
    amount: i64,
    corrects: Option<EntryId>,
    today: Date,
) -> Booked {
    Booked {
        id: entry.id().clone(),
        month,
        category,
        amount,
        corrects,
        note: entry.note().clone(),
        entered_on: today,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> Date {
        ws_core::parse_day(text).unwrap_or_else(|| panic!("{text}"))
    }

    fn id(text: &str) -> EntryId {
        EntryId::parse(text).unwrap_or_else(|| panic!("{text}"))
    }

    fn month(text: &str) -> Month {
        Month::parse(text).unwrap_or_else(|| panic!("{text}"))
    }

    fn cost(place: &str, name: &str, on: &str, amount: i64) -> Sourced {
        Sourced {
            place: place.to_owned(),
            entry: Entry::cost(
                id(name),
                Currency::Eur,
                month(on),
                Category::Infrastructure,
                amount,
                Note::default(),
            )
            .unwrap_or_else(|err| panic!("{err}")),
        }
    }

    fn correction(place: &str, name: &str, corrects: &str, amount: i64) -> Sourced {
        Sourced {
            place: place.to_owned(),
            entry: Entry::correction(
                id(name),
                Currency::Eur,
                id(corrects),
                amount,
                Note::default(),
            )
            .unwrap_or_else(|err| panic!("{err}")),
        }
    }

    const TODAY: &str = "2026-12-17";

    fn run(stored: &[Booked], entries: &[Sourced]) -> Result<Plan, Vec<Refusal>> {
        plan(
            &Stored::whole(stored),
            Some(Currency::Eur),
            entries,
            day(TODAY),
        )
    }

    fn places(result: Result<Plan, Vec<Refusal>>) -> Vec<String> {
        match result {
            Ok(plan) => panic!("taken in: {plan:?}"),
            Err(refusals) => refusals.into_iter().map(|r| r.place).collect(),
        }
    }

    #[test]
    fn the_same_entries_again_change_nothing() {
        let file = [
            cost("line 1", "a", "2026-11", 100),
            correction("line 2", "b", "a", -40),
        ];
        let first = run(&[], &file).unwrap_or_else(|err| panic!("{err:?}"));
        assert_eq!(first.new.len(), 2);
        let again = run(&first.new, &file).unwrap_or_else(|err| panic!("{err:?}"));
        assert_eq!((again.new.len(), again.already), (0, 2));
    }

    #[test]
    fn a_correction_takes_the_month_and_category_of_its_cost() {
        let file = [
            correction("line 1", "b", "a", -40),
            cost("line 2", "a", "2026-11", 100),
        ];
        let plan = run(&[], &file).unwrap_or_else(|err| panic!("{err:?}"));
        // Costs come first, so the foreign key finds them.
        assert_eq!(plan.new[0].id, id("a"));
        assert_eq!(plan.new[1].corrects, Some(id("a")));
        assert_eq!(plan.new[1].month, month("2026-11"));
        assert_eq!(plan.new[1].category, Category::Infrastructure);
    }

    #[test]
    fn a_changed_entry_is_refused_and_names_its_line() {
        let stored = run(&[], &[cost("line 1", "a", "2026-11", 100)])
            .unwrap_or_else(|err| panic!("{err:?}"))
            .new;
        let file = [
            cost("line 1", "ok", "2026-10", 5),
            cost("line 2", "a", "2026-11", 101),
        ];
        assert_eq!(places(run(&stored, &file)), ["line 2"]);
    }

    #[test]
    fn an_id_twice_with_other_values_is_refused() {
        let file = [
            cost("line 1", "a", "2026-11", 100),
            cost("line 2", "a", "2026-11", 100),
        ];
        let plan = run(&[], &file).unwrap_or_else(|err| panic!("{err:?}"));
        assert_eq!(plan.new.len(), 1);
        let file = [
            cost("line 1", "a", "2026-11", 100),
            cost("line 2", "a", "2026-10", 100),
        ];
        assert_eq!(places(run(&[], &file)), ["line 2"]);
    }

    #[test]
    fn a_month_that_has_not_begun_is_refused() {
        assert!(run(&[], &[cost("line 1", "a", "2026-12", 1)]).is_ok());
        assert_eq!(
            places(run(&[], &[cost("line 1", "a", "2027-01", 1)])),
            ["line 1"]
        );
    }

    #[test]
    fn a_correction_of_nothing_or_of_a_correction_is_refused() {
        // Rises, so that no sum below zero refuses them for another reason.
        let file = [
            cost("line 1", "a", "2026-11", 100),
            correction("line 2", "b", "a", 1),
            correction("line 3", "c", "b", 1),
            correction("line 4", "d", "nothing", 1),
        ];
        assert_eq!(places(run(&[], &file)), ["line 3", "line 4"]);
        // The same with the correction it names in the ledger already.
        let stored = run(&[], &file[..2])
            .unwrap_or_else(|err| panic!("{err:?}"))
            .new;
        assert_eq!(
            places(run(&stored, &[correction("line 1", "c", "b", 1)])),
            ["line 1"]
        );
    }

    #[test]
    fn corrections_never_take_a_cost_below_zero() {
        let file = [
            cost("line 1", "a", "2026-11", 100),
            correction("line 2", "b", "a", -60),
            correction("line 3", "c", "a", -40),
        ];
        let stored = run(&[], &file).unwrap_or_else(|err| panic!("{err:?}")).new;
        assert_eq!(
            places(run(&stored, &[correction("line 1", "d", "a", -1)])),
            ["line 1"]
        );
        // A rise and a fall in one file count together.
        let file = [
            correction("line 1", "d", "a", 5),
            correction("line 2", "e", "a", -5),
        ];
        assert!(run(&stored, &file).is_ok());
    }

    #[test]
    fn every_entry_is_in_the_ledgers_currency() {
        let mut usd = cost("line 2", "b", "2026-11", 1);
        usd.entry = Entry::cost(
            id("b"),
            Currency::Usd,
            month("2026-11"),
            Category::Other,
            1,
            Note::default(),
        )
        .unwrap_or_else(|err| panic!("{err}"));
        let file = [cost("line 1", "a", "2026-11", 1), usd.clone()];
        assert_eq!(places(run(&[], &file)), ["line 2"]);
        // A ledger without a currency takes the first entry's.
        let plan = plan(&Stored::default(), None, &[usd], day(TODAY))
            .unwrap_or_else(|err| panic!("{err:?}"));
        assert_eq!(plan.currency, Currency::Usd);
        assert_eq!(
            places(super::plan(&Stored::default(), None, &[], day(TODAY))),
            ["source"]
        );
    }

    #[test]
    fn at_most_50_refusals_are_named_the_first_ones_of_the_source() {
        let file: Vec<Sourced> = (1..=51)
            .map(|n| cost(&format!("line {n}"), &format!("c{n}"), "2027-01", 1))
            .collect();
        let first: Vec<String> = (1..=50).map(|n| format!("line {n}")).collect();
        assert_eq!(places(run(&[], &file)), first);
    }
}
