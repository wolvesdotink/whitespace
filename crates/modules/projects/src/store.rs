//! The records of projects and of who belongs to them.
//!
//! # Lock order
//!
//! 1. Account standings (shared, through `AccountStanding::lock_standing`),
//!    then the row of the organisation that acts (shared).
//! 2. Project rows: `FOR UPDATE` in [`lock_for_member`], which archiving,
//!    every change of a project's words or members and an invite go through,
//!    and in both erasures, in ascending id order there. `FOR SHARE` in
//!    [`crate::invitations::accept`] and for the callers of
//!    [`crate::PlaceRecords`]. `FOR NO KEY UPDATE` for a publication that can
//!    take the project public (`ws_core::lock_projects_to_publish`).
//!    The rows of `named` are written under the project's.
//! 3. Invitation rows: `FOR UPDATE` in an accept, through the unique
//!    constraint in an invite, through the delete in a removal and in
//!    archiving.

use sqlx::{Connection as _, PgConnection, Postgres, Transaction};
use time::OffsetDateTime;
use ws_core::{
    AppState, Event, LookupError, LookupFuture, Page, Position, ProjectAnnounced, ProjectChange,
    ProjectChanged, ProjectDeleted, ProjectFounder, ProjectFounding, ProjectPartExpected,
    ProjectPlaceOffered, begin_write, hex, public_organisations,
};
use ws_protocol::AccountId;

use crate::PlaceRecords;
use crate::acting::{Acting, standing};
use crate::error::{Code, Failure};
use crate::members::write_role;

/// An account that owns this many projects creates no other: 25. A hand-over,
/// the deletion handler and terms that two accounts signed can still make it
/// the owner of more. A person may run more projects than organisations (which
/// allows 10), since projects are lighter: a photographer, a musician or a
/// studio may have many active ones at once. 25 is generous without being
/// unbounded.
const OWNER_LIMIT: i64 = 25;

/// The first key of every advisory lock of this module, "proj" in ASCII.
const LOCK_CLASS: i32 = 0x7072_6f6a;

/// The role integer for an admin.
pub(crate) const ROLE_ADMIN: i16 = 1;

/// The kind of a member that is an organisation. A person's is 0.
pub(crate) const ORGANISATION: i16 = 1;

/// The role integer for an owner.
pub(crate) const ROLE_OWNER: i16 = 2;

/// The cursor prefix of the caller's projects.
pub(crate) const CURSOR_MINE: char = 'p';

/// How long before a project goes public its members learn of it: time to
/// leave for whoever does not want to be named there.
const NOTICE_DAYS: i32 = 7;

/// How many rows one batch of an erasure handles at most.
pub(crate) const ERASE_BATCH: i64 = 100;

/// How many rows one export query reads at most.
pub(crate) const EXPORT_PAGE: i64 = 100;

/// The role of an integer as a string.
pub(crate) fn role_name(role: i16) -> &'static str {
    match role {
        0 => "contributor",
        1 => "admin",
        2 => "owner",
        _ => "unknown",
    }
}

/// The role integer for a name, or `None`.
pub(crate) fn parse_role(name: &str) -> Option<i16> {
    match name {
        "contributor" => Some(0),
        "admin" => Some(ROLE_ADMIN),
        "owner" => Some(ROLE_OWNER),
        _ => None,
    }
}

pub(crate) fn id(account: &AccountId) -> &[u8] {
    &account.as_bytes()[..]
}

/// 16 random bytes from the operating system.
pub(crate) fn random_id() -> Result<[u8; 16], Failure> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| Failure::Internal("the random source failed"))?;
    Ok(bytes)
}

/// Tells `account` that the project invited it, or made it the `owner`.
pub(crate) async fn tell(
    tx: &mut Transaction<'_, Postgres>,
    project: &[u8],
    account: &[u8],
    owner: bool,
) -> Result<(), Failure> {
    let event = ProjectPlaceOffered {
        project: hex(project),
        account: hex(account),
        owner,
    };
    record(tx, &event).await
}

