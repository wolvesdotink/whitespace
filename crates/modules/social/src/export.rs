//! The social section of the account export, and the handler of an
//! account deletion.

use serde_json::json;
use sqlx::PgConnection;
use ws_core::{
    AccountDeleted, AccountExport, AccountStanding, AppState, Delivery, ExportError, ExportFuture,
    ExportSink, HandlerError, Subscription,
};
use ws_protocol::AccountId;

use crate::env::Env;
use crate::error::Failure;
use crate::store::{self, List};
use crate::text;

fn export_error(failure: Failure) -> ExportError {
    match failure {
        Failure::Database(e) => ExportError::Database(e),
        Failure::Internal(what) => ExportError::Internal(what),
        Failure::Refused { .. } => ExportError::Internal("a read was refused"),
    }
}

/// Writes the accounts the account follows and the accounts that follow
/// it, each list newest follow first, without deleted accounts. The format
/// is in the crate README.
pub(crate) struct SocialExport;

async fn write(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    account: &AccountId,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    for (list, kind) in [
        (List::Following, "following"),
        (List::Followers, "follower"),
    ] {
        let mut before = None;
        loop {
            let (accounts, next) = store::export_page(conn, standing, account, list, before)
                .await
                .map_err(export_error)?;
            for other in &accounts {
                sink.record(kind, &json!({ "account": text::hex(other.as_bytes()) }))
                    .await?;
            }
            match next {
                Some(position) => before = Some(position),
                None => break,
            }
        }
    }
    Ok(())
}

impl AccountExport for SocialExport {
    fn section(&self) -> &'static str {
        "social"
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

/// What the dispatcher logs about a failed erasure: the kind of failure,
/// and for a database error only its SQLSTATE. A database error's message
/// and detail can quote a key, such as the account id, which no log may
/// hold.
fn handler_error(failure: Failure) -> HandlerError {
    match failure {
        Failure::Database(err) => {
            let code = err
                .as_database_error()
                .and_then(|db| db.code())
                .map_or_else(|| "none".to_owned(), |code| code.into_owned());
            format!("a database error, SQLSTATE {code}").into()
        }
        Failure::Internal(what) => what.into(),
        Failure::Refused { .. } => "a refusal".into(),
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
