//! Pushes for new entries of an account's list: the account's choice, and
//! the round that marks the devices of the accounts whose time has come.

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool};
use tracing::warn;
use utoipa::ToSchema;
use ws_core::{AppState, PROBLEM_JSON, Problem, SignedRequest, begin_write};
use ws_protocol::AccountId;

use crate::activity;
use crate::error::{Code, Failure, loggable};
use crate::push::{self, BATCH, lock_own_device, no_query};

/// When the hub wakes the account's devices for something new in its list.
/// `when` names the choice. Every account starts with `off`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "when", rename_all = "snake_case")]
pub enum News {
    /// Never. A sign-in on another device still wakes them.
    Off,
    /// When something happens, at most once an hour.
    AsItHappens,
    /// Once a day, if there is something new.
    Daily {
        /// The hour of the day in UTC, 0 to 23.
        #[schema(maximum = 23)]
        hour: u8,
    },
}

/// The choice as the table holds it: no row, or its `hour`.
fn from_row(row: Option<Option<i16>>) -> Result<News, Failure> {
    Ok(match row {
        None => News::Off,
        Some(None) => News::AsItHappens,
        Some(Some(hour)) => News::Daily {
            hour: u8::try_from(hour).map_err(|_| Failure::Internal("a stored hour is none"))?,
        },
    })
}

/// What `account` chose.
pub(crate) async fn chosen(pool: &PgPool, account: &AccountId) -> Result<News, Failure> {
    let row = sqlx::query_scalar("SELECT hour FROM notifications.push_choices WHERE account = $1")
        .bind(account.as_bytes().as_slice())
        .fetch_optional(pool)
        .await?;
    from_row(row)
}

