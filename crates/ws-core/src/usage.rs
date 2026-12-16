//! Usage events: what a source of cost reports to the costs module.
//!
//! A source of cost, such as the hub's storage provider or, later, the
//! media pipeline, publishes [`UsageRecorded`] through the outbox, and the
//! costs module adds it to its totals per account and per day. The event
//! lives here so that a source never depends on the costs module, as
//! [`AccountDeleted`](crate::AccountDeleted) lives here for the identity
//! module.
//!
//! # What an event may hold
//!
//! Principle 3 of `docs/PLAN.md`: nothing links a viewer to what they
//! viewed. An entry names the account that is charged for a resource,
//! which is an account that keeps it, never the account or device that
//! asked for it, and a UTC day, never a time of day. An entry carries the
//! total of one metering interval, which can be the bytes of a single
//! request.
//!
//! # Amounts
//!
//! Amounts are whole numbers of the unit of their [`UsageKind`], written as
//! decimal strings, so that a total above 2^53 reaches a JavaScript reader
//! unchanged and a total above 2^64 fits. A reader takes them as `u128`.

use serde::{Deserialize, Serialize};
use time::{Date, Month, OffsetDateTime};
use ws_protocol::{AccountId, UnixTime};

use crate::Event;

/// The most entries one event holds, account entries and platform entries
/// together. [`UsageRecorded::batches`] splits larger reports.
pub const MAX_USAGE_ENTRIES: usize = 500;

/// What an amount counts. Each kind has one unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageKind {
    /// Bytes kept, integrated over time: one byte kept for one second is
    /// one byte-second. A day of 1 GB kept is 86,400 GB-seconds. A price
    /// per GB-month converts by the seconds of the month.
    StoredByteSeconds,
    /// Bytes the provider handed to readers' connections, counted per
    /// chunk; a download that ends early counts the chunks handed out
    /// before it ended.
    ServedBytes,
    /// Milliseconds of worker time spent transcoding media. No source
    /// reports it yet; the video pipeline will.
    TranscodeMilliseconds,
}

impl UsageKind {
    /// Every kind, in a fixed order.
    pub const ALL: [Self; 3] = [
        Self::StoredByteSeconds,
        Self::ServedBytes,
        Self::TranscodeMilliseconds,
    ];

    /// The kind as it is written in events and stored.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::StoredByteSeconds => "stored_byte_seconds",
            Self::ServedBytes => "served_bytes",
            Self::TranscodeMilliseconds => "transcode_milliseconds",
        }
    }

    /// The kind written as `text`, if there is one.
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == text)
    }
}

/// An amount charged to one account on one day.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageEntry {
    /// The account charged, as 32 lowercase hex digits: the account that
    /// keeps the resource, never the one that asked for it.
    pub account: String,
    /// The UTC day, as `YYYY-MM-DD`.
    pub day: String,
    /// What the amount counts.
    pub kind: UsageKind,
    /// The amount, a whole number in decimal digits.
    pub amount: String,
}

impl UsageEntry {
    /// The entry for `amount` of `kind` charged to `account` on `day`.
    pub fn new(account: &AccountId, day: Date, kind: UsageKind, amount: u128) -> Self {
        Self {
            account: hex(account.as_bytes()),
            day: format_day(day),
            kind,
            amount: amount.to_string(),
        }
    }

    /// The account, day and amount, or `None` if one of them does not
    /// parse.
    pub fn parts(&self) -> Option<(AccountId, Date, UsageKind, u128)> {
        Some((
            parse_account(&self.account)?,
            parse_day(&self.day)?,
            self.kind,
            parse_amount(&self.amount)?,
        ))
    }
}

/// An amount of the whole platform on one day. It names no account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformEntry {
    /// The UTC day, as `YYYY-MM-DD`.
    pub day: String,
    /// What the amount counts.
    pub kind: UsageKind,
    /// The amount, a whole number in decimal digits.
    pub amount: String,
}

impl PlatformEntry {
    /// The entry for `amount` of `kind` on `day`.
    pub fn new(day: Date, kind: UsageKind, amount: u128) -> Self {
        Self {
            day: format_day(day),
            kind,
            amount: amount.to_string(),
        }
    }

