//! How amounts come back from the database.

use crate::error::Failure;

/// An amount as the database writes a `numeric` cast to text.
pub(crate) fn amount_from_db(text: &str) -> Result<u128, Failure> {
    ws_core::parse_amount(text).ok_or(Failure::Internal("an amount out of range in the database"))
}
