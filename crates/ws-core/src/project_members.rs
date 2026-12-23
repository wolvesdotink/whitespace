//! Who belongs to a project, for the module that divides its money, and new
//! projects, for the module in which two accounts agree on one.

use std::any::Any;

use sqlx::PgConnection;
use ws_protocol::AccountId;

use crate::LookupFuture;

/// A person who belongs to a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectMember {
    /// Who.
    pub account: AccountId,
    /// Whether they own it. A project has at most one owner.
    pub owner: bool,
    /// Since when, in Unix seconds of the database's clock. Who
    /// left and came back belongs to it since they came back.
    pub since: i64,
}

/// The members of projects. The projects module implements it, on the
/// caller's connection, inside the caller's transaction.
pub trait ProjectMembers: Any + Send + Sync + 'static {
    /// Everyone who belongs to `project` now, in the order in which they
    /// joined. Nobody for a project that is gone or never was. Locks nothing.
    fn members<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        project: &'a [u8; 16],
    ) -> LookupFuture<'a, Vec<ProjectMember>>;

    /// Whether everybody can read `project` now and it goes on: it is public,
    /// no moderator removed it and it is not archived. Locks nothing.
    fn is_open<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        project: &'a [u8; 16],
    ) -> LookupFuture<'a, bool>;
}

/// One of the two accounts that a new project belongs to from the start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectFounder {
    /// Who.
    pub account: AccountId,
    /// Whether it is an organisation, and not a person.
    pub is_organisation: bool,
}

/// Makes the project that two accounts agreed on. The projects module
/// implements it.
pub trait ProjectFounding: Any + Send + Sync + 'static {
    /// Creates a private project named `name`, which `owner` owns and of which
    /// `other` is an admin, in the caller's transaction, and returns its id.
    /// No limit of how many projects an account owns refuses it.
    ///
    /// The caller holds the standing of both accounts by
    /// [`AccountStanding::lock_standing`](crate::AccountStanding::lock_standing),
    /// and knows that neither is deleted, that an organisation has a public
    /// page, and that `name` passed [`parse_name`](crate::text::parse_name).
    fn found<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        name: &'a str,
        owner: ProjectFounder,
        other: ProjectFounder,
    ) -> LookupFuture<'a, [u8; 16]>;
}
