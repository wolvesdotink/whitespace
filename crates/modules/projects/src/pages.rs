//! The public pages of projects, for the modules that show or follow them and
//! for the one that keeps cases about them.

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use sqlx::PgConnection;
use ws_core::{
    ActingRole, ActsFor, FundRecord, HeldPage, LookupError, LookupFuture, PageGoals, PageKind,
    PageStanding, PageWords, Pages, PublishedPages,
};
use ws_protocol::AccountId;

use crate::PlaceRecords;
use crate::error::Failure;
use crate::fund;
use crate::named::is_named;
use crate::store::{ORGANISATION, ROLE_ADMIN, ROLE_OWNER, id, membership};

/// The role of `person` in the project.
pub(crate) async fn role_of(
    conn: &mut PgConnection,
    project: &[u8; 16],
    person: &AccountId,
) -> Result<Option<i16>, LookupError> {
    match membership(conn, project, person).await {
        Ok(member) => Ok(member.map(|member| member.role)),
        Err(Failure::Database(err)) => Err(LookupError::Database(err)),
        Err(_) => Err(LookupError::Internal("a membership could not be read")),
    }
}

/// The words of the goals of projects, for the payment service.
pub const GOALS: PageGoals = PageGoals("projects.projects");

/// The pages of projects, with who acts for the organisations in them.
pub struct ProjectPages(pub Box<dyn ActsFor>);

impl Pages for ProjectPages {
    fn kind(&self) -> PageKind {
        PageKind::Project
    }

    fn lock_public<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        page: &'a AccountId,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            let words = PlaceRecords.lock_shown(conn, page.as_bytes()).await?;
            Ok(words.is_some())
        })
    }

    fn known<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        ids: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<(AccountId, PageStanding)>> {
        Box::pin(async move {
            let ids: Vec<&[u8]> = ids.iter().map(id).collect();
            let found: Vec<([u8; 16], bool, bool)> = sqlx::query_as(
                "SELECT id, coalesce(public_at <= now(), FALSE), removed_by <> '{}'
                 FROM projects.projects
                 WHERE id = ANY($1)",
            )
            .bind(ids)
            .fetch_all(conn)
            .await?;
            let standing = |(id, is_public, removed)| {
                let standing = match (is_public, removed) {
                    (false, _) => PageStanding::Unverified,
                    (true, true) => PageStanding::Withheld,
                    (true, false) => PageStanding::Shown,
                };
                (AccountId::from_bytes(id), standing)
            };
            Ok(found.into_iter().map(standing).collect())
        })
    }

    fn has_member<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        page: &'a AccountId,
        person: &'a AccountId,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move { Ok(role_of(conn, page.as_bytes(), person).await?.is_some()) })
    }

    fn edited_by<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        page: &'a AccountId,
        person: &'a AccountId,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            // Their own place first: it asks for no organisation.
            let admins: Vec<[u8; 16]> = sqlx::query_scalar(
                "SELECT member FROM projects.members
                 WHERE project = $1 AND role >= $2 AND (member = $3 OR member_kind = $4)
                 ORDER BY member = $3 DESC",
            )
            .bind(id(page))
            .bind(ROLE_ADMIN)
            .bind(id(person))
            .bind(ORGANISATION)
            .fetch_all(&mut *conn)
            .await?;
            for admin in admins.into_iter().map(AccountId::from_bytes) {
                // By their role if they have one that acts, whatever was named.
                let role = ActingRole::Admin;
                let named = !self.0.holds_role(conn, person, &admin, role).await?
                    && is_named(conn, page.as_bytes(), &admin, person).await?;
                let least = if named {
                    ActingRole::Member
                } else {
                    ActingRole::Admin
                };
                let acts = admin == *person
                    || self.0.holds_role(conn, person, &admin, least).await?
                        && self.0.acts_for(conn, person, &admin, least).await?;
                if !acts {
                    continue;
                }
                // Every change of a role and of a name locks the project
                // exclusively, so both are read again under this lock.
                let open: Option<bool> = sqlx::query_scalar(
                    "SELECT archived_at IS NULL FROM projects.projects WHERE id = $1 FOR SHARE",
                )
                .bind(id(page))
                .fetch_optional(&mut *conn)
                .await?;
                let role = role_of(conn, page.as_bytes(), &admin).await?;
                let still = !named || is_named(conn, page.as_bytes(), &admin, person).await?;
                return Ok(open == Some(true)
                    && still
                    && role.is_some_and(|role| role >= ROLE_ADMIN));
            }
            Ok(false)
        })
    }

    fn read_by<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        ids: &'a [AccountId],
        person: &'a AccountId,
    ) -> LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async move {
            let ids: Vec<&[u8]> = ids.iter().map(id).collect();
            let rows: Vec<([u8; 16], [u8; 16], bool)> = sqlx::query_as(
                "SELECT m.project, m.member, n.person IS NOT NULL
                 FROM projects.members m
                 LEFT JOIN projects.named n ON n.project = m.project
                     AND n.organisation = m.member AND n.person = $2
                 WHERE m.project = ANY($1) AND (m.member = $2 OR m.member_kind = $3)
                 ORDER BY m.member = $2 DESC",
            )
            .bind(ids)
            .bind(id(person))
            .bind(ORGANISATION)
            .fetch_all(&mut *conn)
            .await?;
            // By the least role that acts for a member: one that named the person
            // needs them to belong to it alone.
            let own = (*person, ActingRole::Admin);
            let mut acts = HashMap::from([(own, true)]);
            let mut read = Vec::new();
            for (project, member, named) in rows {
                let least = if named {
                    ActingRole::Member
                } else {
                    ActingRole::Admin
                };
                let (project, member) = (
                    AccountId::from_bytes(project),
                    AccountId::from_bytes(member),
                );
                // Their own places come first: no role is asked for these.
                if read.contains(&project) {
                    continue;
                }
                if let Entry::Vacant(unasked) = acts.entry((member, least)) {
                    let holds = self.0.holds_role(conn, person, &member, least);
                    unasked.insert(holds.await?);
                }
                if acts.get(&(member, least)) == Some(&true) {
                    read.push(project);
                }
            }
            Ok(read)
        })
    }
}

