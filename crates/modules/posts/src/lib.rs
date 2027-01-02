//! The posts module: publishing, reading and deleting posts with text and
//! images, a creator's posts and the following feed.
//!
//! A post is the signed envelope of section 5 of `docs/protocol/posts.md`.
//! The hub publishes it by section 12.1, signs a publication record with
//! its media key, serves both exactly as stored, and deletes the post by
//! section 5.3. The module keeps posts, deleted post ids and the hub media
//! keys that signed records, and nothing about who read what.
//!
//! The module reads key standings and the hub clock through
//! [`ws_core::KeyDirectory`], which the identity module implements, and
//! the follow graph through [`ws_core::FollowGraph`], which the social
//! module implements, and the manifests posts name, with the display hints
//! of their images and what the scan found of their videos and sound, through [`ws_core::ManifestRecords`], which the media
//! module implements. It answers the media module through
//! [`PostsManifests`] whether a post names a manifest. It reads no other
//! module's tables and depends on no other module crate. The app puts
//! these, and the [`ws_core::HubRecordSigner`] that signs publication
//! records with the hub media key, into the [`ws_core::AppState`].
//!
//! # Routes
//!
//! | Route | Signed | What it does |
//! |---|---|---|
//! | `PUT /posts/{post_id}` | yes | Publishes a post of the caller, or of an organisation they are an editor of |
//! | `GET /posts/{post_id}` | no | Reads a post and its record |
//! | `DELETE /posts/{post_id}` | yes | Deletes a post of the caller |
//! | `PUT /posts/{post_id}/pages` | yes | Says where a post of the caller shows |
//! | `DELETE /posts/{post_id}/pages/{page}` | yes | Takes a post off an organisation or a project, for its owners and admins |
//! | `PUT /posts/{post_id}/topic` | yes | Says what a post of the caller is about |
//! | `PUT /posts/{post_id}/area` | yes | Says which place a post of the caller is about |
//! | `GET /posts/own` | yes | The caller's own posts, also those nobody else reads, in pages |
//! | `GET /posts/{post_id}/publisher` | yes | Who published a post of an organisation, for its owners and admins |
//! | `GET /posts/by-account/{account}` | no | A creator's posts, in pages |
//! | `GET /posts/{post_id}/in-project` | yes | A post in a project, for its members |
//! | `GET /posts/highlights/{account}` | no | The highlights of a person, newest first |
//! | `GET /posts/explore` | no | A random sample of recent posts, in pages |
//! | `GET /posts/by-topic/{topic}` | no | The posts of one topic, newest first, in pages |
//! | `GET /posts/areas` | no | The places a post can be about |
//! | `GET /posts/by-area/{area}` | no | The posts about one place and those inside it, newest first, in pages |
//! | `GET /posts/search` | no | The posts with the words a person looks for, in pages |
//! | `GET /posts/feed` | yes | The caller's following feed, in pages |
//! | `GET /posts/withheld/{post_id}` | yes | A post of the caller that a moderator removed |
//! | `POST /posts/views` | yes | Counts a view of each post the caller's device showed |
//! | `GET /posts/views` | yes | How often posts of the caller were viewed |
//! | `GET /posts/collections` | no | The collections in Explore |
//! | `GET /posts/collections/{id}` | no | A collection with its posts |
//! | `GET /posts/staff/collections` | staff | The collections, also ended ones |
//! | `PUT /posts/staff/collections/{id}` | staff | Opens a collection or changes it |
//! | `DELETE /posts/staff/collections/{id}` | staff | Ends a collection now |
//! | `GET /posts/staff/candidates/{post_id}` | staff | A post as everyone reads it, and why no collection takes it |
//!
//! # No key standing, for now
//!
//! The module serves no key standing: not the account and revocation time
//! of the device key that signed a post, and not the hub media keys that
//! sign records. Sections 11 and 15 of the protocol require a viewer to
//! use signature-authenticated key standing even when the hub supplies it,
//! and an unsigned answer would make that depend on TLS. So a viewer
//! cannot complete section 11 from this module's answers alone. Signed
//! directory answers, and the hub key that signs them, get their own
//! protocol document and module change later.
//!
//! The hub itself still decides by key standing what it serves: a post
//! whose signing key was revoked at or before its receipt time is not
//! served. The module keeps every hub media key that signed a record in
//! its own table, for later signing and serving decisions. Nothing public
//! reads it yet.
//!
//! # Posts with images, video and sound
//!
//! A post with an image, a video or a recording names a manifest the media module accepted
//! through its publish gate. The hub checks the post with that manifest by
//! section 11, then the publish rule of section 12.1, then each file
//! against what its block says of it, using what the media module's scans
//! found. The record names the manifest with
//! the time the hub received it. Every route serves the manifest envelope
//! beside the post, and the display hints of each image, which are the
//! hub's own data and signed by nobody. The read of one post also serves the
//! signed derivations its videos and sound play from. See the README for the order of
//! the checks, the locks and the shape.
//!
//! # Times
//!
//! The receipt time and the publication time come from the hub clock of
//! the identity module. The receipt time is read after the shared lock on
//! the post's signing key and before the wait for the publication counter,
//! without storing it or locking the clock. The publication time is read
//! under the counter and stored, never before the receipt time. A
//! revocation of that key waits for the key's lock and then reads the same
//! clock, so its time R is never before the receipt time of a post the hub
//! accepted before it. Publications commit one after another through the
//! counter, so their publication times never decrease along their
//! sequence numbers. The two times differ when a publication waits for the
//! counter while the clock moves on. The store's module docs explain the
//! locks, why they cannot deadlock, and their cost. A retry that passes
//! verification against the original receipt time, of a post that is still
//! published, gets the original record with both timestamps intact. A
//! revocation recorded at the original receipt time makes the retry fail
//! with `wrong_signer`. A retry leaves the original record's timestamps
//! unchanged.
//!
//! # The publication request
//!
//! The hub records the request that asked for a post (section 12.2): what
//! the first accepted request carried, from
//! [`ws_core::SignedRequest::signed_parts`]. That is the signature header
//! value, the method, the path, the raw query, and the body with its
//! BLAKE3 hash, enough to verify the signature again with the hub's
//! audience. A retry keeps the first request. A deletion clears the body,
//! which holds the post, and keeps the rest. No answer shows any of it.
//!
//! # Order
//!
//! A creator's posts and the following feed use
//! [`ordering::Rule::NewestFirst`]: newest first by publication time, and
//! within a second the post the hub published later first. The explore
//! sample uses [`ordering::Rule::ExploreSample`]: a deterministic shuffle
//! the hub draws once per period with a random seed. A search uses
//! [`ordering::Rule::NewestFirst`] or [`ordering::Rule::OldestFirst`], as the
//! person chooses. A collection uses [`ordering::Rule::ChosenByStaff`]: the
//! order that curators stored. Every page names the
//! rule in `rule`. The [`ordering`] module docs give the rules and what
//! they may use. The following feed inserts nothing. Collapsing a run of
//! posts of one account is left to the app.
//!
//! A cursor is the sequence number of the last post a page served. So a
//! post published during a walk lands above the walk's place and is not
//! on it, and a walk never skips or repeats a post.
//!
//! # New posts in the feed
//!
//! The feed's `mark` is the highest sequence number of the whole hub in
//! the snapshot that served a page read without a cursor, also when that
//! publication is withheld, deleted or of an account the caller does not
//! follow. An answer with a withheld post equals the answer with that
//! post deleted, the mark included, but not the answer had it never been
//! published. The app passes the mark it kept as
//! `since` on every page of a walk. A post is new if its number is above
//! the mark, and the new posts of a walk come first, because the order is
//! the order of the numbers. The answer says how many posts of the page
//! are new (`new_posts`) and whether a new post follows (`caught_up`).
//! `since` changes no post of a page. Each page shows the accounts the
//! caller follows when it is read, so a newly followed account's posts
//! above the walk's place are not on that walk, and they are not new
//! against a mark taken after them: every new post is shown as new while
//! the follows stay the same. The same holds for a post attached to a
//! followed page after the mark: it comes at its own place and is not new.
//! The README gives the rule in full.
//!
//! Cursors and marks show sequence numbers, and so the number of
//! publications on the whole hub between two posts, or between a post and
//! a mark. A creator's list shows nothing about its account that the list
//! does not show anyway.
//!
//! A page reads in batches. Each batch makes one bounded index read per
//! followed account, at most the batch's rows, and merges them, so the
//! cost of a batch grows with the number of followed accounts and the
//! batch size, and not with their histories or the cursor's depth. A page
//! with no withheld rows in its way takes one batch. Withheld rows can add
//! batches, and nothing but the rows bounds how many: a run of withheld
//! posts, which only a holder of that account's keys can make, costs the
//! pages that pass it work that grows with the run. The store's module docs give the
//! query and the batches, and the README gives measured numbers.
//!
//! # Who sees what
//!
//! No answer holds a count but one: `GET /posts/views` tells an author how
//! often their posts were viewed, and an organisation's editors, admins and
//! owners those of its posts. Nobody reads who viewed them. The hub learns it
//! while it handles a report and does not keep it: see "Views" in the README. A
//! creator's list is public, as posts are in version 1 of the protocol,
//! and a list can be walked to the end, so the number of an account's
//! public posts is not secret. The feed is the caller's own. A post that
//! was never published, one that was deleted, one withheld for a
//! moderation decision, and one whose signing key was revoked at or before
//! its receipt time all read as `post_not_found`.
//!
//! # Answers
//!
//! Every refusal is an RFC 9457 problem with a `code` member, see
//! [`Code`], and a `block` member with the index of the block at fault
//! when one block is: for a refusal of the publish rule, and for a block
//! that does not parse. Every answer carries
//! `Cache-Control: no-store`, so a deleted post stops being served at
//! once.
//!
//! # Events
//!
//! A publication publishes `posts.post_published` and a deletion
//! `posts.post_deleted` through the outbox, in the same transaction, see
//! [`events`]. When the deleted post named a manifest, it publishes
//! `media.manifest_released` too. A retry, a second deletion, and a refused or failed request
//! publish nothing.
//!
//! # Withheld posts
//!
//! The moderation module withholds a post a moderator removed through
//! [`PostsRecords`] (`PublishedPosts::withhold`), in the transaction of
//! the decision: every other route and [`PostsRecords`] treat it as
//! deleted, to its author too, and the hub keeps it with the case id.
//! A reversal of the decision lifts it (`PublishedPosts::lift`) in the
//! transaction of the complaint's decision. Its author alone reads it,
//! with the case id, at `GET /posts/withheld/{post_id}`. The handler of
//! `moderation.post_removed` ([`ws_core::PostRemoved`]) does the same for
//! the events of decisions an earlier version recorded without
//! withholding. See the README.
//!
//! # Deleted accounts
//!
//! The handler of `identity.account_deleted` removes every row of the
//! deleted account, its deleted post ids included, and the section
//! `posts` of the account export holds every row of the account. A
//! deletion of a post locks the account's standing through
//! [`ws_core::AccountStanding`] and refuses a deleted account. The store's
//! module docs give the lock order and why nothing lands after an account
//! deletion.
//!
//! # Tests
//!
//! The tests of races live in the crate's own unit test target, in
//! `src/tests`, with the hooks of the module `hooks`, which exist only
//! under `cfg(test)`. The tests of the routes live in `tests/`. Both share
//! the helpers in `tests/common`, which stand in for the request verifier,
//! the key directory and the follow graph: this crate may not depend on
//! the identity or the social module. The tests in `bins/ws-api` run the
//! routes with the real ones.

