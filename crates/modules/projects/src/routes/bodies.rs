//! The bodies of requests and answers.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use ws_core::PageKind;

/// The body of `POST /projects`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CreateProjectInput {
    /// The name: 1 to 60 grapheme clusters, at least one letter, number
    /// or emoji, same character rules as a display name.
    pub name: String,
    /// The description: 0 to 300 grapheme clusters, at most 5 line
    /// breaks, same character rules as a bio.
    #[serde(default)]
    pub description: String,
    /// 32 lowercase hex digits the client drew at random. A retry with
    /// the same key returns the existing project.
    pub creation_key: String,
}

/// The body of `PUT /projects/{id}`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct ProjectWordsInput {
    /// The new name, by the rules of a new project.
    pub name: String,
    /// The new description, by the rules of a new project. It may be empty
    /// but not missing.
    pub description: String,
    /// The new links, in the order the page shows them: at most 5, each an
    /// https address of at most 200 characters with a host name and no user
    /// name or password. The hub stores the ASCII form of each and never asks
    /// for what it names.
    #[serde(default)]
    #[schema(nullable = false)]
    pub links: Option<Vec<String>>,
    /// The words that the new ones replace.
    pub replaces: ProjectReplacedWords,
}

/// The words as the caller last read them.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct ProjectReplacedWords {
    /// The name.
    pub name: String,
    /// The description.
    pub description: String,
    /// The links. Without them, they may have changed.
    #[serde(default)]
    #[schema(nullable = false)]
    pub links: Option<Vec<String>>,
}

/// One project as the caller sees it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProjectViewResponse {
    /// The id, 32 lowercase hex digits.
    #[schema(example = "8f14e45fceea167a5a36dedd4bea2543")]
    pub id: String,
    /// The name.
    pub name: String,
    /// The description.
    pub description: String,
    /// The links. Absent when there are none. Show each address itself, so
    /// that a reader knows where it leads.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<String>,
    /// The content id of the picture, whose bytes are at
    /// `GET /media/pictures/{id}/{picture}`, for a page that not everyone
    /// reads at `GET /media/member-pictures/{id}/{picture}`. Absent without
    /// one, and while a decision removes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub picture: Option<String>,
    /// Seconds since the Unix epoch.
    pub created_at: i64,
    /// Whether only the members may read the project now.
    pub is_private: bool,
    /// Since when everyone may read it, or from when on, in seconds since the
    /// Unix epoch. Null unless its owner announced it or a paid part went live.
    pub public_at: Option<i64>,
    /// Whether nobody can call `public_at` off any more, because a paid part of
    /// the collaboration that made the project is live.
    pub public_is_final: bool,
    /// Whether the first paid part of the collaboration that made it takes it
    /// public without another notice: at once, or from `part_from` on. False once
    /// that part is live.
    pub public_with_part: bool,
    /// The day before which no paid part takes it public, in seconds since the
    /// Unix epoch, because members were there before a price was agreed. It is
    /// `public_at` if the owner announced an earlier day. Null if
    /// that day is over or there was none, and without `public_with_part`.
    pub part_from: Option<i64>,
    /// The ids of the moderation cases whose decisions removed the page, so
    /// that only members read it whatever `public_at` says. The owner reads
    /// why in the statement with the case id at `GET /moderation/statements`.
    /// Absent while there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed_by_cases: Vec<String>,
    /// Whether the day in `public_at` came and still only members read the
    /// project, because a decision removed the page. True also where
    /// `removed_by_cases` names no case, since the hub may not tell of one yet:
    /// then a client says that the page is not public now, and no reason. Absent
    /// when not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub page_down: bool,
    /// When the project was archived, in seconds since the Unix epoch, or
    /// null.
    pub archived_at: Option<i64>,
    /// The caller's role: `owner`, `admin` or `contributor`. Only for a
    /// member.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub role: Option<String>,
    /// The owner, or null when an archived project has none, and for somebody
    /// who is no member while the owner's account is closed.
    pub owner: Option<ProjectOwner>,
}

/// The owner of a project.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProjectOwner {
    /// The account, 32 lowercase hex digits.
    pub account: String,
    /// Whether the owner is a `person` or an `organisation`.
    pub kind: PageKind,
}

/// One project in a list.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProjectEntry {
    /// The id, 32 lowercase hex digits.
    #[schema(example = "8f14e45fceea167a5a36dedd4bea2543")]
    pub id: String,
    /// The name.
    pub name: String,
    /// When the project was archived, in seconds since the Unix epoch, or
    /// null.
    pub archived_at: Option<i64>,
    /// The caller's role.
    pub role: String,
}

