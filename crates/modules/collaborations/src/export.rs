//! The section `collaborations` of the account export and the handler of an
//! account deletion.

use sqlx::PgConnection;
use ws_core::{
    AccountDeleted, AccountExport, AccountStanding, AppState, BlockCheck, Delivery, ExportError,
    ExportFuture, ExportSink, Failure, Subscription,
};
use ws_protocol::AccountId;

use crate::routes::{RequestsFromSetting, view};
use crate::store::{self, List};

/// How many requests the export reads at once.
const EXPORT_BATCH: i64 = 100;

/// Writes the setting, if the account chose one, every request it sent, and of
/// those it received the ones its own list shows.
pub(crate) struct CollaborationsExport;

async fn write(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    blocks: Option<&dyn BlockCheck>,
    account: &AccountId,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    let blocks = blocks.ok_or(ExportError::Internal("the app has no block check"))?;
    if let Some(requests_from) = store::chosen(conn, account).await? {
        sink.record("setting", &RequestsFromSetting { requests_from })
            .await?;
    }
    for (list, kind) in [
        (List::Sent, "request_sent"),
        (List::Received, "request_received"),
    ] {
        let mut after = None;
        loop {
            let all = list == List::Sent;
            let (requests, next) = store::batch(
                conn,
                (standing, blocks),
                account,
                list,
                after,
                EXPORT_BATCH,
                all,
            )
            .await?;
            for request in requests {
                sink.record(kind, &view(list, request)).await?;
            }
            after = next;
            if after.is_none() {
                break;
            }
        }
    }
    Ok(())
}

impl AccountExport for CollaborationsExport {
    fn section(&self) -> &'static str {
        "collaborations"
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

/// The handler of `identity.account_deleted`: [`store::erase`].
pub(crate) fn erase_on_deletion() -> Subscription {
    Subscription::new(
        "erase_collaboration_requests",
        move |state: AppState, delivery: Delivery<AccountDeleted>| async move {
            let account = delivery
                .event
                .account_id()
                .ok_or("the deletion event names no account")?;
            store::erase(state.pool(), &account)
                .await
                .map_err(Failure::into_handler_error)
        },
    )
}