mod check;
mod env;
mod error;
pub mod events;
mod export;
mod hooks;
pub mod ordering;
mod routes;
mod store;
#[cfg(test)]
mod tests;
mod text;

// Lets the helpers in `tests/common`, which `src/tests` shares with the
// integration tests, name this crate as `ws_posts` in both places.
#[cfg(test)]
extern crate self as ws_posts;

use std::sync::Arc;
use std::time::Duration;
use utoipa_axum::router::OpenApiRouter;

use sqlx::{PgConnection, Postgres, Transaction};
use ws_core::{
    AccountExport, AppState, HeldPost, LookupError, LookupFuture, ManifestRecords, ManifestUse,
    ManifestUsers, Migration, Module, Pages, PostDrafts, Problem, PublishedPosts, Reader,
    ShowsImage, SignedRequest, Subscription, Task,
};
use ws_protocol::post::SignedPost;
use ws_protocol::{AccountId, ContentId, UnixTime};

use crate::env::Env;

pub use error::Code;
pub use routes::{
    BODY_LIMIT_BYTES, DEFAULT_PAGE_LIMIT, FeedPage, MAX_HIGHLIGHTS, MAX_PAGE_LIMIT, NO_STORE,
    NewPost, PostPage, PostPlaces, PostReaders, PostView, PublishedDraft, PublishedView,
};

