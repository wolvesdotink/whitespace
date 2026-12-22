//! The projects module: projects, their members and their invitations.
//!
//! A project is work that people and organisations do together.
//! A new project is private: only its members see its page, its
//! members and its posts. The module knows an account only by the
//! [`AccountId`] of a signed request. It reads no other module's
//! tables and depends on no other module crate. It asks the identity
//! module whether an account was deleted through [`AccountStanding`]
//! of ws-core, and the social module whether a block stands between
//! two accounts through [`BlockCheck`].
//!
//! [`AccountId`]: ws_protocol::AccountId
//! [`AccountStanding`]: ws_core::AccountStanding
//! [`BlockCheck`]: ws_core::BlockCheck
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
//! | `GET /projects/{id}/members` | The members, for every member, in pages |
//! | `POST /projects/{id}/invitations` | The owner or an admin invites a person as contributor or admin |
//! | `GET /projects/{id}/invitations` | The open invitations, for the owner and admins, in pages |
//! | `DELETE /projects/{id}/invitations/{invitation_id}` | The invited person declines, or the owner or an admin withdraws |
//! | `POST /projects/{id}/invitations/{invitation_id}/accept` | The invited person becomes a member |
//! | `GET /projects/invitations` | The caller's own open invitations, in pages |
//!
//! # Who sees what
//!
//! A member sees the projects it belongs to. For anyone else, and
//! for an id that does not exist, the same 404, so the route tells
//! nobody whether a project exists. No count of members anywhere.
//! An invited person sees the project's name and id, the role and who
//! invited, and nothing more until they accept.
//!
//! # Answers
//!
//! Every refusal is an RFC 9457 problem with a `code` member, see
//! [`Code`].
//!
//! # Roles
//!
//! Stored as an integer: 0 = contributor, 1 = admin, 2 = owner.
//! Each includes the rights of the roles below it. Creating a project
//! gives `owner`; an invitation gives one of the other two.
//!
//! # Deleted accounts
//!
//! When an account is deleted, its memberships and the invitations it
//! received go. The invitations it sent stay, with no inviter. A
//! project with no member left goes. When the owner goes and others
//! remain, the longest-serving admin becomes the owner; with no admin
//! the project stays without an owner.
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
mod invitations;
mod routes;
mod store;
mod text;

use std::sync::Arc;

use utoipa_axum::router::OpenApiRouter;
use ws_core::{AccountExport, AppState, Migration, Module, Subscription};

pub use error::Code;
pub use invitations::INVITATION_LIMIT;
pub use routes::{
    CREATE_BODY_LIMIT, CreateProjectInput, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT, NO_STORE,
    ProjectAcceptView, ProjectEntry, ProjectInvitation, ProjectInvitationPage, ProjectInviteInput,
    ProjectMemberEntry, ProjectMemberPage, ProjectPage, ProjectViewResponse,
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
        vec![
            Migration::new(
                1,
                "projects, creation keys and members",
                include_str!("../migrations/0001_projects.sql"),
            ),
            Migration::new(
                2,
                "invitations",
                include_str!("../migrations/0002_invitations.sql"),
            ),
            Migration::new(
                3,
                "index of the member list",
                include_str!("../migrations/0003_members_by_joining.sql"),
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
        Some(Arc::new(export::ProjectsExport))
    }
}
