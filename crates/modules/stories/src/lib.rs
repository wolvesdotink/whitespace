//! The stories module: publishing text and image stories, serving an
//! account's live stories until each ends, and deleting them, in the
//! Postgres schema `stories`.
//!
//! A story is the signed envelope of section 7 of
//! `docs/protocol/stories.md`. The hub publishes a story by section 10,
//! with its own clock as now and as the publication time P, signs the
//! publication record of the posts protocol with P through the
//! [`ws_core::HubRecordSigner`], and serves both exactly as stored until
//! the story ends at P plus 86400 seconds, an image story no longer than
//! until its manifest expires. For an image story the
//! manifest must already be published through the media module, and the
//! hub serves it with the manifest, display hints and delisted objects,
//! as the posts module does for a post with images. From then on no route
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
//! `media.manifest_released` when an image story is deleted, and keeps
//! nothing about who read a story. The moderation module withholds a story and
//! reads one a case names through [`ws_core::PublishedStories`], and the
//! task asks it through [`ws_core::StoryCases`] which ended stories a case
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
use tracing::warn;
use utoipa_axum::router::OpenApiRouter;
use ws_core::{
    AccountExport, AppState, CancellationToken, KeyDirectory, LookupFuture, ManifestUsers,
    Migration, Module, Subscription, Task, TaskExit,
};
use ws_protocol::ContentId;

pub use bodies::{
    DisplayHints, FollowedStories, FollowedStory, NewStory, StoryDirectory, StoryOrder, StoryPage,
    StoryPublished, StoryView,
};
pub use moderation::StoryRecords;
pub use routes::BODY_LIMIT_BYTES;
pub use store::{MAX_FOLLOWED_WITH_STORIES, MAX_LIVE_STORIES};

/// How long the task that removes ended stories waits between rounds. An
/// ended story's row stays about this long after its end while the worker
/// runs, served only in its owner's export.
pub const REMOVAL_INTERVAL: Duration = Duration::from_secs(300);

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
    fn names_manifest<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_id: &'a ContentId,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            if self.posts.names_manifest(conn, manifest_id).await? {
                return Ok(true);
            }
            let now = self.directory.peek_hub_clock(conn).await?;
            store::names_manifest(conn, manifest_id, now).await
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
        ]
    }

    fn routes(&self) -> OpenApiRouter<AppState> {
        routes::router()
    }

    fn subscriptions(&self) -> Vec<Subscription> {
        vec![export::erase_on_deletion()]
    }

    fn account_export(&self) -> Option<Arc<dyn AccountExport>> {
        Some(Arc::new(export::StoriesExport))
    }

    fn tasks(&self) -> Vec<Task> {
        vec![Task::new("remove_ended", remove_ended)]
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
        .story_cases()
        .ok_or("the app cannot tell which stories a case needs")?;
    store::remove_ended(state.pool(), directory, cases)
        .await
        .map_err(|failure| error::loggable(&failure))
}

async fn remove_ended(state: AppState, shutdown: CancellationToken) -> TaskExit {
    loop {
        tokio::select! {
            () = shutdown.cancelled() => return TaskExit::ShutDown,
            round = remove_ended_now(&state) => if let Err(why) = round {
                warn!(why, "stories: removing ended stories failed");
            },
        }
        tokio::select! {
            () = shutdown.cancelled() => return TaskExit::ShutDown,
            () = tokio::time::sleep(REMOVAL_INTERVAL) => {}
        }
    }
}
