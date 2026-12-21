//! The handlers of a removal and of an account deletion, and the
//! module's section of the account export.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgConnection;
use tracing::warn;
use ws_core::{
    AccountDeleted, AccountExport, AccountStanding, AppState, Delivery, Event, ExportError,
    ExportFuture, ExportSink, HandlerError, PostRemoved, Subscription,
};
use ws_protocol::AccountId;

use crate::error::{Failure, loggable};
use crate::routes::view;
use crate::store::{self, Subject};

fn handler_error(failure: &Failure) -> HandlerError {
    loggable(failure).into()
}

/// `moderation.post_removed` as the outbox stores it. The handler decodes
/// it into [`PostRemoved`] itself, so that a payload that does not parse
/// ends its delivery at once instead of failing every attempt.
#[derive(Debug, Serialize, Deserialize)]
#[serde(transparent)]
struct StoredRemoval(Value);

impl StoredRemoval {
    fn parse(&self) -> Option<(AccountId, [u8; 16])> {
        let event = PostRemoved::deserialize(&self.0).ok()?;
        Some((event.accounts().into_iter().next()?, event.case()?))
    }
}

impl Event for StoredRemoval {
    const TOPIC: &'static str = PostRemoved::TOPIC;

    fn accounts(&self) -> Vec<AccountId> {
        self.parse()
            .map(|(account, _)| account)
            .into_iter()
            .collect()
    }
}

/// The handler of `moderation.post_removed`: the notification for the
/// post's account, pointing to the case. The event exists if and only if
/// a decision withheld a post, so a removal of a post its author had
/// deleted makes none. A redelivery finds the row and adds nothing, an
/// account that is deleted or unknown gets nothing, and a payload that
/// does not parse is logged and dropped.
pub(crate) fn notify_on_removal() -> Subscription {
    Subscription::new(
        "notify_post_removed",
        |state: AppState, delivery: Delivery<StoredRemoval>| async move {
            let Some((account, case)) = delivery.event.parse() else {
                warn!(event = %delivery.event_id, "notifications: a removal event does not parse");
                return Ok(());
            };
            let standing = state
                .account_standing()
                .ok_or("the handler state has no account standing")?;
            let made_at = delivery.occurred_at.unix_timestamp();
            store::add(
                state.pool(),
                standing,
                &account,
                Subject::PostRemoved(case),
                made_at,
            )
            .await
            .map(drop)
            .map_err(|failure| handler_error(&failure))
        },
    )
}

/// The handler of `identity.account_deleted`: removes the account's
/// notifications.
pub(crate) fn erase_on_deletion() -> Subscription {
    Subscription::new(
        "erase_account",
        |state: AppState, delivery: Delivery<AccountDeleted>| async move {
            let account = delivery
                .event
                .account_id()
                .ok_or("the deletion event names no account")?;
            store::erase(state.pool(), &account)
                .await
                .map_err(|failure| handler_error(&failure))
        },
    )
}

/// The section `notifications`: one record of kind `notification` per
/// notification the hub keeps, oldest first, as the route answers it.
pub(crate) struct NotificationsExport;

fn export_error(failure: Failure) -> ExportError {
    match failure {
        Failure::Database(err) => ExportError::Database(err),
        Failure::Internal(what) => ExportError::Internal(what),
        Failure::Refused { .. } => ExportError::Internal("a read of the export was refused"),
    }
}

async fn write(
    conn: &mut PgConnection,
    account: &AccountId,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    let mut after = 0;
    loop {
        let page = store::export_page(conn, account, after)
            .await
            .map_err(export_error)?;
        let full = i64::try_from(page.len()) == Ok(store::BATCH);
        for stored in page {
            after = stored.seq;
            sink.record("notification", &view(stored)).await?;
        }
        if !full {
            return Ok(());
        }
    }
}

impl AccountExport for NotificationsExport {
    fn section(&self) -> &'static str {
        "notifications"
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