/// The posts module.
#[derive(Default)]
pub struct Posts {
    env: Env,
}

impl Posts {
    /// The module.
    pub fn new() -> Self {
        Self::default()
    }

    /// The same module, pausing at the points `hooks` asks for. Only in
    /// this crate's unit tests.
    #[cfg(test)]
    pub(crate) fn with_hooks(mut self, hooks: std::sync::Arc<dyn hooks::Hooks>) -> Self {
        self.env = self.env.with_hooks(hooks);
        self
    }
}

impl Module for Posts {
    fn name(&self) -> &'static str {
        "posts"
    }

    fn migrations(&self) -> Vec<Migration> {
        vec![
            Migration::new(
                1,
                "posts and hub media keys",
                include_str!("../migrations/0001_posts.sql"),
            ),
            Migration::new(
                2,
                "account deletion",
                include_str!("../migrations/0002_deletion.sql"),
            ),
            Migration::new(
                3,
                "the manifest a post names",
                include_str!("../migrations/0003_manifests.sql"),
            ),
            Migration::new(
                4,
                "posts withheld by a moderation decision",
                include_str!("../migrations/0004_withheld.sql"),
            ),
            Migration::new(
                5,
                "lifting a withholding",
                include_str!("../migrations/0005_lifted.sql"),
            ),
            Migration::new(
                6,
                "the explore sample",
                include_str!("../migrations/0006_explore.sql"),
            ),
            Migration::new(
                7,
                "posts kept for a case",
                include_str!("../migrations/0007_kept.sql"),
            ),
            Migration::new(
                8,
                "small explore samples",
                include_str!("../migrations/0008_explore_small.sql"),
            ),
            Migration::new(
                9,
                "posts in the voice of an organisation",
                include_str!("../migrations/0009_voice.sql"),
            ),
            Migration::new(
                10,
                "where a post shows",
                include_str!("../migrations/0010_places.sql"),
            ),
            Migration::new(
                11,
                "the posts on a timeline",
                include_str!("../migrations/0011_timelines.sql"),
            ),
            Migration::new(
                12,
                "posts of who left a private project",
                include_str!("../migrations/0012_author_left.sql"),
            ),
            Migration::new(
                13,
                "how often a post was viewed",
                include_str!("../migrations/0013_views.sql"),
            ),
            Migration::new(
                14,
                "the words of a post",
                include_str!("../migrations/0014_words.sql"),
            ),
            Migration::new(
                15,
                "the search by the words of posts",
                include_str!("../migrations/0015_words_indexes.sql"),
            ),
            Migration::new(
                16,
                "the topic of a post",
                include_str!("../migrations/0016_topics.sql"),
            ),
            Migration::new(
                17,
                "the posts of a topic",
                include_str!("../migrations/0017_topic_index.sql"),
            ),
            Migration::new(
                18,
                "highlights",
                include_str!("../migrations/0018_highlights.sql"),
            ),
            Migration::new(
                19,
                "the list of highlights",
                include_str!("../migrations/0019_highlights_index.sql"),
            ),
            Migration::new(
                20,
                "the topics moderators took off",
                include_str!("../migrations/0020_topics_removed.sql"),
            ),
            Migration::new(
                21,
                "the mark of an undisclosed advertisement",
                include_str!("../migrations/0021_marked_as_ad.sql"),
            ),
            Migration::new(
                22,
                "the collections in Explore",
                include_str!("../migrations/0022_collections.sql"),
            ),
            Migration::new(
                23,
                "what authors keep out of collections",
                include_str!("../migrations/0023_authors_and_collections.sql"),
            ),
            Migration::new(
                24,
                "the place a post is about",
                include_str!("../migrations/0024_areas.sql"),
            ),
            Migration::new(
                25,
                "the list of the posts about a place",
                include_str!("../migrations/0025_area_index.sql"),
            ),
            Migration::new(
                26,
                "which places have posts",
                include_str!("../migrations/0026_areas_with_posts.sql"),
            ),
            Migration::new(
                27,
                "who paid for a post",
                include_str!("../migrations/0027_paid.sql"),
            ),
            Migration::new(
                28,
                "the places moderators took off",
                include_str!("../migrations/0028_areas_removed.sql"),
            ),
            Migration::new(
                29,
                "every deleted post in the export",
                include_str!("../migrations/0029_deleted_index.sql"),
            ),
            Migration::new(
                30,
                "a feed from the index alone",
                include_str!("../migrations/0030_timeline_index_only.sql"),
            ),
            Migration::new(
                31,
                "organisations and projects in a feed from the index alone",
                include_str!("../migrations/0031_pages_index_only.sql"),
            ),
        ]
    }

    fn routes(&self) -> OpenApiRouter<AppState> {
        routes::router(self.env.clone())
    }

    fn subscriptions(&self) -> Vec<Subscription> {
        vec![
            export::erase_on_deletion(),
            export::withhold_on_removal(),
            export::leave_deleted_project(),
        ]
    }

    fn account_export(&self) -> Option<Arc<dyn AccountExport>> {
        Some(Arc::new(export::PostsExport))
    }

    fn tasks(&self) -> Vec<Task> {
        vec![
            Task::every("release_kept", RELEASE_INTERVAL, |state| async move {
                release_kept(&state).await
            }),
            Task::every("drop_collections", DROP_INTERVAL, |state| async move {
                drop_collections(&state).await
            }),
            Task::every("find_areas", AREAS_INTERVAL, |state| async move {
                find_areas(&state).await
            }),
            Task::every("index_posts", INDEX_INTERVAL, |state| async move {
                index_posts(&state).await
            }),
        ]
    }
}

