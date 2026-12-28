//! What other modules read of an organisation: a moderation case, whose
//! decision also changes it, and the follows of its page.

use sqlx::PgConnection;
use ws_core::{
    AccountStanding, ActingRole, ActsFor, HeldPage, LookupError, LookupFuture, PageGoals, PageKind,
    PageStanding, PageWords, Pages, PublishedPages,
};
use ws_protocol::AccountId;

use crate::error::Failure;
use crate::store::{Organisation, ROLE_OWNER, id, load, membership, with_open_owner};
use crate::voice::Roles;

/// The words of the goals of organisations, for the payment service.
pub const GOALS: PageGoals = PageGoals("organisations.organisations");

/// The module's [`PublishedPages`] and [`Pages`], with the standing of
/// the owners.
pub struct OrganisationRecords(pub Box<dyn AccountStanding>);

fn lookup_error(failure: Failure) -> LookupError {
    match failure {
        Failure::Database(err) => LookupError::Database(err),
        Failure::Internal(what) => LookupError::Internal(what),
        Failure::Busy => LookupError::Busy,
        Failure::Refused { .. } | Failure::Suspended(_) | Failure::Answered(_) => {
            LookupError::Internal("a lookup of an organisation was refused")
        }
    }
}

fn words(org: Organisation) -> PageWords {
    PageWords {
        name: org.name,
        description: org.description,
        links: org.links,
        website: org.website,
        fund: None,
        goal: org.goal.filter(|_| org.goal_public),
        legal_notice: org.legal_notice,
    }
}

impl PublishedPages for OrganisationRecords {
    fn lock_shown<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        organisation: &'a [u8; 16],
    ) -> LookupFuture<'a, Option<PageWords>> {
        Box::pin(async move {
            // Asked before the lock too, which a page nobody is shown must not
            // wait for.
            let open = with_open_owner(conn, &*self.0, &[*organisation]).await?;
            if open.is_empty() {
                return Ok(None);
            }
            // Every write of the page locks this row first. Without the lock
            // there are no words, also when the page became public since.
            let locked = sqlx::query(
                "SELECT 1 FROM organisations.organisations o
                 WHERE o.id = $1 AND o.removed_by = '{}' AND EXISTS (
                     SELECT 1 FROM organisations.verified_websites v WHERE v.organisation = o.id)
                 FOR SHARE OF o",
            )
            .bind(&organisation[..])
            .execute(&mut *conn)
            .await?;
            if locked.rows_affected() == 0
                || with_open_owner(conn, &*self.0, &[*organisation])
                    .await?
                    .is_empty()
            {
                return Ok(None);
            }
            let found = load(conn, None, organisation).await.map_err(lookup_error)?;
            Ok(found.filter(Organisation::shown).map(words))
        })
    }

    fn held_page<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        organisation: &'a [u8; 16],
    ) -> LookupFuture<'a, Option<HeldPage>> {
        Box::pin(async move {
            let found = load(conn, None, organisation).await.map_err(lookup_error)?;
            Ok(found.map(|org| HeldPage {
                standing: if org.shown() {
                    PageStanding::Shown
                } else if org.removed_by.is_empty() {
                    PageStanding::Unverified
                } else {
                    PageStanding::Withheld
                },
                words: words(org),
            }))
        })
    }

    fn withhold<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        organisation: &'a [u8; 16],
        reported_website: Option<&'a str>,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, Option<Vec<AccountId>>> {
        Box::pin(async move {
            let found = sqlx::query(
                "UPDATE organisations.organisations
                 SET removed_by = array_append(array_remove(removed_by, $2), $2) WHERE id = $1",
            )
            .bind(&organisation[..])
            .bind(&case_id[..])
            .execute(&mut *conn)
            .await?;
            // The website the page was reported with, and the one it has now:
            // its owner can have changed it or closed the organisation since.
            sqlx::query(
                "WITH now AS (SELECT website FROM organisations.verified_websites
                              WHERE organisation = $1 FOR UPDATE)
                 INSERT INTO organisations.held_websites (website, case_id)
                 SELECT replace(website, '://www.', '://'), $2
                 FROM (SELECT website FROM now UNION SELECT $3) w WHERE website IS NOT NULL
                 ON CONFLICT DO NOTHING",
            )
            .bind(&organisation[..])
            .bind(&case_id[..])
            .bind(reported_website)
            .execute(&mut *conn)
            .await?;
            if found.rows_affected() == 0 {
                return Ok(None);
            }
            Ok(Some(self.owners(conn, organisation).await?))
        })
    }

    fn lift<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        organisation: &'a [u8; 16],
        case_id: [u8; 16],
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            sqlx::query(
                "UPDATE organisations.organisations SET removed_by = array_remove(removed_by, $2)
                 WHERE id = $1",
            )
            .bind(&organisation[..])
            .bind(&case_id[..])
            .execute(&mut *conn)
            .await?;
            sqlx::query("DELETE FROM organisations.held_websites WHERE case_id = $1")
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
                "SELECT organisation FROM organisations.members WHERE account = $1 AND role = $2",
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
        organisation: &'a [u8; 16],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async move {
            let owners: Vec<[u8; 16]> = sqlx::query_scalar(
                "SELECT account FROM organisations.members
                 WHERE organisation = $1 AND role = $2 ORDER BY account",
            )
            .bind(&organisation[..])
            .bind(ROLE_OWNER)
            .fetch_all(conn)
            .await?;
            Ok(owners.into_iter().map(AccountId::from_bytes).collect())
        })
    }
}

impl Pages for OrganisationRecords {
    fn kind(&self) -> PageKind {
        PageKind::Organisation
    }

    fn lock_public<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        page: &'a AccountId,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move { Ok(self.lock_shown(conn, page.as_bytes()).await?.is_some()) })
    }

    fn known<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        ids: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<(AccountId, PageStanding)>> {
        Box::pin(async move {
            let ids: Vec<&[u8]> = ids.iter().map(id).collect();
            let found: Vec<([u8; 16], bool, bool)> = sqlx::query_as(
                "SELECT o.id, o.removed_by <> '{}', v.organisation IS NOT NULL
                 FROM organisations.organisations o
                 LEFT JOIN organisations.verified_websites v ON v.organisation = o.id
                 WHERE o.id = ANY($1)",
            )
            .bind(ids)
            .fetch_all(&mut *conn)
            .await?;
            let verified = found
                .iter()
                .filter(|(_, removed, verified)| !removed && *verified);
            let verified: Vec<_> = verified.map(|(org, ..)| *org).collect();
            let open = with_open_owner(conn, &*self.0, &verified).await?;
            let standing = |(org, removed, _)| {
                let standing = match (removed, open.contains(&org)) {
                    (true, _) => PageStanding::Withheld,
                    (false, true) => PageStanding::Shown,
                    (false, false) => PageStanding::Unverified,
                };
                (AccountId::from_bytes(org), standing)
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
        Box::pin(async move {
            let member = membership(conn, page.as_bytes(), person).await;
            Ok(member.map_err(lookup_error)?.is_some())
        })
    }

    fn edited_by<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        page: &'a AccountId,
        person: &'a AccountId,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            // A stranger waits for nobody and locks nothing.
            Ok(Roles
                .holds_role(conn, person, page, ActingRole::Admin)
                .await?
                && Roles
                    .acts_for(conn, person, page, ActingRole::Admin)
                    .await?)
        })
    }
}
