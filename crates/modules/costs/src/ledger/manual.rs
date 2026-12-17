//! The first [`CostSource`]: the operator's file of manual entries.
//!
//! The file is JSON Lines, UTF-8 without a byte order mark: one entry per
//! line, as a JSON object.
//! Blank lines are skipped. A cost:
//!
//! ```json
//! {"id": "2026-11-servers", "month": "2026-11", "category": "infrastructure", "amount": "182.40", "currency": "EUR", "note": "invoice 4711"}
//! ```
//!
//! A correction names the cost it corrects and the difference; it takes
//! that cost's month and category, so it names neither:
//!
//! ```json
//! {"id": "2026-11-servers-credit", "corrects": "2026-11-servers", "amount": "-20.00", "currency": "EUR"}
//! ```
//!
//! Every member but `note` is required, a correction leaves out `month`
//! and `category`, and any other member is refused. The crate README
//! lists the categories and the rules.

use serde::Deserialize;

use super::{
    Category, CostSource, Currency, Entry, EntryId, Month, Note, Refusal, Source, SourceFuture,
    Sourced, parse_amount,
};

/// The largest file, in bytes: 4 MiB. A line is about 150 bytes, so this
/// holds years of a hub's invoices; anything larger is a wrong file.
pub const MAX_FILE_BYTES: usize = 4 << 20;

/// The most entries one file holds.
pub(crate) const MAX_LINES: usize = 10_000;

/// The byte order mark of UTF-8, which some editors write at the start of
/// a file. JSON does not allow it, so the file is refused with a message
/// that names it, not with a parse error at line 1.
const BYTE_ORDER_MARK: &[u8] = b"\xEF\xBB\xBF";

/// The most refusals one take-in lists. The rest of the file is still
/// checked, but an operator who sees 50 needs to look at the file anyway.
const MAX_REFUSALS: usize = 50;

/// A file of manual entries, read into memory.
#[derive(Debug, Clone)]
pub struct ManualFile {
    bytes: Vec<u8>,
}

impl ManualFile {
    /// The file with the content `bytes`.
    pub fn new(bytes: Vec<u8>) -> Self {
        Self { bytes }
    }

    /// The entries of the file, each with its line, or every line that is
    /// wrong and why, at most 50.
    ///
    /// # Errors
    ///
    /// The refusals, each naming its line.
    pub fn parse(&self) -> Result<Vec<Sourced>, Vec<Refusal>> {
        if self.bytes.len() > MAX_FILE_BYTES {
            return Err(vec![Refusal::new(
                "file",
                format!("it is larger than {MAX_FILE_BYTES} bytes"),
            )]);
        }
        if self.bytes.starts_with(BYTE_ORDER_MARK) {
            return Err(vec![Refusal::new(
                "file",
                "it starts with a byte order mark (the bytes EF BB BF). Save it as UTF-8 \
                 without one",
            )]);
        }
        let mut entries = Vec::new();
        let mut refusals = Vec::new();
        for (index, line) in self.bytes.split(|&b| b == b'\n').enumerate() {
            let place = format!("line {}", index.saturating_add(1));
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            if entries.len().saturating_add(refusals.len()) >= MAX_LINES {
                refusals.push(Refusal::new(
                    place,
                    format!("a file holds at most {MAX_LINES} entries"),
                ));
                break;
            }
            match entry(line) {
                Ok(entry) => entries.push(Sourced { place, entry }),
                Err(reason) => refusals.push(Refusal::new(place, reason)),
            }
        }
        if refusals.is_empty() && entries.is_empty() {
            refusals.push(Refusal::new("file", "it holds no entry"));
        }
        if refusals.is_empty() {
            Ok(entries)
        } else {
            refusals.truncate(MAX_REFUSALS);
            Err(refusals)
        }
    }
}

impl CostSource for ManualFile {
    fn source(&self) -> Source {
        Source::Manual
    }

    fn entries(&self) -> SourceFuture<'_> {
        let parsed = self.parse();
        Box::pin(async move { parsed })
    }
}

/// One line as JSON, before its values are checked.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Line {
    id: String,
    month: Option<String>,
    category: Option<String>,
    amount: String,
    currency: String,
    corrects: Option<String>,
    note: Option<String>,
}