/// Deletes those of `projects`, which the caller holds `FOR UPDATE`, that have
/// no member left, and publishes [`ProjectDeleted`] for each.
pub(crate) async fn delete_without_members(
    tx: &mut Transaction<'_, Postgres>,
    projects: &[impl AsRef<[u8]>],
) -> Result<(), Failure> {
    let projects: Vec<&[u8]> = projects.iter().map(AsRef::as_ref).collect();
    let gone: Vec<(Vec<u8>, bool)> = sqlx::query_as(
        "DELETE FROM projects.projects p
         WHERE p.id = ANY($1) AND NOT EXISTS (
             SELECT 1 FROM projects.members m WHERE m.project = p.id)
         RETURNING p.id, coalesce(p.public_at <= now(), FALSE)",
    )
    .bind(projects)
    .fetch_all(&mut **tx)
    .await?;
    for (project, was_public) in gone {
        let project = hex(&project);
        let event = ProjectDeleted {
            project,
            was_public,
        };
        record(tx, &event).await?;
    }
    Ok(())
}

/// Publishes `event` in the caller's transaction.
pub(crate) async fn record(
    tx: &mut Transaction<'_, Postgres>,
    event: &impl Event,
) -> Result<(), Failure> {
    ws_core::publish(tx, event).await.map_err(unpublished)?;
    Ok(())
}

fn unpublished(err: ws_core::Error) -> Failure {
    match err {
        ws_core::Error::Database(err) => Failure::Database(err),
        _ => Failure::Internal("an event could not be published"),
    }
}

/// Tells those `members` since when the project is public, or will be.
pub(crate) async fn announce(
    tx: &mut Transaction<'_, Postgres>,
    project: &[u8; 16],
    members: &[[u8; 16]],
) -> Result<(), Failure> {
    let events: Vec<_> = members
        .iter()
        .map(|member| ProjectAnnounced {
            project: hex(project),
            account: hex(member),
        })
        .collect();
    let published = ws_core::publish_all(tx, &events).await;
    published.map_err(unpublished)?;
    Ok(())
}

/// Tells `account` that somebody else gave it another role.
pub(crate) async fn tell_role(
    tx: &mut Transaction<'_, Postgres>,
    project: &[u8],
    account: &AccountId,
) -> Result<(), Failure> {
    let event = changed(project, id(account), ProjectChange::Role);
    record(tx, &event).await
}

/// Tells every member but those of `knows` what happened to the project.
pub(crate) async fn tell_others(
    tx: &mut Transaction<'_, Postgres>,
    project: &[u8],
    knows: &[&AccountId],
    change: ProjectChange,
) -> Result<(), Failure> {
    let others: Vec<[u8; 16]> = sqlx::query_scalar(
        "SELECT member FROM projects.members WHERE project = $1 AND member <> ALL($2)",
    )
    .bind(project)
    .bind(knows.iter().map(|account| id(account)).collect::<Vec<_>>())
    .fetch_all(&mut **tx)
    .await?;
    let events: Vec<_> = others
        .iter()
        .map(|member| changed(project, member, change))
        .collect();
    let published = ws_core::publish_all(tx, &events).await;
    published.map_err(unpublished)?;
    Ok(())
}

fn changed(project: &[u8], account: &[u8], change: ProjectChange) -> ProjectChanged {
    ProjectChanged {
        project: hex(project),
        account: hex(account),
        change,
    }
}

async fn announce_to_all(
    tx: &mut Transaction<'_, Postgres>,
    project: &[u8; 16],
) -> Result<(), Failure> {
    let members: Vec<[u8; 16]> =
        sqlx::query_scalar("SELECT member FROM projects.members WHERE project = $1")
            .bind(&project[..])
            .fetch_all(&mut **tx)
            .await?;
    announce(tx, project, &members).await
}

