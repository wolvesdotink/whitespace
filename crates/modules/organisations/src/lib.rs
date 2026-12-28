//! The organisations module: organisations, their members and invitations.
//!
//! An organisation is any company, studio, label, association or other
//! group. Its page is private until it is verified by its website; before
//! that only its members see it. A member has one role, and an owner can do
//! everything.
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
//! Every route but the two that need a reading pass is signed, and the
//! account that acts is always the one that signed. Every answer carries `Cache-Control: no-store`.
//!
//! | Route | What it does |
//! |---|---|
//! | `POST /organisations` | The caller creates an organisation and becomes its owner |
//! | `GET /organisations/{id}` | One organisation the caller is a member of, or the page of a verified one that no moderator removed |
//! | `PUT /organisations/{id}` | An owner changes the name, the description and the links |
//! | `DELETE /organisations/{id}` | An owner closes the organisation |
//! | `GET /organisations/search` | The public pages whose name matches, for anyone with a reading pass |
//! | `GET /organisations/{id}/page` | The name and the website of a public page, for anyone with a reading pass |
//! | `GET /organisations` | The organisations the caller is a member of, in pages |
//! | `POST /organisations/{id}/invitations` | An admin or owner invites an account with a role |
//! | `GET /organisations/{id}/invitations` | The open invitations (admin or owner) |
//! | `DELETE /organisations/{id}/invitations/{invitation_id}` | Decline or withdraw an invitation |
//! | `GET /organisations/{id}/members` | The members (any member), those who hide it only for owners and admins |
//! | `GET /organisations/{id}/shown-members` | The members that a public page shows |
//! | `GET /organisations/of/{account}` | The organisations that a person shows |
//! | `PUT /organisations/{id}/membership` | A member hides their membership, or shows it again |
//! | `GET /organisations/invitations` | The caller's own open invitations |
//! | `POST /organisations/{id}/invitations/{invitation_id}/accept` | Accept an invitation |
//! | `PUT /organisations/{id}/members/{account}` | An admin or owner sets a member's role, or a member steps down |
//! | `DELETE /organisations/{id}/members/{account}` | An admin or owner removes a member |
//! | `POST /organisations/{id}/leave` | The caller ends their own membership |
//! | `PUT /organisations/{id}/legal-notice` | An owner sets the legal notice |
//! | `PUT /organisations/{id}/website` | An owner names the website and gets the code that proves it |
//! | `POST /organisations/{id}/website/check` | The hub looks for the code at the website and in its DNS (owner) |
//! | `PUT /organisations/{id}/voice-key/approval` | An owner approves the next voice key |
//! | `POST /organisations/{id}/voice-key/revocations` | An owner revokes a voice key that was replaced |
//! | `GET /organisations/{id}/drafts` | The drafts the members share (any member) |
//! | `GET /organisations/{id}/drafts/{draft}` | One of them with its photos, its video or its sound (any member) |
//! | `PUT /organisations/{id}/drafts/{draft}` | An editor, admin or owner saves one |
//! | `DELETE /organisations/{id}/drafts/{draft}` | An editor, admin or owner deletes one |
//!
//! # Who sees what
//!
//! A member sees the organisations it belongs to, and everyone the page of
//! a verified one that no moderator removed: its name, description, links,
//! website and legal notice. For anyone else before that, and for an id that
//! does not exist, the same 404, so the route tells nobody whether an unverified organisation
//! exists. No count of members anywhere.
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
//! rows and its own account go. An admin who becomes the owner that way starts without the
//! legal notice and the verification. The invitations the account received go, and `invited_by`
//! is set to null on the ones it sent.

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

mod drafts;
mod error;
mod export;
mod invitations;
mod members;
mod moderation;
mod routes;
mod search;
mod store;
mod text;
mod verification;
mod voice;

use std::sync::Arc;
use std::time::Duration;

use utoipa_axum::router::OpenApiRouter;
use ws_core::{AccountExport, AppState, Migration, Module, Subscription, Task};

