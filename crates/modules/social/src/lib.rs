//! The social module: the follow graph, blocks and the likes of posts and
//! stories.
//!
//! An account follows other accounts, blocks accounts and likes posts and
//! stories. The module keeps who follows whom and the two counts of each
//! account, who blocks whom, who likes which post or story and the total of
//! each, and nothing about who reads what.
//! It knows an account only by the [`AccountId`] of a signed request or of
//! a path. It reads no other module's tables and depends on no other
//! module crate.
//!
//! [`AccountId`]: ws_protocol::AccountId
//!
//! # Routes
//!
//! Every route is signed, and the account that acts is always the one that
//! signed.
//!
//! | Route | What it does |
//! |---|---|
//! | `PUT /social/following/{account}` | The caller follows the account |
//! | `DELETE /social/following/{account}` | The caller stops following it |
//! | `GET /social/following/{account}` | Whether the caller follows it |
//! | `GET /social/following` | The accounts the caller follows, in pages |
//! | `GET /social/followers` | The accounts that follow the caller, in pages |
//! | `DELETE /social/followers/{account}` | The caller removes a follower |
//! | `GET /social/me` | The caller's two counts |
//! | `GET /social/pages/{page}` | For the members of an organisation or project: how many follow it |
//! | `PUT /social/blocks/{account}` | The caller blocks the account |
//! | `DELETE /social/blocks/{account}` | The caller lifts the block |
//! | `GET /social/blocks/{account}` | Whether the caller blocks the account |
//! | `GET /social/blocks` | The accounts the caller blocks, in pages |
//! | `PUT /social/post-likes/{post_id}` | The caller likes the post |
//! | `DELETE /social/post-likes/{post_id}` | The caller takes back its like |
//! | `GET /social/post-likes` | Whether the caller likes each of up to 50 posts |
//! | `GET /social/post-likes/{post_id}/likers` | For the post's author: the total and who likes it, in pages. For the members of an organisation: the total of its post |
//! | `PUT /social/story-likes/{story_id}` | The caller likes the live story |
//! | `DELETE /social/story-likes/{story_id}` | The caller takes back its like |
//! | `GET /social/story-likes` | The live stories the caller likes, in pages |
//! | `GET /social/story-likes/{story_id}/likers` | As for a post, for a live story |
//!
//! # Who sees what
//!
//! Follower and following counts are visible to the account they belong
//! to and to nobody else, and so are the two lists: an account that could
//! page through another's list could count it. So every route answers
//! about the caller's own graph only. The two exceptions are for members: the
//! number of followers of their organisation or project, and the number of
//! likes of a post of their organisation, without names. Another module can
//! show the band of a person's followers, never the number, once that person
//! chose it ([`ws_core::FollowGraph::follower_bands`]). About another account X the caller
//! learns exactly three facts: whether the caller follows X, whether the
//! caller blocks X, and, through its own followers list, whether X follows
//! the caller. An admin of an organisation also learns whether that blocks X.
//! Only a follow also tells whether a person or a public page has
//! the id X.
//!
//! A like is a statement the liker makes to the post's author. The liker
//! sees its own like, and the author sees the total and who liked. For any
//! post but the caller's own or their organisation's, the list of likes answers exactly as for a
//! post that does not exist, so nobody else learns a total or a liker. A
//! like publishes no event, so the pair of liker and post is in the
//! module's tables and nowhere else.
//!
//! # Lists
//!
//! Both lists are in one stated order: newest follow first. A follow that
//! ends and begins again counts as new. There is no ranking and no
//! suggestion. A page holds at most `limit` accounts, 50 by default and
//! [`MAX_PAGE_LIMIT`] at most, and an opaque `next_cursor` leads to the
//! next page. A walk shows each account at most once, and shows every
//! follow that existed when it began and was not removed before the walk
//! reached it. The store's module docs explain why.
//!
//! A cursor is a position in the caller's own list of that kind. Any
//! well-formed cursor of the right list is accepted, also one the caller
//! made up, and it can only move the caller through its own list. A cursor
//! is refused with `invalid_cursor` only if it is malformed or belongs to
//! another list. Clients must still treat a cursor as opaque, because
//! its format may change.
//!
//! # Answers
//!
//! Every refusal is an RFC 9457 problem with a `code` member, see
//! [`Code`]. No route takes a body.
//!
//! | Code | Status |
//! |---|---|
//! | `malformed`, `invalid_cursor`, `invalid_limit` | 400 |
//! | `post_not_found`, `story_not_found`, `page_not_found` | 404 |
//! | `cannot_follow_self`, `cannot_block_self` | 422 |
//! | `following_limit_reached`, `follow_not_allowed`, `like_not_allowed`, `block_limit_reached` | 409 |
//! | `account_deleted` | 410 |
//!
//! Every answer carries `Cache-Control: no-store`.
//!
//! # Pages
//!
//! One follows people, organisations and projects. Whether an id is of an
//! organisation or a project, and whether its page is public, the module asks
//! [`ws_core::Pages`], and it records the kind with the follow. A deleted or
//! closed account and a closed organisation get `account_deleted`, and every
//! other id that is neither a person's nor a public page's gets
//! `page_not_found`. A follow whose page
//! stops being public stays and is left out of every answer until the page is
//! public again. It ends with the organisation, through
//! `identity.account_deleted`, or the project, through `projects.deleted`. A
//! follow from before the kind was recorded counts as one of the page that has
//! its id, or of a person while the hub has no [`ws_core::Pages`] of that
//! page's kind. Any well-formed id can be blocked.
//!
//! # Deleted accounts
//!
//! The module asks [`ws_core::AccountStanding`] whether an account was
//! deleted. Every write locks the standing of both its accounts first,
//! and refuses a deleted caller or followee with `account_deleted`. Every
//! read leaves deleted accounts out. The handler of
//! `identity.account_deleted` removes every follow of the deleted account
//! and to it, in batches, and the section `social` of the account export
//! lists both of an account's lists. The same handler removes the likes
//! the account gave and the likes of its posts and stories, and the export lists
//! both.
//! The store's module docs give the lock order.
//!
//! # Posts
//!
//! The module asks [`ws_core::PublishedPosts`] whether a post exists and
//! whose it is. A like locks the post id through it, so a deletion of the
//! post waits for a like in flight, and a like that waits for a deletion
//! finds the post gone. The handler of `posts.post_deleted`
//! ([`ws_core::PostDeleted`]) removes the likes of a deleted post. Every
//! read asks the posts module too, so the likes of a deleted post are
//! gone from every answer before the handler has run.
//!
//! # Stories
//!
//! A like of a story follows the rules of a like of a post, through
//! [`ws_core::PublishedStories`], and goes with the story: the handler of
//! `stories.story_ended` ([`ws_core::StoryEnded`]) removes the likes of one
//! that ended or that its author deleted, and no answer shows them from its end
//! on. The caller reads all its likes of live stories as one list, so it never
//! names the stories it opens.
//!
//! # The graph for other modules
//!
//! [`SocialGraph`] implements [`ws_core::FollowGraph`]: the following feed
//! of the posts module reads whom the caller follows through it, inside
//! its own transaction, without reading this module's tables. It answers
//! for one account at a time, and the caller shows the answer only to
//! that account.
//!
//! # Events
//!
//! Each change of the follow graph or the blocks publishes exactly one
//! event through the outbox, in the same transaction: `social.followed`,
//! `social.unfollowed`, `social.follower_removed`, `social.blocked` and
//! `social.unblocked`, see [`events`]. A block that also ends follows
//! publishes the unfollow and follower-removed events alongside the block
//! event. Each names the two accounts and nothing else. A request that
//! changes nothing publishes nothing, and neither does a refused or failed
//! one. A like and an unlike publish nothing at all.
//!
//! # Concurrency
//!
//! Every write runs at `READ COMMITTED`, locks the standing of its two
//! accounts, then the rows of its two accounts in the order of their ids, then changes the edge and both
//! counts in the same transaction. A like locks the post id, then the
//! standing of the liker and of the post's account, then the post's row,
//! and changes the like and the total under it. The store's module docs
//! give the reasons.
//!
//! # Tests
//!
//! The tests of races live in the crate's own unit test target, in
//! `src/tests`. There the module `hooks` adds named points at which a test
//! can hold an operation. The hooks exist only under `cfg(test)`. The
//! tests of the routes live in `tests/`. Both share the helpers in
//! `tests/common`, which use a stand-in verifier of signed requests: this
//! crate may not depend on the identity module. The tests in `bins/ws-api`
//! run the routes with the real verifier.

