//! The projects section of the account export and the handler of an
//! account deletion.

use serde_json::json;
use sqlx::PgConnection;
use ws_core::{
    AccountDeleted, AccountExport, AccountStanding, AppState, Delivery, ExportError, ExportFuture,
    ExportSink, HandlerError, Subscription,
};
use ws_protocol::AccountId;

use crate::error::Failure;
use crate::invitations;
use crate::store;
use crate::text;

fn export_error(failure: Failure) -> ExportError {
    match failure {
        Failure::Database(e) => ExportError::Database(e),
        Failure::Internal(what) => ExportError::Internal(what),
        Failure::Refused { .. } => ExportError::Internal("a read was refused"),
    }
}

/// Writes the account's memberships (the project's id, name and the role)
/// and the open invitations it received.
pub(crate) struct ProjectsExport;

async fn write(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    account: &AccountId,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    let page_size = usize::try_from(store::EXPORT_PAGE).unwrap_or(usize::MAX);
    let mut after: Option<[u8; 16]> = None;
    loop {
        let rows = store::export_page(conn, account, after)
            .await
            .map_err(export_error)?;
        for row in &rows {
            let data = json!({
                "project": text::hex(&row.project_id),
                "name": row.name,
                "role": store::role_name(row.role),
            });
            sink.record("membership", &data).await?;
        }
        if rows.len() < page_size {
            break;
        }
        after = rows.last().map(|r| r.project_id);
    }
    let mut after: Option<[u8; 16]> = None;
    loop {
        let rows = invitations::export_page(conn, standing, account, after)
            .await
            .map_err(export_error)?;
        for inv in &rows {
            let data = json!({
                "id": text::hex(&inv.id),
                "project": text::hex(&inv.project),
                "name": inv.project_name,
                "role": store::role_name(inv.role),
                "invited_by": inv.invited_by.map(|by| text::hex(&by)),
                "invited_at": inv.created_at.unix_timestamp(),
            });
            sink.record("invitation", &data).await?;
        }
        if rows.len() < page_size {
            return Ok(());
        }
        after = rows.last().map(|inv| inv.id);
    }
}

impl AccountExport for ProjectsExport {
    fn section(&self) -> &'static str {
        "projects"
    }

    fn export<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        standing: &'a dyn AccountStanding,
        account: &'a AccountId,
        sink: &'a mut ExportSink,
    ) -> ExportFuture<'a> {
        Box::pin(write(conn, standing, account, sink))
    }
}

/// What the dispatcher logs about a failed erasure.
fn handler_error(failure: Failure) -> HandlerError {
    match failure {
        Failure::Database(err) => ws_core::loggable_database_error(&err).into(),
        Failure::Internal(what) => what.into(),
        Failure::Refused { .. } => "a refusal".into(),
    }
}

/// The handler of `identity.account_deleted`: [`store::erase`], then
/// [`invitations::erase`].
pub(crate) fn erase_on_deletion() -> Subscription {
    Subscription::new(
        "erase_project_memberships",
        move |state: AppState, delivery: Delivery<AccountDeleted>| async move {
            let account = delivery
                .event
                .account_id()
                .ok_or("the deletion event names no account")?;
            store::erase(state.pool(), &account)
                .await
                .map_err(handler_error)?;
            invitations::erase(state.pool(), &account)
                .await
                .map_err(handler_error)
        },
    )
}
