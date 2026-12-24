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
//! [`Rule::OldestFirst`] is the same order from its other end. Only the search
//! has it, for whoever asks for it.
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
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use ws_crypto::ContentHash;
use ws_protocol::{AccountId, ContentId, UnixTime};

// Explore constants. They live here because the rule that uses them lives
// here, and the README states them with the rule.

/// How far back the explore sample reaches while that gives
/// [`EXPLORE_ENOUGH`] posts: 24 hours before the draw. 86400 seconds is
/// long enough for variety and short enough that every post in it is recent.
pub const EXPLORE_WINDOW_SECS: u64 = 86_400;

/// How long a sample holds at most: until the hour ends. 3600 seconds is
/// long enough that a walk finishes, and short enough that the sample stays
/// fresh.
pub const EXPLORE_PERIOD_SECS: u64 = 3_600;

/// A sample is small if the window gives fewer posts than this. It then
/// holds the newest posts of any age, up to this many. 100 is five full
/// pages of 20.
pub const EXPLORE_ENOUGH: u32 = 100;

/// How long a small sample holds at least. After that it is drawn again
/// once the hub published something. 60 seconds let a new post appear soon,
/// and keep strangers who ask on purpose to one draw a minute.
pub const EXPLORE_REDRAW_SECS: u64 = 60;

/// The most posts the sample holds, taken after the shuffle. 500 is 25
/// full pages of 20, more than a person scrolls through in an hour.
pub const EXPLORE_MAX_SAMPLE: u32 = 500;

/// How many posts one account may contribute to a sample: its newest
/// three. Without this limit an account that posted fifty
/// times in a day would be fifty times as likely to appear as one that
/// posted once. Three lets varied content through without crowding.
pub const EXPLORE_POSTS_PER_ACCOUNT: u32 = 3;

/// A topic needs this many candidates for a place of its own in each round of
/// the sample. With fewer, the same few posts would stand at the top of every
/// sample of the day. Ten are at least four accounts, see
/// [`EXPLORE_POSTS_PER_ACCOUNT`].
pub const EXPLORE_TOPIC_ENOUGH: usize = 10;

/// What a post is about, as its author says: at most one of this fixed list.
/// No signature covers it.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Topic {
    /// Art and design.
    Art,
    /// Photography.
    Photography,
    /// Music.
    Music,
    /// Film and series.
    Film,
    /// Books and writing.
    Books,
    /// Games.
    Games,
    /// Science and technology.
    Science,
    /// Nature and animals.
    Nature,
    /// Food.
    Food,
    /// Sport.
    Sport,
    /// Travel.
    Travel,
    /// Politics and society.
    Society,
}

impl Topic {
    /// Every topic.
    pub const ALL: [Self; 12] = [
        Self::Art,
        Self::Photography,
        Self::Music,
        Self::Film,
        Self::Books,
        Self::Games,
        Self::Science,
        Self::Nature,
        Self::Food,
        Self::Sport,
        Self::Travel,
        Self::Society,
    ];

    /// The word for the topic in paths, answers and the database.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Art => "art",
            Self::Photography => "photography",
            Self::Music => "music",
            Self::Film => "film",
            Self::Books => "books",
            Self::Games => "games",
            Self::Science => "science",
            Self::Nature => "nature",
            Self::Food => "food",
            Self::Sport => "sport",
            Self::Travel => "travel",
            Self::Society => "society",
        }
    }

    /// The topic that `word` stands for, if there is one.
    pub fn from_word(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|topic| topic.as_str() == word)
    }
}

