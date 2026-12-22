//! The event of a block, for the modules that act on it.

use serde::{Deserialize, Serialize};
use ws_protocol::AccountId;

use crate::Event;

/// `social.blocked`: `blocker` blocked `blocked`. The block may be lifted
/// when a handler runs: ask [`BlockCheck`](crate::BlockCheck).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountBlocked {
    /// The account that blocked, as 32 lowercase hex digits.
    pub blocker: String,
    /// The account that was blocked, as 32 lowercase hex digits.
    pub blocked: String,
}

impl AccountBlocked {
    /// The two accounts, or `None` if the payload does not hold their ids.
    pub fn both(&self) -> Option<(AccountId, AccountId)> {
        let parse = crate::usage::parse_account;
        Some((parse(&self.blocker)?, parse(&self.blocked)?))
    }
}

impl Event for AccountBlocked {
    const TOPIC: &'static str = "social.blocked";

    fn accounts(&self) -> Vec<AccountId> {
        self.both().map(|(a, b)| vec![a, b]).unwrap_or_default()
    }
}
