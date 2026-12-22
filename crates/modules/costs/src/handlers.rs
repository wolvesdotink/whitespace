//! The module's event handlers and its section of the account export.

use std::sync::Arc;

use serde_json::json;
use sqlx::PgConnection;
use time::Date;
use ws_core::{
    AccountDeleted, AccountExport, AccountStanding, AppState, BlockCheck, Delivery, ExportError,
    ExportFuture, ExportSink, HandlerError, Subscription, UsageRecorded,
};
use ws_protocol::AccountId;

use crate::clock::Clock;
use crate::error::Failure;
use crate::store::{self, EXPORT_PAGE};
use crate::totals::Batch;

/// What the dispatcher stores and logs about a failed delivery: the kind
/// of failure, and for a database error only its SQLSTATE. A database
/// message can quote a key, such as an account id, which no log may hold.
fn handler_error(failure: Failure) -> HandlerError {
    match failure {
        Failure::Database(err) => ws_core::loggable_database_error(&err).into(),
        Failure::Internal(what) => what.into(),
        Failure::Refused { .. } | Failure::RefusedEntry { .. } | Failure::Problem(_) => {
            "a refusal".into()
        }
    }
}

/// The handler of `usage.recorded`: adds the event's entries once, see
/// [`store::record`].
pub(crate) fn record_usage() -> Subscription {
    Subscription::new(
        "record_usage",
        |state: AppState, delivery: Delivery<UsageRecorded>| async move {
            let batch = Batch::of(&delivery.event)?;
            let standing = state
                .account_standing()
                .ok_or("the app has no account standing")?;
            store::record(state.pool(), standing, delivery.event_id, &batch)
                .await
                .map_err(handler_error)?;
            Ok(())
        },
    )
}

/// The handler of `identity.account_deleted`: removes the account's rows.
/// The platform totals stay.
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
                .map_err(handler_error)
        },
    )
}

fn export_error(failure: Failure) -> ExportError {
    match failure {
        Failure::Database(e) => ExportError::Database(e),
        Failure::Internal(what) => ExportError::Internal(what),
        Failure::Refused { .. } | Failure::RefusedEntry { .. } | Failure::Problem(_) => {
            ExportError::Internal("a read was refused")
        }
    }
}

/// The section `costs`: one record of kind `usage` per finished UTC day
/// and kind with usage, in day order. The format is in the crate README.
///
/// It leaves out the current day by `clock`, as the route does: an
/// account that exported again and again would otherwise see when its
/// objects were read, to the interval.
pub(crate) struct CostsExport {
    pub(crate) clock: Arc<dyn Clock>,
}

async fn write(
    conn: &mut PgConnection,
    account: &AccountId,
    today: Date,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    let mut after = None;
    loop {
        let rows = store::export_page(conn, account, today, after)
            .await
            .map_err(export_error)?;
        for (day, kind, amount) in &rows {
            let data = json!({
                "day": ws_core::format_day(*day),
                "kind": kind.as_str(),
                "amount": amount.to_string(),
            });
            sink.record("usage", &data).await?;
        }
        if i64::try_from(rows.len()).unwrap_or(i64::MAX) < EXPORT_PAGE {
            return Ok(());
        }
        after = rows.last().map(|(day, kind, _)| (*day, *kind));
    }
}

impl AccountExport for CostsExport {
    fn section(&self) -> &'static str {
        "costs"
    }

    fn export<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        _standing: &'a dyn AccountStanding,
        _blocks: Option<&'a dyn BlockCheck>,
        account: &'a AccountId,
        sink: &'a mut ExportSink,
    ) -> ExportFuture<'a> {
        let today = ws_core::day_of(self.clock.now());
        Box::pin(write(conn, account, today, sink))
    }
}
