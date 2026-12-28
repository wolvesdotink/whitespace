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
//! Every route but the search is signed, and every answer carries `Cache-Control: no-store`.
//! The account that acts is the one that signed, or the organisation that the
//! parameter `organisation` names and that the signer is an owner or admin of,
//! or was named by for that one project. "The caller" is that account.
//!
//! | Route | What it does |
//! |---|---|
//! | `POST /projects` | The caller creates a project and becomes its owner |
//! | `GET /projects/{id}` | One project the caller is a member of, or one that is public |
//! | `PUT /projects/{id}` | The owner or an admin changes the name, the description and the links |
//! | `GET /projects` | The projects the caller is a member of, in pages |
//! | `GET /projects/search` | The public projects whose name matches, for whoever has a reading pass, in pages |
//! | `GET /projects/{id}/members` | The members, for every member, and for everyone while the page is public, in pages |
//! | `PUT /projects/{id}/members/{account}` | The owner or an admin sets a role, a member steps down, or the owner hands the project over |
//! | `DELETE /projects/{id}/members/{account}` | The owner or an admin removes a member |
//! | `POST /projects/{id}/leave` | The caller ends their own membership |
//! | `POST /projects/{id}/archive` | The owner archives the project |
//! | `PUT /projects/{id}/fund` | The owner says what the project's fund is for |
//! | `PUT /projects/{id}/fund/entries/{entry}` | The owner adds something the fund was spent on |
//! | `DELETE /projects/{id}/fund/entries/{entry}` | The owner takes such an entry back |
//! | `PUT /projects/{id}/publication` | The owner announces that the project goes public in 7 days |
//! | `DELETE /projects/{id}/publication` | The owner calls that off before it is public |
//! | `POST /projects/{id}/invitations` | The owner or an admin invites a person or an organisation as contributor or admin |
//! | `GET /projects/{id}/invitations` | The open invitations, for the owner and admins, in pages |
//! | `DELETE /projects/{id}/invitations/{invitation_id}` | The invited person declines, or the owner or an admin withdraws |
//! | `POST /projects/{id}/invitations/{invitation_id}/accept` | The invited person becomes a member |
//! | `GET /projects/invitations` | The caller's own open invitations, in pages |
//! | `GET /projects/{id}/named` | Whom the organisation named to act for it there, for its owners and admins |
//! | `PUT /projects/{id}/named/{account}` | An owner or admin of the organisation names a member of it |
//! | `DELETE /projects/{id}/named/{account}` | They take that back, or whoever was named does |
//! | `GET /projects/named` | The projects in which organisations named the person who signed, in pages |
//!
//! # Who sees what
//!
//! A member sees the projects it belongs to, and everyone with an account
//! one that is public and whose page no moderator removed: its page, and all its members with their roles. For
//! anyone else, and for an id that does not exist, the same 404, so the
//! route tells nobody whether a project exists. No count of members
//! anywhere. An invited person sees the project's name and id, the role, who
//! invited and whether it is or goes public, and nothing more until they
//! accept.
//!
//! # Organisations
//!
//! An organisation owns and joins projects through the people who act for it.
//! It creates and joins one, and gets one handed over, while its page is
//! public, and invites others while it is. The hub does not record which person
//! acted. Its owners and admins act for it, and in one project also those of its
//! members whom they name: these read the project and do what an admin of it
//! may, as far as the role of the organisation goes. What the owner of a project
//! alone decides, joining, leaving and naming others stays with the owners and
//! admins of the organisation.
//!
//! # Going public
//!
//! The owner announces it, and 7 days later the project is public, for good.
//! The other members are told at once, and whoever joins meanwhile when they
//! join, so that somebody who does not want to be named there can leave
//! before. The owner may call it off until then, and archiving does. No
//! project goes public on a hub without [`ws_core::ProjectsOpen`].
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
//! gives `owner`; an invitation gives one of the other two. The owner
//! and admins set the role of everyone but the owner and remove them,
//! and a member may lower their own role. The owner hands the project
//! over by making another member owner, and becomes an admin.
//!
//! # Archiving
//!
//! The owner archives a project, for good. It keeps its members and who
//! can read it, and takes no invitation, no removal and no change of
//! roles or of its words. Its members may leave, the owner too. A project
//! that is not archived has an owner. Archiving, announcing and leaving as
//! the owner are refused to a device that is new, as a hand-over is.
//!
//! # Deleted accounts
//!
//! When an account is deleted, or an organisation closes, its memberships and
//! the invitations it received go. The invitations it sent stay, with no inviter. A
//! project with no member left goes. When the owner goes and others
//! remain, the longest-serving admin becomes the owner, one who can act before
//! a person whose account a moderator closed and an organisation whose page is
//! not public; with no admin the project is archived.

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

mod acting;
mod error;
mod export;
mod fund;
mod invitations;
mod members;
mod money;
mod named;
mod pages;
mod routes;
mod search;
mod store;
mod text;

use std::sync::Arc;

use utoipa_axum::router::OpenApiRouter;
use ws_core::{AccountExport, AppState, Migration, Module, Subscription};

pub use error::Code;
pub use invitations::PlaceRecords;
pub use money::MemberRecords;
pub use pages::{GOALS, ProjectPages};
pub use routes::{
    CreateProjectInput, FoundProject, FoundProjectPage, FundEntryInput, FundPurposeInput,
    NamedPeople, NamedProject, NamedProjectPage, ProjectAcceptView, ProjectEntry,
    ProjectInvitation, ProjectInvitationPage, ProjectInviteInput, ProjectMemberEntry,
    ProjectMemberPage, ProjectOwner, ProjectPage, ProjectReplacedWords, ProjectSetRoleInput,
    ProjectViewResponse, ProjectWordsInput,
};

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
            Migration::new(
                4,
                "archiving",
                include_str!("../migrations/0004_archiving.sql"),
            ),
            Migration::new(
                5,
                "going public",
                include_str!("../migrations/0005_public.sql"),
            ),
            Migration::new(
                6,
                "removals of the page",
                include_str!("../migrations/0006_removed_by.sql"),
            ),
            Migration::new(
                7,
                "organisations as members",
                include_str!("../migrations/0007_organisations.sql"),
            ),
            Migration::new(
                8,
                "the links of a page",
                include_str!("../migrations/0008_links.sql"),
            ),
            Migration::new(
                9,
                "the search by name",
                include_str!("../migrations/0009_search.sql"),
            ),
            Migration::new(
                10,
                "the first paid part",
                include_str!("../migrations/0010_paid_part.sql"),
            ),
            Migration::new(
                11,
                "whom an organisation names for a project",
                include_str!("../migrations/0011_named.sql"),
            ),
            Migration::new(
                12,
                "what the fund is for",
                include_str!("../migrations/0012_fund.sql"),
            ),
            Migration::new(
                13,
                "the words of a goal",
                include_str!("../migrations/0013_goal.sql"),
            ),
        ]
    }

    fn routes(&self) -> OpenApiRouter<AppState> {
        routes::router()
    }

    fn subscriptions(&self) -> Vec<Subscription> {
        vec![export::erase_on_deletion(), named::forget_former_members()]
    }

    fn account_export(&self) -> Option<Arc<dyn AccountExport>> {
        Some(Arc::new(export::ProjectsExport))
    }
}
