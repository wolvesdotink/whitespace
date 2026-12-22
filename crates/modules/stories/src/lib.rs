//! The stories module: publishing text and image stories, serving an
//! account's live stories until each ends, and deleting them, in the
//! Postgres schema `stories`.
//!
//! A story is the signed envelope of section 7 of
//! `docs/protocol/stories.md`. The hub publishes a story by section 10,
//! with its own clock as now and as the publication time P, signs the
//! publication record of the posts protocol with P through the
//! [`ws_core::HubRecordSigner`], and serves both exactly as stored until
//! the story ends at P plus 86400 seconds. For an image story the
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
//! reads no other module's tables, publishes no events and keeps nothing
//! about who read a story. The README holds the routes, the refusals and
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

mod error;
mod export;
mod routes;
mod store;

use std::sync::Arc;
use std::time::Duration;

use sqlx::PgConnection;
use tracing::warn;
use utoipa_axum::router::OpenApiRouter;
use ws_core::{
    AccountExport, AppState, CancellationToken, KeyDirectory, LookupError, LookupFuture,
    ManifestUsers, Migration, Module, Subscription, Task, TaskExit,
};
use ws_protocol::ContentId;

pub use routes::{
    BODY_LIMIT_BYTES, DisplayHints, FollowedStories, FollowedStory, NewStory, StoryDirectory,
    StoryOrder, StoryPage, StoryPublished, StoryView,
};
pub use store::{MAX_FOLLOWED_WITH_STORIES, MAX_LIVE_STORIES};

/// How long the task that removes ended stories waits between rounds. An
/// ended story's row stays about this long after its end while the worker
/// runs, served only in its owner's export.
pub const REMOVAL_INTERVAL: Duration = Duration::from_secs(300);

/// The module's answer to the media module: whether a live story names a
/// manifest. A story holds its manifest only while it is live by the hub
/// clock.
pub struct StoriesManifests {
    directory: Box<dyn KeyDirectory>,
}

impl std::fmt::Debug for StoriesManifests {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoriesManifests").finish_non_exhaustive()
    }
}

impl StoriesManifests {
    /// A manifest check that reads the hub clock through `directory`.
    pub fn new(directory: impl KeyDirectory) -> Self {
        Self {
            directory: Box::new(directory),
        }
    }

    /// Whether a live, non-deleted, non-ended story names `manifest_id`.
    pub fn names_manifest<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_id: &'a ContentId,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            let now = self.directory.peek_hub_clock(conn).await?;
            let ended = i64::try_from(
                now.as_secs()
                    .saturating_sub(ws_protocol::limits::STORY_LIFETIME_SECS),
            )
            .map_err(|_| LookupError::Internal("a time beyond the database"))?;
            store::names_manifest(conn, manifest_id, ended)
                .await
                .map_err(LookupError::Database)
        })
    }
}

/// A [`ManifestUsers`] that checks both a primary (posts) and a
/// secondary (stories) source. The media module's deletion calls
/// [`ManifestUsers::names_manifest`]: this returns true when either
/// a post or a live story names the manifest.
pub struct ChainedManifestUsers<P: ManifestUsers> {
    primary: P,
    stories: StoriesManifests,
}

impl<P: ManifestUsers + std::fmt::Debug> std::fmt::Debug for ChainedManifestUsers<P> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChainedManifestUsers")
            .field("primary", &self.primary)
            .finish_non_exhaustive()
    }
}

impl<P: ManifestUsers> ChainedManifestUsers<P> {
    /// Wraps `primary` and adds the stories module's check through
    /// `stories`.
    pub fn new(primary: P, stories: StoriesManifests) -> Self {
        Self { primary, stories }
    }
}

impl<P: ManifestUsers> ManifestUsers for ChainedManifestUsers<P> {
    fn names_manifest<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_id: &'a ContentId,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            if self.primary.names_manifest(conn, manifest_id).await? {
                return Ok(true);
            }
            self.stories.names_manifest(conn, manifest_id).await
        })
    }

    fn post_manifest<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        post_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<ContentId>> {
        self.primary.post_manifest(conn, post_id)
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
/// by the hub clock, deleted or not, and returns how many. The worker runs
/// it every [`REMOVAL_INTERVAL`].
///
/// # Errors
///
/// A description fit for a log, which names no story and no account.
pub async fn remove_ended_now(state: &AppState) -> Result<u64, String> {
    let directory = state
        .key_directory()
        .ok_or("the app has no key directory")?;
    store::remove_ended(state.pool(), directory)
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