/// The public attributes of one post that ordering may use: what its
/// publication record states, which anyone can verify, the hub's
/// publication order, and the topic and the pages its author chose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PostAttributes {
    /// The post id.
    pub post_id: ContentId,
    /// The account the post was published for.
    pub account: AccountId,
    /// The organisation and the project whose pages the post shows on, for a
    /// list built from the follow graph.
    pub pages: [Option<AccountId>; 2],
    /// The topic its author gave the post.
    pub topic: Option<Topic>,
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
    /// The people and pages the reader follows, for a list built from them, or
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
    /// Oldest first: the order of [`Rule::NewestFirst`] from its other end.
    OldestFirst,
    /// A random sample of recent posts, the same for everyone who asks in
    /// the same period: an hour, or less while the hub has few posts. The
    /// hub draws the order once per period at random,
    /// and nobody can know it before the period is drawn. Of each 13 posts,
    /// one is from each topic with enough recent posts, and the other places
    /// go to all other posts, also those without a topic. Nothing about
    /// the caller, and no count of likes, comments or follows, decides
    /// the order.
    ExploreSample,
}

impl Rule {
    /// The name of the rule in an answer.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NewestFirst => "newest_first",
            Self::OldestFirst => "oldest_first",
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
            Self::OldestFirst => Some("seq ASC"),
            Self::ExploreSample => None,
        }
    }

    /// Whether `a` comes before `b` in a list by this rule, if the rule
    /// orders by comparison. `ExploreSample` reads by stored position
    /// and never compares posts at runtime.
    pub fn compare(self, a: &PostAttributes, b: &PostAttributes) -> Option<Ordering> {
        match self {
            Self::NewestFirst => Some(b.seq.cmp(&a.seq)),
            Self::OldestFirst => Some(a.seq.cmp(&b.seq)),
            Self::ExploreSample => None,
        }
    }

    /// The candidates of `input` in the order of this rule. For a list
    /// built from the follow graph, only posts of followed accounts and on
    /// followed pages stay.
    /// For [`Rule::ExploreSample`], the order is a deterministic shuffle
    /// by the seed, BLAKE3(seed || post_id), lowest hash first, dealt out in
    /// rounds that take equally from every topic.
    pub fn order(self, input: OrderingInput) -> Vec<PostAttributes> {
        let OrderingInput {
            mut posts,
            follows,
            seed,
        } = input;
        if let Some(follows) = follows {
            posts.retain(|post| {
                let mut shown = post.pages.iter().flatten().chain([&post.account]);
                shown.any(|page| follows.contains(page))
            });
        }
        match self {
            Self::NewestFirst => {
                posts.sort_by_key(|a| std::cmp::Reverse(a.seq));
            }
            Self::OldestFirst => posts.sort_by_key(|a| a.seq),
            Self::ExploreSample => {
                posts.sort_by_cached_key(|a| explore_key(&seed, &a.post_id));
                posts = in_rounds(posts);
            }
        }
        posts
    }
}

/// `shuffled` in rounds with one place for each topic and one more. A topic
/// with at least [`EXPLORE_TOPIC_ENOUGH`] posts takes its place in every round
/// until it has no more. All other posts, with a topic or without, share the
/// other places. Within a round, and among the posts for the same places, the
/// order stays.
fn in_rounds(shuffled: Vec<PostAttributes>) -> Vec<PostAttributes> {
    let mut large: BTreeMap<Topic, usize> = BTreeMap::new();
    for topic in shuffled.iter().filter_map(|post| post.topic) {
        *large.entry(topic).or_default() += 1;
    }
    large.retain(|_, posts| *posts >= EXPLORE_TOPIC_ENOUGH);
    let others = Topic::ALL.len() + 1 - large.len();
    let mut dealt: BTreeMap<Option<Topic>, usize> = BTreeMap::new();
    let mut rounds: Vec<(usize, PostAttributes)> = shuffled
        .into_iter()
        .map(|post| {
            let topic = post.topic.filter(|topic| large.contains_key(topic));
            let before = dealt.entry(topic).or_default();
            let round = *before / if topic.is_some() { 1 } else { others };
            *before += 1;
            (round, post)
        })
        .collect();
    rounds.sort_by_key(|(round, _)| *round);
    rounds.into_iter().map(|(_, post)| post).collect()
}

/// The sort key of a post in the explore sample: BLAKE3(seed || post_id).
/// Deterministic: the same seed and post id give the same key.
pub fn explore_key(seed: &[u8; 32], post_id: &ContentId) -> [u8; 32] {
    let mut buf = [0u8; 65];
    buf[..32].copy_from_slice(seed);
    buf[32..].copy_from_slice(&post_id.to_bytes());
    *ContentHash::of(&buf).as_bytes()
}

