//! How every list of posts is sorted: the one documented place for the
//! rules (docs/PLAN.md, "Feeds and discovery").
//!
//! # The rule
//!
//! [`Rule::NewestFirst`] is the rule of every list this module serves, the
//! following feed and a creator's posts alike:
//!
//! 1. Newest first by the hub's publication time, the `published at` of
//!    each post's publication record (section 12.3 of
//!    `docs/protocol/posts.md`). Not by the creator's `created at`, which
//!    the creator could move.
//! 2. Posts with the same publication time, which has whole seconds, by
//!    post id, larger first. The post id is the content id of the
//!    envelope, so nobody chooses where a post lands among posts of the
//!    same second, and the order is total.
//!
//! Nothing else decides the order and nothing is inserted: no
//! recommendation, no paid placement, and nothing about the
//! paid-partnership label, which ordering must not use (section 12.3).
//! The answers name the rule in their `rule` member, so the app can show
//! "How this is sorted" from it.
//!
//! # Enforced in the type system
//!
//! An ordering function receives an [`OrderingInput`] and nothing else. It
//! holds the public attributes of each candidate post ([`PostAttributes`]),
//! the follow graph of the reader and a random seed. It has no field for
//! likes, comments, views or dwell time, and neither has
//! [`PostAttributes`], so engagement ranking does not compile:
//!
//! ```compile_fail,E0560
//! use ws_posts::ordering::PostAttributes;
//! use ws_protocol::{AccountId, ContentId, UnixTime};
//!
//! let _ = PostAttributes {
//!     post_id: ContentId::of(b"post"),
//!     account: AccountId::from_bytes([1; 16]),
//!     published_at: UnixTime::from_secs(1),
//!     likes: 3,
//! };
//! ```
//!
//! ```compile_fail,E0560
//! use ws_posts::ordering::OrderingInput;
//!
//! let _ = OrderingInput {
//!     posts: Vec::new(),
//!     follows: None,
//!     seed: [0; 32],
//!     views: Vec::new(),
//! };
//! ```
//!
//! The store selects candidates from Postgres in the same order, because a
//! page needs a `LIMIT` in that order. Its query spells the order out, and
//! unit tests check that it agrees with the rule.
//!
//! # Collapsing runs
//!
//! The plan has the following feed collapse a run of posts by one account
//! into one card. The app does that for now: it sees the order and the
//! accounts of a page, and the collapse changes no order. If the hub takes
//! it over, it belongs here, as a function of an [`OrderingInput`].

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use ws_protocol::{AccountId, ContentId, UnixTime};

/// The public attributes of one post that ordering may use. Each comes from
/// the post's publication record, which anyone can verify.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PostAttributes {
    /// The post id.
    pub post_id: ContentId,
    /// The account the post was published for.
    pub account: AccountId,
    /// When the hub published the post.
    pub published_at: UnixTime,
}

/// Everything an ordering function may look at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderingInput {
    /// The candidate posts, in any order.
    pub posts: Vec<PostAttributes>,
    /// The accounts the reader follows, for a list built from them, or
    /// `None` for a list that does not depend on the reader.
    pub follows: Option<Vec<AccountId>>,
    /// A random seed, for a rule that samples. The same seed gives the
    /// same order.
    pub seed: [u8; 32],
}

/// A rule that sorts a list, by name.
///
/// The `rule` member of every page names one, and the app maps it to its
/// "How this is sorted" text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    /// Newest first by the hub's publication time, and by post id, larger
    /// first, among posts of the same second. Nothing else counts and
    /// nothing is inserted.
    NewestFirst,
}

impl Rule {
    /// The name of the rule in an answer.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NewestFirst => "newest_first",
        }
    }

    /// The `ORDER BY` of the rule over the columns `published_at` and
    /// `post_id`. The store's page query spells it out, as `sqlx` takes
    /// only literal SQL, and a unit test checks that the two agree.
    #[cfg(test)]
    pub(crate) const fn sql_order(self) -> &'static str {
        match self {
            Self::NewestFirst => "published_at DESC, post_id DESC",
        }
    }

    /// Whether `a` comes before `b` in a list by this rule.
    pub fn compare(self, a: &PostAttributes, b: &PostAttributes) -> Ordering {
        match self {
            Self::NewestFirst => b
                .published_at
                .cmp(&a.published_at)
                .then_with(|| b.post_id.to_bytes().cmp(&a.post_id.to_bytes())),
        }
    }

    /// The candidates of `input` in the order of this rule. For a list
    /// built from the follow graph, only posts of followed accounts stay.
    pub fn order(self, input: OrderingInput) -> Vec<PostAttributes> {
        let OrderingInput {
            mut posts,
            follows,
            seed: _,
        } = input;
        if let Some(follows) = follows {
            posts.retain(|post| follows.contains(&post.account));
        }
        posts.sort_by(|a, b| self.compare(a, b));
        posts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(seed: u8, account: u8, at: u64) -> PostAttributes {
        PostAttributes {
            post_id: ContentId::of(&[seed]),
            account: AccountId::from_bytes([account; 16]),
            published_at: UnixTime::from_secs(at),
        }
    }

    #[test]
    fn newest_first_then_larger_post_id() {
        let posts = vec![
            post(1, 1, 10),
            post(2, 2, 30),
            post(3, 1, 20),
            post(4, 2, 20),
        ];
        let ordered = Rule::NewestFirst.order(OrderingInput {
            posts: posts.clone(),
            follows: None,
            seed: [0; 32],
        });
        let times: Vec<u64> = ordered.iter().map(|p| p.published_at.as_secs()).collect();
        assert_eq!(times, [30, 20, 20, 10]);
        let (a, b) = (posts[2], posts[3]);
        let larger = if a.post_id.to_bytes() > b.post_id.to_bytes() {
            a
        } else {
            b
        };
        assert_eq!(ordered[1], larger);
    }

    #[test]
    fn a_list_from_the_follow_graph_keeps_followed_accounts_only() {
        let ordered = Rule::NewestFirst.order(OrderingInput {
            posts: vec![post(1, 1, 10), post(2, 2, 30), post(3, 3, 20)],
            follows: Some(vec![
                AccountId::from_bytes([1; 16]),
                AccountId::from_bytes([3; 16]),
            ]),
            seed: [9; 32],
        });
        let times: Vec<u64> = ordered.iter().map(|p| p.published_at.as_secs()).collect();
        assert_eq!(times, [20, 10]);
        let nobody = Rule::NewestFirst.order(OrderingInput {
            posts: vec![post(1, 1, 10)],
            follows: Some(Vec::new()),
            seed: [9; 32],
        });
        assert!(nobody.is_empty());
    }

    #[test]
    fn the_rule_has_one_name() {
        assert_eq!(
            serde_json::to_value(Rule::NewestFirst).ok(),
            Some(serde_json::json!(Rule::NewestFirst.as_str()))
        );
        assert_eq!(
            Rule::NewestFirst.sql_order(),
            "published_at DESC, post_id DESC"
        );
    }
}