fn entry(line: &[u8]) -> Result<Entry, String> {
    let line: Line = serde_json::from_slice(line).map_err(|err| {
        format!(
            "it is not an entry: {err}. Write one JSON object per line with id, month, \
             category, amount and currency, and an optional note"
        )
    })?;
    let id = EntryId::parse(&line.id).ok_or(
        "id is 1 to 64 letters, digits, dots, underscores, colons or hyphens, with no spaces",
    )?;
    let currency = Currency::parse(&line.currency).ok_or_else(|| {
        let known: Vec<&str> = Currency::ALL.iter().map(|c| c.code()).collect();
        format!("currency is one of {}", known.join(", "))
    })?;
    let amount = parse_amount(&line.amount, currency.digits())?;
    let note = Note::parse(line.note.as_deref().unwrap_or_default())
        .ok_or("note is at most 500 characters, without line breaks or other control characters")?;
    match (line.corrects, line.month, line.category) {
        (Some(corrects), None, None) => {
            let corrects = EntryId::parse(&corrects).ok_or("corrects names an entry by its id")?;
            Ok(Entry::correction(id, currency, corrects, amount, note)?)
        }
        (Some(_), _, _) => Err("a correction takes the month and category of the entry it \
                                corrects: leave out month and category"
            .to_owned()),
        (None, Some(month), Some(category)) => {
            let month = Month::parse(&month).ok_or("month is written YYYY-MM, such as 2026-11")?;
            let category = Category::parse(&category).ok_or_else(|| {
                let known: Vec<&str> = Category::ALL.iter().map(|c| c.as_str()).collect();
                format!("category is one of {}", known.join(", "))
            })?;
            Ok(Entry::cost(id, currency, month, category, amount, note)?)
        }
        (None, _, _) => Err("a cost names its month and category".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::Change;

    fn parse(text: &str) -> Result<Vec<Sourced>, Vec<Refusal>> {
        ManualFile::new(text.as_bytes().to_vec()).parse()
    }

    fn refused(text: &str) -> Vec<String> {
        match parse(text) {
            Ok(entries) => panic!("parsed: {entries:?}"),
            Err(refusals) => refusals.iter().map(ToString::to_string).collect(),
        }
    }

    #[test]
    fn a_file_holds_costs_and_corrections_one_per_line() {
        let text = "\
{\"id\": \"a\", \"month\": \"2026-11\", \"category\": \"salaries\", \"amount\": \"3000.00\", \"currency\": \"EUR\", \"note\": \"November\"}\r

{\"id\": \"b\", \"corrects\": \"a\", \"amount\": \"-12.34\", \"currency\": \"EUR\"}
";
        let entries = parse(text).unwrap_or_else(|err| panic!("{err:?}"));
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].place, "line 1");
        assert_eq!(entries[1].place, "line 3");
        assert!(matches!(
            entries[0].entry.change(),
            Change::Cost {
                category: Category::Salaries,
                amount: 300_000,
                ..
            }
        ));
        assert_eq!(entries[0].entry.note().as_str(), "November");
        assert!(matches!(
            entries[1].entry.change(),
            Change::Correction { amount: -1234, .. }
        ));
    }

    #[test]
    fn every_wrong_line_is_named() {
        let good = r#"{"id": "a", "month": "2026-11", "category": "other", "amount": "1.00", "currency": "EUR"}"#;
        let text = [
            good,
            r#"{"id": "b", "month": "2026-11", "category": "rent", "amount": "1.00", "currency": "EUR"}"#,
            r#"{"id": "c", "month": "2026-11", "category": "other", "amount": "1.0", "currency": "EUR"}"#,
            r#"{"id": "d", "month": "2026-11", "category": "other", "amount": "1.00", "currency": "EUR", "vat": "0"}"#,
            r#"{"id": "e", "corrects": "a", "month": "2026-11", "amount": "1.00", "currency": "EUR"}"#,
            r#"{"id": "f", "month": "2026-11", "amount": "1.00", "currency": "EUR"}"#,
            r#"{"id": "g", "month": "2026-11", "category": "other", "amount": "-1.00", "currency": "EUR"}"#,
            r#"{"id": "h", "month": "2026-11", "category": "other", "amount": "1", "currency": "JPY"}"#,
            "not json",
            good,
        ]
        .join("\n");
        let refusals = refused(&text);
        let lines: Vec<&str> = refusals
            .iter()
            .map(|r| r.split(':').next().unwrap_or_default())
            .collect();
        assert_eq!(
            lines,
            [
                "line 2", "line 3", "line 4", "line 5", "line 6", "line 7", "line 8", "line 9"
            ]
        );
        assert!(
            refusals[0].contains("category is one of infrastructure"),
            "{}",
            refusals[0]
        );
    }

    #[test]
    fn an_empty_or_oversized_file_is_refused() {
        assert_eq!(refused("\n \n"), ["file: it holds no entry"]);
        let big = ManualFile::new(vec![b' '; MAX_FILE_BYTES + 1]).parse();
        assert!(big.is_err());
    }

    #[test]
    fn a_file_with_a_byte_order_mark_is_refused_by_name() {
        let line = r#"{"id": "a", "month": "2026-11", "category": "other", "amount": "1.00", "currency": "EUR"}"#;
        let refusals = refused(&format!("\u{feff}{line}\n"));
        assert_eq!(refusals.len(), 1, "{refusals:?}");
        assert!(
            refusals[0].starts_with("file: it starts with a byte order mark"),
            "{refusals:?}"
        );
        assert!(parse(line).is_ok());
    }

    #[test]
    fn a_file_holds_at_most_10000_entries() {
        let line = r#"{"id": "a", "month": "2026-11", "category": "other", "amount": "1.00", "currency": "EUR"}"#;
        let ok = vec![line; MAX_LINES].join("\n");
        assert_eq!(parse(&ok).map(|e| e.len()).ok(), Some(MAX_LINES));
        let over = vec![line; MAX_LINES + 1].join("\n");
        assert_eq!(
            refused(&over),
            ["line 10001: a file holds at most 10000 entries"]
        );
    }
}