/// The name, the description, the links and the goal that others may see.
type Said = (String, String, Vec<String>, Option<String>);

fn words((name, description, links, goal): Said, fund: FundRecord) -> PageWords {
    PageWords {
        goal,
        fund: (fund != FundRecord::default()).then_some(fund),
        name,
        description,
        links,
        website: None,
        legal_notice: None,
    }
}

impl PublishedPages for PlaceRecords {
    fn lock_shown<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        project: &'a [u8; 16],
    ) -> LookupFuture<'a, Option<PageWords>> {
        Box::pin(async move {
            let found: Option<Said> = sqlx::query_as(
                "SELECT name, description, links,
                        CASE WHEN goal_public AND archived_at IS NULL THEN goal END
                 FROM projects.projects
                 WHERE id = $1 AND public_at <= now() AND removed_by = '{}' FOR SHARE",
            )
            .bind(&project[..])
            .fetch_optional(&mut *conn)
            .await?;
            let Some(found) = found else { return Ok(None) };
            Ok(Some(words(found, fund::read(conn, project).await?)))
        })
    }

    fn held_page<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        project: &'a [u8; 16],
    ) -> LookupFuture<'a, Option<HeldPage>> {
        Box::pin(async move {
            type Row = (String, String, Vec<String>, Option<String>, bool, bool);
            let found: Option<Row> = sqlx::query_as(
                "SELECT name, description, links,
                        CASE WHEN goal_public AND archived_at IS NULL THEN goal END, removed_by <> '{}',
                        coalesce(public_at <= now(), FALSE)
                 FROM projects.projects WHERE id = $1",
            )
            .bind(&project[..])
            .fetch_optional(&mut *conn)
            .await?;
            let Some((name, description, links, goal, removed, is_public)) = found else {
                return Ok(None);
            };
            let fund = fund::read(conn, project).await?;
            Ok(Some(HeldPage {
                words: words((name, description, links, goal), fund),
                standing: match (removed, is_public) {
                    (true, _) => PageStanding::Withheld,
                    (false, true) => PageStanding::Shown,
                    (false, false) => PageStanding::Unverified,
                },
            }))
        })
    }

    fn withhold<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        project: &'a [u8; 16],
        _: Option<&'a str>,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, Option<Vec<AccountId>>> {
        Box::pin(async move {
            let found = sqlx::query(
                "UPDATE projects.projects
                 SET removed_by = array_append(array_remove(removed_by, $2), $2) WHERE id = $1",
            )
            .bind(&project[..])
            .bind(&case_id[..])
            .execute(&mut *conn)
            .await?;
            if found.rows_affected() == 0 {
                return Ok(None);
            }
            Ok(Some(self.owners(conn, project).await?))
        })
    }

    fn lift<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        project: &'a [u8; 16],
        case_id: [u8; 16],
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            sqlx::query(
                "UPDATE projects.projects SET removed_by = array_remove(removed_by, $2)
                 WHERE id = $1",
            )
            .bind(&project[..])
            .bind(&case_id[..])
            .execute(conn)
            .await?;
            Ok(())
        })
    }

    fn owned<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Vec<[u8; 16]>> {
        Box::pin(async move {
            Ok(sqlx::query_scalar(
                "SELECT project FROM projects.members
                 WHERE member = $1 AND role = $2",
            )
            .bind(id(account))
            .bind(ROLE_OWNER)
            .fetch_all(conn)
            .await?)
        })
    }

    fn owners<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        project: &'a [u8; 16],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async move {
            let owners: Vec<[u8; 16]> = sqlx::query_scalar(
                "SELECT member FROM projects.members WHERE project = $1 AND role = $2",
            )
            .bind(&project[..])
            .bind(ROLE_OWNER)
            .fetch_all(conn)
            .await?;
            Ok(owners.into_iter().map(AccountId::from_bytes).collect())
        })
    }
}