    /// The day and amount, or `None` if one of them does not parse.
    pub fn parts(&self) -> Option<(Date, UsageKind, u128)> {
        Some((
            parse_day(&self.day)?,
            self.kind,
            parse_amount(&self.amount)?,
        ))
    }
}

/// `usage.recorded`: a source of cost measured usage. The costs module
/// adds every entry to its totals, once per event id.
///
/// The per-account entries and the platform entries are separate counts:
/// an object that two accounts keep is charged to both, and counted once
/// in the platform entry. See the costs module README.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageRecorded {
    /// Where the usage was measured, such as `hosted_storage`. For logs and
    /// for later sources; the totals do not depend on it.
    pub source: String,
    /// Amounts charged to accounts.
    pub entries: Vec<UsageEntry>,
    /// Amounts of the platform as a whole.
    pub platform: Vec<PlatformEntry>,
}

impl UsageRecorded {
    /// `entries` and `platform` of `source`, split into events of at most
    /// [`MAX_USAGE_ENTRIES`] entries each. The platform entries come in the
    /// first events. No event is empty, so a report without entries gives
    /// none.
    pub fn batches(
        source: &str,
        entries: Vec<UsageEntry>,
        platform: Vec<PlatformEntry>,
    ) -> Vec<Self> {
        let mut events = Vec::new();
        let mut current = Self {
            source: source.to_owned(),
            entries: Vec::new(),
            platform: Vec::new(),
        };
        let full = |event: &Self| {
            event.entries.len().saturating_add(event.platform.len()) >= MAX_USAGE_ENTRIES
        };
        for entry in platform {
            if full(&current) {
                let next = current.empty_like();
                events.push(std::mem::replace(&mut current, next));
            }
            current.platform.push(entry);
        }
        for entry in entries {
            if full(&current) {
                let next = current.empty_like();
                events.push(std::mem::replace(&mut current, next));
            }
            current.entries.push(entry);
        }
        if !current.entries.is_empty() || !current.platform.is_empty() {
            events.push(current);
        }
        events
    }

    fn empty_like(&self) -> Self {
        Self {
            source: self.source.clone(),
            entries: Vec::new(),
            platform: Vec::new(),
        }
    }
}

impl Event for UsageRecorded {
    const TOPIC: &'static str = "usage.recorded";

    fn accounts(&self) -> Vec<AccountId> {
        let mut accounts: Vec<AccountId> = self
            .entries
            .iter()
            .filter_map(|entry| parse_account(&entry.account))
            .collect();
        accounts.sort_unstable_by_key(|account| *account.as_bytes());
        accounts.dedup();
        accounts
    }
}

/// The UTC day of `time`. A time past the last day `time` can represent
/// gives that last day.
pub fn day_of(time: UnixTime) -> Date {
    i64::try_from(time.as_secs())
        .ok()
        .and_then(|secs| OffsetDateTime::from_unix_timestamp(secs).ok())
        .map_or(Date::MAX, OffsetDateTime::date)
}

/// The first second of `day`, UTC.
pub fn day_start(day: Date) -> UnixTime {
    let secs = day.midnight().assume_utc().unix_timestamp();
    UnixTime::from_secs(u64::try_from(secs).unwrap_or(0))
}

/// `day` as `YYYY-MM-DD`.
pub fn format_day(day: Date) -> String {
    format!(
        "{:04}-{:02}-{:02}",
        day.year(),
        u8::from(day.month()),
        day.day()
    )
}

/// A day written as `YYYY-MM-DD`, with a year from 0000 to 9999, or `None`.
pub fn parse_day(text: &str) -> Option<Date> {
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes.get(4) != Some(&b'-') || bytes.get(7) != Some(&b'-') {
        return None;
    }
    let number = |range: std::ops::Range<usize>| -> Option<u32> {
        bytes.get(range)?.iter().try_fold(0u32, |n, &digit| {
            let value = char::from(digit).to_digit(10)?;
            n.checked_mul(10)?.checked_add(value)
        })
    };
    let year = i32::try_from(number(0..4)?).ok()?;
    let month = Month::try_from(u8::try_from(number(5..7)?).ok()?).ok()?;
    let day = u8::try_from(number(8..10)?).ok()?;
    Date::from_calendar_date(year, month, day).ok()
}

