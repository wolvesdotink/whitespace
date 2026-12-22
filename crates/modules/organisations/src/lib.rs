//! The organisations module: organisations, their members and invitations.
//!
//! An organisation is any company, studio, label, association or other
//! group. Its page is private until it is verified; before that only its
//! members see it. A member has one role, and an owner can do everything.
//!
//! The module knows an account only by the [`AccountId`] of a signed
//! request. It reads no other module's tables and depends on no other
//! module crate. It asks the identity module whether an account was
//! deleted through [`AccountStanding`] of ws-core, and whether a block
//! stands between two accounts through [`BlockCheck`] of ws-core.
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
//! | `POST /organisations` | The caller creates an organisation and becomes its owner |
//! | `GET /organisations/{id}` | One organisation the caller is a member of |
//! | `GET /organisations` | The organisations the caller is a member of, in pages |
//! | `POST /organisations/{id}/invitations` | An admin or owner invites an account with a role |
//! | `GET /organisations/{id}/invitations` | The open invitations (admin or owner) |
//! | `DELETE /organisations/{id}/invitations/{invitation_id}` | Decline or withdraw an invitation |
//! | `GET /organisations/{id}/members` | The members (any member) |
//! | `GET /organisations/invitations` | The caller's own open invitations |
//! | `POST /organisations/{id}/invitations/{invitation_id}/accept` | Accept an invitation |
//! | `PUT /organisations/{id}/members/{account}` | An admin or owner sets a member's role, or a member steps down |
//! | `DELETE /organisations/{id}/members/{account}` | An admin or owner removes a member |
//! | `POST /organisations/{id}/leave` | The caller ends their own membership |
//!
//! # Who sees what
//!
//! A member sees the organisations it belongs to. For anyone else, and
//! for an id that does not exist, the same 404, so the route tells
//! nobody whether an organisation exists. No count of members anywhere.
//!
//! # Answers
//!
//! Every refusal is an RFC 9457 problem with a `code` member, see
//! [`Code`].
//!
//! # Roles
//!
//! Stored as an integer: 0 = member, 1 = editor, 2 = admin, 3 = owner.
//! Each includes the rights of the roles below it. An admin or owner
//! may invite anyone with a role up to their own, and may set any role
//! up to their own on a member whose current role is not above theirs.
//! Only an owner may invite or change an owner. A member may lower
//! their own role, and an owner only when another owner remains.
//! Removing follows the same rule: an admin or owner removes a member
//! whose role is not above theirs, and only an owner removes an owner.
//! The last owner cannot step down, be removed or leave.
//!
//! # Deleted accounts
//!
//! When an account is deleted, its memberships go. If the account was
//! the last owner and no admin exists, the organisation closes: its
//! rows go. The invitations the account received go, and `invited_by`
//! is set to null on the ones it sent.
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
    AcceptView, CREATE_BODY_LIMIT, CreateInput, DEFAULT_PAGE_LIMIT, InvitationPage, InvitationView,
    InviteInput, MAX_PAGE_LIMIT, MemberEntry, MemberPage, NO_STORE, OrgInvitationEntry,
    OrgInvitationPage, OrganisationEntry, OrganisationPage, OrganisationView, READ_BODY_LIMIT,
    SetRoleInput,
};
pub use store::{INVITATION_LIMIT, OWNER_LIMIT};

/// The organisations module.
#[derive(Default)]
pub struct Organisations;

impl Organisations {
    /// The module.
    pub fn new() -> Self {
        Self
    }
}

impl Module for Organisations {
    fn name(&self) -> &'static str {
        "organisations"
    }

    fn migrations(&self) -> Vec<Migration> {
        vec![
            Migration::new(
                1,
                "organisations and members",
                include_str!("../migrations/0001_organisations.sql"),
            ),
            Migration::new(
                2,
                "review fixes: creation keys table, cursor index",
                include_str!("../migrations/0002_review_fixes.sql"),
            ),
            Migration::new(
                3,
                "invitations",
                include_str!("../migrations/0003_invitations.sql"),
            ),
            Migration::new(
                4,
                "index of the member list",
                include_str!("../migrations/0004_members_by_joining.sql"),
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
        Some(Arc::new(export::OrganisationsExport))
    }
}
