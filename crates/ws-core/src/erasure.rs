//! Account deletion through the outbox.
//!
//! The identity module accepts a deletion and, in the same transaction,
//! calls [`erase_account`]. That publishes [`AccountDeleted`] and records
//! the account in `ws_core.erasures`. Every module that keeps data about
//! accounts subscribes to [`AccountDeleted`] and removes its data in its
//! handler.
//!
//! The dispatcher finishes an erasure in its rounds: once every delivery
//! of every event that names the account is `done`, the deletion event's
//! own deliveries included, it deletes those events with their deliveries
//! and the erasure row, in one statement. From then on the outbox holds
//! nothing about the account, and [`erasure_pending`] is false. The
//! account counts as deleted on the hub only then.
//!
//! A delivery that ends `dead` stops the erasure from finishing. The data
//! stays hidden, because every route checks the account's standing, but it
//! stays in the database until an operator fixes the handler and sets the
//! delivery back to `pending`.
//!
//! # Rules for handlers
//!
//! - A handler of [`AccountDeleted`] must be idempotent and must publish no
//!   event that names the account: a redelivery must find nothing left to do.
//!   The organisations module's handler publishes one that names another: with
//!   its last owner an organisation ends, and with it an account of its own.
//! - Any handler that writes data about an account must first lock the
//!   account's standing through [`AccountStanding`](crate::AccountStanding)
//!   and write nothing for a deleted account. Otherwise an event published
//!   before a deletion could be handled after the deletion handler ran and
//!   bring data back.
//!
//! # Events stored before account erasure existed
//!
//! The dispatcher finds the events of an account only through
//! `ws_core.event_accounts`, which [`publish`] fills. Events stored by an
//! earlier release have no rows there. The migration of each module that
//! owns such a topic records the accounts from the payload, both ends of a
//! follow event included, and leaves the deliveries as they were. Every
//! event row also carries `accounts_recorded`, which has no default, so a
//! process of an earlier release that still runs during a rollout cannot
//! store an event without its accounts: its insert fails and its
//! transaction rolls back with the change the event belonged to.
//!
//! # Why nothing names the account after an erasure finishes
//!
//! Every write that publishes an event naming an account takes the
//! account's standing lock first, and the identity module takes the
//! conflicting lock to record the deletion. So every such event committed
//! before the deletion did, and every later write sees the account as
//! deleted and publishes nothing. A write may take another lock in place
//! of the standing's when a handler of the deletion must wait for that
//! lock before the erasure can finish, and the write names only accounts
//! its locked rows still name: a moderator's decision locks its case and
//! the case's reports, which the deletion's handler unlinks, and the row of
//! the organisation whose owners it tells. The recording
//! of a revocation locks the row of its device key instead, which the
//! deletion locks and removes. The dispatcher
//! therefore sees every event that names the account when it finishes
//! the erasure.

use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use uuid::Uuid;
use ws_protocol::AccountId;

use crate::{Error, Event, publish};

/// `identity.account_deleted`: the hub accepted the deletion of `account`.
/// Every module removes what it keeps about the account.
///
/// The identity module publishes it through [`erase_account`]. It lives in
/// ws-core so that every module can subscribe without depending on the
/// identity module.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountDeleted {
    /// The deleted account, as 32 lowercase hex digits.
    pub account: String,
}

impl AccountDeleted {
    /// The event for `account`.
    pub fn new(account: &AccountId) -> Self {
        Self {
            account: account
                .as_bytes()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
        }
    }

    /// The deleted account, or `None` if the payload does not hold one.
    pub fn account_id(&self) -> Option<AccountId> {
        crate::usage::parse_account(&self.account)
    }
}

impl Event for AccountDeleted {
    const TOPIC: &'static str = "identity.account_deleted";

    fn accounts(&self) -> Vec<AccountId> {
        self.account_id().into_iter().collect()
    }
}

/// Publishes [`AccountDeleted`] for `account` and records the erasure,
/// inside `tx`. The identity module calls it in the transaction that
/// records the deletion, so the event exists if and only if the deletion
/// does.
///
/// Calling it again for an account whose erasure is still pending fails
/// with a unique violation and leaves `tx` unusable. The identity module
/// records each deletion once.
pub async fn erase_account(
    tx: &mut Transaction<'_, Postgres>,
    account: &AccountId,
) -> Result<Uuid, Error> {
    sqlx::query("INSERT INTO ws_core.erasures (account) VALUES ($1)")
        .bind(account.as_bytes().as_slice())
        .execute(&mut **tx)
        .await?;
    publish(tx, &AccountDeleted::new(account)).await
}

/// Whether the erasure of `account` has not finished: some module may
/// still hold data about it, or the outbox still holds an event that
/// names it. False for an account that was never deleted.
pub async fn erasure_pending(conn: &mut PgConnection, account: &AccountId) -> Result<bool, Error> {
    let pending: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM ws_core.erasures WHERE account = $1)")
            .bind(account.as_bytes().as_slice())
            .fetch_one(conn)
            .await?;
    Ok(pending)
}

/// Finishes every pending erasure whose events are all delivered, and
/// returns the accounts it finished. The dispatcher calls it in each
/// round.
///
/// One statement locks the erasure rows it finishes with `FOR UPDATE SKIP
/// LOCKED`, so two dispatchers never work on the same row, and deletes
/// the events, which takes their deliveries and account rows with them
/// through `ON DELETE CASCADE`, and then the erasure rows.
pub(crate) async fn finish_erasures(pool: &PgPool) -> Result<Vec<AccountId>, Error> {
    let rows: Vec<Vec<u8>> = sqlx::query_scalar(FINISH_SQL).fetch_all(pool).await?;
    Ok(rows
        .into_iter()
        .filter_map(|bytes| <[u8; 16]>::try_from(bytes).ok())
        .map(AccountId::from_bytes)
        .collect())
}

/// An erasure is ready when no delivery of an event that names the account
/// is pending or dead. The events of a ready account go, then its row.
const FINISH_SQL: &str = "
WITH ready AS (
    SELECT r.account
    FROM ws_core.erasures r
    WHERE NOT EXISTS (
        SELECT 1
        FROM ws_core.event_accounts ea
        JOIN ws_core.deliveries d ON d.event_id = ea.event_id
        WHERE ea.account = r.account AND d.status <> 'done'
    )
    ORDER BY r.requested_at
    LIMIT 100
    FOR UPDATE OF r SKIP LOCKED
), gone AS (
    DELETE FROM ws_core.events e
    USING ws_core.event_accounts ea, ready
    WHERE ea.event_id = e.id AND ea.account = ready.account
    RETURNING e.id
)
DELETE FROM ws_core.erasures r
USING ready
WHERE r.account = ready.account
RETURNING r.account
";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_event_names_its_account_in_hex() {
        let account = AccountId::from_bytes([0xab; 16]);
        let event = AccountDeleted::new(&account);
        assert_eq!(event.account, "ab".repeat(16));
        assert_eq!(event.account_id(), Some(account));
        assert_eq!(event.accounts(), vec![account]);
        assert!(crate::validate_topic(AccountDeleted::TOPIC).is_ok());
        for bad in ["AB".repeat(16), "ab".repeat(15), "zz".repeat(16)] {
            let event = AccountDeleted { account: bad };
            assert_eq!(event.account_id(), None);
            assert!(event.accounts().is_empty());
        }
    }
}
