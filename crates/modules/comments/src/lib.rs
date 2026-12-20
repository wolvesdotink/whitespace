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

use utoipa_axum::router::OpenApiRouter;
use ws_core::{AccountExport, AppState, Migration, Module, Subscription, Task};

pub use error::Code;
pub use review::{
    CANDIDATES, FIRST_RETRY, GIVE_UP_AFTER, HEALTH_MIN_VERDICTS, HEALTH_ONE_FAILURE_IN,
    HEALTH_WINDOW_MINUTES, LEASE, LEASE_MARGIN, MAX_COUNTED_FAILURES, MAX_RETRY, MAX_WAITING,
    REVIEW_TIMEOUT, ROUND_SIZE, Round, RoundError, review_round, review_round_within,
};
pub use routes::{
    BODY_LIMIT_BYTES, CommentDirectory, CommentPage, CommentReason, CommentState,
    DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT, MyComments, NO_STORE, NewComment, OwnComment,
    PublishedComment,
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
        vec![Migration::new(
            1,
            "comments and their positions",
            include_str!("../migrations/0001_comments.sql"),
        )]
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