/// Those of `projects` that go public with the first paid part of their
/// collaboration, and of which only the members read the page until then. None
/// that a moderator removed, and none whose first paid part is live.
pub(crate) async fn public_with_part(
    state: &AppState,
    conn: &mut PgConnection,
    projects: &[[u8; 16]],
) -> Result<Vec<[u8; 16]>, Failure> {
    let Some(drafts) = state.collaboration_drafts() else {
        return Ok(Vec::new());
    };
    let ids: Vec<&[u8]> = projects.iter().map(|id| &id[..]).collect();
    let private: Vec<[u8; 16]> = sqlx::query_scalar(
        "SELECT id FROM projects.projects
         WHERE id = ANY($1) AND coalesce(public_at > now(), TRUE)
           AND archived_at IS NULL AND removed_by = '{}' AND NOT is_final",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;
    Ok(drafts.public_with_part(conn, &private).await?)
}

/// The one 404 of the routes that name a project.
pub(crate) fn not_a_member() -> Failure {
    Failure::refuse(
        Code::NotFound,
        "No project with this id exists, or the caller is not a member.",
    )
}

pub(crate) fn below_admin() -> Failure {
    Failure::refuse(Code::Forbidden, "Only an admin or the owner may do this.")
}

/// One member of a project.
#[derive(Debug, Clone)]
pub(crate) struct Member {
    pub(crate) account: AccountId,
    /// 0 for a person, or [`ORGANISATION`].
    pub(crate) kind: i16,
    pub(crate) role: i16,
    pub(crate) joined_at: OffsetDateTime,
}

/// The columns of a [`Member`], in its order.
pub(crate) type MemberRow = ([u8; 16], i16, i16, OffsetDateTime);

impl From<MemberRow> for Member {
    fn from((account, kind, role, joined_at): MemberRow) -> Self {
        Self {
            account: AccountId::from_bytes(account),
            kind,
            role,
            joined_at,
        }
    }
}

/// The membership of `account` in the project.
pub(crate) async fn membership(
    conn: &mut PgConnection,
    project: &[u8; 16],
    account: &AccountId,
) -> Result<Option<Member>, Failure> {
    let member: Option<MemberRow> = sqlx::query_as(
        "SELECT member, member_kind, role, joined_at FROM projects.members
         WHERE project = $1 AND member = $2",
    )
    .bind(&project[..])
    .bind(id(account))
    .fetch_optional(conn)
    .await?;
    Ok(member.map(Member::from))
}

/// The caller's role, or the 404 that a project which does not exist gives
/// too.
pub(crate) async fn require_member(
    conn: &mut PgConnection,
    project: &[u8; 16],
    caller: &AccountId,
) -> Result<i16, Failure> {
    let member = membership(conn, project, caller).await?;
    Ok(member.ok_or_else(not_a_member)?.role)
}

/// A project that a member holds locked.
pub(crate) struct Locked {
    pub(crate) name: String,
    pub(crate) archived: bool,
    /// The role of the member.
    pub(crate) role: i16,
}

/// Locks the project `FOR UPDATE` for a member. `None` for anyone else, who
/// never waits for the lock: to them a project that is locked would answer
/// later than one that does not exist.
///
/// Reads the role after the lock is held, so it is the one that a change
/// which committed during the wait left.
pub(crate) async fn lock_for_member(
    conn: &mut PgConnection,
    project: &[u8; 16],
    caller: &AccountId,
) -> Result<Option<Locked>, Failure> {
    let found: Option<(String, bool)> = sqlx::query_as(
        "SELECT p.name, p.archived_at IS NOT NULL FROM projects.projects p
         WHERE p.id = $1 AND EXISTS (
             SELECT 1 FROM projects.members m
             WHERE m.project = p.id AND m.member = $2)
         FOR UPDATE OF p",
    )
    .bind(&project[..])
    .bind(id(caller))
    .fetch_optional(&mut *conn)
    .await?;
    let Some((name, archived)) = found else {
        return Ok(None);
    };
    let member = membership(conn, project, caller).await?;
    Ok(member.map(|member| Locked {
        name,
        archived,
        role: member.role,
    }))
}

fn archived() -> Failure {
    Failure::refuse(
        Code::ProjectArchived,
        "This project is archived. Its members can only leave it.",
    )
}

/// [`lock_for_member`] for a change that an archived project refuses.
/// Returns the project's name and the caller's role.
pub(crate) async fn lock_to_change(
    conn: &mut PgConnection,
    project: &[u8; 16],
    caller: &AccountId,
) -> Result<Option<(String, i16)>, Failure> {
    match lock_for_member(conn, project, caller).await? {
        Some(locked) if locked.archived => Err(archived()),
        locked => Ok(locked.map(|locked| (locked.name, locked.role))),
    }
}

/// The name, the description and, unless they stay as they are, the links.
pub(crate) type Words<'a> = (&'a str, &'a str, Option<&'a [String]>);