/// The number of a period that begins at a time: its minute.
pub fn explore_period(now_secs: u64) -> u64 {
    now_secs / EXPLORE_REDRAW_SECS
}

/// The first number a period of the same hour can have.
pub fn explore_hour(period: u64) -> u64 {
    period - period % (EXPLORE_PERIOD_SECS / EXPLORE_REDRAW_SECS)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A post with sequence number `seq`, published at `at`.
    fn post(seq: u64, account: u8, at: u64) -> PostAttributes {
        PostAttributes {
            post_id: ContentId::of(&seq.to_be_bytes()),
            account: AccountId::from_bytes([account; 16]),
            pages: [None, None],
            topic: None,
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
    fn a_list_from_the_follow_graph_keeps_followed_accounts_and_pages_only() {
        let on_page = |post: PostAttributes, page: u8| PostAttributes {
            pages: [None, Some(AccountId::from_bytes([page; 16]))],
            ..post
        };
        let ordered = Rule::NewestFirst.order(OrderingInput {
            posts: vec![
                post(1, 1, 10),
                on_page(post(3, 2, 30), 4),
                on_page(post(2, 4, 20), 3),
            ],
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
        for rule in [Rule::NewestFirst, Rule::OldestFirst, Rule::ExploreSample] {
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
    fn a_topic_has_one_word() {
        for topic in Topic::ALL {
            let word = topic.as_str();
            assert_eq!(serde_json::to_value(topic).ok(), Some(word.into()));
            assert_eq!(Topic::from_word(word), Some(topic));
        }
    }

    #[test]
    fn each_round_of_the_sample_takes_equally_from_every_large_topic() {
        // Of 300 posts, 100 are about music and 10 about food. The 2 about
        // travel are too few, and stand among the 188 without a topic.
        let topic_of = |n: u64| match n {
            1..=100 => Some(Topic::Music),
            101..=110 => Some(Topic::Food),
            111..=112 => Some(Topic::Travel),
            _ => None,
        };
        let posts = (1..=300).map(|n| PostAttributes {
            topic: topic_of(n),
            ..post(n, 1, n)
        });
        let sample = Rule::ExploreSample.order(OrderingInput {
            posts: posts.collect(),
            follows: None,
            seed: [7; 32],
        });
        let of = |round: &[PostAttributes], topic| {
            round.iter().filter(|post| post.topic == topic).count()
        };
        let mut rounds = sample.chunks(13);
        for round in rounds.by_ref().take(10) {
            let topics = [Topic::Music, Topic::Food].map(|topic| of(round, Some(topic)));
            assert_eq!(topics, [1, 1]);
        }
        // Without food, a round has 12 posts: the others are not its heirs.
        let rest: Vec<PostAttributes> = rounds.flatten().copied().collect();
        assert!(
            rest.chunks(12)
                .take(7)
                .all(|round| of(round, Some(Topic::Music)) == 1)
        );
        assert_eq!(sample.len(), 300);
    }

    #[test]
    fn the_explore_order_depends_on_the_seed_and_the_post_ids_only() {
        let order = |posts: Vec<PostAttributes>, seed: u8| -> Vec<ContentId> {
            Rule::ExploreSample
                .order(OrderingInput {
                    posts,
                    follows: None,
                    seed: [seed; 32],
                })
                .iter()
                .map(|post| post.post_id)
                .collect()
        };
        let posts: Vec<PostAttributes> = (1..=20).map(|n| post(n, 1, 100 + n)).collect();
        // The same post ids, with every other attribute changed.
        let others: Vec<PostAttributes> = posts
            .iter()
            .map(|p| PostAttributes {
                post_id: p.post_id,
                ..post(100 - p.seq, 99, 900 - p.seq)
            })
            .collect();
        assert_eq!(order(posts.clone(), 7), order(others, 7));
        assert_ne!(order(posts.clone(), 7), order(posts, 8));
    }
}
