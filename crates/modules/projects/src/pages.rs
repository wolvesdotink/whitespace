//! The public pages of projects, for the modules that show or follow them.

use sqlx::PgConnection;
use ws_core::{LookupError, LookupFuture, PageKind, Pages};
use ws_protocol::AccountId;

use crate::PlaceRecords;
use crate::error::Failure;
use crate::store::{id, membership};

pub(crate) async fn has_member(
    conn: &mut PgConnection,
    project: &[u8; 16],
    person: &AccountId,
) -> Result<bool, LookupError> {
    match membership(conn, project, person).await {
        Ok(member) => Ok(member.is_some()),
        Err(Failure::Database(err)) => Err(LookupError::Database(err)),
        Err(_) => Err(LookupError::Internal("a membership could not be read")),
    }
}

impl Pages for PlaceRecords {
    fn kind(&self) -> PageKind {
        PageKind::Project
    }

    fn lock_public<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        page: &'a AccountId,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            let public = sqlx::query(
                "SELECT 1 FROM projects.projects WHERE id = $1 AND public_at <= now() FOR SHARE",
            );
            let public = public.bind(id(page)).fetch_optional(conn).await?;
            Ok(public.is_some())
        })
    }

    fn known<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        ids: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<(AccountId, bool)>> {
        Box::pin(async move {
            let ids: Vec<&[u8]> = ids.iter().map(id).collect();
            let found: Vec<([u8; 16], bool)> = sqlx::query_as(
                "SELECT id, coalesce(public_at <= now(), FALSE) FROM projects.projects
                 WHERE id = ANY($1)",
            )
            .bind(ids)
            .fetch_all(conn)
            .await?;
            let found = found.into_iter();
            Ok(found
                .map(|(id, public)| (AccountId::from_bytes(id), public))
                .collect())
        })
    }

    fn has_member<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        page: &'a AccountId,
        person: &'a AccountId,
    ) -> LookupFuture<'a, bool> {
        Box::pin(has_member(conn, page.as_bytes(), person))
    }
}
