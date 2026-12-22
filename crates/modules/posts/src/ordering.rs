//! How every list of posts is sorted: the one documented place for the
//! rules (docs/PLAN.md, "Feeds and discovery").
//!
//! # The rule
//!
//! [`Rule::NewestFirst`] is the rule of a creator's posts and the following
//! feed:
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
use ws_crypto::ContentHash;
use ws_protocol::{AccountId, ContentId, UnixTime};

// Explore constants. They live here because the rule that uses them lives
// here, and the README states them with the rule.

/// How far back the explore sample reaches: posts published in the last
/// 24 hours. 86400 seconds is long enough for variety and short enough
/// that every post in it is recent.
pub const EXPLORE_WINDOW_SECS: u64 = 86_400;

/// How often the sample rotates: every hour. Two people who ask in the
/// same hour see the same posts in the same order. 3600 seconds is long
/// enough that a walk finishes within one period, and short enough that
/// the sample stays fresh.
pub const EXPLORE_PERIOD_SECS: u64 = 3_600;

/// The most posts the sample holds. The window may hold more after the
/// per-account limit; this caps the stored sample, after the shuffle. 500 is about 25 full pages
/// of 20, which is more than a person scrolls through in an hour.
pub const EXPLORE_MAX_SAMPLE: u32 = 500;

/// How many posts one account may contribute to a sample: its newest
/// three of the window. Without this limit an account that posted fifty
/// times in a day would be fifty times as likely to appear as one that
/// posted once. Three lets varied content through without crowding.
pub const EXPLORE_POSTS_PER_ACCOUNT: u32 = 3;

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
    /// A random sample of recent posts, the same for everyone who asks in
    /// the same period. The hub draws the order once per period at random,
    /// and nobody can know it before the period is drawn. Nothing about
    /// the caller, and no count of likes, comments or follows, decides
    /// the order.
    ExploreSample,
}

impl Rule {
    /// The name of the rule in an answer.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NewestFirst => "newest_first",
            Self::ExploreSample => "explore_sample",
        }
    }

    /// The `ORDER BY` of a rule over the column `seq`, if the rule sorts
    /// by it. The store's page query spells it out, as `sqlx` takes only
    /// literal SQL, and a unit test checks that the two agree.
    /// `ExploreSample` reads by stored position and has no SQL order.
    #[cfg(test)]
    pub(crate) fn sql_order(self) -> Option<&'static str> {
        match self {
            Self::NewestFirst => Some("seq DESC"),
            Self::ExploreSample => None,
        }
    }

    /// Whether `a` comes before `b` in a list by this rule, if the rule
    /// orders by comparison. `ExploreSample` reads by stored position
    /// and never compares posts at runtime.
    pub fn compare(self, a: &PostAttributes, b: &PostAttributes) -> Option<Ordering> {
        match self {
            Self::NewestFirst => Some(b.seq.cmp(&a.seq)),
            Self::ExploreSample => None,
        }
    }

    /// The candidates of `input` in the order of this rule. For a list
    /// built from the follow graph, only posts of followed accounts stay.
    /// For [`Rule::ExploreSample`], the order is a deterministic shuffle
    /// by the seed: BLAKE3(seed || post_id), lowest hash first.
    pub fn order(self, input: OrderingInput) -> Vec<PostAttributes> {
        let OrderingInput {
            mut posts,
            follows,
            seed,
        } = input;
        if let Some(follows) = follows {
            posts.retain(|post| follows.contains(&post.account));
        }
        match self {
            Self::NewestFirst => {
                posts.sort_by_key(|a| std::cmp::Reverse(a.seq));
            }
            Self::ExploreSample => {
                posts.sort_by_cached_key(|a| explore_key(&seed, &a.post_id));
            }
        }
        posts
    }
}

/// The sort key of a post in the explore sample: BLAKE3(seed || post_id).
/// Deterministic: the same seed and post id give the same key.
pub fn explore_key(seed: &[u8; 32], post_id: &ContentId) -> [u8; 32] {
    let mut buf = [0u8; 65];
    buf[..32].copy_from_slice(seed);
    buf[32..].copy_from_slice(&post_id.to_bytes());
    *ContentHash::of(&buf).as_bytes()
}

/// The period number from a time.
pub fn explore_period(now_secs: u64) -> u64 {
    now_secs / EXPLORE_PERIOD_SECS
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
        for rule in [Rule::NewestFirst, Rule::ExploreSample] {
            assert_eq!(
                serde_json::to_value(rule).ok(),
                Some(serde_json::json!(rule.as_str())),
                "{rule:?}"
            );
        }
        assert_eq!(Rule::NewestFirst.sql_order(), Some("seq DESC"));
        assert_eq!(Rule::ExploreSample.sql_order(), None);
    }

    #[test]
    fn the_same_seed_gives_the_same_explore_order() {
        let posts = vec![post(1, 1, 10), post(2, 2, 20), post(3, 3, 30)];
        let seed = [42u8; 32];
        let first = Rule::ExploreSample.order(OrderingInput {
            posts: posts.clone(),
            follows: None,
            seed,
        });
        let second = Rule::ExploreSample.order(OrderingInput {
            posts,
            follows: None,
            seed,
        });
        assert_eq!(first, second);
    }

    #[test]
    fn another_seed_gives_another_explore_order() {
        let posts: Vec<PostAttributes> = (1..=20)
            .map(|i| post(i, (i % 5 + 1) as u8, 100 + i))
            .collect();
        let seed_a = [1u8; 32];
        let seed_b = [2u8; 32];
        let order_a: Vec<u64> = Rule::ExploreSample
            .order(OrderingInput {
                posts: posts.clone(),
                follows: None,
                seed: seed_a,
            })
            .iter()
            .map(|p| p.seq)
            .collect();
        let order_b: Vec<u64> = Rule::ExploreSample
            .order(OrderingInput {
                posts,
                follows: None,
                seed: seed_b,
            })
            .iter()
            .map(|p| p.seq)
            .collect();
        assert_ne!(order_a, order_b);
    }

    #[test]
    fn explore_order_does_not_depend_on_seq_or_account() {
        let seed = [7u8; 32];
        let ids: Vec<ContentId> = (1..=10u64)
            .map(|i| ContentId::of(&i.to_be_bytes()))
            .collect();
        let order_a: Vec<ContentId> = Rule::ExploreSample
            .order(OrderingInput {
                posts: ids
                    .iter()
                    .enumerate()
                    .map(|(i, id)| PostAttributes {
                        post_id: *id,
                        account: AccountId::from_bytes([(i as u8) + 1; 16]),
                        published_at: UnixTime::from_secs(100 + i as u64),
                        seq: (i as u64) + 1,
                    })
                    .collect(),
                follows: None,
                seed,
            })
            .iter()
            .map(|p| p.post_id)
            .collect();
        // Change every seq and every account, keep the post ids and seed.
        let order_b: Vec<ContentId> = Rule::ExploreSample
            .order(OrderingInput {
                posts: ids
                    .iter()
                    .enumerate()
                    .map(|(i, id)| PostAttributes {
                        post_id: *id,
                        account: AccountId::from_bytes([99; 16]),
                        published_at: UnixTime::from_secs(900 + i as u64),
                        seq: (i as u64) + 100,
                    })
                    .collect(),
                follows: None,
                seed,
            })
            .iter()
            .map(|p| p.post_id)
            .collect();
        assert_eq!(order_a, order_b);
    }

    #[test]
    fn explore_period_changes_every_hour() {
        assert_eq!(explore_period(3600), 1);
        assert_eq!(explore_period(7199), 1);
        assert_eq!(explore_period(7200), 2);
    }
}