/// How often the worker looks for deleted posts that no case needs any more.
const RELEASE_INTERVAL: Duration = Duration::from_secs(300);

/// One round of the task: deletes the posts their authors deleted that the
/// hub kept for a moderation case which needs them no more.
///
/// # Errors
///
/// A description fit for a log, which names no post and no account.
pub async fn release_kept(state: &AppState) -> Result<(), String> {
    let cases = state
        .content_cases()
        .ok_or("the app cannot tell which posts a case needs")?;
    store::release(state.pool(), cases)
        .await
        .map_err(|failure| export::handler_error(failure).to_string())
}

/// How often the worker looks for collections that ended long ago.
const DROP_INTERVAL: Duration = Duration::from_secs(3600);

/// One round of the task: deletes the collections that ended 184 days ago.
///
/// # Errors
///
/// A description fit for a log, which names no post and no account.
pub async fn drop_collections(state: &AppState) -> Result<(), String> {
    let directory = state.key_directory();
    let directory = directory.ok_or("the app has no key directory")?;
    store::collections::drop_old(state.pool(), directory)
        .await
        .map_err(|failure| export::handler_error(failure).to_string())
}

/// How often the worker looks which places have posts.
const AREAS_INTERVAL: Duration = Duration::from_secs(3600);

/// One round of the task: finds the places with posts that everyone reads, also
/// without an account, for the list of places.
///
/// # Errors
///
/// A description fit for a log, which names no post and no account.
pub async fn find_areas(state: &AppState) -> Result<(), String> {
    let access = state.reading_access();
    let reader = Reader::signed_out(access.ok_or("the app has no reading access")?);
    let find = async {
        let audience = routes::audience(state, reader)?;
        store::areas::find_with_posts(state.pool(), &audience).await
    };
    find.await
        .map_err(|failure| export::handler_error(failure).to_string())
}

