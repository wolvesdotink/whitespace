//! The events the module publishes through the outbox of `ws-core`.
//!
//! A publication and a deletion each publish exactly one event, in the
//! same transaction as the change, so the event exists if and only if the
//! change does. A retry that returns the first record, a second deletion,
//! and a refused or failed request publish nothing.
//!
//! Every payload names the post and its account and nothing else: the
//! post id as 66 lowercase hex digits, the account as 32. A subscriber
//! that needs the post reads it through the public route, and the outbox
//! records when the event happened.
//!
//! | Topic | Payload |
//! |---|---|
//! | `posts.post_published` | `post_id`, `account` |
//! | `posts.post_deleted` | `post_id`, `account` |

use serde::{Deserialize, Serialize};
use ws_core::Event;
use ws_protocol::AccountId;

use crate::text::parse_account;

/// `posts.post_published`: the hub published a post of `account`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostPublished {
    /// The post id.
    pub post_id: String,
    /// The account the post was published for.
    pub account: String,
}

impl Event for PostPublished {
    const TOPIC: &'static str = "posts.post_published";

    fn accounts(&self) -> Vec<AccountId> {
        parse_account(&self.account).into_iter().collect()
    }
}

/// `posts.post_deleted`: `account` deleted its post. The post id is
/// never published again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostDeleted {
    /// The post id.
    pub post_id: String,
    /// The account of the post.
    pub account: String,
}

impl Event for PostDeleted {
    const TOPIC: &'static str = "posts.post_deleted";

    fn accounts(&self) -> Vec<AccountId> {
        parse_account(&self.account).into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topics_are_valid_and_payloads_name_the_post_and_account_only() {
        for topic in [PostPublished::TOPIC, PostDeleted::TOPIC] {
            assert!(ws_core::validate_topic(topic).is_ok(), "{topic}");
        }
        let (post_id, account) = ("01".repeat(33), "ab".repeat(16));
        let expected = serde_json::json!({"post_id": post_id, "account": account});
        let published = PostPublished {
            post_id: post_id.clone(),
            account: account.clone(),
        };
        assert_eq!(serde_json::to_value(published).ok(), Some(expected.clone()));
        let deleted = PostDeleted { post_id, account };
        assert_eq!(serde_json::to_value(deleted).ok(), Some(expected));
    }
}
