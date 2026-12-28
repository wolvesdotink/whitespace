//! Who belongs to a project, for the module that divides its money, and new
//! projects, for the module in which two accounts agree on one.

use std::any::Any;

use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use utoipa::ToSchema;
use ws_protocol::AccountId;

use crate::LookupFuture;

/// A person or an organisation that belongs to a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectMember {
    /// Who.
    pub account: AccountId,
    /// Whether it is an organisation, and not a person.
    pub is_organisation: bool,
    /// Whether they own it. A project has at most one owner.
    pub owner: bool,
    /// Since when, in Unix seconds of the database's clock. Who
    /// left and came back belongs to it since they came back.
    pub since: i64,
}

/// What the owner of a project says of its fund. The hub checks none of it
/// against the money.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct FundRecord {
    /// What the fund is for, empty while the owner has not said it.
    pub purpose: String,
    /// What it was spent on, the newest day first.
    pub entries: Vec<FundEntry>,
}

/// Something a project's fund was spent on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct FundEntry {
    /// The id, 32 lowercase hex digits.
    pub id: String,
    /// The day, as `YYYY-MM-DD`.
    pub spent_on: String,
    /// The amount in euro cents.
    pub amount: i64,
    /// What it was for, or `null` once the owner took the entry back.
    pub words: Option<String>,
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

    /// What the owner says of the fund of `project`, which is nothing for one
    /// that is gone. Locks nothing.
    fn fund<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        project: &'a [u8; 16],
    ) -> LookupFuture<'a, FundRecord>;

    /// Whether the owner says what the fund of `project` is for, without a read
    /// of all that it was spent on. `false` for one that is gone. Locks nothing.
    fn has_fund_purpose<'a>(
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

/// Makes the project that two accounts agreed on, and takes it public as they
/// agreed. The projects module implements it.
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

    /// Locks `project` until the caller's transaction ends, if it is not public
    /// yet, so that [`go_public`](Self::go_public) and
    /// [`price_changed`](Self::price_changed) wait for nobody later. The order of
    /// the locks is that of
    /// [`lock_projects_to_publish`](crate::lock_projects_to_publish). Answers the
    /// day, in Unix seconds, before which no paid part takes the project public,
    /// if that lies ahead.
    fn lock_to_go_public<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        project: &'a [u8; 16],
    ) -> LookupFuture<'a, Option<i64>>;

    /// Notes that the terms of the collaboration that made `project` have a price
    /// from now on, or with `None` that they have none any more. Its members but
    /// the two `sides` were promised 7 days of notice: they get an event now, and
    /// no paid part takes the project public before those days are over. Without
    /// such a member nobody has to wait. Changes nothing for a project that is
    /// public or archived or gone, nor once a paid part went live. Call it after
    /// [`lock_to_go_public`](Self::lock_to_go_public).
    fn price_changed<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        project: &'a [u8; 16],
        sides: Option<&'a [AccountId; 2]>,
    ) -> LookupFuture<'a, ()>;

    /// Makes `project` public for good, because a paid part goes live: now, or on
    /// the day that [`price_changed`](Self::price_changed) set if that lies ahead,
    /// and never later than its owner announced. Nobody calls that off. Tells each
    /// member. Changes nothing for one that is public or archived or gone, and
    /// nothing for a second part. A page that a moderator removed stays away.
    fn go_public<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        project: &'a [u8; 16],
    ) -> LookupFuture<'a, ()>;
}
