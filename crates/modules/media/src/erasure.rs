//! The handler of an account deletion.

use ws_core::{AccountDeleted, AppState, Delivery, HandlerError, Subscription};
use ws_storage::OsClock;

use crate::error::Failure;
use crate::store;

/// What the dispatcher logs about a failed erasure: the kind of failure,
/// and for a database error only its SQLSTATE. A database error's message
/// and detail can quote a key, such as the account id, which no log may
/// hold.
fn handler_error(failure: Failure) -> HandlerError {
    match failure {
        Failure::Database(err) => ws_core::loggable_database_error(&err).into(),
        Failure::Internal(what) => what.into(),
        // The provider's own errors name no account: a database error of
        // the provider arrives as `Failure::Database` above.
        Failure::Storage(what) => what.into(),
        Failure::Refused { .. } => "a refusal".into(),
    }
}

/// The handler of `identity.account_deleted`: [`store::erase`], with the
/// provider clock read from the operating system, as the hosted provider
/// reads it.
pub(crate) fn erase_on_deletion() -> Subscription {
    Subscription::new(
        "erase_account",
        |state: AppState, delivery: Delivery<AccountDeleted>| async move {
            let account = delivery
                .event
                .account_id()
                .ok_or("the deletion event names no account")?;
            store::erase(state.pool(), &account, &OsClock)
                .await
                .map_err(handler_error)
        },
    )
}
