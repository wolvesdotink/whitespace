//! The handler of an account deletion: removes the answers the directory
//! stored about the account.
//!
//! Section 9.5 of `docs/protocol/identity.md`: from the deletion the hub
//! serves no directory answer for the account's root key and device keys,
//! and keeps nothing that names the account but the account id and the
//! bare key ids, which the identity module keeps. The stored key standing
//! answers and root key statements name the account and carry its device
//! certificates, revocations and root key, so they go. The serving path
//! already serves none of them once the identity module's records are
//! gone. Provider entries, hub key certificates and the configuration name
//! no account and stay.
//!
//! No lookup stores an answer about the account after the deletion
//! committed: a key standing lookup holds the device key's shared lock,
//! and a root key lookup the account's, while it reads the record and
//! stores the answer, and the deletion takes both exclusively before it
//! removes the records. So a lookup that stored an answer committed before
//! the deletion, and this handler, which runs after the deletion
//! committed, removes it.

use ws_core::{AccountDeleted, AppState, Delivery, HandlerError, Subscription};

use crate::error::Failure;
use crate::store;

/// What the dispatcher logs about a failed erasure: the kind of failure,
/// and for a database error only its SQLSTATE, which never quotes the
/// account id.
fn handler_error(failure: Failure) -> HandlerError {
    match failure {
        Failure::Database(err) => ws_core::loggable_database_error(&err).into(),
        Failure::Internal(what) => what.into(),
        Failure::Refused { .. } => "a refusal".into(),
        Failure::HubKeyUnusable(_) => "a hub key unusable".into(),
        Failure::Busy => "busy".into(),
    }
}

/// The handler of `identity.account_deleted`: [`store::erase`].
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
