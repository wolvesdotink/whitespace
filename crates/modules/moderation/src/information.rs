//! What the command that exports an account for an authority asks and records
//! of the order it names (`docs/decisions/0009-orders-of-authorities.md`,
//! section 6). No route does either.

use sqlx::{PgConnection, PgPool};
use ws_core::{AccountStanding, LookupError, Standing};
use ws_protocol::AccountId;

/// Why nothing can be given out for the order `order_id`, if so: an owner of
/// the hub entered none with this id, or said that it is answered or none.
///
/// # Errors
///
/// The database error.
pub async fn closed(
    pool: &PgPool,
    order_id: [u8; 16],
) -> Result<Option<&'static str>, sqlx::Error> {
    let open: Option<bool> = sqlx::query_scalar(
        "SELECT answered_at IS NULL FROM moderation.information_orders WHERE order_id = $1",
    )
    .bind(&order_id[..])
    .fetch_optional(pool)
    .await?;
    Ok(match open {
        Some(true) => None,
        Some(false) => Some(
            "the order is answered already. A new question of the authority is a new order: enter \
             it first",
        ),
        None => Some("no order for information has this id: enter it in the admin app first"),
    })
}

/// Records on `conn`, in the caller's transaction, that the sections `sections`
/// of the export of `account` were written for the order `order_id`, so that
/// the person can be told. Returns false without a change if the order was
/// answered or the account deleted meanwhile: then nothing may go out.
///
/// # Errors
///
/// That of the lookup.
pub async fn gave(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    order_id: [u8; 16],
    account: &AccountId,
    sections: &[&str],
) -> Result<bool, LookupError> {
    let found = standing.lock_standing(conn, &[*account]).await?;
    if found
        .first()
        .is_none_or(|found| *found == Standing::Deleted)
    {
        return Ok(false);
    }
    let written = sqlx::query(
        "INSERT INTO moderation.information_given AS g
         SELECT order_id, $2, $3, floor(extract(epoch FROM now()))::bigint
         FROM moderation.information_orders WHERE order_id = $1 AND answered_at IS NULL
         FOR UPDATE
         ON CONFLICT (order_id, account) DO UPDATE SET given_at = excluded.given_at,
             sections = ARRAY(SELECT unnest(g.sections || excluded.sections)
                              GROUP BY 1 ORDER BY 1)",
    )
    .bind(&order_id[..])
    .bind(&account.as_bytes()[..])
    .bind(sections)
    .execute(conn)
    .await?;
    Ok(written.rows_affected() == 1)
}
