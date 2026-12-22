//! The cost ledger: what the platform paid, as entries with a month, a
//! category, an amount in minor units of the ledger's one currency, and the
//! source the entry came from.
//!
//! # Owners
//!
//! The table `costs.ledger_entries` owns every entry. An entry never
//! changes and never goes: triggers refuse both to every statement of the
//! hub, and a mistake is
//! corrected by a later entry that names it in `corrects` and carries the
//! difference. A correction takes the month and the category of the entry
//! it corrects; a foreign key over the four columns holds the copy equal,
//! so it cannot drift. The table `costs.ledger_currency` owns the
//! currency: the first entry taken in sets it, and it never changes.
//!
//! The month totals are not stored. Each read has the database sum the
//! entries per month, category, kind and day, and [`totals`] adds those
//! sums up, so a new entry shows in the next read and nothing can disagree
//! with the entries.
//!
//! Sources hand in entries through [`CostSource`]. The first one is the
//! operator's file of manual entries, [`ManualFile`].

mod manual;
mod new_entry;
pub(crate) mod plan;
pub(crate) mod store;
pub(crate) mod totals;

use std::fmt;
use std::future::Future;
use std::pin::Pin;

use time::Date;

pub use manual::{MAX_FILE_BYTES, ManualFile};
pub(crate) use new_entry::NewEntry;

/// The largest amount of one entry, in minor units, either way: 10^12, ten
/// billion units of the currency. It keeps every sum of the ledger far
/// inside `i64` and `i128`, and no invoice of this platform comes near it.
pub(crate) const MAX_ENTRY_AMOUNT: i64 = 1_000_000_000_000;

/// The longest note, in characters.
pub(crate) const MAX_NOTE_CHARS: usize = 500;

/// The longest entry id, in bytes.
pub(crate) const MAX_ID_BYTES: usize = 64;

/// The most refusals one take-in lists. The rest of the source is still
/// checked, but an operator who sees 50 needs to look at the file anyway.
pub(crate) const MAX_REFUSALS: usize = 50;

/// A calendar month, from 0001-01 to 9999-12.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Month {
    year: u16,
    month: u8,
}

impl Month {
    /// The month written as `YYYY-MM`, or `None`.
    pub fn parse(text: &str) -> Option<Self> {
        let bytes = text.as_bytes();
        if bytes.len() != 7 || bytes.get(4) != Some(&b'-') {
            return None;
        }
        let number = |range: std::ops::Range<usize>| -> Option<u16> {
            bytes.get(range)?.iter().try_fold(0u16, |n, &digit| {
                let value = u16::try_from(char::from(digit).to_digit(10)?).ok()?;
                n.checked_mul(10)?.checked_add(value)
            })
        };
        let year = number(0..4)?;
        let month = u8::try_from(number(5..7)?).ok()?;
        Self::new(year, month)
    }

    fn new(year: u16, month: u8) -> Option<Self> {
        ((1..=9999).contains(&year) && (1..=12).contains(&month)).then_some(Self { year, month })
    }

    /// The month of `day`. A day outside the years 1 to 9999 gives the
    /// nearest month inside them.
    pub fn of(day: Date) -> Self {
        let year = u16::try_from(day.year().clamp(1, 9999)).unwrap_or(1);
        Self {
            year,
            month: u8::from(day.month()),
        }
    }

    /// The first day of the month.
    pub fn first_day(self) -> Date {
        time::Month::try_from(self.month)
            .ok()
            .and_then(|month| Date::from_calendar_date(i32::from(self.year), month, 1).ok())
            .unwrap_or(Date::MIN)
    }

    /// The month before this one, or `None` before 0001-01.
    pub fn previous(self) -> Option<Self> {
        match self.month {
            1 => Self::new(self.year.checked_sub(1)?, 12),
            month => Self::new(self.year, month - 1),
        }
    }
}

impl fmt::Display for Month {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}", self.year, self.month)
    }
}

/// What a cost was for. A closed set: the plan names salaries and the
/// comment review server as their own lines.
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
pub enum Category {
    /// Servers, storage, bandwidth and the other running costs of the hub,
    /// apart from the comment review server.
    Infrastructure,
    /// The server that runs the comment reviewer, its own line by the plan.
    CommentReview,
    /// Fees of payment processing, such as Stripe's.
    PaymentFees,
    /// Fees of the app stores.
    AppStoreFees,
    /// Salaries, with what the employer pays on top of them.
    Salaries,
    /// Everything else, such as legal and tax advice or domains.
    Other,
}