/// A whole number in decimal digits, at most 39 of them, that fits in a
/// `u128`.
pub fn parse_amount(text: &str) -> Option<u128> {
    if text.is_empty() || text.len() > 39 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// An account id written as 32 lowercase hex digits, or `None`.
pub(crate) fn parse_account(text: &str) -> Option<AccountId> {
    let bytes = text.as_bytes();
    if bytes.len() != 32 {
        return None;
    }
    let digit = |c: u8| match c {
        b'0'..=b'9' | b'a'..=b'f' => char::from(c)
            .to_digit(16)
            .and_then(|d| u8::try_from(d).ok()),
        _ => None,
    };
    let mut out = [0u8; 16];
    let (pairs, _) = bytes.as_chunks::<2>();
    for (byte, [high, low]) in out.iter_mut().zip(pairs) {
        *byte = digit(*high)? << 4 | digit(*low)?;
    }
    Some(AccountId::from_bytes(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_round_trip_and_parsing_is_strict() {
        let day = day_of(UnixTime::from_secs(1_765_843_200 + 86_399));
        assert_eq!(format_day(day), "2025-12-16");
        assert_eq!(parse_day("2025-12-16"), Some(day));
        assert_eq!(day_start(day), UnixTime::from_secs(1_765_843_200));
        assert_eq!(format_day(day_of(UnixTime::from_secs(0))), "1970-01-01");
        for bad in [
            "2025-12-32",
            "2025-13-01",
            "2025-2-01",
            "+025-12-01",
            "2025/12/01",
            "",
            "2025-12-1x",
        ] {
            assert_eq!(parse_day(bad), None, "{bad}");
        }
        assert_eq!(day_of(UnixTime::NEVER), Date::MAX);
    }

    #[test]
    fn amounts_are_plain_decimal_numbers() {
        assert_eq!(parse_amount("0"), Some(0));
        assert_eq!(parse_amount(&u128::MAX.to_string()), Some(u128::MAX));
        for bad in [
            "",
            "-1",
            "+1",
            "1.0",
            " 1",
            "1e3",
            "340282366920938463463374607431768211456",
        ] {
            assert_eq!(parse_amount(bad), None, "{bad}");
        }
    }

    #[test]
    fn entries_round_trip() {
        let account = AccountId::from_bytes([0xab; 16]);
        let day = day_of(UnixTime::from_secs(86_400 * 3));
        let entry = UsageEntry::new(&account, day, UsageKind::ServedBytes, u128::MAX);
        assert_eq!(
            entry.parts(),
            Some((account, day, UsageKind::ServedBytes, u128::MAX))
        );
        let json = serde_json::to_value(&entry).unwrap_or_default();
        assert_eq!(json["kind"], "served_bytes");
        assert_eq!(json["day"], "1970-01-04");
        assert!(json["amount"].is_string());
        for kind in UsageKind::ALL {
            assert_eq!(UsageKind::parse(kind.as_str()), Some(kind));
        }
    }

    #[test]
    fn batches_split_large_reports_and_name_every_account() {
        let day = day_of(UnixTime::from_secs(0));
        let entries: Vec<UsageEntry> = (0..1_203u32)
            .map(|n| {
                let mut bytes = [0u8; 16];
                bytes[..4].copy_from_slice(&n.to_be_bytes());
                UsageEntry::new(
                    &AccountId::from_bytes(bytes),
                    day,
                    UsageKind::ServedBytes,
                    1,
                )
            })
            .collect();
        let platform = vec![PlatformEntry::new(day, UsageKind::ServedBytes, 1_203)];
        let events = UsageRecorded::batches("test", entries, platform);
        assert_eq!(events.len(), 3);
        assert!(
            events
                .iter()
                .all(|e| e.entries.len() + e.platform.len() <= MAX_USAGE_ENTRIES)
        );
        assert_eq!(events[0].platform.len(), 1);
        let named: usize = events.iter().map(|e| e.accounts().len()).sum();
        assert_eq!(named, 1_203);
        assert!(UsageRecorded::batches("test", Vec::new(), Vec::new()).is_empty());
        assert!(crate::validate_topic(UsageRecorded::TOPIC).is_ok());
    }
}