/// The owner or an admin sets the words of the page to `new`, unless others
/// than `replaced` stand.
pub(crate) async fn set_words(
    acting: &Acting<'_>,
    project: &[u8; 16],
    new: Words<'_>,
    replaced: Words<'_>,
) -> Result<Project, Failure> {
    let (mut tx, actor) = acting.begin_write_in(project).await?;
    let caller = &actor.account;
    let (_, role) = acting
        .lock(&mut tx, project, &actor)
        .await?
        .ok_or_else(not_a_member)?;
    if role < ROLE_ADMIN {
        return Err(below_admin());
    }
    let old = read(&mut tx, caller, project)
        .await?
        .ok_or_else(not_a_member)?;
    // The new words may stand already, after an answer that was lost.
    let stands = |(name, description, links): Words<'_>| {
        (name, description) == (&*old.name, &*old.description)
            && links.is_none_or(|links| links == old.links)
    };
    if !stands(replaced) && !stands(new) {
        return Err(Failure::refuse(
            Code::WordsChanged,
            "The name, the description or the links changed since the caller read them.",
        ));
    }
    let links = new.2.unwrap_or(&old.links).to_vec();
    sqlx::query(
        "UPDATE projects.projects
         SET name = $2, description = $3, links = $4 WHERE id = $1",
    )
    .bind(&project[..])
    .bind(new.0)
    .bind(new.1)
    .bind(&links)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Project {
        name: new.0.to_owned(),
        description: new.1.to_owned(),
        links,
        role: Some(role),
        ..old
    })
}

/// Begins a transaction in which the owner decides about the whole project,
/// which it holds locked. Returns whether the project is archived. Refuses
/// every other member.
pub(crate) async fn begin_as_owner(
    acting: &Acting<'_>,
    project: &[u8; 16],
) -> Result<(Transaction<'static, Postgres>, AccountId, bool), Failure> {
    let (mut tx, ref caller) = acting.begin_write().await?;
    let locked = lock_for_member(&mut tx, project, caller)
        .await?
        .ok_or_else(not_a_member)?;
    if locked.role < ROLE_OWNER {
        return Err(Failure::refuse(
            Code::Forbidden,
            "Only the owner may do this.",
        ));
    }
    Ok((tx, *caller, locked.archived))
}

/// The owner announces that the project goes public [`NOTICE_DAYS`] from now,
/// and every member is told, the owner too, whose stolen phone may have
/// asked. A repeat changes nothing. Refuses a device that is new, and a
/// project that is archived, also a public one.
pub(crate) async fn publish(acting: &Acting<'_>, project: &[u8; 16]) -> Result<Project, Failure> {
    let (mut tx, ref caller, is_archived) = begin_as_owner(acting, project).await?;
    acting.refuse_new_device(&mut tx).await?;
    if is_archived {
        return Err(archived());
    }
    let announced = sqlx::query(
        "UPDATE projects.projects SET public_at = now() + make_interval(days => $2)
         WHERE id = $1 AND public_at IS NULL",
    )
    .bind(&project[..])
    .bind(NOTICE_DAYS)
    .execute(&mut *tx)
    .await?;
    if announced.rows_affected() > 0 {
        announce_to_all(&mut tx, project).await?;
    }
    let found = read(&mut tx, caller, project).await?;
    tx.commit().await?;
    found.ok_or_else(not_a_member)
}

/// The owner calls off that the project goes public. A repeat changes
/// nothing. A project that is public already stays so, and so does the day once
/// a paid part went live. A device that is new
/// may: the owner who lost a phone must stop what it announced, and who calls
/// off without right costs a new announcement.
pub(crate) async fn call_off(acting: &Acting<'_>, project: &[u8; 16]) -> Result<Project, Failure> {
    let (mut tx, ref caller, _) = begin_as_owner(acting, project).await?;
    sqlx::query(
        "UPDATE projects.projects SET public_at = NULL
         WHERE id = $1 AND public_at > clock_timestamp() AND NOT is_final",
    )
    .bind(&project[..])
    .execute(&mut *tx)
    .await?;
    let found = read(&mut tx, caller, project)
        .await?
        .ok_or_else(not_a_member)?;
    if found.public_at.is_some() {
        return Err(Failure::refuse(
            Code::ProjectPublic,
            "The project is public, or a paid part of it is and the project follows. It stays so.",
        ));
    }
    tx.commit().await?;
    Ok(found)
}