impl Category {
    /// Every category, in the order the public read lists them.
    pub const ALL: [Self; 6] = [
        Self::Infrastructure,
        Self::CommentReview,
        Self::PaymentFees,
        Self::AppStoreFees,
        Self::Salaries,
        Self::Other,
    ];

    /// The name of the category in files, the database and the API.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Infrastructure => "infrastructure",
            Self::CommentReview => "comment_review",
            Self::PaymentFees => "payment_fees",
            Self::AppStoreFees => "app_store_fees",
            Self::Salaries => "salaries",
            Self::Other => "other",
        }
    }

    /// The category named `text`, or `None`.
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|category| category.as_str() == text)
    }
}

/// The currency of the ledger. A closed set of currencies with two minor
/// digits; adding one is a line here and in the migration's check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Currency {
    /// Euro.
    Eur,
    /// US dollar.
    Usd,
    /// Pound sterling.
    Gbp,
    /// Swiss franc.
    Chf,
}

impl Currency {
    /// Every currency the ledger can be kept in.
    pub const ALL: [Self; 4] = [Self::Eur, Self::Usd, Self::Gbp, Self::Chf];

    /// The ISO 4217 code.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Eur => "EUR",
            Self::Usd => "USD",
            Self::Gbp => "GBP",
            Self::Chf => "CHF",
        }
    }

    /// How many digits follow the point: a unit is 10^digits minor units.
    pub const fn digits(self) -> u32 {
        match self {
            Self::Eur | Self::Usd | Self::Gbp | Self::Chf => 2,
        }
    }

    /// The currency with the code `text`, or `None`.
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|currency| currency.code() == text)
    }
}

/// An entry's id, unique within its source: 1 to 64 bytes of ASCII
/// letters, digits, `.`, `_`, `:` and `-`. The source chooses it; for a
/// manual entry the operator does.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntryId(String);

impl EntryId {
    /// The id `text`, or `None` if it breaks the rule above.
    pub fn parse(text: &str) -> Option<Self> {
        let fits = !text.is_empty()
            && text.len() <= MAX_ID_BYTES
            && text
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'));
        fits.then(|| Self(text.to_owned()))
    }

    /// The id as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A private note to an entry: at most 500 characters, no control
/// characters. The public read never serves it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Note(String);

impl Note {
    /// The note `text`, or `None` if it breaks the rule above.
    pub fn parse(text: &str) -> Option<Self> {
        let fits = text.chars().count() <= MAX_NOTE_CHARS && !text.chars().any(char::is_control);
        fits.then(|| Self(text.to_owned()))
    }

    /// The note as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What an entry does to the ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// A cost: what the platform paid for `category` in `month`.
    Cost {
        /// The month the cost belongs to.
        month: Month,
        /// What it was for.
        category: Category,
        /// Minor units, from 1 to 10^12.
        amount: i64,
    },
    /// A correction of the cost `corrects`, in its month and category, by
    /// `amount` minor units, which is not zero and may be negative.
    Correction {
        /// The id of the corrected cost, of the same source.
        corrects: EntryId,
        /// The difference, in minor units.
        amount: i64,
    },
}

/// An entry a source hands in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    id: EntryId,
    currency: Currency,
    change: Change,
    note: Note,
}

impl Entry {
    /// A cost of `amount` minor units, which must be from 1 to
    /// 10^12.
    ///
    /// # Errors
    ///
    /// Why the amount is refused.
    pub fn cost(
        id: EntryId,
        currency: Currency,
        month: Month,
        category: Category,
        amount: i64,
        note: Note,
    ) -> Result<Self, &'static str> {
        if !(1..=MAX_ENTRY_AMOUNT).contains(&amount) {
            return Err("a cost is more than zero and at most 10^12 minor units");
        }
        Ok(Self {
            id,
            currency,
            change: Change::Cost {
                month,
                category,
                amount,
            },
            note,
        })
    }

    /// A correction of `corrects` by `amount` minor units, which must not
    /// be zero and at most 10^12 either way.
    ///
    /// # Errors
    ///
    /// Why the amount is refused.
    pub fn correction(
        id: EntryId,
        currency: Currency,
        corrects: EntryId,
        amount: i64,
        note: Note,
    ) -> Result<Self, &'static str> {
        if amount == 0 || amount.unsigned_abs() > MAX_ENTRY_AMOUNT.unsigned_abs() {
            return Err("a correction is not zero and at most 10^12 minor units either way");
        }
        Ok(Self {
            id,
            currency,
            change: Change::Correction { corrects, amount },
            note,
        })
    }

    /// The id.
    pub fn id(&self) -> &EntryId {
        &self.id
    }

    /// The currency the source states for the amount.
    pub fn currency(&self) -> Currency {
        self.currency
    }

    /// What the entry does.
    pub fn change(&self) -> &Change {
        &self.change
    }

    /// The private note.
    pub fn note(&self) -> &Note {
        &self.note
    }
}

