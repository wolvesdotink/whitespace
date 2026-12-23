//! Who belongs to a project, as the payments module asks.

use sqlx::PgConnection;
use ws_core::{LookupFuture, ProjectMember, ProjectMembers};
use ws_protocol::AccountId;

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
            let rows: Vec<([u8; 16], bool, i64)> = sqlx::query_as(
                "SELECT member, role = $2, floor(extract(epoch FROM joined_at))::bigint
                 FROM projects.members WHERE project = $1 AND member_kind = 0
                 ORDER BY joined_at, member",
            )
            .bind(&project[..])
            .bind(ROLE_OWNER)
            .fetch_all(conn)
            .await?;
            let member = |(account, owner, since)| ProjectMember {
                account: AccountId::from_bytes(account),
                owner,
                since,
            };
            Ok(rows.into_iter().map(member).collect())
        })
    }
}