pub use drafts::{DraftContent, DraftManifests, DraftPhoto, DraftRecording, SharedDraftRecords};
pub use error::Code;
pub use invitations::InvitationRecords;
pub use moderation::{GOALS, OrganisationRecords};
pub use routes::{
    AcceptView, CreateInput, DraftFile, DraftInput, FoundOrganisation, FoundPage, InvitationPage,
    InvitationView, InviteInput, MemberEntry, MemberPage, OnAccountDeletion, OrgInvitationEntry,
    OrgInvitationPage, OrganisationEntry, OrganisationPage, OrganisationView, RootKeyChangeInput,
    RootKeyRecorded, SetRoleInput, SharedDraftEntry, SharedDraftList, SharedDraftView,
    VoiceKeyApproval, VoiceKeyInput, VoiceKeyRevocation, VoiceKeyRevoked, WebsiteCode,
    WebsiteInput, WordsInput,
};
pub use verification::{
    CodePlace, HubReader, ReadFuture, RecordFuture, WEBSITE_FETCHES, WebsiteReader, look_again,
};
pub use voice::Roles;

/// The organisations module.
pub struct Organisations {
    reader: Arc<dyn WebsiteReader>,
}

impl Organisations {
    /// The module, which fetches from websites under the rules of
    /// [`ws_fetch`].
    pub fn new() -> Self {
        Self::with_reader(verification::HubReader::default())
    }

    /// The module with another way to fetch from a website, for tests.
    pub fn with_reader(reader: impl WebsiteReader) -> Self {
        Self {
            reader: Arc::new(reader),
        }
    }
}

impl Default for Organisations {
    fn default() -> Self {
        Self::new()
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
            Migration::new(
                5,
                "legal notice and verification by website",
                include_str!("../migrations/0005_verification.sql"),
            ),
            Migration::new(
                6,
                "pages a moderator removed",
                include_str!("../migrations/0006_removed_by.sql"),
            ),
            Migration::new(
                7,
                "index of the search by name",
                include_str!("../migrations/0007_search.sql"),
            ),
            Migration::new(
                8,
                "websites of removed pages",
                include_str!("../migrations/0008_held_websites.sql"),
            ),
            Migration::new(
                9,
                "the links of a page",
                include_str!("../migrations/0009_links.sql"),
            ),
            Migration::new(
                10,
                "hidden memberships",
                include_str!("../migrations/0010_hidden_memberships.sql"),
            ),
            Migration::new(
                11,
                "later looks at verified websites",
                include_str!("../migrations/0011_website_looks.sql"),
            ),
            Migration::new(
                12,
                "since when a website is an organisation's",
                include_str!("../migrations/0012_proven_websites.sql"),
            ),
            Migration::new(
                13,
                "the words of a goal",
                include_str!("../migrations/0013_goal.sql"),
            ),
            Migration::new(
                14,
                "drafts that members share",
                include_str!("../migrations/0014_drafts.sql"),
            ),
            Migration::new(
                15,
                "videos and sound in shared drafts",
                include_str!("../migrations/0015_draft_recordings.sql"),
            ),
        ]
    }

    fn routes(&self) -> OpenApiRouter<AppState> {
        routes::router(Arc::clone(&self.reader))
    }

    fn subscriptions(&self) -> Vec<Subscription> {
        vec![export::erase_on_deletion()]
    }

    fn account_export(&self) -> Option<Arc<dyn AccountExport>> {
        Some(Arc::new(export::OrganisationsExport))
    }

    fn tasks(&self) -> Vec<Task> {
        vec![Task::every(
            "forget_old_drafts",
            FORGET_INTERVAL,
            |state| async move { forget_old_drafts(&state).await },
        )]
    }
}

/// How often the worker looks for drafts that end by themselves.
const FORGET_INTERVAL: Duration = Duration::from_secs(3600);

/// One round of the task: ends the shared drafts that nobody saved for 184 days.
///
/// # Errors
///
/// A description fit for a log, which names nobody.
pub async fn forget_old_drafts(state: &AppState) -> Result<(), String> {
    let forgot = drafts::forget_old(state).await;
    forgot.map_err(|failure| failure.into_handler_error().to_string())
}
