//! The organisations section of the account export and the handler of an
//! account deletion.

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

/// Writes the account's memberships: the organisation's id, name and the
/// role.
pub(crate) struct OrganisationsExport;

/// The role name as a string, for the export.
fn role_name(role: i16) -> &'static str {
    match role {
        0 => "member",
        1 => "editor",
        2 => "admin",
        3 => "owner",
        _ => "unknown",
    }
}

async fn write(
    conn: &mut PgConnection,
    account: &AccountId,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    let mut after: Option<[u8; 16]> = None;
    loop {
        let rows = store::export_page(conn, account, after)
            .await
            .map_err(export_error)?;
        if rows.is_empty() {
            return Ok(());
        }
        let last = rows.last().map(|r| r.org_id);
        for row in &rows {
            let data = json!({
                "organisation": text::hex(&row.org_id),
                "name": row.name,
                "role": role_name(row.role),
            });
            sink.record("membership", &data).await?;
        }
        if rows.len() < store::EXPORT_PAGE as usize {
            return Ok(());
        }
        after = last;
    }
}

impl AccountExport for OrganisationsExport {
    fn section(&self) -> &'static str {
        "organisations"
    }

    fn export<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        _standing: &'a dyn AccountStanding,
        account: &'a AccountId,
        sink: &'a mut ExportSink,
    ) -> ExportFuture<'a> {
        Box::pin(write(conn, account, sink))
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

/// The handler of `identity.account_deleted`: [`store::erase`].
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
                .map_err(handler_error)
        },
    )
}