/// How often the worker looks for posts without their words: those that a hub
/// from before the search published, also while an update still runs one.
const INDEX_INTERVAL: Duration = Duration::from_secs(300);

/// One round of the task: stores the words of every post that has none yet,
/// so that a search finds it.
///
/// # Errors
///
/// A description fit for a log, which names no post and no account.
pub async fn index_posts(state: &AppState) -> Result<(), String> {
    store::index(state.pool())
        .await
        .map_err(|failure| export::handler_error(failure).to_string())
}

/// Writes the views of posts that wait in the memory of this process, those of
/// all readers in one transaction. `ws-api` calls it every
/// [`ws_core::VIEW_WRITE_INTERVAL`] and when it stops. Views it fails to write
/// are lost: the hub cannot tell whether a commit without an answer happened,
/// and a number that is a little low harms nobody.
///
/// # Errors
///
/// A description fit for a log, which names no post and no account.
pub async fn write_views(state: &AppState) -> Result<(), String> {
    store::views::add(state.pool(), state.waiting_post_views().take())
        .await
        .map_err(|failure| export::handler_error(failure).to_string())
}

/// The module's answer to the media module: who still needs a manifest for a
/// post. The app puts it into the [`AppState`] with
/// [`AppState::with_manifest_users`].
#[derive(Debug, Clone, Copy, Default)]
pub struct PostsManifests;

