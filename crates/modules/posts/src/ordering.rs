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
//! 2. Posts with the same publication time, which has whole seconds, in
//!    the order the hub published them, the later first.
//!
//! Both come from one number: the hub's publication sequence number, which
//! the hub hands out one after another and in the order of the commits.
//! A publication reads the hub clock while it holds the counter that hands
//! out the numbers, and the hub clock never goes back, so the publication
//! time never decreases as the number grows (see `crate::store`). Sorting
//! by the number, highest first, is therefore the same as sorting by
//! publication time and then by publication order within a second. The
//! order is total, and nobody but the hub chooses where a post lands: the
//! creator controls neither the number nor the time.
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
//!     seq: 1,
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

/// The public attributes of one post that ordering may use: what its
/// publication record states, which anyone can verify, and the hub's
/// publication order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PostAttributes {
    /// The post id.
    pub post_id: ContentId,
    /// The account the post was published for.
    pub account: AccountId,
    /// When the hub published the post.
    pub published_at: UnixTime,
    /// The hub's publication sequence number: the post's place in the
    /// order in which the hub published posts. Lists show it to callers
    /// as their cursors.
    pub seq: u64,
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
    /// Newest first by the hub's publication time, and among posts of the
    /// same second the one the hub published later first: highest
    /// publication sequence number first. Nothing else counts and nothing
    /// is inserted.
    NewestFirst,
}

impl Rule {
    /// The name of the rule in an answer.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NewestFirst => "newest_first",
        }
    }

    /// The `ORDER BY` of the rule over the column `seq`. The store's page
    /// query spells it out, as `sqlx` takes only literal SQL, and a unit
    /// test checks that the two agree.
    #[cfg(test)]
    pub(crate) const fn sql_order(self) -> &'static str {
        match self {
            Self::NewestFirst => "seq DESC",
        }
    }

    /// Whether `a` comes before `b` in a list by this rule.
    pub fn compare(self, a: &PostAttributes, b: &PostAttributes) -> Ordering {
        match self {
            Self::NewestFirst => b.seq.cmp(&a.seq),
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

    /// A post with sequence number `seq`, published at `at`.
    fn post(seq: u64, account: u8, at: u64) -> PostAttributes {
        PostAttributes {
            post_id: ContentId::of(&seq.to_be_bytes()),
            account: AccountId::from_bytes([account; 16]),
            published_at: UnixTime::from_secs(at),
            seq,
        }
    }

    #[test]
    fn newest_first_then_published_later_first() {
        // Times never decrease along the numbers, as the hub hands them out.
        let posts = vec![
            post(1, 1, 10),
            post(4, 2, 30),
            post(2, 1, 20),
            post(3, 2, 20),
        ];
        let ordered = Rule::NewestFirst.order(OrderingInput {
            posts,
            follows: None,
            seed: [0; 32],
        });
        let order: Vec<(u64, u64)> = ordered
            .iter()
            .map(|p| (p.seq, p.published_at.as_secs()))
            .collect();
        assert_eq!(order, [(4, 30), (3, 20), (2, 20), (1, 10)]);
    }

    #[test]
    fn the_post_id_does_not_decide() {
        // Two posts of one second: the later publication comes first,
        // whichever post id is larger.
        let mut a = post(1, 1, 10);
        let mut b = post(2, 1, 10);
        for (small, large) in [([0x00; 32], [0xff; 32]), ([0xff; 32], [0x00; 32])] {
            a.post_id = ContentId::of(&small);
            b.post_id = ContentId::of(&large);
            let ordered = Rule::NewestFirst.order(OrderingInput {
                posts: vec![a, b],
                follows: None,
                seed: [0; 32],
            });
            assert_eq!(ordered, [b, a]);
        }
    }

    #[test]
    fn a_list_from_the_follow_graph_keeps_followed_accounts_only() {
        let ordered = Rule::NewestFirst.order(OrderingInput {
            posts: vec![post(1, 1, 10), post(3, 2, 30), post(2, 3, 20)],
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
        assert_eq!(Rule::NewestFirst.sql_order(), "seq DESC");
    }
}
