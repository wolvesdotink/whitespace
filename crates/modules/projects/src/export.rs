//! The projects section of the account export and the handler of an
//! account deletion.

use serde_json::json;
use sqlx::PgConnection;
use ws_core::{
    AccountDeleted, AccountExport, AccountStanding, AppState, BlockCheck, Delivery, ExportError,
    ExportFuture, ExportSink, Failure, Subscription, hex,
};
use ws_protocol::AccountId;

use crate::{fund, invitations, named, store};

/// Writes the account's memberships, whom it named or who named it to act in a
/// project, what it said a fund was spent on, and the open invitations it
/// received, those that its own list shows.
pub(crate) struct ProjectsExport;

async fn write(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    blocks: Option<&dyn BlockCheck>,
    account: &AccountId,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    let blocks = blocks.ok_or(ExportError::Internal("the app has no block check"))?;
    let mut after = None;
    loop {
        let rows = store::export_page(conn, account, after).await?;
        let Some(last) = rows.last() else { break };
        after = Some(last.0);
        for (project, name, role, goal) in &rows {
            let data = json!({
                "project": hex(project),
                "name": name,
                "role": store::role_name(*role),
                "goal": goal,
            });
            sink.record("membership", &data).await?;
        }
    }
    let mut after = None;
    loop {
        let rows = named::export_page(conn, account, after.as_ref()).await?;
        for (project, organisation, person, at) in &rows {
            let data = json!({
                "project": hex(project),
                "organisation": hex(organisation),
                "person": hex(person),
                "named_at": at.unix_timestamp(),
            });
            sink.record("named", &data).await?;
        }
        let Some(last) = rows.into_iter().last() else {
            break;
        };
        after = Some(last);
    }
    let mut after = None;
    loop {
        let rows = fund::export_page(conn, account, after).await?;
        let Some(last) = rows.last() else { break };
        after = Some((last.0, last.1));
        for (project, id, spent_on, amount, words) in &rows {
            let data = json!({
                "project": hex(project),
                "id": hex(id),
                "spent_on": spent_on.to_string(),
                "amount": amount,
                "words": words,
            });
            sink.record("fund_entry", &data).await?;
        }
    }
    let mut after = None;
    loop {
        let (rows, last) = invitations::export_page(conn, standing, blocks, account, after).await?;
        if last.is_none() {
            return Ok(());
        }
        after = last;
        for inv in &rows {
            let data = json!({
                "id": hex(&inv.id),
                "project": hex(&inv.project),
                "name": inv.project_name,
                "role": store::role_name(inv.role),
                "invited_by": inv.invited_by.map(|by| hex(&by)),
                "invited_at": inv.created_at.unix_timestamp(),
            });
            sink.record("invitation", &data).await?;
        }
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
        blocks: Option<&'a dyn BlockCheck>,
        account: &'a AccountId,
        sink: &'a mut ExportSink,
    ) -> ExportFuture<'a> {
        Box::pin(write(conn, standing, blocks, account, sink))
    }
}

/// The handler of `identity.account_deleted`: [`store::erase`],
/// [`invitations::erase`], then [`named::erase`].
pub(crate) fn erase_on_deletion() -> Subscription {
    Subscription::new(
        "erase_project_memberships",
        move |state: AppState, delivery: Delivery<AccountDeleted>| async move {
            let account = delivery
                .event
                .account_id()
                .ok_or("the deletion event names no account")?;
            store::erase(&state, &account)
                .await
                .map_err(Failure::into_handler_error)?;
            invitations::erase(state.pool(), &account)
                .await
                .map_err(Failure::into_handler_error)?;
            named::erase(state.pool(), &account)
                .await
                .map_err(Failure::into_handler_error)
        },
    )
}
