//! The collaborations module: requests to a person or an organisation to work
//! together, the terms that both sides of an accepted one sign, the project it
//! then has, who belongs to its message thread, and the directory of people who
//! are open to work together.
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

mod answers;
mod directory;
mod directory_routes;
mod drafts;
mod drafts_routes;
mod error;
mod export;
mod figures;
mod moderation;
mod objections;
mod objections_routes;
mod partnership;
mod partnership_routes;
mod parts;
mod prices;
mod routes;
mod shown;
mod store;
mod submitted;
mod terms;
mod terms_routes;
mod thread;
mod thread_routes;

use std::sync::Arc;
use std::time::Duration;

use utoipa_axum::router::OpenApiRouter;
use ws_core::{AccountExport, AppState, Migration, Module, Subscription, Task};

pub use directory::{DirectoryWords, DirectoryWork};
pub use directory_routes::{DirectoryPage, DirectoryPerson, OwnDirectoryEntry};
pub use drafts::{DraftManifests, DraftRecords};
pub use drafts_routes::{
    CollaborationAnswer, CollaborationChangesInput, CollaborationDraft, CollaborationDraftContent,
    CollaborationDraftDirectory, CollaborationDraftInput, CollaborationMoney, CollaborationPart,
    CollaborationParts, CollaborationReturnInput,
};
pub use error::Code;
pub use figures::{PostFigures, RequestFigures, RequestFiguresInput};
pub use moderation::RequestRecords;
pub use objections_routes::{
    CollaborationDecision, CollaborationDecisionInput, CollaborationObjection,
    CollaborationObjectionCase, CollaborationObjectionDraft, CollaborationObjectionInput,
    CollaborationObjectionList, CollaborationObjectionSummary, CollaborationOutcome,
};
pub use partnership_routes::{
    CollaborationMonth, CollaborationMonthInput, CollaborationMonthPost, CollaborationPartners,
    CollaborationPartnership, CollaborationPartnershipPage, CollaborationPartnershipState,
};
pub use prices::SignedParts;
pub use routes::{
    CollaborationReach, CollaborationRequest, CollaborationRequestInput, CollaborationRequestPage,
    EndedCollaborationRequest, EndedCollaborationRequestPage, RequestsFromSetting,
};
pub use store::{RequestState, RequestsFrom};
pub use terms_routes::{
    CollaborationMonthlyInput, CollaborationPartInput, CollaborationPartKind, CollaborationSide,
    CollaborationSignature, CollaborationSignatureInput, CollaborationTerms,
    CollaborationTermsInput, CollaborationVersion,
};
pub use thread_routes::{CollaborationThread, CollaborationThreadPerson};

/// How often the worker looks for requests that are kept no longer.
const REMOVAL_INTERVAL: Duration = Duration::from_secs(3600);

/// How often the worker looks for entries of the directory whose band is of an
/// earlier month: every entry has the new one an hour after the month began.
const BAND_INTERVAL: Duration = Duration::from_secs(3600);

/// How often the worker looks for parts whose figures are due.
const FIGURES_INTERVAL: Duration = Duration::from_secs(3600);

