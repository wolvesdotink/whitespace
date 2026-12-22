//! The events the module publishes through the outbox of `ws-core`.
//!
//! Each change of the follow graph or the blocks publishes exactly one
//! event, in the same transaction as the change, so the event exists if
//! and only if the change does. A block that also ends follows publishes
//! the unfollow and follower-removed events alongside the block event. A
//! request that changes nothing publishes nothing, and so does a refused
//! or failed one.
//!
//! Every payload names the two accounts and nothing else, each as 32
//! lowercase hex digits. The topic says what happened and who did it:
//!
//! | Topic | Who acted | Payload |
//! |---|---|---|
//! | `social.followed` | the follower | `follower`, `followee` |
//! | `social.unfollowed` | the follower | `follower`, `followee` |
//! | `social.follower_removed` | the followee | `follower`, `followee` |
//! | `social.blocked` | the blocker | `blocker`, `blocked` |
//! | `social.unblocked` | the blocker | `blocker`, `blocked` |
//!
//! No payload carries a count, a position or a time. A subscriber that
//! needs a count keeps its own, and the outbox records when the event
//! happened.

use serde::{Deserialize, Serialize};
use ws_core::Event;
use ws_protocol::AccountId;

use crate::text::parse_account;

/// `social.followed`: `follower` began to follow `followee`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Followed {
    /// The account that follows now.
    pub follower: String,
    /// The account it follows.
    pub followee: String,
}

impl Event for Followed {
    const TOPIC: &'static str = "social.followed";

    fn accounts(&self) -> Vec<AccountId> {
        [&self.follower, &self.followee]
            .into_iter()
            .filter_map(|a| parse_account(a))
            .collect()
    }
}

/// `social.unfollowed`: `follower` stopped following `followee`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unfollowed {
    /// The account that stopped following.
    pub follower: String,
    /// The account it followed.
    pub followee: String,
}

impl Event for Unfollowed {
    const TOPIC: &'static str = "social.unfollowed";

    fn accounts(&self) -> Vec<AccountId> {
        [&self.follower, &self.followee]
            .into_iter()
            .filter_map(|a| parse_account(a))
            .collect()
    }
}

/// `social.follower_removed`: `followee` removed `follower` from its
/// followers. The follower may follow again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FollowerRemoved {
    /// The account that was removed.
    pub follower: String,
    /// The account that removed it.
    pub followee: String,
}

impl Event for FollowerRemoved {
    const TOPIC: &'static str = "social.follower_removed";

    fn accounts(&self) -> Vec<AccountId> {
        [&self.follower, &self.followee]
            .into_iter()
            .filter_map(|a| parse_account(a))
            .collect()
    }
}

/// `social.blocked`: `blocker` blocked `blocked`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blocked {
    /// The account that blocked.
    pub blocker: String,
    /// The account that was blocked.
    pub blocked: String,
}

impl Event for Blocked {
    const TOPIC: &'static str = "social.blocked";

    fn accounts(&self) -> Vec<AccountId> {
        [&self.blocker, &self.blocked]
            .into_iter()
            .filter_map(|a| parse_account(a))
            .collect()
    }
}

/// `social.unblocked`: `blocker` lifted its block of `blocked`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unblocked {
    /// The account that lifted the block.
    pub blocker: String,
    /// The account that is no longer blocked.
    pub blocked: String,
}

impl Event for Unblocked {
    const TOPIC: &'static str = "social.unblocked";

    fn accounts(&self) -> Vec<AccountId> {
        [&self.blocker, &self.blocked]
            .into_iter()
            .filter_map(|a| parse_account(a))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topics_are_valid_and_payloads_name_the_two_accounts_only() {
        for topic in [
            Followed::TOPIC,
            Unfollowed::TOPIC,
            FollowerRemoved::TOPIC,
            Blocked::TOPIC,
            Unblocked::TOPIC,
        ] {
            assert!(ws_core::validate_topic(topic).is_ok(), "{topic}");
        }
        let (a, b) = ("ab".repeat(16), "cd".repeat(16));
        let expected = serde_json::json!({"follower": a, "followee": b});
        let json = |value: serde_json::Result<serde_json::Value>| value.unwrap_or_default();
        let (follower, followee) = (a.clone(), b.clone());
        assert_eq!(
            json(serde_json::to_value(Followed { follower, followee })),
            expected
        );
        let (follower, followee) = (a.clone(), b.clone());
        assert_eq!(
            json(serde_json::to_value(Unfollowed { follower, followee })),
            expected
        );
        let (follower, followee) = (a.clone(), b.clone());
        assert_eq!(
            json(serde_json::to_value(FollowerRemoved { follower, followee })),
            expected
        );
        let expected_block = serde_json::json!({"blocker": a, "blocked": b});
        let (blocker, blocked) = (a.clone(), b.clone());
        assert_eq!(
            json(serde_json::to_value(Blocked { blocker, blocked })),
            expected_block
        );
        let (blocker, blocked) = (a, b);
        assert_eq!(
            json(serde_json::to_value(Unblocked { blocker, blocked })),
            expected_block
        );
    }
}