mod env;
mod error;
pub mod events;
mod export;
mod graph;
mod hooks;
mod routes;
mod store;
#[cfg(test)]
mod tests;
mod text;

// Lets the helpers in `tests/common`, which `src/tests` shares with the
// integration tests, name this crate as `ws_social` in both places.
#[cfg(test)]
extern crate self as ws_social;

use std::sync::Arc;

use utoipa_axum::router::OpenApiRouter;
use ws_core::{
    AccountExport, AppState, Migration, Module, Pages, PublishedPosts, PublishedStories,
    Subscription,
};

use crate::env::Env;

pub use error::Code;
pub use graph::{SocialBlockCheck, SocialGraph};
pub use routes::{
    AccountEntry, AccountPage, BODY_LIMIT_BYTES, BlockView, CountsView, DEFAULT_PAGE_LIMIT,
    FollowView, LikeView, LikedStories, LikersPage, LikesView, MAX_LIKE_QUERY, MAX_PAGE_LIMIT,
    NO_STORE, PageView, StoryLikeView, StoryLikersPage,
};
pub use store::{BLOCK_LIMIT, FOLLOWING_LIMIT};

/// The social module.
pub struct Social {
    env: Env,
    export: export::SocialExport,
}

impl Social {
    /// The module. `posts`, `stories` and the `pages` that say who is in a
    /// project answer its export, which has no [`AppState`].
    pub fn new(
        posts: impl PublishedPosts,
        stories: impl PublishedStories,
        pages: Vec<Box<dyn Pages>>,
    ) -> Self {
        Self {
            env: Env::default(),
            export: export::SocialExport {
                posts: Arc::new(posts),
                stories: Arc::new(stories),
                pages: pages.into(),
            },
        }
    }