/// The owner archives the project, from no device that is new. A repeat
/// changes nothing.
pub(crate) async fn archive(acting: &Acting<'_>, project: &[u8; 16]) -> Result<(), Failure> {
    let (mut tx, ref caller, is_archived) = begin_as_owner(acting, project).await?;
    if !is_archived {
        acting.refuse_open_part(&mut tx, project, None).await?;
    }
    acting.refuse_new_device(&mut tx).await?;
    write_archived(&mut tx, project).await?;
    if !is_archived {
        tell_others(&mut tx, project, &[caller], ProjectChange::Archived).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Marks a project the caller holds `FOR UPDATE` as archived, and removes
/// its open invitations, which nobody can accept any more. One that is not
/// public by now stays private, unless a paid part of it went live.
async fn write_archived(conn: &mut PgConnection, project: &[u8]) -> Result<(), Failure> {
    sqlx::query(
        "UPDATE projects.projects SET archived_at = now(),
             public_at = CASE WHEN is_final OR public_at <= clock_timestamp()
                              THEN public_at END
         WHERE id = $1 AND archived_at IS NULL",
    )
    .bind(project)
    .execute(&mut *conn)
    .await?;
    sqlx::query("DELETE FROM projects.invitations WHERE project = $1")
        .bind(project)
        .execute(conn)
        .await?;
    Ok(())
}

/// One project as the caller sees it.
#[derive(Debug, Clone)]
pub(crate) struct Project {
    pub(crate) id: [u8; 16],
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) links: Vec<String>,
    pub(crate) created_at: OffsetDateTime,
    /// Whether only its members may read it now.
    pub(crate) is_private: bool,
    /// Since when it is public, or when it goes public.
    pub(crate) public_at: Option<OffsetDateTime>,
    /// Whether nobody calls that off any more, because a paid part went live.
    pub(crate) is_final: bool,
    /// The day before which no paid part takes it public, if that lies ahead.
    pub(crate) part_from: Option<OffsetDateTime>,
    /// The moderation cases that removed its page.
    pub(crate) removed_by: Vec<Vec<u8>>,
    /// Whether it would be public without them.
    pub(crate) is_down: bool,
    pub(crate) archived_at: Option<OffsetDateTime>,
    /// The caller's role, if they are a member.
    pub(crate) role: Option<i16>,
    /// The owner and its kind. An archived project may have none, and who is no
    /// member is not shown one that is deleted or closed.
    pub(crate) owner: Option<(AccountId, i16)>,
}

/// Creates a project with the caller as its owner. Returns it, and whether
/// it is new.
///
/// The caller and the 16 bytes the client drew at random are the creation
/// key. A repeat with it returns the existing project and compares nothing
/// of the body, or refuses when the caller is no longer a member. An
/// organisation creates one while its page is public.
pub(crate) async fn create(
    acting: &Acting<'_>,
    client_key: &[u8; 16],
    name: &str,
    description: &str,
) -> Result<(Project, bool), Failure> {
    let (mut tx, ref caller) = acting.begin_write().await?;

    // Two creations by one account commit one after the other, so the
    // limit and the look for a repeat hold. The key is 4 bytes of the id.
    let [a, b, c, d, ..] = *caller.as_bytes();
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(LOCK_CLASS)
        .bind(i32::from_be_bytes([a, b, c, d]))
        .execute(&mut *tx)
        .await?;

    let existing: Option<[u8; 16]> = sqlx::query_scalar(
        "SELECT project FROM projects.creation_keys
         WHERE account = $1 AND client_key = $2",
    )
    .bind(id(caller))
    .bind(&client_key[..])
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(project) = existing {
        let found = read(&mut tx, caller, &project).await?;
        return found
            .filter(|project| project.role.is_some())
            .map(|project| (project, false))
            .ok_or_else(not_a_member);
    }

    let kind = acting.kind(caller);
    if kind == ORGANISATION {
        acting.refuse_unverified(&mut tx, caller).await?;
    }

    let owned: i64 =
        sqlx::query_scalar("SELECT count(*) FROM projects.members WHERE member = $1 AND role = $2")
            .bind(id(caller))
            .bind(ROLE_OWNER)
            .fetch_one(&mut *tx)
            .await?;
    if owned >= OWNER_LIMIT {
        return Err(Failure::refuse(
            Code::ProjectLimitReached,
            "This account owns 25 or more projects, the most it may create.",
        ));
    }

    let project = random_id()?;
    let owner = [(caller, kind, ROLE_OWNER)];
    let created_at = insert(&mut tx, &project, name, description, &owner).await?;
    sqlx::query(
        "INSERT INTO projects.creation_keys (account, client_key, project)
         VALUES ($1, $2, $3)",
    )
    .bind(id(caller))
    .bind(&client_key[..])
    .bind(&project[..])
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    let created = Project {
        id: project,
        name: name.to_owned(),
        description: description.to_owned(),
        links: Vec::new(),
        created_at,
        is_private: true,
        public_at: None,
        is_final: false,
        part_from: None,
        removed_by: Vec::new(),
        is_down: false,
        archived_at: None,
        role: Some(ROLE_OWNER),
        owner: Some((*caller, kind)),
    };
    Ok((created, true))
}

/// Inserts a private project with `members`, each with its kind and its role,
/// and returns when it was made.
async fn insert(
    conn: &mut PgConnection,
    project: &[u8; 16],
    name: &str,
    description: &str,
    members: &[(&AccountId, i16, i16)],
) -> Result<OffsetDateTime, sqlx::Error> {
    let created_at = sqlx::query_scalar(
        "INSERT INTO projects.projects (id, name, description)
         VALUES ($1, $2, $3)
         RETURNING created_at",
    )
    .bind(&project[..])
    .bind(name)
    .bind(description)
    .fetch_one(&mut *conn)
    .await?;
    for (member, kind, role) in members {
        sqlx::query(
            "INSERT INTO projects.members (project, member_kind, member, role)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(&project[..])
        .bind(kind)
        .bind(id(member))
        .bind(role)
        .execute(&mut *conn)
        .await?;
    }
    Ok(created_at)
}

impl ProjectFounding for PlaceRecords {
    fn found<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        name: &'a str,
        owner: ProjectFounder,
        other: ProjectFounder,
    ) -> LookupFuture<'a, [u8; 16]> {
        Box::pin(async move {
            let project =
                random_id().map_err(|_| LookupError::Internal("the random source failed"))?;
            // ORGANISATION is 1, and a person 0.
            let kind = |founder: ProjectFounder| i16::from(founder.is_organisation);
            let members = [
                (&owner.account, kind(owner), ROLE_OWNER),
                (&other.account, kind(other), ROLE_ADMIN),
            ];
            insert(conn, &project, name, "", &members).await?;
            Ok(project)
        })
    }

    fn lock_to_go_public<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        project: &'a [u8; 16],
    ) -> LookupFuture<'a, Option<i64>> {
        Box::pin(async move {
            let day: Option<Option<i64>> = sqlx::query_scalar(
                "SELECT CASE WHEN part_from > now()
                             THEN ceil(extract(epoch FROM least(public_at, part_from)))::bigint END
                 FROM projects.projects
                 WHERE id = $1 AND archived_at IS NULL AND coalesce(public_at > now(), TRUE)
                 FOR NO KEY UPDATE",
            )
            .bind(&project[..])
            .fetch_optional(conn)
            .await?;
            Ok(day.flatten())
        })
    }

    fn price_changed<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        project: &'a [u8; 16],
        sides: Option<&'a [AccountId; 2]>,
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            // A part of the caller's transaction, as an event needs one.
            let mut tx = conn.begin().await?;
            let waiting: Vec<[u8; 16]> = sqlx::query_scalar(
                "SELECT member FROM projects.members WHERE project = $1 AND member <> ALL($2)",
            )
            .bind(&project[..])
            .bind(sides.map(|sides| sides.iter().map(id).collect::<Vec<_>>()))
            .fetch_all(&mut *tx)
            .await?;
            // A whole second, so that every answer names the same time.
            let changed = sqlx::query(
                "UPDATE projects.projects
                 SET part_from = CASE WHEN $2 THEN
                         date_trunc('second', now() + make_interval(days => $3, secs => 1)) END
                 WHERE id = $1 AND NOT is_final AND archived_at IS NULL
                     AND coalesce(public_at > now(), TRUE)",
            )
            .bind(&project[..])
            .bind(!waiting.is_empty())
            .bind(NOTICE_DAYS)
            .execute(&mut *tx)
            .await?;
            if changed.rows_affected() > 0 {
                let event = |member: &[u8; 16]| ProjectPartExpected {
                    project: hex(project),
                    account: hex(member),
                };
                let events: Vec<_> = waiting.iter().map(event).collect();
                let told = ws_core::publish_all(&mut tx, &events).await;
                told.map_err(|_| LookupError::Internal("the members could not be told"))?;
            }
            Ok(tx.commit().await?)
        })
    }

    fn go_public<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        project: &'a [u8; 16],
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            // A part of the caller's transaction, as an event needs one.
            let mut tx = conn.begin().await?;
            let went = sqlx::query(
                "UPDATE projects.projects
                 SET public_at = least(public_at, greatest(part_from, now())), is_final = TRUE
                 WHERE id = $1 AND NOT is_final AND archived_at IS NULL
                     AND coalesce(public_at > now(), TRUE)",
            )
            .bind(&project[..])
            .execute(&mut *tx)
            .await?;
            if went.rows_affected() > 0 {
                let told = announce_to_all(&mut tx, project).await;
                told.map_err(|_| LookupError::Internal("the members could not be told"))?;
            }
            Ok(tx.commit().await?)
        })
    }
}

