//! The comments module of Whitespace: signed comments on posts, their
//! review, and who sees them.
//!
//! A writer's device signs a comment that names the post it answers
//! (`docs/protocol/comments.md`). The hub checks it, signs a record of it
//! with the hub media key, and keeps it waiting. A loop in the worker
//! ([`review_round`]) hands waiting comments to the
//! [`ws_core::CommentReviewer`] of the app state and records the verdicts:
//! pass publishes the comment, rephrase and hold keep it for its writer
//! with a reason, and a comment the reviewer cannot answer while it is
//! healthy leaves the queue as unreviewable. The crate README lists the
//! routes, the states and who sees which, and the decisions.
//!
//! The module depends on no other module crate and reads no other
//! module's tables. It asks the identity module for device keys, the hub
//! clock and account standing through [`ws_core::KeyDirectory`] and
//! [`ws_core::AccountStanding`], the posts module whether a post is
//! published and whose it is through [`ws_core::PublishedPosts`], the social
//! module about blocks through [`ws_core::BlockCheck`] and about followers
//! through [`ws_core::FollowGraph`], the organisations module about members
//! through [`ws_core::ActsFor`], and the
//! directory module for signed answers through [`ws_core::HubDirectory`].
//! It has records signed with the hub media key through the
//! [`ws_core::HubRecordSigner`] of the app state, which holds the key.
//!
//! # Tests
//!
//! The tests live in `tests/`, with helpers in `tests/common` that stand
//! in for the request verifier, the key directory, the posts and the
//! account standing: this crate may not depend on the identity or the
//! posts module. The tests in `bins/ws-api` run the routes with the real
//! ones.

mod error;
mod export;
mod review;
mod routes;
mod store;
mod text;

use std::sync::Arc;
use std::time::Duration;

use sqlx::{PgConnection, Postgres, Transaction};
use utoipa_axum::router::OpenApiRouter;
use ws_core::{
    AccountExport, AppState, CommentLimit, CommentOf, DecidedComment, HeldComment, LookupError,
    LookupFuture, Migration, Module, PublishedComments, ReviewCounts, ReviewDecision,
    ReviewDecisions, Subscription, Task,
};
use ws_protocol::{AccountId, ContentId};

pub use error::Code;
pub use review::{Round, RoundError, review_round};
pub use routes::{
    Appeal, BODY_LIMIT_BYTES, CommentDirectory, CommentPage, CommentReason, CommentState,
    DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT, MyComments, NO_STORE, NewComment, OwnComment,
    PublishedComment, WithheldComment,
};

/// The comments module.
#[derive(Debug, Default)]
pub struct Comments;

impl Comments {
    /// The module.
    pub fn new() -> Self {
        Self
    }
}

impl Module for Comments {
    fn name(&self) -> &'static str {
        "comments"
    }

    fn migrations(&self) -> Vec<Migration> {
        vec![
            Migration::new(
                1,
                "comments and their positions",
                include_str!("../migrations/0001_comments.sql"),
            ),
            Migration::new(
                2,
                "comments the post's author hid",
                include_str!("../migrations/0002_hidden.sql"),
            ),
            Migration::new(
                3,
                "comments a moderator removed",
                include_str!("../migrations/0003_withheld.sql"),
            ),
            Migration::new(
                4,
                "comments turned off for a post",
                include_str!("../migrations/0004_closed.sql"),
            ),
            Migration::new(
                5,
                "the appeal state of a comment",
                include_str!("../migrations/0005_appeals.sql"),
            ),
            Migration::new(
                6,
                "comments kept for a case",
                include_str!("../migrations/0006_kept.sql"),
            ),
            Migration::new(
                7,
                "how often the reviewer gave each verdict",
                include_str!("../migrations/0007_review_counts.sql"),
            ),
            Migration::new(
                8,
                "the comment a post's author pinned",
                include_str!("../migrations/0008_pins.sql"),
            ),
            Migration::new(
                9,
                "comments for the members of a project",
                include_str!("../migrations/0009_project.sql"),
            ),
            Migration::new(
                10,
                "comments from followers only",
                include_str!("../migrations/0010_followers.sql"),
            ),
            Migration::new(
                11,
                "what the review decided, for the writer",
                include_str!("../migrations/0011_review_decisions.sql"),
            ),
        ]
    }

    fn routes(&self) -> OpenApiRouter<AppState> {
        routes::router()
    }

    fn subscriptions(&self) -> Vec<Subscription> {
        vec![
            export::erase_on_deletion(),
            export::remove_on_post_deletion(),
            export::hide_on_block(),
        ]
    }

    fn account_export(&self) -> Option<Arc<dyn AccountExport>> {
        Some(Arc::new(export::CommentsExport))
    }

    fn tasks(&self) -> Vec<Task> {
        vec![
            review::task(),
            Task::every("release_kept", RELEASE_INTERVAL, |state| async move {
                release_kept(&state).await
            }),
            Task::every("clear_decisions", CLEAR_INTERVAL, |state| async move {
                clear_decisions(&state).await
            }),
        ]
    }
}

/// How often the worker looks for deleted comments that no case needs any
/// more.
const RELEASE_INTERVAL: Duration = Duration::from_secs(300);

/// How often the worker looks for decisions of the review past their time.
const CLEAR_INTERVAL: Duration = Duration::from_secs(3600);

