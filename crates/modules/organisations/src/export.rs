//! The organisations section of the account export and the handler of an
//! account deletion.

use serde_json::json;
use sqlx::PgConnection;
use ws_core::{
    AccountDeleted, AccountExport, AccountStanding, AppState, BlockCheck, Delivery, ExportError,
    ExportFuture, ExportSink, Failure, Subscription, hex,
};
use ws_protocol::AccountId;

use crate::{drafts, invitations, members, store};

/// Writes the account's memberships and the open invitations it received,
/// those that its own list shows. For an organisation, first its page, its
/// members and the open invitations it sent.
pub(crate) struct OrganisationsExport;

async fn write_organisation(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    org: &store::Organisation,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    let removed_by_cases = sink.told_among(conn, org.removed_by.clone()).await?;
    let data = json!({
        "name": org.name,
        "description": org.description,
        "created_at": org.created_at.unix_timestamp(),
        "website": org.website,
        "legal_notice": org.legal_notice,
        "goal": org.goal,
        "goal_public": org.goal_public,
        "verified_at": org.verified_at.map(|at| at.unix_timestamp()),
        "removed_by_cases": removed_by_cases.iter().map(|case| hex(case)).collect::<Vec<_>>(),
    });
    sink.record("organisation", &data).await?;
    let mut after = None;
    loop {
        let rows = members::export_page(conn, &org.id, after).await?;
        let Some(last) = rows.last() else { break };
        after = Some(last.0);
        let accounts: Vec<_> = rows.iter().map(|m| AccountId::from_bytes(m.0)).collect();
        let gone = standing.deleted(conn, &accounts).await?;
        for (account, role, joined_at, hidden) in &rows {
            if gone.contains(&AccountId::from_bytes(*account)) {
                continue;
            }
            let data = json!({
                "account": hex(account),
                "role": store::role_name(*role),
                "joined_at": joined_at.unix_timestamp(),
                "hidden": hidden,
            });
            sink.record("member", &data).await?;
        }
    }
    for inv in invitations::export_sent(conn, standing, &org.id).await? {
        let data = json!({
            "id": hex(&inv.id),
            "account": hex(&inv.account),
            "role": store::role_name(inv.role),
            "invited_by": inv.invited_by.map(|by| hex(&by)),
            "invited_at": inv.created_at.unix_timestamp(),
        });
        sink.record("sent_invitation", &data).await?;
    }
    let drafts = drafts::export_of(conn, &org.id).await?;
    let savers = drafts.iter().filter_map(|draft| draft.saved_by);
    let savers: Vec<_> = savers.map(AccountId::from_bytes).collect();
    let gone = standing.deleted(conn, &savers).await?;
    for draft in drafts {
        let saved_by = draft.saved_by;
        let saved_by = saved_by.filter(|by| !gone.contains(&AccountId::from_bytes(*by)));
        let data = json!({
            "id": hex(&draft.id),
            "content": draft.content,
            "saved_by": saved_by.map(|by| hex(&by)),
            "saved_at": draft.saved_at.unix_timestamp(),
        });
        sink.record("draft", &data).await?;
    }
    Ok(())
}

async fn write(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    blocks: Option<&dyn BlockCheck>,
    account: &AccountId,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    let blocks = blocks.ok_or(ExportError::Internal("the app has no block check"))?;
    if let Some(org) = store::load(conn, None, account.as_bytes()).await? {
        write_organisation(conn, standing, &org, sink).await?;
    }
    let mut after = None;
    loop {
        let rows = store::export_page(conn, account, after).await?;
        let Some(last) = rows.last() else { break };
        after = Some(last.0);
        for (organisation, name, role, hidden) in &rows {
            // An owner answers for the website, the legal notice and the goal.
            let own = match *role {
                store::ROLE_OWNER => store::read(conn, account, organisation).await?,
                _ => None,
            };
            let data = json!({
                "organisation": hex(organisation),
                "name": name,
                "role": store::role_name(*role),
                "hidden": hidden,
                "website": own.as_ref().map(|own| &own.website),
                "legal_notice": own.as_ref().map(|own| &own.legal_notice),
                "goal": own.as_ref().map(|own| &own.goal),
            });
            sink.record("membership", &data).await?;
        }
    }
    for (organisation, draft, saved_at) in drafts::export_saved_by(conn, account).await? {
        let data = json!({
            "organisation": hex(&organisation),
            "draft": hex(&draft),
            "saved_at": saved_at.unix_timestamp(),
        });
        sink.record("saved_draft", &data).await?;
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
                "organisation": hex(&inv.org),
                "name": inv.org_name,
                "role": store::role_name(inv.role),
                "invited_by": inv.invited_by.map(|by| hex(&by)),
                "invited_at": inv.created_at.unix_timestamp(),
            });
            sink.record("invitation", &data).await?;
        }
    }
}

impl AccountExport for OrganisationsExport {
    fn section(&self) -> &'static str {
        "organisations"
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

/// The handler of `identity.account_deleted`: [`store::erase`], then
/// [`invitations::erase`].
pub(crate) fn erase_on_deletion() -> Subscription {
    Subscription::new(
        "erase_organisation_memberships",
        move |state: AppState, delivery: Delivery<AccountDeleted>| async move {
            let account = delivery
                .event
                .account_id()
                .ok_or("the deletion event names no account")?;
            let accounts = state
                .organisation_accounts()
                .ok_or("the app holds no accounts of organisations")?;
            store::erase(state.pool(), accounts, &account)
                .await
                .map_err(Failure::into_handler_error)?;
            invitations::erase(state.pool(), &account)
                .await
                .map_err(Failure::into_handler_error)
        },
    )
}
