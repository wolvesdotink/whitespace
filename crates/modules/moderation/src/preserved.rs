//! What the hub keeps of a removal as terrorist content, for the commands on
//! the hub's server that hand it to an authority or a court.

use serde_json::Value;
use sqlx::types::Json;
use sqlx::{PgConnection, PgPool};

/// The copy of the content that the case `case_id` keeps, and until when, in
/// seconds since the Unix epoch. The README of this crate gives its members.
///
/// # Errors
///
/// The database error.
pub async fn read(pool: &PgPool, case_id: [u8; 16]) -> Result<Option<(Value, i64)>, sqlx::Error> {
    let row: Option<(Json<Value>, i64)> =
        sqlx::query_as("SELECT content, until FROM moderation.preserved WHERE case_id = $1")
            .bind(&case_id[..])
            .fetch_optional(pool)
            .await?;
    Ok(row.map(|(content, until)| (content.0, until)))
}

/// Keeps it until `until`, on the caller's transaction. Returns false without a
/// change if the case keeps nothing, or already does until then or longer, and
/// for a time more than a year from now, since the regulation wants it kept only
/// for as long as proceedings need it and a wrong year could not be taken back.
///
/// # Errors
///
/// The database error.
pub async fn extend(
    conn: &mut PgConnection,
    case_id: [u8; 16],
    until: i64,
) -> Result<bool, sqlx::Error> {
    let sql = "UPDATE moderation.preserved SET until = $2 WHERE case_id = $1 AND until < $2
               AND $2 <= extract(epoch FROM now()) + 367 * 86400";
    let extended = sqlx::query(sql).bind(&case_id[..]).bind(until);
    Ok(extended.execute(conn).await?.rows_affected() == 1)
}
