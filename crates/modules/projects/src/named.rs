//! The members of its own whom an organisation names to act for it in one
//! project, beside its owners and admins.

use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use ws_core::{
    ActingRole, AppState, Delivery, LookupError, MemberChanged, Page, Position, ProjectNamed,
    Standing, Subscription, hex, one_more, parse_hex,
};
use ws_protocol::AccountId;

use crate::acting::Acting;
use crate::error::{Code, Failure};
use crate::store::{
    EXPORT_PAGE, id, lock_for_member, lock_to_change, not_a_member, record, require_member,
};

/// How many members an organisation names for one project at most, as for one
/// message thread.
const NAMED_LIMIT: i64 = 20;

/// The cursor prefix of the projects in which the caller was named.
pub(crate) const CURSOR: char = 'n';

/// Whether `organisation` named `person` for the project, whether or not they
/// still belong to it. Locks nothing.
pub(crate) async fn is_named(
    conn: &mut PgConnection,
    project: &[u8; 16],
    organisation: &AccountId,
    person: &AccountId,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM projects.named
             WHERE project = $1 AND organisation = $2 AND person = $3)",
    )
    .bind(&project[..])
    .bind(id(organisation))
    .bind(id(person))
    .fetch_one(conn)
    .await
}

/// Whom the organisation that the caller is an owner or admin of named for the
/// project, by account, so that the order says nothing about anybody.
pub(crate) async fn list(
    acting: &Acting<'_>,
    project: &[u8; 16],
) -> Result<Vec<AccountId>, Failure> {
    let (mut tx, ref organisation) = acting.begin_read().await?;
    require_member(&mut tx, project, organisation).await?;
    let people: Vec<[u8; 16]> = sqlx::query_scalar(
        "SELECT person FROM projects.named WHERE project = $1 AND organisation = $2
         ORDER BY person",
    )
    .bind(&project[..])
    .bind(id(organisation))
    .fetch_all(&mut *tx)
    .await?;
    Ok(people.into_iter().map(AccountId::from_bytes).collect())
}

/// An owner or admin of an organisation names `person`, a member of it, for the
/// project, and the hub tells them. A repeat changes nothing.
pub(crate) async fn name(
    acting: &Acting<'_>,
    project: &[u8; 16],
    person: &AccountId,
) -> Result<(), Failure> {
    let (mut tx, ref organisation, standing) = acting.begin_write_on(person).await?;
    lock_to_change(&mut tx, project, organisation)
        .await?
        .ok_or_else(not_a_member)?;
    // The transaction holds the organisation, so nobody leaves it before. A
    // deleted account can still be on its list, and no later step of the
    // deletion would take the name away.
    let joined_at = acting.joined_at(&mut tx, person, organisation).await?;
    let joined_at = joined_at.filter(|_| standing == Standing::Active);
    let joined_at = joined_at.ok_or_else(|| {
        Failure::refuse(Code::NotAMember, "An organisation names its own members.")
    })?;
    // One from before they left and came back ends as if the worker had been here.
    let of = [id(organisation), id(person)];
    forget(&mut tx, of, joined_at).await?;
    if is_named(&mut tx, project, organisation, person).await? {
        tx.commit().await?;
        return Ok(());
    }
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM projects.named WHERE project = $1 AND organisation = $2",
    )
    .bind(&project[..])
    .bind(id(organisation))
    .fetch_one(&mut *tx)
    .await?;
    if count >= NAMED_LIMIT {
        return Err(Failure::refuse(
            Code::NamedLimitReached,
            "The organisation named 20 members for this project, the most there can be.",
        ));
    }
    // Not the start of the transaction, which can lie before they joined.
    sqlx::query(
        "INSERT INTO projects.named (project, organisation, person, named_at)
         VALUES ($1, $2, $3, clock_timestamp())",
    )
    .bind(&project[..])
    .bind(id(organisation))
    .bind(id(person))
    .execute(&mut *tx)
    .await?;
    let event = ProjectNamed {
        project: hex(project),
        account: hex(person.as_bytes()),
    };
    record(&mut tx, &event).await?;
    tx.commit().await?;
    Ok(())
}

