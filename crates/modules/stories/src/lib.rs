//! The stories module: publishing text, image and video stories, serving an
//! account's live stories until each ends, and deleting them, in the
//! Postgres schema `stories`.
//!
//! A story is the signed envelope of section 7 of
//! `docs/protocol/stories.md`. The hub publishes a story by section 10,
//! with its own clock as now and as the publication time P, signs the
//! publication record of the posts protocol with P through the
//! [`ws_core::HubRecordSigner`], and serves both exactly as stored until
//! the story ends at P plus 86400 seconds, one with media no longer than
//! until its manifest expires. For an image or a video story the
//! manifest must already be published through the media module, and the
//! hub serves it with the manifest, display hints, delisted objects and
//! derivations, as the posts module does for a post with media. From then on no route
//! but the owner's own export serves the story or its record, whatever
//! the worker's task has done; the task removes ended rows.
//!
//! The module reads key standings and the hub clock through
//! [`ws_core::KeyDirectory`], account standings through
//! [`ws_core::AccountStanding`], whom an account follows through
//! [`ws_core::FollowGraph`], the signed directory answers it serves
//! through [`ws_core::HubDirectory`], and the media manifests through
//! [`ws_core::ManifestRecords`]. It depends on no other module crate,
//! reads no other module's tables, publishes
//! `stories.story_ended` when a story ended, is deleted or loses its project, and
//! `media.manifest_released` when one with media does, and keeps
//! nothing about who read a story. The moderation module withholds a story and
//! reads one a case names through [`ws_core::PublishedStories`], and the
//! task asks it through [`ws_core::ContentCases`] which ended stories a case
//! still needs. The README holds the routes, the refusals and
//! the decisions; `src/store.rs` the locks.

// Bytes from strangers reach this crate. In code outside tests, no index,
// slice, arithmetic, cast or call in the lists of clippy.toml may panic or
// wrap: use get, checked_*, try_from and iterators. See docs/engineering.md,
// "Types that refuse wrong states".
#![cfg_attr(
    not(test),
    warn(
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::string_slice,
        clippy::disallowed_methods,
        clippy::disallowed_macros
    )
)]

mod bodies;
mod error;
mod export;
mod moderation;
mod routes;
mod store;

use std::sync::Arc;
use std::time::Duration;

use sqlx::PgConnection;
use utoipa_axum::router::OpenApiRouter;
use ws_core::{
    AccountExport, AppState, KeyDirectory, LookupFuture, ManifestUse, ManifestUsers, Migration,
    Module, Problem, ShowsImage, SignedRequest, StoryDrafts, Subscription, Task,
};
use ws_protocol::story::{MentionOpening, SignedStory};
use ws_protocol::{AccountId, ContentId, UnixTime};

pub use bodies::{
    DisplayHints, FollowedStories, FollowedStory, NewStory, StoryDirectory, StoryOrder, StoryPage,
    StoryPublished, StoryPublisher, StoryView,
};
pub use moderation::StoryRecords;
pub use routes::BODY_LIMIT_BYTES;
pub use store::{MAX_FOLLOWED_WITH_STORIES, MAX_LIVE_STORIES};

/// How long the task that removes ended stories waits between rounds. An
/// ended story's row stays about this long after its end while the worker
/// runs, served only in its owner's export.
pub const REMOVAL_INTERVAL: Duration = Duration::from_secs(300);

/// Whether this hub takes a video as a story, as an extension of its
/// [`AppState`]. A hub without the extension takes none. It concerns new
/// stories alone: one that is published stays readable until it ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VideoStories {
    /// A new one gets `unsupported_block`.
    #[default]
    Off,
    /// The hub publishes them.
    On,
}

/// The module's check of a draft, by the rules of a publication. The app puts
/// it into the [`AppState`] with [`AppState::with_story_drafts`].
#[derive(Debug, Clone, Copy, Default)]
pub struct DraftChecks;

impl StoryDrafts for DraftChecks {
    fn check_draft<'a>(
        &'a self,
        state: &'a AppState,
        asked: &'a SignedRequest,
        story: &'a SignedStory,
        mention: Option<&'a MentionOpening>,
    ) -> LookupFuture<'a, Result<Option<UnixTime>, Box<Problem>>> {
        Box::pin(async move {
            match routes::check_draft(state, asked, story, mention).await {
                Ok(passed_at) => Ok(Ok(passed_at)),
                Err(failure) => failure.answered().map(Err),
            }
        })
    }
}

/// The questions of the media module, answered for two modules: whether a
/// post names a manifest, by `posts`, or a story that has not ended by the
/// hub clock, and which manifest a post or a story names.
pub struct ChainedManifestUsers<P> {
    posts: P,
    directory: Box<dyn KeyDirectory>,
}

impl<P> std::fmt::Debug for ChainedManifestUsers<P> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChainedManifestUsers")
            .finish_non_exhaustive()
    }
}

