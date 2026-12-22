//! The projects module: projects and their members.
//!
//! A project is work that people and organisations do together.
//! A new project is private: only its members see its page, its
//! members and its posts. The module knows an account only by the
//! [`AccountId`] of a signed request. It reads no other module's
//! tables and depends on no other module crate. It asks the identity
//! module whether an account was deleted through [`AccountStanding`]
//! of ws-core.
//!
//! [`AccountId`]: ws_protocol::AccountId
//! [`AccountStanding`]: ws_core::AccountStanding
//!
//! # Routes
//!
//! Every route is signed, and the account that acts is always the one
//! that signed. Every answer carries `Cache-Control: no-store`.
//!
//! | Route | What it does |
//! |---|---|
//! | `POST /projects` | The caller creates a project and becomes its owner |
//! | `GET /projects/{id}` | One project the caller is a member of |
//! | `GET /projects` | The projects the caller is a member of, in pages |
//!
//! # Who sees what
//!
//! A member sees the projects it belongs to. For anyone else, and
//! for an id that does not exist, the same 404, so the route tells
//! nobody whether a project exists. No count of members anywhere.
//!
//! # Answers
//!
//! Every refusal is an RFC 9457 problem with a `code` member, see
//! [`Code`].
//!
//! # Roles
//!
//! Stored as an integer: 0 = contributor, 1 = admin, 2 = owner.
//! Each includes the rights of the roles below it. Only `owner` is
//! written today.
//!
//! # Deleted accounts
//!
//! When an account is deleted, its memberships go. Today the owner
//! is the only member, so the project's rows go with it. The later
//! step: if the last owner leaves and admins exist, promote the
//! longest-serving admin; with no admin, archive the project.
//!
//! # Tests
//!
//! The tests live in `tests/`. They share the helpers in `tests/common`,
//! which use a stand-in verifier of signed requests.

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
mod text;

use std::sync::Arc;

use utoipa_axum::router::OpenApiRouter;
use ws_core::{AccountExport, AppState, Migration, Module, Subscription};

pub use error::Code;
pub use routes::{
    CREATE_BODY_LIMIT, CreateProjectInput, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT, NO_STORE,
    ProjectEntry, ProjectPage, ProjectViewResponse,
};
pub use store::OWNER_LIMIT;

/// The projects module.
#[derive(Default)]
pub struct Projects;

impl Projects {
    /// The module.
    pub fn new() -> Self {
        Self
    }
}

impl Module for Projects {
    fn name(&self) -> &'static str {
        "projects"
    }

    fn migrations(&self) -> Vec<Migration> {
        vec![Migration::new(
            1,
            "projects, creation keys and members",
            include_str!("../migrations/0001_projects.sql"),
        )]
    }

    fn routes(&self) -> OpenApiRouter<AppState> {
        routes::router()
    }

    fn subscriptions(&self) -> Vec<Subscription> {
        vec![export::erase_on_deletion()]
    }

    fn account_export(&self) -> Option<Arc<dyn AccountExport>> {
        Some(Arc::new(export::ProjectsExport))
    }
}