/// The columns of a [`Project`] after its id, in its order.
type Row = (
    String,
    String,
    Vec<String>,
    OffsetDateTime,
    bool,
    Option<OffsetDateTime>,
    bool,
    Option<OffsetDateTime>,
    Vec<Vec<u8>>,
    bool,
    Option<OffsetDateTime>,
    Option<i16>,
    Option<[u8; 16]>,
    Option<i16>,
);

/// The project, if `caller` is a member, or if it is public and no moderator
/// removed its page.
pub(crate) async fn read(
    conn: &mut PgConnection,
    caller: &AccountId,
    project: &[u8; 16],
) -> Result<Option<Project>, Failure> {
    let row: Option<Row> = sqlx::query_as(
        "SELECT p.name, p.description, p.links, p.created_at,
                coalesce(p.public_at > now(), TRUE) OR p.removed_by <> '{}',
                p.public_at, p.is_final,
                CASE WHEN p.part_from > now() AND coalesce(p.public_at > now(), TRUE)
                     THEN least(p.public_at, p.part_from) END,
                p.removed_by, coalesce(p.public_at <= now(), FALSE) AND p.removed_by <> '{}',
                p.archived_at, m.role, o.member, o.member_kind
         FROM projects.projects p
         LEFT JOIN projects.members m
             ON m.project = p.id AND m.member = $2
         LEFT JOIN projects.members o
             ON o.project = p.id AND o.role = $3
         WHERE p.id = $1 AND (m.member IS NOT NULL OR p.public_at <= now() AND p.removed_by = '{}')",
    )
    .bind(&project[..])
    .bind(id(caller))
    .bind(ROLE_OWNER)
    .fetch_optional(conn)
    .await?;
    Ok(row.map(|row| {
        let (name, description, links, created_at, is_private, public_at, is_final, ..) = row;
        let (.., part_from, removed_by, is_down, archived_at, role, owner, owner_kind) = row;
        Project {
            id: *project,
            name,
            description,
            links,
            created_at,
            is_private,
            public_at,
            is_final,
            part_from,
            removed_by,
            is_down,
            archived_at,
            role,
            owner: owner.map(AccountId::from_bytes).zip(owner_kind),
        }
    }))
}

