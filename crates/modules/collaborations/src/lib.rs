//! The collaborations module: requests of one person to another to work
//! together, the terms that both sides of an accepted one sign, and the
//! project it then has.
//!
//! The crate's README holds the routes, the rules and the decisions.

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
mod moderation;
mod routes;
mod store;
mod terms;
mod terms_routes;

use std::sync::Arc;
use std::time::Duration;

use utoipa_axum::router::OpenApiRouter;
use ws_core::{AccountExport, AppState, Migration, Module, Subscription, Task};

pub use error::Code;
pub use moderation::RequestRecords;
pub use routes::{
    CollaborationReach, CollaborationRequest, CollaborationRequestInput, CollaborationRequestPage,
    EndedCollaborationRequest, EndedCollaborationRequestPage, RequestsFromSetting,
};
pub use store::{RequestState, RequestsFrom};
pub use terms_routes::{
    CollaborationPartInput, CollaborationPartKind, CollaborationSide, CollaborationSignature,
    CollaborationSignatureInput, CollaborationTerms, CollaborationTermsInput, CollaborationVersion,
};

/// How often the worker looks for requests that are kept no longer.
const REMOVAL_INTERVAL: Duration = Duration::from_secs(3600);

/// In the [`AppState`] of a hub where an account can take requests from
/// everyone or from accounts it follows ([`AppState::with_extension`]). No hub
/// installs it before step 2 of `docs/decisions/0011-collaborations.md` is
/// complete: a request can be reported, but no app has the form yet.
#[derive(Debug, Clone, Copy)]
pub struct RequestsOpen;

/// The collaborations module.
#[derive(Default)]
pub struct Collaborations;

impl Collaborations {
    /// The module.
    pub fn new() -> Self {
        Self
    }
}

impl Module for Collaborations {
    fn name(&self) -> &'static str {
        "collaborations"
    }

    fn migrations(&self) -> Vec<Migration> {
        vec![
            Migration::new(
                1,
                "who may send requests, and the requests",
                include_str!("../migrations/0001_requests.sql"),
            ),
            Migration::new(
                2,
                "terms and signatures",
                include_str!("../migrations/0002_terms.sql"),
            ),
            Migration::new(
                3,
                "the project of a request",
                include_str!("../migrations/0003_project.sql"),
            ),
            Migration::new(
                4,
                "requests that a decision withholds",
                include_str!("../migrations/0004_removed_by.sql"),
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
        Some(Arc::new(export::CollaborationsExport))
    }

    fn tasks(&self) -> Vec<Task> {
        vec![Task::every(
            "remove_old_requests",
            REMOVAL_INTERVAL,
            |state| async move { remove_old_requests(&state).await },
        )]
    }
}

/// One round of the task: removes the requests that led to nothing and ended
/// 184 days ago or earlier.
///
/// # Errors
///
/// What the database answered, without what it quotes.
pub async fn remove_old_requests(state: &AppState) -> Result<(), String> {
    store::remove_old(state.pool())
        .await
        .map_err(|err| ws_core::loggable_database_error(&err).to_string())
}
