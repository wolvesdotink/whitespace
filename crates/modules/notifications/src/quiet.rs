//! The hours in which no push for news or a message wakes the devices of an
//! account. Two places ask for them: the round that looks for news
//! ([`crate::news`]), and the claim of a push that is about to go
//! ([`crate::push`]). Both move what they find to the end of the hours.

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use utoipa::ToSchema;
use ws_core::{AppState, PROBLEM_JSON, Problem, SignedRequest, begin_write};
use ws_protocol::AccountId;

use crate::error::{Code, Failure};
use crate::push::{lock_own_device, no_query};

/// The hours in which nothing but a warning wakes the account's devices.
/// `when` names the choice. Every account starts with `off`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "when", rename_all = "snake_case")]
pub enum QuietHours {
    /// There are none.
    Off,
    /// Every day, also across midnight.
    Daily {
        /// The hour of the day in UTC at which they begin, 0 to 23.
        #[schema(maximum = 23)]
        from: u8,
        /// The hour of the day in UTC at which they end, 0 to 23 and not
        /// `from`.
        #[schema(maximum = 23)]
        to: u8,
    },
}

/// The hours as the table holds them, or none without a row.
pub(crate) fn from_row(row: Option<(i16, i16)>) -> Result<QuietHours, Failure> {
    let hour = |hour| u8::try_from(hour).map_err(|_| Failure::Internal("a stored hour is none"));
    Ok(match row {
        None => QuietHours::Off,
        Some((from, to)) => QuietHours::Daily {
            from: hour(from)?,
            to: hour(to)?,
        },
    })
}

/// What `account` chose, for the export.
pub(crate) async fn chosen(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<QuietHours, Failure> {
    let row = sqlx::query_as(
        "SELECT from_hour, to_hour FROM notifications.quiet_hours WHERE account = $1",
    )
    .bind(account.as_bytes().as_slice())
    .fetch_optional(conn)
    .await?;
    from_row(row)
}

/// Lets go what waits for the end of the hours that the account `$1` has now,
/// so that the next round asks again. What waits for it has exactly that time.
/// A wake-up has its hour for new tries from now on. A daily push for news at
/// that very hour waits for its own. Each statement
/// takes the row also when it changes nothing: a round that holds it may be
/// writing the old end.
const RELEASE: [&str; 2] = [
    "UPDATE notifications.push_choices c
     SET next_at = CASE
         WHEN c.hour IS DISTINCT FROM q.to_hour
             AND c.next_at = notifications.quiet_end(q.from_hour, q.to_hour, now())
         THEN now() ELSE c.next_at END
     FROM notifications.quiet_hours q
     WHERE c.account = $1 AND q.account = $1",
    "UPDATE notifications.push_targets t
     SET (not_before, news_until) = (SELECT
         CASE WHEN held THEN now() ELSE t.not_before END,
         CASE WHEN held THEN now() + interval '1 hour' ELSE t.news_until END
         FROM (SELECT t.news_until IS NOT NULL
             AND t.not_before = notifications.quiet_end(q.from_hour, q.to_hour, now())) AS h (held))
     FROM notifications.quiet_hours q
     WHERE q.account = $1 AND t.device IN (
         SELECT device FROM notifications.push_targets
         WHERE account = $1 ORDER BY device FOR UPDATE)",
];

/// Choose the hours in which your devices stay quiet.
///
/// For every device of the account. Inside them no push for news and none for
/// a message goes out. When they end, a device gets one if there still is
/// something new. A push for a sign-in or another change of the account's
/// keys, for another bank account, and the last one of a revoked device go at
/// once all the same. What waits follows a new choice: with `off` it goes now.
#[utoipa::path(
    put,
    path = "/push/quiet-hours",
    tag = "notifications",
    request_body = QuietHours,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The choice as the hub now holds it.", body = QuietHours),
        (status = 400, description = "`malformed`: the body is no choice, both hours are the same, or the request has a query. Or the signature header does not parse.", body = Problem, content_type = PROBLEM_JSON),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = PROBLEM_JSON),
        (status = 409, description = "`revoked`: the device was signed out meanwhile.", body = Problem, content_type = PROBLEM_JSON),
    ),
)]
pub(crate) async fn choose_quiet_hours(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<QuietHours>, Failure> {
    const MALFORMED: Failure = Failure::Refused {
        code: Code::Malformed,
        detail: "The body is not a choice, both hours are the same, or the request has a query.",
    };
    no_query(&signed)?;
    let wanted: QuietHours = serde_json::from_slice(signed.body()).map_err(|_| MALFORMED)?;
    let hours = match wanted {
        QuietHours::Off => None,
        QuietHours::Daily {
            from: from @ 0..=23,
            to: to @ 0..=23,
        } if from != to => Some((i16::from(from), i16::from(to))),
        QuietHours::Daily { .. } => return Err(MALFORMED),
    };
    let account = signed.caller().account();
    let account = account.as_bytes().as_slice();
    let mut tx = begin_write(state.pool()).await?;
    lock_own_device(&state, &mut tx, &signed).await?;
    for release in RELEASE {
        sqlx::query(release).bind(account).execute(&mut *tx).await?;
    }
    if let Some((from, to)) = hours {
        sqlx::query(
            "INSERT INTO notifications.quiet_hours (account, from_hour, to_hour)
             VALUES ($1, $2, $3)
             ON CONFLICT (account) DO UPDATE
             SET from_hour = excluded.from_hour, to_hour = excluded.to_hour",
        )
        .bind(account)
        .bind(from)
        .bind(to)
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query("DELETE FROM notifications.quiet_hours WHERE account = $1")
            .bind(account)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(Json(wanted))
}