/// One page of the caller's projects.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProjectPage {
    /// The projects of this page, newest membership first.
    pub projects: Vec<ProjectEntry>,
    /// The cursor of the next page, or null on the last page.
    pub next_cursor: Option<String>,
}

/// The body of `POST /projects/{id}/invitations`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct ProjectInviteInput {
    /// The account to invite, 32 lowercase hex digits.
    pub account: String,
    /// The role: `contributor` or `admin`.
    pub role: String,
}

/// The body of `PUT /projects/{id}/members/{account}`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct ProjectSetRoleInput {
    /// The new role: `contributor`, `admin` or `owner`.
    pub role: String,
}

/// One open invitation, as the invited person and the project see it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProjectInvitation {
    /// The invitation, 32 lowercase hex digits.
    pub id: String,
    /// The project, 32 lowercase hex digits.
    pub project: String,
    /// The project's name.
    pub name: String,
    /// The invited account, 32 lowercase hex digits.
    pub account: String,
    /// Whether the invited account is a `person` or an `organisation`.
    pub kind: PageKind,
    /// The offered role.
    pub role: String,
    /// Who invited, or null when the hub deleted that account.
    pub invited_by: Option<String>,
    /// Seconds since the Unix epoch.
    pub invited_at: i64,
    /// Since when everyone may read the project and who its members are, or
    /// from when on, in seconds since the Unix epoch. Null unless its owner
    /// announced it. It does not say that a moderator removed the page, after
    /// which only members read both.
    pub public_at: Option<i64>,
    /// Whether the first paid part of the collaboration that made it takes it
    /// public without another notice. False once that part is live.
    pub public_with_part: bool,
}

/// One page of open invitations.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProjectInvitationPage {
    /// The invitations of this page, newest first.
    pub invitations: Vec<ProjectInvitation>,
    /// The cursor of the next page, or null on the last page.
    pub next_cursor: Option<String>,
}

/// The membership of a person who accepted an invitation.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProjectAcceptView {
    /// The project, 32 lowercase hex digits.
    pub project: String,
    /// The project's name.
    pub name: String,
    /// The caller's role.
    pub role: String,
    /// When the caller joined, in seconds since the Unix epoch.
    pub joined_at: i64,
}

/// One member of a project.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProjectMemberEntry {
    /// The account, 32 lowercase hex digits.
    pub account: String,
    /// Whether the member is a `person` or an `organisation`.
    pub kind: PageKind,
    /// The role.
    pub role: String,
    /// When the member joined, in seconds since the Unix epoch.
    pub joined_at: i64,
}

/// One page of a project's members.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProjectMemberPage {
    /// The members of this page, newest first.
    pub members: Vec<ProjectMemberEntry>,
    /// The cursor of the next page, or null on the last page.
    pub next_cursor: Option<String>,
}

/// One match of `GET /projects/search`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct FoundProject {
    /// The project, 32 lowercase hex digits.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its description, which may be empty.
    pub description: String,
    /// The content id of its picture, whose bytes are at
    /// `GET /media/pictures/{id}/{picture}`. Absent without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub picture: Option<String>,
}

/// One page of the matches of a search.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct FoundProjectPage {
    /// The matches, by when each project went public.
    pub projects: Vec<FoundProject>,
    /// The cursor of the next page, or null on the last page.
    pub next_cursor: Option<String>,
}

/// Whom an organisation named to act for it in a project.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct NamedPeople {
    /// Their accounts, each 32 lowercase hex digits, in the order of these. At
    /// most 20.
    pub people: Vec<String>,
}

/// A project in which an organisation named the caller.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct NamedProject {
    /// The project, 32 lowercase hex digits.
    pub id: String,
    /// The project's name.
    pub name: String,
    /// The organisation the caller acts for there, 32 lowercase hex digits.
    pub organisation: String,
    /// What the caller may do there: the role of the organisation, and `admin`
    /// where it is the owner.
    pub role: String,
    /// When the project was archived, in seconds since the Unix epoch, or
    /// null.
    pub archived_at: Option<i64>,
}

/// One page of the projects in which organisations named the caller.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct NamedProjectPage {
    /// The projects of this page, the latest name first.
    pub projects: Vec<NamedProject>,
    /// The cursor of the next page, or null on the last page.
    pub next_cursor: Option<String>,
}