impl ManifestUsers for PostsManifests {
    fn manifest_use<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_id: &'a ContentId,
    ) -> LookupFuture<'a, ManifestUse> {
        Box::pin(async move {
            store::manifest_use(conn, manifest_id)
                .await
                .map_err(LookupError::Database)
        })
    }

    fn content_manifest<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        post_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<ContentId>> {
        Box::pin(async move {
            store::post_manifest(conn, post_id)
                .await
                .map_err(lookup_error)
        })
    }

    fn contents<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_id: &'a ContentId,
    ) -> LookupFuture<'a, Vec<(ShowsImage, AccountId)>> {
        Box::pin(async move {
            let posts = store::posts_of(conn, manifest_id)
                .await
                .map_err(lookup_error)?;
            let posts = posts.into_iter();
            Ok(posts.map(|(id, by)| (ShowsImage::Post(id), by)).collect())
        })
    }
}

/// The module's check of a draft, by the rules of a publication. The app puts
/// it into the [`AppState`] with [`AppState::with_post_drafts`].
#[derive(Debug, Clone, Copy, Default)]
pub struct DraftChecks;

impl PostDrafts for DraftChecks {
    fn check_draft<'a>(
        &'a self,
        state: &'a AppState,
        asked: &'a SignedRequest,
        post: &'a SignedPost,
    ) -> LookupFuture<'a, Result<Option<UnixTime>, Box<Problem>>> {
        Box::pin(async move {
            match routes::check_draft(state, asked, post).await {
                Ok(passed_at) => Ok(Ok(passed_at)),
                Err(failure) => failure.answered().map(Err),
            }
        })
    }
}

/// The module's answer to modules that keep records about a post, such as
/// the likes of the social module: whether a post id names a post the hub
/// published, did not delete and does not withhold for a moderation decision,
/// that everyone or a member of its project reads, and whose it is. The app
/// puts it into the [`AppState`] with [`AppState::with_published_posts`].
#[derive(Default)]
pub struct PostsRecords {
    pages: Vec<Box<dyn Pages>>,
}

impl PostsRecords {
    /// The records of a hub with `pages` of organisations and projects. It
    /// takes a post on a page that is not among them for one that nobody reads
    /// there.
    pub fn new(pages: Vec<Box<dyn Pages>>) -> Self {
        Self { pages }
    }

    fn pages(&self) -> Vec<&dyn Pages> {
        self.pages.iter().map(|pages| &**pages).collect()
    }
}

fn lookup_error(failure: error::Failure) -> LookupError {
    match failure {
        error::Failure::Database(err) => LookupError::Database(err),
        error::Failure::Internal(what) => LookupError::Internal(what),
        // The lookups and the withholding read and write rows and sign
        // nothing.
        error::Failure::SignInRequired
        | error::Failure::Problem(_)
        | error::Failure::RateLimited(_)
        | error::Failure::Refused { .. }
        | error::Failure::HubKeyUnusable(_)
        | error::Failure::Busy => {
            LookupError::Internal("a lookup of published posts failed otherwise")
        }
    }
}

