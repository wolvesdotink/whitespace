//! Who belongs to a project, for the module that divides its money.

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