impl<P: ManifestUsers> ChainedManifestUsers<P> {
    /// The answers of `posts`, and those of the stories module with the
    /// hub clock of `directory`.
    pub fn new(posts: P, directory: impl KeyDirectory) -> Self {
        Self {
            posts,
            directory: Box::new(directory),
        }
    }
}

impl<P: ManifestUsers> ManifestUsers for ChainedManifestUsers<P> {
    fn manifest_use<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_id: &'a ContentId,
    ) -> LookupFuture<'a, ManifestUse> {
        Box::pin(async move {
            let now = self.directory.peek_hub_clock(conn).await?;
            let stories = store::manifest_use(conn, manifest_id, now).await?;
            Ok(stories.max(self.posts.manifest_use(conn, manifest_id).await?))
        })
    }

    fn content_manifest<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        content_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<ContentId>> {
        Box::pin(async move {
            // A content id is the digest of one envelope, so it names a post
            // or a story, never both.
            match self.posts.content_manifest(conn, content_id).await? {
                Some(manifest) => Ok(Some(manifest)),
                None => Ok(store::manifest_of(conn, content_id).await?),
            }
        })
    }

    fn contents<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_id: &'a ContentId,
    ) -> LookupFuture<'a, Vec<(ShowsImage, AccountId)>> {
        Box::pin(async move {
            let mut contents = self.posts.contents(conn, manifest_id).await?;
            let stories = store::stories_of(conn, manifest_id).await?;
            contents.extend(
                stories
                    .into_iter()
                    .map(|(id, by)| (ShowsImage::Story(id), by)),
            );
            Ok(contents)
        })
    }
}

/// The stories module.
#[derive(Debug, Default)]
pub struct Stories;

impl Stories {
    /// The module.
    pub fn new() -> Self {
        Self
    }
}

impl Module for Stories {
    fn name(&self) -> &'static str {
        "stories"
    }

    fn migrations(&self) -> Vec<Migration> {
        vec![
            Migration::new(1, "stories", include_str!("../migrations/0001_stories.sql")),
            Migration::new(
                2,
                "stories",
                include_str!("../migrations/0002_manifest.sql"),
            ),
            Migration::new(
                3,
                "stories",
                include_str!("../migrations/0003_moderation.sql"),
            ),
            Migration::new(
                4,
                "stories their authors deleted, kept for a case",
                include_str!("../migrations/0004_author_deleted.sql"),
            ),
            Migration::new(
                5,
                "stories in the voice of an organisation",
                include_str!("../migrations/0005_voice.sql"),
            ),
            Migration::new(
                7,
                "stories in a project",
                include_str!("../migrations/0007_project.sql"),
            ),
            Migration::new(
                8,
                "how often a story was viewed",
                include_str!("../migrations/0008_views.sql"),
            ),
            Migration::new(
                9,
                "who a story mentions",
                include_str!("../migrations/0009_mention.sql"),
            ),
            Migration::new(
                10,
                "the mark of an advertisement",
                include_str!("../migrations/0010_marked_as_ad.sql"),
            ),
            Migration::new(
                11,
                "who paid for a story",
                include_str!("../migrations/0011_paid.sql"),
            ),
        ]
    }

    fn routes(&self) -> OpenApiRouter<AppState> {
        routes::router()
    }

    fn subscriptions(&self) -> Vec<Subscription> {
        vec![
            export::erase_on_deletion(),
            export::end_with_project(),
            export::end_mentions_on_block(),
        ]
    }

    fn account_export(&self) -> Option<Arc<dyn AccountExport>> {
        Some(Arc::new(export::StoriesExport))
    }

    fn tasks(&self) -> Vec<Task> {
        vec![Task::every(
            "remove_ended",
            REMOVAL_INTERVAL,
            |state| async move { remove_ended_now(&state).await.map(drop) },
        )]
    }
}

/// One round of the task: removes the rows of every story that has ended
/// by the hub clock, deleted or not, unless a moderation case needs the
/// story, and returns how many. The worker runs it every
/// [`REMOVAL_INTERVAL`].
///
/// # Errors
///
/// A description fit for a log, which names no story and no account.
pub async fn remove_ended_now(state: &AppState) -> Result<u64, String> {
    let directory = state
        .key_directory()
        .ok_or("the app has no key directory")?;
    let cases = state
        .content_cases()
        .ok_or("the app cannot tell which stories a case needs")?;
    store::remove_ended(state.pool(), directory, cases)
        .await
        .map_err(|failure| error::loggable(&failure))
}

/// Writes the views of stories that wait in the memory of this process, as the
/// posts module does for posts.
///
/// # Errors
///
/// A description fit for a log, which names no story and no account.
pub async fn write_views(state: &AppState) -> Result<(), String> {
    store::views::add(state.pool(), state.waiting_story_views().take())
        .await
        .map_err(|failure| error::loggable(&failure))
}