impl PublishedPosts for PostsRecords {
    fn sent_at<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        post_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<i64>> {
        let sent = sqlx::query_scalar("SELECT received_at FROM posts.posts WHERE post_id = $1");
        let id = post_id.to_bytes();
        Box::pin(async move { Ok(sent.bind(id.to_vec()).fetch_optional(conn).await?) })
    }

    fn published_by<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        person: &'a AccountId,
        post_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<ContentId>> {
        Box::pin(async move {
            store::published_by(conn, person, post_ids)
                .await
                .map_err(lookup_error)
        })
    }

    fn lock_post<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        post_id: &'a ContentId,
        reader: Option<&'a AccountId>,
    ) -> LookupFuture<'a, Option<AccountId>> {
        Box::pin(async move {
            store::lock_published(conn, &self.pages(), post_id, reader)
                .await
                .map_err(lookup_error)
        })
    }

    fn post_accounts<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        post_ids: &'a [ContentId],
        reader: Option<&'a AccountId>,
    ) -> LookupFuture<'a, Vec<(ContentId, AccountId)>> {
        Box::pin(async move {
            store::published_accounts(conn, &self.pages(), post_ids, reader)
                .await
                .map_err(lookup_error)
        })
    }

    fn post_views<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        author: &'a AccountId,
        post_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<(ContentId, u64)>> {
        Box::pin(async move {
            store::views::of(conn, author, post_ids, false)
                .await
                .map_err(lookup_error)
        })
    }

    fn closed_to<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        person: &'a AccountId,
        post_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<ContentId>> {
        Box::pin(async move {
            store::closed_to(conn, &self.pages(), person, post_ids)
                .await
                .map_err(lookup_error)
        })
    }

    fn private_project<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        post_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<AccountId>> {
        Box::pin(async move {
            store::private_project(conn, &self.pages(), post_id)
                .await
                .map_err(lookup_error)
        })
    }

    fn author_left<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        project: &'a [u8; 16],
        author: &'a AccountId,
        left: bool,
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            store::author_left(conn, project, author, left)
                .await
                .map_err(lookup_error)
        })
    }

    fn withhold<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        post_id: &'a ContentId,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            store::withhold(conn, post_id, case_id)
                .await
                .map_err(lookup_error)
        })
    }

    fn lift<'a>(
        &'a self,
        tx: &'a mut Transaction<'static, Postgres>,
        post_id: &'a ContentId,
        case_id: [u8; 16],
        next: Option<[u8; 16]>,
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            store::lift(tx, post_id, case_id, next)
                .await
                .map_err(lookup_error)
        })
    }

    fn take_topic<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        post_id: &'a ContentId,
        topic: &'a str,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            store::take_topic(conn, post_id, topic)
                .await
                .map_err(lookup_error)
        })
    }

    fn give_topic<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        post_id: &'a ContentId,
        topic: &'a str,
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            store::give_topic(conn, post_id, topic)
                .await
                .map_err(lookup_error)
        })
    }

    fn take_area<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        post_id: &'a ContentId,
        area: &'a str,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            store::take_area(conn, post_id, area)
                .await
                .map_err(lookup_error)
        })
    }

    fn give_area<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        post_id: &'a ContentId,
        area: &'a str,
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            store::give_area(conn, post_id, area)
                .await
                .map_err(lookup_error)
        })
    }

    fn mark_as_ad<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        post_id: &'a ContentId,
        marked: bool,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            store::mark_as_ad(conn, post_id, marked)
                .await
                .map_err(lookup_error)
        })
    }

    fn held_post<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        post_id: &'a ContentId,
        manifests: &'a dyn ManifestRecords,
    ) -> LookupFuture<'a, Option<HeldPost>> {
        Box::pin(async move {
            store::held(conn, post_id, manifests)
                .await
                .map_err(lookup_error)
        })
    }
}
