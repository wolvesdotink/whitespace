//! The pages of organisations and projects, for the module that keeps who
//! follows them. Each of the two modules answers for its own.

use std::any::Any;

use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use utoipa::ToSchema;
use ws_protocol::AccountId;

use crate::{Event, LookupError, LookupFuture, PageStanding, parse_hex};

/// What a page is of. It never changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PageKind {
    /// A person.
    Person,
    /// An organisation. Its id is the id of its account.
    Organisation,
    /// A project.
    Project,
}

/// In the [`AppState`](crate::AppState) of a hub whose projects can go public
/// ([`with_extension`](crate::AppState::with_extension)), and of its worker:
/// `ws-app` installs it in both if the operator sets `WS_OPEN_PROJECTS=on`.
/// Without it, no route publishes a project.
#[derive(Debug, Clone, Copy)]
pub struct ProjectsOpen;

/// The pages of one kind other than people's.
///
/// The modules of organisations and of projects each implement it, on the
/// caller's connection, inside the caller's transaction. An id is written as
/// an [`AccountId`] because follows hold ids of people beside those of pages.
/// A page that ends for good is announced, so that its follows go: an
/// organisation with [`AccountDeleted`](crate::AccountDeleted), a project with
/// [`ProjectDeleted`].
pub trait Pages: Any + Send + Sync + 'static {
    /// The kind of all of them.
    fn kind(&self) -> PageKind;

    /// Whether everyone may read `page` now. If so, it does not end before the
    /// caller's transaction ends, so whatever hears of its end finds what the
    /// caller wrote. It may stop being public meanwhile. If not, the call
    /// never waits for a lock, so its time tells nobody that the page exists.
    /// Call it at `READ COMMITTED`, after
    /// [`AccountStanding::lock_standing`](crate::AccountStanding::lock_standing)
    /// and before any lock of the caller's own schema that a transaction
    /// holding the page can wait for.
    fn lock_public<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        page: &'a AccountId,
    ) -> LookupFuture<'a, bool>;

    /// Those of `ids` that are pages of this kind, each with who reads it. A
    /// project that never was public is [`PageStanding::Unverified`] whatever a
    /// decision says about it. Locks nothing.
    fn known<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        ids: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<(AccountId, PageStanding)>>;

    /// Whether `person` belongs to `page`, in any role. False for a page that
    /// is not of this kind. Locks nothing.
    fn has_member<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        page: &'a AccountId,
        person: &'a AccountId,
    ) -> LookupFuture<'a, bool>;

    /// Whether `person` edits `page`: an owner or an admin of it, for a project
    /// also through an organisation they act for there. False for a page that is not
    /// of this kind, and for a project that is archived. They stay one until
    /// the caller's transaction ends. Call it after the locks of accounts.
    fn edited_by<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _page: &'a AccountId,
        _person: &'a AccountId,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async { Ok(false) })
    }

    /// Those of `ids` whose posts `person` reads as a member, also while not
    /// everyone does: the projects they are in, and those in which they
    /// act for an organisation. Nobody reads the page of an organisation so. Locks
    /// nothing.
    fn read_by<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _ids: &'a [AccountId],
        _person: &'a AccountId,
    ) -> LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// `projects.deleted`: the project is gone for good. The projects module
/// publishes it in the transaction that deletes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectDeleted {
    /// The project's id, as 32 lowercase hex digits.
    pub project: String,
    /// Whether everyone could read it.
    #[serde(default)]
    pub was_public: bool,
}

impl ProjectDeleted {
    /// The project's id, unless the payload names none.
    pub fn page(&self) -> Option<AccountId> {
        parse_hex(self.project.as_bytes()).map(AccountId::from_bytes)
    }
}

impl Event for ProjectDeleted {
    const TOPIC: &'static str = "projects.deleted";

    fn accounts(&self) -> Vec<AccountId> {
        Vec::new()
    }
}

/// Those of `projects` in which `person` reads what is for the members, or none
/// for somebody the hub does not know. Locks nothing.
///
/// # Errors
///
/// Those of [`Pages::read_by`].
pub async fn read_as_member(
    pages: &[&dyn Pages],
    conn: &mut PgConnection,
    person: Option<&AccountId>,
    projects: &[AccountId],
) -> Result<Vec<AccountId>, LookupError> {
    let mut read = Vec::new();
    if let (Some(person), false) = (person, projects.is_empty()) {
        for pages in pages {
            read.extend(pages.read_by(&mut *conn, projects, person).await?);
        }
    }
    Ok(read)
}

/// Those of `ids` that are pages everyone may read now. Asks nothing for no ids,
/// and locks nothing.
///
/// # Errors
///
/// Those of [`Pages::known`].
pub async fn public_pages(
    pages: &[&dyn Pages],
    conn: &mut PgConnection,
    ids: &[AccountId],
) -> Result<Vec<AccountId>, LookupError> {
    let mut public = Vec::new();
    if !ids.is_empty() {
        for pages in pages {
            let known = pages.known(&mut *conn, ids).await?.into_iter();
            let shown = known.filter(|(_, standing)| *standing == PageStanding::Shown);
            public.extend(shown.map(|(page, _)| page));
        }
    }
    Ok(public)
}
