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
//! published and whose it is through [`ws_core::PublishedPosts`], and the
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

use sqlx::PgConnection;
use utoipa_axum::router::OpenApiRouter;
use ws_core::{
    AccountExport, AppState, AppealCaseComment, AppealableComment, CommentOf, HeldComment,
    LookupError, LookupFuture, Migration, Module, PublishedComments, Subscription, Task,
};
use ws_protocol::{AccountId, ContentId};

pub use error::Code;
pub use review::{Round, RoundError, review_round};
pub use routes::{
    BODY_LIMIT_BYTES, CommentDirectory, CommentPage, CommentReason, CommentState,
    DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT, MyComments, NO_STORE, NewComment, OwnComment,
    PublishedComment, WithheldComment,
};
pub use store::AppealedComment;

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
        ]
    }

    fn routes(&self) -> OpenApiRouter<AppState> {
        routes::router()
    }

    fn subscriptions(&self) -> Vec<Subscription> {
        vec![
            export::erase_on_deletion(),
            export::remove_on_post_deletion(),
        ]
    }

    fn account_export(&self) -> Option<Arc<dyn AccountExport>> {
        Some(Arc::new(export::CommentsExport))
    }

    fn tasks(&self) -> Vec<Task> {
        vec![review::task()]
    }
}

/// The module's answer to modules that keep records about a comment, such
/// as the reports of the moderation module: whether a comment id names a
/// published comment, who wrote it and under which post; and the
/// withholding of a comment for a moderation decision. The app puts it
/// into the [`AppState`] with [`AppState::with_published_comments`].
#[derive(Debug, Clone, Copy, Default)]
pub struct CommentRecords;

impl PublishedComments for CommentRecords {
    fn published_comment<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        comment_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<CommentOf>> {
        Box::pin(async move {
            store::published(conn, comment_id)
                .await
                .map(|found| found.map(|(writer, post_id)| CommentOf { writer, post_id }))
                .map_err(lookup_error)
        })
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
    ) -> LookupFuture<'a, Option<AppealableComment>> {
        Box::pin(async move {
            store::appealable(conn, comment_id, account)
                .await
                .map_err(lookup_error)
        })
    }

    fn publish_on_appeal<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        comment_id: &'a ContentId,
        published_at: i64,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            store::publish_appealed(conn, comment_id, published_at)
                .await
                .map_err(lookup_error)
        })
    }

    fn set_appeal_open<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        comment_id: &'a ContentId,
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            store::set_appeal(conn, comment_id, "open")
                .await
                .map_err(lookup_error)
        })
    }

    fn set_appeal_rejected<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        comment_id: &'a ContentId,
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            store::set_appeal(conn, comment_id, "rejected")
                .await
                .map_err(lookup_error)
        })
    }

    fn comment_for_appeal<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        comment_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<AppealCaseComment>> {
        Box::pin(async move {
            let held = store::comment_for_appeal(conn, comment_id)
                .await
                .map_err(lookup_error)?;
            Ok(held.map(|c| AppealCaseComment {
                held: c.held,
                reason: c.reason,
                envelope: c.envelope,
                record: c.record,
                signer_key_id: c.signer_key_id,
                media_key_id: c.media_key_id,
            }))
        })
    }
}

/// A failure of the store as another module's call sees it. The calls
/// read or write one row and sign nothing.
fn lookup_error(failure: error::Failure) -> LookupError {
    match failure {
        error::Failure::Database(err) => LookupError::Database(err),
        error::Failure::Internal(what) => LookupError::Internal(what),
        error::Failure::Refused { .. }
        | error::Failure::HubKeyUnusable(_)
        | error::Failure::Busy => {
            LookupError::Internal("a call into the comments failed otherwise")
        }
    }
}