/// An entry with the place in its source it came from, such as `line 3`,
/// which a refusal names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sourced {
    /// Where in the source the entry is, for messages.
    pub place: String,
    /// The entry.
    pub entry: Entry,
}

/// What kind of rule a refusal is about. The route matches on this
/// exhaustively; the reason is prose for the operator's file output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusalKind {
    /// The entry is in a currency the ledger does not keep.
    WrongCurrency,
    /// The same id appears in the source with other values.
    DuplicateId,
    /// The month has not begun yet.
    FutureMonth,
    /// The correction names an entry that is not in the ledger or the source.
    UnknownCorrects,
    /// The correction names another correction, not a cost.
    CorrectsCorrection,
    /// The ledger holds an entry with this id and other values.
    Conflict,
    /// A cost and its corrections would sum to less than zero.
    SumBelowZero,
    /// The source as a whole, such as an empty file.
    Source,
}

/// Why one entry, or the source as a whole, was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// Where in the source, such as `line 3`, or `file` for the whole.
    pub place: String,
    /// What is wrong and what to write instead.
    pub reason: String,
    /// Which rule was broken, so a route can match on it.
    pub kind: RefusalKind,
}

impl Refusal {
    /// A refusal at `place` for `reason`.
    pub fn new(place: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            place: place.into(),
            reason: reason.into(),
            kind: RefusalKind::Source,
        }
    }

    /// A refusal at `place` for `reason` of `kind`.
    pub fn of(kind: RefusalKind, place: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            place: place.into(),
            reason: reason.into(),
            kind,
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.place, self.reason)
    }
}

/// Where entries come from. Each source has its own ids, and a correction
/// corrects an entry of its own source. A new source adds a variant here
/// and to the migration's check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    /// The operator's file of manual entries.
    Manual,
}

impl Source {
    /// The name stored with each entry.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
        }
    }
}

/// What [`CostSource::entries`] returns.
pub type SourceFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Vec<Sourced>, Vec<Refusal>>> + Send + 'a>>;

/// A source of ledger entries: the operator's file today; cloud invoices,
/// Stripe and the app stores later. A source reads its entries, async so
/// that one can fetch them from a service; [`take_in`](crate::take_in)
/// checks them against the ledger and stores all of them or none.
///
/// A source must give each entry the same id every time it hands it in,
/// so that taking the same entries in again changes nothing.
pub trait CostSource: Send + Sync {
    /// Which source this is.
    fn source(&self) -> Source;

    /// The entries, or why they could not be read.
    fn entries(&self) -> SourceFuture<'_>;
}

/// `minor` minor units written as a decimal with `digits` digits after the
/// point, such as `-12.50`.
pub fn format_amount(minor: i128, digits: u32) -> String {
    let scale = 10i128.checked_pow(digits).unwrap_or(1);
    let sign = if minor < 0 { "-" } else { "" };
    let abs = minor.unsigned_abs();
    let scale = scale.unsigned_abs();
    if digits == 0 {
        return format!("{sign}{abs}");
    }
    format!(
        "{sign}{}.{:0width$}",
        abs / scale,
        abs % scale,
        width = usize::try_from(digits).unwrap_or(0)
    )
}

