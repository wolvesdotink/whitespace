//! One manual entry as it is written, in a line of the operator's file or
//! in the body of `POST /costs/entries`, and the one check of its members.

use serde::Deserialize;
use utoipa::ToSchema;

use super::{Category, Currency, Entry, EntryId, Month, Note, parse_amount};

/// One entry of the body of `POST /costs/entries`, with the same members
/// as a line of the operator's file.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewEntry {
    /// 1 to 64 letters, digits, `.`, `_`, `:` or `-`.
    pub id: String,
    /// A cost's month, `YYYY-MM`. A correction leaves it out.
    #[serde(default)]
    pub month: Option<String>,
    /// A cost's category. A correction leaves it out.
    #[serde(default)]
    pub category: Option<String>,
    /// A decimal with exactly the currency's digits after the point.
    pub amount: String,
    /// `EUR`, `USD`, `GBP` or `CHF`, and the ledger's currency once it has
    /// one.
    pub currency: String,
    /// For a correction: the id of the cost it corrects.
    #[serde(default)]
    pub corrects: Option<String>,
    /// Optional, at most 500 characters on one line. Private: only staff with
    /// `enter_costs` read it.
    #[serde(default)]
    pub note: Option<String>,
}

/// The member of an entry that breaks a rule, and which rule.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct BrokenMember {
    pub(crate) member: &'static str,
    pub(crate) reason: String,
}

fn broken(member: &'static str, reason: impl Into<String>) -> BrokenMember {
    BrokenMember {
        member,
        reason: reason.into(),
    }
}

impl NewEntry {
    /// The entry, or its first member that breaks a rule of its own. The
    /// rules that need the ledger are [`plan`](super::plan::plan)'s.
    pub(crate) fn check(&self) -> Result<Entry, BrokenMember> {
        let id = EntryId::parse(&self.id).ok_or_else(|| {
            broken(
                "id",
                "id is 1 to 64 letters, digits, dots, underscores, colons or hyphens",
            )
        })?;
        let currency = Currency::parse(&self.currency).ok_or_else(|| {
            let known = Currency::ALL.map(Currency::code).join(", ");
            broken("currency", format!("currency is one of {known}"))
        })?;
        let amount = parse_amount(&self.amount, currency.digits())
            .map_err(|reason| broken("amount", reason))?;
        let note = Note::parse(self.note.as_deref().unwrap_or_default()).ok_or_else(|| {
            broken(
                "note",
                "note is at most 500 characters, without line breaks or other control characters",
            )
        })?;
        let entry = match (&self.corrects, &self.month, &self.category) {
            (Some(corrects), None, None) => {
                let corrects = EntryId::parse(corrects)
                    .ok_or_else(|| broken("corrects", "corrects names an entry by its id"))?;
                Entry::correction(id, currency, corrects, amount, note)
            }
            (Some(_), _, _) => {
                return Err(broken(
                    "corrects",
                    "a correction takes the month and category of the entry it corrects: leave \
                     out month and category",
                ));
            }
            (None, Some(month), Some(category)) => {
                let month = Month::parse(month)
                    .ok_or_else(|| broken("month", "month is written YYYY-MM, such as 2026-11"))?;
                let category = Category::parse(category).ok_or_else(|| {
                    let known = Category::ALL.map(Category::as_str).join(", ");
                    broken("category", format!("category is one of {known}"))
                })?;
                Entry::cost(id, currency, month, category, amount, note)
            }
            (None, month, _) => {
                let missing = if month.is_some() { "category" } else { "month" };
                return Err(broken(missing, "a cost names its month and category"));
            }
        };
        entry.map_err(|reason| broken("amount", reason))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_broken_member_is_named() {
        for (line, member) in [
            (r#""month": "2026-11""#, "category"),
            (r#""category": "other""#, "month"),
            (r#""note": """#, "month"),
            (r#""month": "2026-13", "category": "other""#, "month"),
            (r#""month": "2026-11", "category": "rent""#, "category"),
            (r#""corrects": "a b""#, "corrects"),
            (r#""corrects": "a", "month": "2026-11""#, "corrects"),
        ] {
            let line = format!(r#"{{"id": "a", "amount": "1.00", "currency": "EUR", {line}}}"#);
            let entry: NewEntry =
                serde_json::from_str(&line).unwrap_or_else(|err| panic!("{line}: {err}"));
            assert_eq!(entry.check().map_err(|b| b.member), Err(member), "{line}");
        }
    }
}
