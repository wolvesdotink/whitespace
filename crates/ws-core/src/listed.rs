//! Unsigned reads of what several accounts show, with one request for all of
//! them.
//!
//! Each account gets what its own route answers. The rate limit counts a list as
//! one request for each account it names, so it is no cheaper way to collect
//! accounts: a new route with a list belongs in `LISTS` of the hub's
//! `rate_limit.rs`.

use ws_protocol::AccountId;
use ws_protocol::identity::CanonicalQuery;

use crate::usage::parse_account;

/// The most accounts one request names: above a page of posts or comments,
/// which has 20 authors at most, and no more than the directory signs in one
/// transaction.
pub const MAX_LISTED_ACCOUNTS: usize = 32;

/// What a list route documents for its parameter.
pub const LISTED_ACCOUNTS: &str =
    "An account id, 32 lowercase hex digits. Once for each account, 1 to 32, each another one.";

/// The accounts that `query` names, each in a parameter `account`, in the order
/// they were sent. `None` for a query with anything else, for no account, one
/// named twice and more than [`MAX_LISTED_ACCOUNTS`].
pub fn listed_accounts(query: Option<&str>) -> Option<Vec<AccountId>> {
    let query = CanonicalQuery::parse(query?).ok()?;
    let mut accounts = Vec::new();
    for (name, value) in query.pairs() {
        let account = parse_account(std::str::from_utf8(value).ok()?)?;
        if name != b"account" || accounts.contains(&account) {
            return None;
        }
        accounts.push(account);
    }
    (1..=MAX_LISTED_ACCOUNTS)
        .contains(&accounts.len())
        .then_some(accounts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_names_between_one_and_32_accounts_and_nothing_else() {
        let name = |n: usize| format!("account={n:032x}");
        let list = |count: usize| (0..count).map(name).collect::<Vec<_>>().join("&");
        let read = |query: &str| listed_accounts(Some(query)).map(|accounts| accounts.len());
        for (query, accounts) in [
            (name(7), Some(1)),
            (list(MAX_LISTED_ACCOUNTS), Some(MAX_LISTED_ACCOUNTS)),
            (list(MAX_LISTED_ACCOUNTS + 1), None),
            (String::new(), None),
            (format!("{}&{}", name(7), name(7)), None),
            (format!("{}&limit=1", name(7)), None),
            (name(7).to_uppercase(), None),
            ("account=7".to_owned(), None),
        ] {
            assert_eq!(read(&query), accounts, "{query}");
        }
        assert_eq!(listed_accounts(None), None);
    }
}