/// Takes back that `person` acts for the organisation in the project: its owners
/// and admins, or that person, also while suspended. Succeeds when there is
/// nothing to take back, and in a project that is archived.
pub(crate) async fn unname(
    acting: &Acting<'_>,
    project: &[u8; 16],
    person: &AccountId,
) -> Result<(), Failure> {
    let (mut tx, ref organisation) = acting.begin_taking_name_back(person).await?;
    // Whoever acts there holds the project and is through first.
    if lock_for_member(&mut tx, project, organisation)
        .await?
        .is_none()
    {
        return Ok(());
    }
    sqlx::query(
        "DELETE FROM projects.named WHERE project = $1 AND organisation = $2 AND person = $3",
    )
    .bind(&project[..])
    .bind(id(organisation))
    .bind(id(person))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// A project in which an organisation named somebody: its id and name, that
/// organisation and its role, when it named them and when the project was
/// archived.
pub(crate) type Named = (
    [u8; 16],
    String,
    [u8; 16],
    i16,
    OffsetDateTime,
    Option<OffsetDateTime>,
);

/// The projects in which organisations named the caller, the latest first.
/// Leaves out those of an organisation they do not belong to any more, whose
/// names [`forget_former_members`] removes at once, so a page can be short.
pub(crate) async fn mine(
    acting: &Acting<'_>,
    after: Option<Position>,
    limit: usize,
) -> Result<Page<Named>, Failure> {
    let (mut tx, ref person) = acting.begin_read().await?;
    let rows: Vec<Named> = sqlx::query_as(
        "SELECT p.id, p.name, n.organisation, m.role, n.named_at, p.archived_at
         FROM projects.named n
         JOIN projects.members m ON m.project = n.project
             AND m.member_kind = n.member_kind AND m.member = n.organisation
         JOIN projects.projects p ON p.id = n.project
         WHERE n.person = $1
           AND (n.named_at, n.project) < (coalesce($2, 'infinity'), coalesce($3, ''::bytea))
         ORDER BY n.named_at DESC, n.project DESC
         LIMIT $4",
    )
    .bind(id(person))
    .bind(after.map(|(at, _)| at))
    .bind(after.map(|(_, key)| key))
    .bind(one_more(limit))
    .fetch_all(&mut *tx)
    .await?;
    let mut page = Page::new(rows, limit, CURSOR, |&(project, _, _, _, at, _)| {
        (at, project)
    });
    let mut left = Vec::new();
    for &(_, _, organisation, ..) in &page.items {
        let of = AccountId::from_bytes(organisation);
        let holds = acting.holds(&mut tx, person, &of, ActingRole::Member);
        if !holds.await? {
            left.push(organisation);
        }
    }
    page.items.retain(|(_, _, of, ..)| !left.contains(of));
    Ok(page)
}

/// One page of the names of `account` for the export, up to [`EXPORT_PAGE`]: the
/// project, the organisation, the person and when it named them. Those of the
/// account, and those it named if it is an organisation.
pub(crate) async fn export_page(
    conn: &mut PgConnection,
    account: &AccountId,
    after: Option<&Exported>,
) -> Result<Vec<Exported>, Failure> {
    let after = after.map(|(project, organisation, person, _)| {
        [&project[..], &organisation[..], &person[..]].map(<[u8]>::to_vec)
    });
    let [project, organisation, person] = after.unwrap_or_default();
    Ok(sqlx::query_as(
        "SELECT project, organisation, person, named_at FROM projects.named
         WHERE (person = $1 OR organisation = $1)
           AND (project, organisation, person) > ($2, $3, $4)
         ORDER BY project, organisation, person
         LIMIT $5",
    )
    .bind(id(account))
    .bind(project)
    .bind(organisation)
    .bind(person)
    .bind(EXPORT_PAGE)
    .fetch_all(conn)
    .await?)
}

/// A row of [`export_page`].
pub(crate) type Exported = ([u8; 16], [u8; 16], [u8; 16], OffsetDateTime);

/// Removes the names of a deleted person. Those that an organisation gave go
/// with its memberships.
pub(crate) async fn erase(pool: &PgPool, person: &AccountId) -> Result<(), Failure> {
    sqlx::query("DELETE FROM projects.named WHERE person = $1")
        .bind(id(person))
        .execute(pool)
        .await?;
    Ok(())
}

/// Removes the names that the organisation gave the person before `until`.
async fn forget(
    conn: &mut PgConnection,
    [organisation, person]: [&[u8]; 2],
    until: OffsetDateTime,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "DELETE FROM projects.named WHERE organisation = $1 AND person = $2 AND named_at < $3",
    )
    .bind(organisation)
    .bind(person)
    .bind(until)
    .execute(conn)
    .await?;
    Ok(())
}

/// Removes the names of whoever left an organisation, also if they are back: a
/// name does not outlive the membership it was given to.
pub(crate) fn forget_former_members() -> Subscription {
    Subscription::new(
        "forget_former_members",
        |state: AppState, delivery: Delivery<MemberChanged>| async move {
            let read = |id: &str| parse_hex(id.as_bytes()).map(AccountId::from_bytes);
            let both = read(&delivery.event.organisation).zip(read(&delivery.event.account));
            let (organisation, person) = both.ok_or("the event names no member")?;
            let mut conn = state.pool().acquire().await?;
            // Read before the members: whoever is back since keeps a new name.
            let asked_at: OffsetDateTime = sqlx::query_scalar("SELECT clock_timestamp()")
                .fetch_one(&mut *conn)
                .await?;
            let missing = LookupError::Internal("the app does not know who acts for it");
            let acts_for = state.acts_for().ok_or(missing)?;
            let members = acts_for.members(&mut conn, &organisation).await?;
            let member = members.iter().find(|member| member.account == person);
            let until = member.map_or(asked_at, |member| member.joined_at);
            Ok(forget(&mut conn, [id(&organisation), id(&person)], until).await?)
        },
    )
}
