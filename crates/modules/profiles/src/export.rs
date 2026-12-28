//! The profiles section of the account export, and the handler of an
//! account deletion.

use serde_json::json;
use sqlx::PgConnection;
use ws_core::{
    AccountDeleted, AccountExport, AccountStanding, AppState, BlockCheck, Delivery, ExportError,
    ExportFuture, ExportSink, HandlerError, Subscription,
};
use ws_protocol::AccountId;

use crate::env::Env;
use crate::error::Failure;
use crate::store;
use crate::text;

fn export_error(failure: Failure) -> ExportError {
    match failure {
        Failure::Database(e) => ExportError::Database(e),
        Failure::Internal(what) => ExportError::Internal(what),
        Failure::SignInRequired | Failure::Refused(_) => {
            ExportError::Internal("a read was refused")
        }
    }
}

/// Writes the account's profile, when it last changed its handle, the
/// handles held for it, and what decisions removed. The format is in the crate README.
pub(crate) struct ProfilesExport;

async fn write(
    conn: &mut PgConnection,
    account: &AccountId,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    if let Some(changed_at) = store::export_account(conn, account)
        .await
        .map_err(export_error)?
    {
        sink.record("account", &json!({ "handle_changed_at": changed_at }))
            .await?;
    }
    if let Some(profile) = store::export_profile(conn, account)
        .await
        .map_err(export_error)?
    {
        sink.record(
            "profile",
            &json!({
                "handle": profile.handle,
                "display_name": profile.display_name,
                "bio": profile.bio,
                "goal": profile.goal,
                "goal_public": profile.goal_public,
                "links": profile.links(),
                "title": profile.title,
                "legal_notice": profile.legal_notice,
                "created_at": profile.created_at,
                "updated_at": profile.updated_at,
            }),
        )
        .await?;
    }
    for (field, value, case_id) in store::export_removed_values(conn, account)
        .await
        .map_err(export_error)?
    {
        if sink
            .told_among(conn, vec![case_id.clone()])
            .await?
            .is_empty()
        {
            continue;
        }
        sink.record(
            "removed_value",
            &json!({ "field": field, "value": value, "case_id": text::hex(&case_id) }),
        )
        .await?;
    }
    let mut after = String::new();
    loop {
        let page = store::export_holds(conn, account, &after)
            .await
            .map_err(export_error)?;
        for held in &page {
            let data = json!({ "handle": held.handle, "held_until": held.held_until });
            sink.record("held_handle", &data).await?;
        }
        match page.last() {
            Some(last) if page.len() == store::export_page_len() => {
                after.clone_from(&last.handle);
            }
            _ => return Ok(()),
        }
    }
}

impl AccountExport for ProfilesExport {
    fn section(&self) -> &'static str {
        "profiles"
    }

    fn export<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        _standing: &'a dyn AccountStanding,
        _blocks: Option<&'a dyn BlockCheck>,
        account: &'a AccountId,
        sink: &'a mut ExportSink,
    ) -> ExportFuture<'a> {
        Box::pin(write(conn, account, sink))
    }
}

/// What the dispatcher logs about a failed erasure: the kind of failure,
/// and for a database error only its SQLSTATE. A database error's message
/// and detail can quote a key, such as the account id, which no log may
/// hold.
fn handler_error(failure: Failure) -> HandlerError {
    match failure {
        Failure::Database(err) => ws_core::loggable_database_error(&err).into(),
        Failure::Internal(what) => what.into(),
        Failure::SignInRequired | Failure::Refused(_) => "a refusal".into(),
    }
}

/// The handler of `identity.account_deleted`: [`store::erase`].
pub(crate) fn erase_on_deletion(env: Env) -> Subscription {
    Subscription::new(
        "erase_account",
        move |state: AppState, delivery: Delivery<AccountDeleted>| {
            let env = env.clone();
            async move {
                let account = delivery
                    .event
                    .account_id()
                    .ok_or("the deletion event names no account")?;
                store::erase(state.pool(), &account, &env)
                    .await
                    .map_err(handler_error)
            }
        },
    )
}