    /// The same module, pausing at the points `hooks` asks for. Only in
    /// this crate's unit tests.
    #[cfg(test)]
    pub(crate) fn with_hooks(mut self, hooks: std::sync::Arc<dyn hooks::Hooks>) -> Self {
        self.env = self.env.with_hooks(hooks);
        self
    }
}

impl Module for Social {
    fn name(&self) -> &'static str {
        "social"
    }

    fn migrations(&self) -> Vec<Migration> {
        vec![
            Migration::new(
                1,
                "follows and counts",
                include_str!("../migrations/0001_follows.sql"),
            ),
            Migration::new(
                2,
                "deletion: accounts of earlier events, inbound follow index",
                include_str!("../migrations/0002_deletion.sql"),
            ),
            Migration::new(
                3,
                "likes of posts",
                include_str!("../migrations/0003_post_likes.sql"),
            ),
            Migration::new(4, "blocks", include_str!("../migrations/0004_blocks.sql")),
            Migration::new(
                5,
                "the kind of page a follow is of",
                include_str!("../migrations/0005_page_kinds.sql"),
            ),
            Migration::new(
                6,
                "likes of stories",
                include_str!("../migrations/0006_story_likes.sql"),
            ),
            Migration::new(
                7,
                "the key of the bands of followers",
                include_str!("../migrations/0007_band_key.sql"),
            ),
        ]
    }

    fn routes(&self) -> OpenApiRouter<AppState> {
        routes::router(self.env.clone())
    }

    fn subscriptions(&self) -> Vec<Subscription> {
        vec![
            export::erase_on_deletion(self.env.clone()),
            export::erase_on_project_end(self.env.clone()),
            export::remove_likes_on_post_deletion(self.env.clone()),
            export::remove_likes_on_story_end(self.env.clone()),
        ]
    }

    fn account_export(&self) -> Option<Arc<dyn AccountExport>> {
        Some(Arc::new(self.export.clone()))
    }
}