/// Reads one project for whom [`read`] shows it.
pub(crate) async fn get(acting: &Acting<'_>, project: &[u8; 16]) -> Result<Project, Failure> {
    let (mut tx, actor) = acting.begin_read_in(project).await?;
    let found = read(&mut tx, &actor.account, project).await?;
    let mut found = found.ok_or_else(not_a_member)?;
    found.role = found.role.map(|role| actor.role(role));
    if let (None, Some((owner, _))) = (found.role, found.owner)
        && !acting.standing.hidden(&mut tx, &[owner]).await?.is_empty()
    {
        found.owner = None;
    }
    Ok(found)
}

/// One membership of an account: the project's id and name, the role, when
/// the account joined and when the project was archived.
pub(crate) type Membership = (
    [u8; 16],
    String,
    i16,
    OffsetDateTime,
    Option<OffsetDateTime>,
);

/// The projects the caller is a member of, newest membership first.
pub(crate) async fn list(
    acting: &Acting<'_>,
    after: Option<Position>,
    limit: usize,
) -> Result<Page<Membership>, Failure> {
    let (mut tx, ref caller) = acting.begin_read().await?;
    let rows: Vec<Membership> = sqlx::query_as(
        "SELECT p.id, p.name, m.role, m.joined_at, p.archived_at
         FROM projects.members m
         JOIN projects.projects p ON p.id = m.project
         WHERE m.member = $1
           AND (m.joined_at, m.project)
               < (coalesce($2, 'infinity'), coalesce($3, ''::bytea))
         ORDER BY m.joined_at DESC, m.project DESC
         LIMIT $4",
    )
    .bind(id(caller))
    .bind(after.map(|(at, _)| at))
    .bind(after.map(|(_, key)| key))
    .bind(ws_core::one_more(limit))
    .fetch_all(&mut *tx)
    .await?;
    Ok(Page::new(
        rows,
        limit,
        CURSOR_MINE,
        |&(project, _, _, at, _)| (at, project),
    ))
}

