//! Who can create an account, and the invitations the operator gives out for
//! it, with every query on their table.

use std::num::NonZeroU16;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool};
use utoipa::ToSchema;
use ws_core::{AppState, LookupError};
use ws_protocol::UnixTime;

use crate::clock::SystemClock;
use crate::directory::lookup_error;
use crate::env::Env;
use crate::error::{Code, Failure, Place};
use crate::store::{peek_hub_clock, to_db};

/// How many seconds after its end an invitation goes. Until then its code is
/// answered with `invitation_over`, so that a person asks for a new one
/// instead of looking for a mistake in what they typed.
const KEPT_SECS: i64 = 30 * 86_400;

/// Crockford's base 32: no I, L, O or U, which people mistake for others.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Who can create an account at this hub, as an extension of its
/// [`AppState`]. A hub without the extension opens to everybody. It never
/// concerns an account that exists: its next device enrols in every case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SignUp {
    /// Whoever asks.
    Everybody,
    /// Whoever has an invitation code that stands.
    Invited,
    /// No one.
    Nobody,
}

impl SignUp {
    /// What `state` says.
    pub(crate) fn of(state: &AppState) -> Self {
        state.extension().copied().unwrap_or(Self::Everybody)
    }
}

/// The SHA-256 of the code a person means by `typed`: in any case, with or
/// without its hyphens or spaces, with the letters the alphabet leaves out
/// read as the digits they look like, or as the link that carries it.
fn code_hash(typed: &str) -> Vec<u8> {
    let code = typed.rsplit('#').next().unwrap_or(typed);
    let plain = code.chars().filter(char::is_ascii_alphanumeric);
    let read = plain.map(|c| match c.to_ascii_uppercase() {
        'O' => '0',
        'I' | 'L' => '1',
        c => c,
    });
    Sha256::digest(read.collect::<String>()).to_vec()
}

/// Makes an invitation for `uses` new accounts within the next `days` days
/// and returns its code of 60 random bits, which the hub does not keep.
///
/// # Errors
///
/// The database error, or that the random source failed.
pub async fn invite(
    pool: &PgPool,
    uses: NonZeroU16,
    days: NonZeroU16,
) -> Result<String, LookupError> {
    let bytes: [u8; 12] =
        ws_crypto::random_bytes().map_err(|_| LookupError::Internal("the random source failed"))?;
    let letters = bytes.map(|byte| char::from(ALPHABET[usize::from(byte % 32)]));
    let groups: Vec<String> = letters.chunks(4).map(String::from_iter).collect();
    let code = groups.join("-");

    let mut conn = pool.acquire().await?;
    let now = peek_hub_clock(&mut conn, &Env::new(Arc::new(SystemClock))).await;
    let ends_at = now.map(|now| now.saturating_add(u64::from(days.get()) * 86_400));
    sqlx::query("INSERT INTO identity.invitations VALUES ($1, $2, $3)")
        .bind(code_hash(&code))
        .bind(i32::from(uses.get()))
        .bind(
            ends_at
                .and_then(|end| to_db(end.as_secs()))
                .map_err(lookup_error)?,
        )
        .execute(&mut *conn)
        .await?;
    Ok(code)
}

/// Whether one more account can be reserved with the code `typed`: the hash
/// to keep with the reservation, `None` where the hub asks for no code.
pub(crate) async fn admit(
    state: &AppState,
    typed: Option<&str>,
    env: &Env,
) -> Result<Option<Vec<u8>>, Failure> {
    let refuse = |code, detail: &str| Err(Failure::refuse(code, Place::Content, detail));
    match SignUp::of(state) {
        SignUp::Everybody => return Ok(None),
        SignUp::Nobody => return refuse(Code::SignUpClosed, "This hub creates no accounts now."),
        SignUp::Invited => {}
    }
    let hash = code_hash(typed.unwrap_or_default());
    let mut conn = state.pool().acquire().await?;
    let now = peek_hub_clock(&mut conn, env).await?;
    let stands: Option<bool> = sqlx::query_scalar(
        "SELECT uses_left > 0 AND ends_at > $2 FROM identity.invitations WHERE code_hash = $1",
    )
    .bind(&hash)
    .bind(to_db(now.as_secs())?)
    .fetch_optional(&mut *conn)
    .await?;
    let unknown = "A new account needs an invitation code of this hub.";
    match stands {
        Some(true) => Ok(Some(hash)),
        Some(false) => Err(over()),
        None => refuse(Code::InvitationUnknown, unknown),
    }
}

/// Spends one use, and returns whether there was one left. The last one ends
/// the invitation. Its end does not count here: who reserved before it has the
/// reservation's time to finish.
pub(crate) async fn spend(
    conn: &mut PgConnection,
    hash: &[u8],
    now: UnixTime,
) -> Result<bool, Failure> {
    let spend = "UPDATE identity.invitations SET uses_left = uses_left - 1,
                     ends_at = CASE WHEN uses_left = 1 THEN least(ends_at, $2) ELSE ends_at END
                 WHERE code_hash = $1 AND uses_left > 0";
    let spend = sqlx::query(spend).bind(hash).bind(to_db(now.as_secs())?);
    Ok(spend.execute(conn).await?.rows_affected() == 1)
}

/// Deletes the invitations that ended more than [`KEPT_SECS`] ago. Waits for
/// no lock.
pub(crate) async fn clean_up(conn: &mut PgConnection, now: UnixTime) -> Result<(), Failure> {
    let ended = "DELETE FROM identity.invitations WHERE code_hash IN (
                     SELECT code_hash FROM identity.invitations WHERE ends_at < $1
                     FOR UPDATE SKIP LOCKED)";
    let ended = sqlx::query(ended).bind(to_db(now.as_secs())?.saturating_sub(KEPT_SECS));
    ended.execute(conn).await?;
    Ok(())
}

/// The refusal of a code that is used up or has ended.
pub(crate) fn over() -> Failure {
    let detail = "The invitation is used up or has ended.";
    Failure::refuse(Code::InvitationOver, Place::Content, detail)
}

#[cfg(test)]
mod tests {
    use super::code_hash;

    #[test]
    fn a_code_is_found_however_a_person_types_it() {
        for typed in [
            "10abcdefgh23",
            " IOab CDEF\u{a0}GH23\n",
            "lo-ab\u{2013}cdef\u{2013}gh23",
            "https://app.example.org/invitation#10AB-CDEF-GH23",
        ] {
            assert_eq!(code_hash(typed), code_hash("10AB-CDEF-GH23"), "{typed:?}");
        }
    }
}
