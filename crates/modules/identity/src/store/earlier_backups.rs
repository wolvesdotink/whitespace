//! The backup keys of an account's earlier root keys, which the hub keeps
//! sealed: section 21.8 of `docs/protocol/identity.md`.

use sqlx::{PgConnection, PgPool};
use ws_core::Caller;
use ws_crypto::VerifyingKey;
use ws_protocol::identity::EarlierBackups;
use ws_protocol::{AccountId, Error, KeyId};

use super::openers::{check_acts, lock_for};
use super::{begin, is_new, signer_too_new};
use crate::env::Env;
use crate::error::{Code, Failure, Place};

/// What the hub keeps for `account`, as received.
pub(crate) async fn sealed(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<Vec<u8>>, Failure> {
    Ok(
        sqlx::query_scalar("SELECT sealed FROM identity.earlier_backups WHERE account = $1")
            .bind(&account.as_bytes()[..])
            .fetch_optional(conn)
            .await?,
    )
}

/// Checks what comes with the change `number` of the root key of `account`, to
/// `root_key`. Before it there were as many root keys, so it brings no more
/// backup keys: whoever fills the copy could otherwise leave the owner no room
/// for that of the root key they replace. Without anything the change is
/// refused if the hub keeps some, which nobody could open any more.
pub(super) async fn check_change(
    conn: &mut PgConnection,
    account: &AccountId,
    (root_key, number): (&VerifyingKey, i32),
    earlier: Option<&EarlierBackups>,
) -> Result<(), Failure> {
    let too_many =
        |earlier: &EarlierBackups| i32::try_from(earlier.keys()).map_or(true, |keys| keys > number);
    let refused = match earlier {
        Some(earlier) if earlier.account() != *account => Error::WrongAccount,
        Some(earlier) if earlier.key_id() != KeyId::of(root_key) => Error::WrongSigner,
        Some(earlier) if too_many(earlier) => Error::OverLimit,
        Some(_) => return Ok(()),
        None if sealed(conn, account).await?.is_none() => return Ok(()),
        None => {
            return Err(Failure::refuse(
                Code::EarlierBackupsMissing,
                Place::Content,
                "The hub keeps backup keys of earlier root keys. The change has to bring them, \
                 sealed for the new one.",
            ));
        }
    };
    Err(Failure::protocol(
        refused,
        Place::Content,
        "earlier backup keys",
    ))
}

/// Stores what came with a change that [`check_change`] let through.
pub(super) async fn write(
    conn: &mut PgConnection,
    earlier: &EarlierBackups,
) -> Result<(), Failure> {
    sqlx::query(
        "INSERT INTO identity.earlier_backups (account, root_key_id, sealed)
         VALUES ($1, $2, $3)
         ON CONFLICT (account) DO UPDATE
         SET root_key_id = excluded.root_key_id, sealed = excluded.sealed",
    )
    .bind(&earlier.account().as_bytes()[..])
    .bind(&earlier.key_id().as_bytes()[..])
    .bind(earlier.as_bytes())
    .execute(conn)
    .await?;
    Ok(())
}

/// Deletes what the caller's account keeps for `root_key`, and nothing that a
/// later change brought. Not for a new device: a thief could otherwise take
/// from the owner what still opens the older backups.
pub(crate) async fn delete(
    pool: &PgPool,
    caller: &Caller,
    root_key: &KeyId,
    env: &Env,
) -> Result<(), Failure> {
    let signer = caller.key_id();
    let mut tx = begin(pool).await?;
    let (_, clock) = lock_for(&mut tx, caller, env).await?;
    let allowed = match check_acts(&mut tx, &signer, clock).await {
        Ok(()) if is_new(&mut tx, &signer, clock).await? => Err(signer_too_new()),
        checked => checked,
    };
    if allowed.is_ok() {
        sqlx::query("DELETE FROM identity.earlier_backups WHERE account = $1 AND root_key_id = $2")
            .bind(&caller.account().as_bytes()[..])
            .bind(&root_key.as_bytes()[..])
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    allowed
}