/// One round of the task: removes what the review decided of the comments that
/// are gone, 184 days after the decision.
///
/// # Errors
///
/// A description fit for a log, which names no comment and no account.
pub async fn clear_decisions(state: &AppState) -> Result<(), String> {
    store::clear_decisions(state.pool())
        .await
        .map_err(|failure| export::handler_error(failure).to_string())
}

/// One round of the task: finishes the deletion of the comments that the hub
/// kept for a moderation case which needs them no more.
///
/// # Errors
///
/// A description fit for a log, which names no comment and no account.
pub async fn release_kept(state: &AppState) -> Result<(), String> {
    let cases = state
        .content_cases()
        .ok_or("the app cannot tell which comments a case needs")?;
    store::release(state.pool(), cases)
        .await
        .map_err(|failure| export::handler_error(failure).to_string())
}

/// The module's answer to modules that keep records about a comment, such
/// as the reports of the moderation module: whether a comment id names a
/// published comment, who wrote it and under which post; and the
/// withholding of a comment for a moderation decision; and to the posts
/// module, whose new post limits who may comment. The app puts it
/// into the [`AppState`] with [`AppState::with_published_comments`].
#[derive(Debug, Clone, Copy, Default)]
pub struct CommentRecords;

impl PublishedComments for CommentRecords {
    fn limit_comments<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        post_id: &'a ContentId,
        author: &'a AccountId,
        limit: CommentLimit,
    ) -> LookupFuture<'a, ()> {
        let commenters = match limit {
            CommentLimit::Followers => store::Commenters::Followers,
            CommentLimit::Nobody => store::Commenters::Nobody,
        };
        Box::pin(async move {
            store::write_commenters(conn, post_id, author, commenters)
                .await
                .map_err(lookup_error)
        })
    }

    fn sent_at<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        comment_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<i64>> {
        let sent =
            sqlx::query_scalar("SELECT received_at FROM comments.comments WHERE comment_id = $1");
        let id = comment_id.to_bytes();
        Box::pin(async move { Ok(sent.bind(id.to_vec()).fetch_optional(conn).await?) })
    }

    fn published_comment<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        comment_id: &'a ContentId,
        lock: bool,
    ) -> LookupFuture<'a, Option<CommentOf>> {
        Box::pin(async move {
            store::published(conn, comment_id, lock)
                .await
                .map_err(lookup_error)
        })
    }

    fn recent_writers<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        author: &'a AccountId,
        post_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<CommentOf>> {
        Box::pin(async move {
            store::recent_writers(conn, author, post_ids)
                .await
                .map_err(lookup_error)
        })
    }

    fn decided_comments<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        writer: &'a AccountId,
        ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<DecidedComment>> {
        Box::pin(async move {
            store::decided(conn, writer, ids)
                .await
                .map_err(lookup_error)
        })
    }

    fn review_decisions<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        writer: &'a AccountId,
        which: ReviewDecisions<'a>,
    ) -> LookupFuture<'a, Vec<ReviewDecision>> {
        Box::pin(async move {
            store::review_decisions(conn, writer, which)
                .await
                .map_err(lookup_error)
        })
    }

    fn review_counts<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        year: i32,
    ) -> LookupFuture<'a, Option<ReviewCounts>> {
        Box::pin(async move { store::review_counts(conn, year).await.map_err(lookup_error) })
    }

    fn held_comment<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        comment_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<HeldComment>> {
        Box::pin(async move { store::held(conn, comment_id).await.map_err(lookup_error) })
    }

    fn withhold<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        comment_id: &'a ContentId,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            store::withhold(conn, comment_id, case_id)
                .await
                .map_err(lookup_error)
        })
    }

    fn lift<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        comment_id: &'a ContentId,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            store::lift(conn, comment_id, case_id)
                .await
                .map_err(lookup_error)
        })
    }

    fn appealable_comment<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        comment_id: &'a ContentId,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Option<ContentId>> {
        Box::pin(async move {
            store::appealable(conn, comment_id, account)
                .await
                .map_err(lookup_error)
        })
    }

    fn publish_on_appeal<'a>(
        &'a self,
        tx: &'a mut Transaction<'static, Postgres>,
        comment_id: &'a ContentId,
        post_id: &'a ContentId,
        state: &'a AppState,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            store::publish_appealed(tx, state, comment_id, post_id)
                .await
                .map_err(lookup_error)
        })
    }

    fn set_appeal<'a>(
        &'a self,
        tx: &'a mut Transaction<'static, Postgres>,
        comment_id: &'a ContentId,
        appeal: &'a str,
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            store::set_appeal(tx, comment_id, appeal)
                .await
                .map_err(lookup_error)
        })
    }
}

/// A failure of the store as another module's call sees it. The calls
/// read or write one row and sign nothing.
fn lookup_error(failure: error::Failure) -> LookupError {
    match failure {
        error::Failure::Database(err) => LookupError::Database(err),
        error::Failure::Internal(what) => LookupError::Internal(what),
        error::Failure::SignInRequired
        | error::Failure::Refused { .. }
        | error::Failure::Problem(_)
        | error::Failure::HubKeyUnusable(_)
        | error::Failure::Busy => {
            LookupError::Internal("a call into the comments failed otherwise")
        }
    }
}