/// How often the worker looks for drafts whose time to answer runs out.
const ANSWER_INTERVAL: Duration = Duration::from_secs(60);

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
            Migration::new(
                5,
                "which sides are organisations",
                include_str!("../migrations/0005_organisations.sql"),
            ),
            Migration::new(
                6,
                "the directory",
                include_str!("../migrations/0006_directory.sql"),
            ),
            Migration::new(7, "drafts", include_str!("../migrations/0007_drafts.sql")),
            Migration::new(
                8,
                "the figures in a request",
                include_str!("../migrations/0008_figures.sql"),
            ),
            Migration::new(9, "answers", include_str!("../migrations/0009_answers.sql")),
            Migration::new(
                10,
                "silence",
                include_str!("../migrations/0010_silence.sql"),
            ),
            Migration::new(
                11,
                "the key of the order of the directory",
                include_str!("../migrations/0011_directory_key.sql"),
            ),
            Migration::new(
                12,
                "live drafts",
                include_str!("../migrations/0012_live_drafts.sql"),
            ),
            Migration::new(
                13,
                "the people of a thread",
                include_str!("../migrations/0013_thread_people.sql"),
            ),
            Migration::new(
                14,
                "stories",
                include_str!("../migrations/0014_stories.sql"),
            ),
            Migration::new(
                15,
                "kept stories",
                include_str!("../migrations/0015_kept_stories.sql"),
            ),
            Migration::new(
                16,
                "the figures of a part",
                include_str!("../migrations/0016_shared_figures.sql"),
            ),
            Migration::new(
                17,
                "the figures of a story",
                include_str!("../migrations/0017_story_figures.sql"),
            ),
            Migration::new(
                18,
                "objections",
                include_str!("../migrations/0018_objections.sql"),
            ),
            Migration::new(
                19,
                "ended partnerships",
                include_str!("../migrations/0019_partnership_ends.sql"),
            ),
            Migration::new(
                20,
                "posts of partnerships",
                include_str!("../migrations/0020_partnership_posts.sql"),
            ),
            Migration::new(
                21,
                "shown parts",
                include_str!("../migrations/0021_shown_parts.sql"),
            ),
            Migration::new(
                22,
                "stories of parts",
                include_str!("../migrations/0022_stories_of_parts.sql"),
            ),
        ]
    }

    fn routes(&self) -> OpenApiRouter<AppState> {
        routes::router()
    }

    fn subscriptions(&self) -> Vec<Subscription> {
        vec![export::erase_on_deletion(), thread::forget_former_members()]
    }

    fn account_export(&self) -> Option<Arc<dyn AccountExport>> {
        Some(Arc::new(export::CollaborationsExport))
    }

    fn tasks(&self) -> Vec<Task> {
        vec![
            Task::every(
                "remove_old_requests",
                REMOVAL_INTERVAL,
                |state| async move { remove_old_requests(&state).await },
            ),
            Task::every("take_bands", BAND_INTERVAL, |state| async move {
                take_bands(&state).await
            }),
            Task::every("forget_old_drafts", REMOVAL_INTERVAL, |state| async move {
                forget_old_drafts(&state).await
            }),
            Task::every("answer_drafts", ANSWER_INTERVAL, |state| async move {
                answer_drafts(&state).await
            }),
            Task::every("take_figures", FIGURES_INTERVAL, |state| async move {
                take_figures(&state).await
            }),
            Task::every("watch_live_parts", ANSWER_INTERVAL, |state| async move {
                watch_live_parts(&state).await
            }),
        ]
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

/// One round of the task: once in a month, on its first day, every entry of
/// the directory gets the band of its followers of now.
///
/// # Errors
///
/// What the database answered, without what it quotes.
pub async fn take_bands(state: &AppState) -> Result<(), String> {
    let graph = state.follow_graph().ok_or("the app has no follow graph")?;
    directory::take_bands(state.pool(), graph)
        .await
        .map_err(|failure| failure.into_handler_error().to_string())
}

/// One round of the task that reminds a side of a draft on the day before its
/// time to answer is over, and takes its silence as a yes after that.
///
/// # Errors
///
/// What failed, without what a database error quotes.
pub async fn answer_drafts(state: &AppState) -> Result<(), String> {
    answers::answer_for_the_silent(state)
        .await
        .map_err(|failure| failure.into_handler_error().to_string())
}

/// One round of the task that takes the figures of the parts that went live 7
/// days ago, if the terms share them.
///
/// # Errors
///
/// As [`answer_drafts`].
pub async fn take_figures(state: &AppState) -> Result<(), String> {
    figures::take_due(state)
        .await
        .map_err(|failure| failure.into_handler_error().to_string())
}

/// One round of the task that looks whether everybody can read the live parts
/// whose money can still go either way.
///
/// # Errors
///
/// As [`answer_drafts`].
pub async fn watch_live_parts(state: &AppState) -> Result<(), String> {
    shown::watch(state)
        .await
        .map_err(|failure| failure.into_handler_error().to_string())
}

/// One round of the task that forgets the posts of drafts that did not go live,
/// 60 days after the last day of their part.
///
/// # Errors
///
/// As [`answer_drafts`].
pub async fn forget_old_drafts(state: &AppState) -> Result<(), String> {
    parts::forget_old_drafts(state)
        .await
        .map_err(|failure| failure.into_handler_error().to_string())
}
