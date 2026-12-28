//! Who belongs to a project, as the payments module asks.

use sqlx::PgConnection;
use ws_core::{FundRecord, LookupFuture, ProjectMember, ProjectMembers};
use ws_protocol::AccountId;

use crate::fund;
use crate::store::ROLE_OWNER;

/// The module's [`ProjectMembers`]. The binary that builds the payment service
/// hands it over.
#[derive(Debug, Clone, Copy, Default)]
pub struct MemberRecords;

impl ProjectMembers for MemberRecords {
    fn members<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        project: &'a [u8; 16],
    ) -> LookupFuture<'a, Vec<ProjectMember>> {
        Box::pin(async move {
            let rows: Vec<([u8; 16], bool, bool, i64)> = sqlx::query_as(
                "SELECT member, member_kind = 1, role = $2, floor(extract(epoch FROM joined_at))::bigint
                 FROM projects.members WHERE project = $1
                 ORDER BY joined_at, member",
            )
            .bind(&project[..])
            .bind(ROLE_OWNER)
            .fetch_all(conn)
            .await?;
            let member = |(account, is_organisation, owner, since)| ProjectMember {
                account: AccountId::from_bytes(account),
                is_organisation,
                owner,
                since,
            };
            Ok(rows.into_iter().map(member).collect())
        })
    }

    fn is_open<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        project: &'a [u8; 16],
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            let open = "SELECT EXISTS (SELECT 1 FROM projects.projects WHERE id = $1
                 AND public_at <= now() AND removed_by = '{}' AND archived_at IS NULL)";
            let open = sqlx::query_scalar(open).bind(&project[..]);
            Ok(open.fetch_one(conn).await?)
        })
    }

    fn fund<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        project: &'a [u8; 16],
    ) -> LookupFuture<'a, FundRecord> {
        Box::pin(async move { Ok(fund::read(conn, project).await?) })
    }

    fn has_fund_purpose<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        project: &'a [u8; 16],
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            let says = "SELECT EXISTS (SELECT 1 FROM projects.projects
                 WHERE id = $1 AND fund_purpose <> '')";
            let says = sqlx::query_scalar(says).bind(&project[..]);
            Ok(says.fetch_one(conn).await?)
        })
    }
}
