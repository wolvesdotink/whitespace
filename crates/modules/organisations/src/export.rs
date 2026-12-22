//! The organisations section of the account export (memberships and open
//! invitations) and the handler of an account deletion (memberships,
//! received invitations, and the inviter on sent invitations).

use serde_json::json;
use sqlx::PgConnection;
use ws_core::{
    AccountDeleted, AccountExport, AccountStanding, AppState, Delivery, ExportError, ExportFuture,
    ExportSink, HandlerError, Subscription,
};
use ws_protocol::AccountId;

use crate::error::Failure;
use crate::store;
use crate::text;

fn export_error(failure: Failure) -> ExportError {
    match failure {
        Failure::Database(e) => ExportError::Database(e),
        Failure::Internal(what) => ExportError::Internal(what),
        Failure::Refused { .. } => ExportError::Internal("a read was refused"),
    }
}

/// Writes the account's memberships and open invitations.
pub(crate) struct OrganisationsExport;

async fn write(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    account: &AccountId,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    // Memberships.
    let mut after: Option<[u8; 16]> = None;
    loop {
        let rows = store::export_page(conn, account, after)
            .await
            .map_err(export_error)?;
        if rows.is_empty() {
            break;
        }
        let last = rows.last().map(|r| r.org_id);
        for row in &rows {
            let data = json!({
                "organisation": text::hex(&row.org_id),
                "name": row.name,
                "role": store::role_name(row.role),
            });
            sink.record("membership", &data).await?;
        }
        let page_size = usize::try_from(store::EXPORT_PAGE).unwrap_or(usize::MAX);
        if rows.len() < page_size {
            break;
        }
        after = last;
    }
    // Open invitations the account received.
    let mut after_inv: Option<[u8; 16]> = None;
    loop {
        let rows = store::export_invitations_page(conn, standing, account, after_inv)
            .await
            .map_err(export_error)?;
        if rows.is_empty() {
            break;
        }
        let last = rows.last().map(|r| r.id);
        for row in &rows {
            let data = json!({
                "id": text::hex(&row.id),
                "organisation": text::hex(&row.org_id),
                "name": row.org_name,
                "role": store::role_name(row.role),
                "invited_by": row.invited_by.as_ref().map(|b| text::hex(b)),
                "invited_at": row.created_at,
            });
            sink.record("invitation", &data).await?;
        }
        let page_size = usize::try_from(store::EXPORT_PAGE).unwrap_or(usize::MAX);
        if rows.len() < page_size {
            break;
        }
        after_inv = last;
    }
    Ok(())
}

impl AccountExport for OrganisationsExport {
    fn section(&self) -> &'static str {
        "organisations"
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

/// The handler of `identity.account_deleted`: [`store::erase`] and
/// [`store::erase_invitations`].
pub(crate) fn erase_on_deletion() -> Subscription {
    Subscription::new(
        "erase_organisation_memberships",
        move |state: AppState, delivery: Delivery<AccountDeleted>| async move {
            let account = delivery
                .event
                .account_id()
                .ok_or("the deletion event names no account")?;
            store::erase(state.pool(), &account)
                .await
                .map_err(handler_error)?;
            store::erase_invitations(state.pool(), &account)
                .await
                .map_err(handler_error)
        },
    )
}