/// Choose when your devices are woken for something new in your list.
///
/// For every device of the account that has a push target, also one that
/// registers later. The push says neither what is new nor how much. What was
/// in the list before the choice wakes nobody. With `off` the hub forgets the
/// choice and what it noted for it.
#[utoipa::path(
    put,
    path = "/push/news",
    tag = "notifications",
    request_body = News,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The choice as the hub now holds it.", body = News),
        (status = 400, description = "`malformed`: the body is no choice, or the request has a query. Or the signature header does not parse.", body = Problem, content_type = PROBLEM_JSON),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = PROBLEM_JSON),
        (status = 409, description = "`revoked`: the device was signed out meanwhile.", body = Problem, content_type = PROBLEM_JSON),
    ),
)]
pub(crate) async fn choose_news(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<News>, Failure> {
    const MALFORMED: Failure = Failure::Refused {
        code: Code::Malformed,
        detail: "The body is not a choice, or the request has a query.",
    };
    no_query(&signed)?;
    let wanted: News = serde_json::from_slice(signed.body()).map_err(|_| MALFORMED)?;
    let hour = match wanted {
        News::Off | News::AsItHappens => None,
        News::Daily {
            hour: hour @ 0..=23,
        } => Some(i16::from(hour)),
        News::Daily { .. } => return Err(MALFORMED),
    };
    let account = signed.caller().account();
    let mut tx = begin_write(state.pool()).await?;
    lock_own_device(&state, &mut tx, &signed).await?;
    if wanted == News::Off {
        sqlx::query("DELETE FROM notifications.push_choices WHERE account = $1")
            .bind(account.as_bytes().as_slice())
            .execute(&mut *tx)
            .await?;
    } else {
        // The same choice again, as after a lost answer, changes nothing.
        sqlx::query(
            "INSERT INTO notifications.push_choices AS c (account, hour, newest, told, next_at)
             SELECT $1, $2::smallint, last.seq, last.seq, notifications.next_news($2::smallint)
             FROM (SELECT coalesce(max(seq), 0) AS seq
                   FROM notifications.last_ids WHERE account = $1) last
             ON CONFLICT (account) DO UPDATE SET hour = excluded.hour, next_at = excluded.next_at
             WHERE c.hour IS DISTINCT FROM excluded.hour",
        )
        .bind(account.as_bytes().as_slice())
        .bind(hour)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(Json(wanted))
}

/// Notes that the list of `account` got the entry `seq`. The first one after
/// the last push waits for the next hour the account chose. An account
/// without a choice has no row.
pub(crate) async fn added(
    conn: &mut PgConnection,
    account: &AccountId,
    seq: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE notifications.push_choices SET newest = $2,
             next_at = CASE WHEN newest > told OR hour IS NULL THEN next_at
                            ELSE notifications.next_news(hour) END
         WHERE account = $1",
    )
    .bind(account.as_bytes().as_slice())
    .bind(seq)
    .execute(conn)
    .await
    .map(drop)
}

/// Notes that a device showed the list of `account` up to the entry `seq`, so
/// that no push announces it. Writes nothing for an account without a choice.
pub(crate) async fn shown(pool: &PgPool, account: &AccountId, seq: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE notifications.push_choices SET told = $2 WHERE account = $1 AND told < $2")
        .bind(account.as_bytes().as_slice())
        .bind(seq)
        .execute(pool)
        .await
        .map(drop)
}

/// The choice of `account` and the id up to which it was told, for the
/// export.
pub(crate) async fn exported(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<(News, i64)>, Failure> {
    let row: Option<(Option<i16>, i64)> =
        sqlx::query_as("SELECT hour, told FROM notifications.push_choices WHERE account = $1")
            .bind(account.as_bytes().as_slice())
            .fetch_optional(conn)
            .await?;
    row.map(|(hour, told)| Ok((from_row(Some(hour))?, told)))
        .transpose()
}

/// Marks the devices of the accounts whose list has something new and whose
/// time has come, and returns how many accounts it settled. An account that
/// fails keeps no other from its push.
pub(crate) async fn mark_due(state: &AppState) -> Result<usize, sqlx::Error> {
    let due: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT account FROM notifications.push_choices
         WHERE newest > told AND next_at <= now() ORDER BY next_at LIMIT $1",
    )
    .bind(BATCH)
    .fetch_all(state.pool())
    .await?;
    let mut settled = 0_usize;
    for account in due {
        let Ok(account) = <[u8; 16]>::try_from(account) else {
            continue;
        };
        match settle(state, &AccountId::from_bytes(account)).await {
            Ok(()) => settled = settled.saturating_add(1),
            Err(failure) => {
                let error = loggable(&failure);
                warn!(error, "notifications: no push for news of an account");
            }
        }
    }
    Ok(settled)
}

/// Marks the devices of `account` if its list, as the account would read it
/// now, holds an entry it was not told of. The lock on its row and the one
/// transaction keep two workers from doing it twice. In the account's quiet
/// hours it waits for their end, and a daily push that is more than an hour
/// late for the next day.
async fn settle(state: &AppState, account: &AccountId) -> Result<(), Failure> {
    let mut tx = begin_write(state.pool()).await?;
    let due: Option<(i64, bool, bool)> = sqlx::query_as(
        "SELECT told, hour IS NOT NULL AND next_at < now() - interval '1 hour',
             EXISTS (SELECT FROM notifications.quiet_hours q WHERE q.account = c.account
                 AND notifications.quiet_end(q.from_hour, q.to_hour, now()) IS NOT NULL)
         FROM notifications.push_choices c
         WHERE account = $1 AND newest > told AND next_at <= now()
         FOR UPDATE OF c SKIP LOCKED",
    )
    .bind(account.as_bytes().as_slice())
    .fetch_optional(&mut *tx)
    .await?;
    let Some((told, is_late, is_quiet)) = due else {
        return Ok(());
    };
    if is_quiet {
        sqlx::query(
            "UPDATE notifications.push_choices c
             SET next_at = notifications.quiet_end(q.from_hour, q.to_hour, now())
             FROM notifications.quiet_hours q WHERE c.account = $1 AND q.account = $1",
        )
        .bind(account.as_bytes().as_slice())
        .execute(&mut *tx)
        .await?;
    } else if is_late {
        sqlx::query(
            "UPDATE notifications.push_choices SET next_at = notifications.next_news(hour)
             WHERE account = $1",
        )
        .bind(account.as_bytes().as_slice())
        .execute(&mut *tx)
        .await?;
    } else {
        let (new, _) = activity::list(state, &mut tx, account, (account, true), told, None).await?;
        let is_new = !new.is_empty();
        sqlx::query(
            "UPDATE notifications.push_choices SET told = newest,
                 next_at = CASE WHEN $2 AND hour IS NULL THEN now() + interval '1 hour'
                                ELSE next_at END
             WHERE account = $1",
        )
        .bind(account.as_bytes().as_slice())
        .bind(is_new)
        .execute(&mut *tx)
        .await?;
        if is_new {
            push::mark_news(&mut tx, account).await?;
        }
    }
    tx.commit().await?;
    Ok(())
}