/// Removes the memberships of a deleted account. When a project has
/// no members left, its rows go. When the owner goes and others remain,
/// the longest-serving admin becomes the owner, one who can act before a
/// person whose account a moderator closed and an organisation whose page is
/// not public; with no admin the project is archived. In an archived project
/// nobody follows the owner.
///
/// Works in batches, in `ORDER BY project` to avoid deadlocks with
/// another concurrent erasure. Locks project rows `FOR UPDATE` before
/// counting members. The account's creation keys go last.
/// Idempotent: if the rows are gone, does nothing.
pub(crate) async fn erase(state: &AppState, account: &AccountId) -> Result<(), Failure> {
    let (pool, standing) = (state.pool(), standing(state)?);
    let me = id(account);
    loop {
        let mut tx = begin_write(pool).await?;

        let projects: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT project FROM projects.members
             WHERE member = $1
             ORDER BY project
             LIMIT $2",
        )
        .bind(me)
        .bind(ERASE_BATCH)
        .fetch_all(&mut *tx)
        .await?;

        if projects.is_empty() {
            break;
        }

        // Lock the project rows in order to prevent deadlocks.
        sqlx::query(
            "SELECT id FROM projects.projects
             WHERE id = ANY($1)
             ORDER BY id
             FOR UPDATE",
        )
        .bind(&projects)
        .execute(&mut *tx)
        .await?;

        let owned: Vec<Vec<u8>> = sqlx::query_scalar(
            "WITH gone AS (
                 DELETE FROM projects.members
                 WHERE member = $1 AND project = ANY($2)
                 RETURNING project, role)
             SELECT gone.project FROM gone
             JOIN projects.projects p ON p.id = gone.project
             WHERE gone.role = $3 AND p.archived_at IS NULL",
        )
        .bind(me)
        .bind(&projects)
        .bind(ROLE_OWNER)
        .fetch_all(&mut *tx)
        .await?;
        for project_id in &owned {
            let admins: Vec<([u8; 16], i16)> = sqlx::query_as(
                "SELECT member, member_kind FROM projects.members
                 WHERE project = $1 AND role = $2
                 ORDER BY joined_at, member",
            )
            .bind(project_id)
            .bind(ROLE_ADMIN)
            .fetch_all(&mut *tx)
            .await?;
            let account = |(member, _): &([u8; 16], i16)| AccountId::from_bytes(*member);
            let accounts: Vec<AccountId> = admins.iter().map(account).collect();
            let hidden = standing.hidden(&mut tx, &accounts).await?;
            let public = public_organisations(state, &mut tx, &accounts).await?;
            let acts = admins.iter().find(|admin| match admin.1 {
                ORGANISATION => public.contains(&account(admin)),
                _ => !hidden.contains(&account(admin)),
            });
            if let Some(owner) = &acts.or(admins.first()).map(account) {
                write_role(&mut tx, project_id, owner, ROLE_OWNER).await?;
                tell(&mut tx, project_id, id(owner), true).await?;
                tell_others(&mut tx, project_id, &[owner], ProjectChange::PassedOn).await?;
            } else {
                write_archived(&mut tx, project_id).await?;
                tell_others(&mut tx, project_id, &[], ProjectChange::Archived).await?;
            }
        }
        delete_without_members(&mut tx, &projects).await?;
        tx.commit().await?;
    }

    let mut tx = begin_write(pool).await?;
    sqlx::query("UPDATE projects.fund_entries SET written_by = NULL WHERE written_by = $1")
        .bind(me)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM projects.creation_keys WHERE account = $1")
        .bind(me)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;

    Ok(())
}

/// One page of the account's memberships for the export: up to
/// [`EXPORT_PAGE`] after the project `after`, by id.
pub(crate) async fn export_page(
    conn: &mut PgConnection,
    account: &AccountId,
    after: Option<[u8; 16]>,
) -> Result<Vec<([u8; 16], String, i16, Option<String>)>, Failure> {
    Ok(sqlx::query_as(
        "SELECT p.id, p.name, m.role, CASE WHEN m.role = $4 THEN p.goal END
         FROM projects.members m
         JOIN projects.projects p ON p.id = m.project
         WHERE m.member = $1 AND p.id > $2
         ORDER BY p.id
         LIMIT $3",
    )
    .bind(id(account))
    .bind(after.map(|id| id.to_vec()).unwrap_or_default())
    .bind(EXPORT_PAGE)
    .bind(ROLE_OWNER)
    .fetch_all(conn)
    .await?)
}
