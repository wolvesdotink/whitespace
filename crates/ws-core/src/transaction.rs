//! The transactions a module's store runs in, begun for a caller.
//!
//! Each names its isolation level, so it does not depend on the settings of
//! the server. The level is part of `BEGIN`: a `SET TRANSACTION` after it
//! would be another way to the database and back, for nearly every request.

use sqlx::{PgPool, Postgres, Transaction};
use ws_protocol::AccountId;

use crate::{AccountStanding, Failure, RefusalCode, Standing};

pub(crate) fn deleted<C: RefusalCode>() -> Failure<C> {
    Failure::refuse(C::ACCOUNT_DELETED, "The hub deleted this account.")
}

/// Begins a writing transaction at `READ COMMITTED`.
pub async fn begin_write(pool: &PgPool) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
    pool.begin_with("BEGIN ISOLATION LEVEL READ COMMITTED")
        .await
}

/// Begins a reading transaction: every query in it sees one snapshot.
pub async fn begin_read(pool: &PgPool) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
    pool.begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .await
}

/// Begins a writing transaction for `caller`, with its account locked
/// against deletion until the end. Refuses a deleted caller.
pub async fn begin_write_as<C: RefusalCode>(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
) -> Result<Transaction<'static, Postgres>, Failure<C>> {
    let mut tx = begin_write(pool).await?;
    lock_caller(&mut tx, standing, caller).await?;
    Ok(tx)
}

/// Locks the account of `caller` against deletion until the end of `tx`, for
/// a transaction that has to take another lock first. Refuses a deleted one.
pub async fn lock_caller<C: RefusalCode>(
    tx: &mut Transaction<'static, Postgres>,
    standing: &dyn AccountStanding,
    caller: &AccountId,
) -> Result<(), Failure<C>> {
    let standings = standing
        .lock_standing(tx, std::slice::from_ref(caller))
        .await?;
    if standings.contains(&Standing::Deleted) {
        return Err(deleted());
    }
    Ok(())
}

/// Begins a writing transaction for `caller` that acts on `other`, with
/// both accounts locked against deletion until the end. Refuses a deleted
/// caller, and returns the standing of `other`.
pub async fn begin_write_on<C: RefusalCode>(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    other: &AccountId,
) -> Result<(Transaction<'static, Postgres>, Standing), Failure<C>> {
    let mut tx = begin_write(pool).await?;
    let standings = standing.lock_standing(&mut tx, &[*caller, *other]).await?;
    let [caller, other] = standings.as_slice() else {
        return Err(Failure::Internal("a standing for each account is missing"));
    };
    if *caller == Standing::Deleted {
        return Err(deleted());
    }
    Ok((tx, *other))
}

/// Begins a reading transaction for `caller`: every query in it sees one
/// snapshot. Refuses a deleted caller.
pub async fn begin_read_as<C: RefusalCode>(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
) -> Result<Transaction<'static, Postgres>, Failure<C>> {
    let mut tx = begin_read(pool).await?;
    let gone = standing
        .deleted(&mut tx, std::slice::from_ref(caller))
        .await?;
    if gone.is_empty() {
        Ok(tx)
    } else {
        Err(deleted())
    }
}