/// The amount `text`, a decimal with exactly `digits` digits after the
/// point and an optional leading `-`, in minor units, within
/// 10^12 either way.
///
/// # Errors
///
/// What is wrong, for the operator.
pub fn parse_amount(text: &str, digits: u32) -> Result<i64, &'static str> {
    const SHAPE: &str = "an amount is a decimal with exactly the currency's digits after the \
                         point, such as 12.50 or -3.00";
    let (negative, rest) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (units, fraction) = rest.split_once('.').ok_or(SHAPE)?;
    let digits_ok = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    if !digits_ok(units)
        || !digits_ok(fraction)
        || u32::try_from(fraction.len()).ok() != Some(digits)
        || units.len() > 13
    {
        return Err(SHAPE);
    }
    let parse = |part: &str| part.parse::<i64>().map_err(|_| SHAPE);
    let scale = 10i64.checked_pow(digits).ok_or(SHAPE)?;
    let minor = parse(units)?
        .checked_mul(scale)
        .and_then(|units| units.checked_add(parse(fraction).ok()?))
        .filter(|minor| *minor <= MAX_ENTRY_AMOUNT)
        .ok_or("an amount is at most 10^12 minor units either way")?;
    Ok(if negative { -minor } else { minor })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_month_is_written_yyyy_mm() {
        let month = Month::parse("2026-11").unwrap_or_else(|| panic!("a month"));
        assert_eq!(month.to_string(), "2026-11");
        assert_eq!(
            month.first_day(),
            ws_core::parse_day("2026-11-01").unwrap_or(Date::MIN)
        );
        assert_eq!(
            month.previous().map(|m| m.to_string()).as_deref(),
            Some("2026-10")
        );
        let january = Month::parse("2027-01").unwrap_or_else(|| panic!("a month"));
        assert_eq!(
            january.previous(),
            Some(Month {
                year: 2026,
                month: 12
            })
        );
        for bad in [
            "2026-13", "2026-00", "0000-01", "2026-1", "2026-011", "2026/11", "+026-11", "",
        ] {
            assert_eq!(Month::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn amounts_have_exactly_the_currencys_digits() {
        assert_eq!(parse_amount("12.50", 2), Ok(1250));
        assert_eq!(parse_amount("-0.01", 2), Ok(-1));
        assert_eq!(parse_amount("10000000000.00", 2), Ok(MAX_ENTRY_AMOUNT));
        for bad in [
            "12.5",
            "12",
            "12.500",
            ".50",
            "12.",
            "1,50",
            "+1.00",
            "1e2.00",
            " 1.00",
            "--1.00",
            "10000000000.01",
            "99999999999999.00",
        ] {
            assert!(parse_amount(bad, 2).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_amount_is_written_with_the_currencys_digits() {
        assert_eq!(format_amount(1250, 2), "12.50");
        assert_eq!(format_amount(-5, 2), "-0.05");
        assert_eq!(format_amount(0, 2), "0.00");
        assert_eq!(format_amount(7, 0), "7");
    }

    #[test]
    fn a_category_has_one_name_in_files_and_in_json() {
        for category in Category::ALL {
            assert_eq!(
                serde_json::to_value(category).ok(),
                Some(serde_json::Value::from(category.as_str()))
            );
            assert_eq!(Category::parse(category.as_str()), Some(category));
        }
    }

    #[test]
    fn ids_and_notes_keep_to_their_rules() {
        assert!(EntryId::parse("2026-11.hetzner:R-1_a").is_some());
        for bad in ["", "a b", "ä", &"x".repeat(65)] {
            assert!(EntryId::parse(bad).is_none(), "{bad}");
        }
        assert!(Note::parse(&"ü".repeat(500)).is_some());
        assert!(Note::parse(&"ü".repeat(501)).is_none());
        assert!(Note::parse("two\nlines").is_none());
    }

    #[test]
    fn a_cost_is_positive_and_a_correction_not_zero() {
        let id = || EntryId::parse("a").unwrap_or_else(|| panic!("an id"));
        let month = Month::parse("2026-11").unwrap_or_else(|| panic!("a month"));
        let cost = |amount| {
            Entry::cost(
                id(),
                Currency::Eur,
                month,
                Category::Other,
                amount,
                Note::default(),
            )
        };
        assert!(cost(1).is_ok());
        assert!(cost(MAX_ENTRY_AMOUNT).is_ok());
        for bad in [0, -1, MAX_ENTRY_AMOUNT + 1] {
            assert!(cost(bad).is_err(), "{bad}");
        }
        let correction =
            |amount| Entry::correction(id(), Currency::Eur, id(), amount, Note::default());
        assert!(correction(-MAX_ENTRY_AMOUNT).is_ok());
        assert!(correction(0).is_err());
        assert!(correction(MAX_ENTRY_AMOUNT + 1).is_err());
    }
}
