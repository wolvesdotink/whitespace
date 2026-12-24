//! Pushes for private messages: the account's choice, and what a message and
//! a read of the queue do to the targets of the devices.

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use utoipa::ToSchema;
use ws_core::{
    AccountStanding, AppState, BlockCheck, LookupError, LookupFuture, MessagePushes, PROBLEM_JSON,
    Problem, SignedRequest, begin_write,
};
use ws_protocol::{AccountId, KeyId};

use crate::error::{Code, Failure};
use crate::push::{lock_own_device, no_query};

/// Whether the account's devices are woken when somebody writes to it. Every
/// account starts with `false`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MessageChoice {
    /// Whether they are.
    pub on: bool,
}

/// Forgets what was noted of messages for the device `$1`, or for every device
/// of the account `$2`, and drops a push that still waits for one. One that a
/// round took already may still go out. A pause after a sign-in stays.
const FORGET: &str = "
UPDATE notifications.push_targets
SET message_next = '-infinity', for_message = false,
    wake = CASE WHEN for_message THEN NULL ELSE wake END,
    news_until = CASE WHEN for_message THEN NULL ELSE news_until END,
    tries = CASE WHEN for_message THEN 0 ELSE tries END,
    not_before = CASE WHEN for_message AND tries > 0 THEN '-infinity' ELSE not_before END
WHERE device IN (
    SELECT device FROM notifications.push_targets
    WHERE (device = $1 OR account = $2) AND message_next > '-infinity' AND NOT ending
    ORDER BY device FOR UPDATE)
";

/// Whether `account` chose pushes for messages.
pub(crate) async fn chosen(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM notifications.message_choices WHERE account = $1)",
    )
    .bind(account.as_bytes().as_slice())
    .fetch_one(conn)
    .await
}

/// Choose whether your devices are woken when somebody writes to you.
///
/// For every device of the account that has a push target, also one that
/// registers later. The push says neither who wrote nor what, and is the same
/// as for anything else. A device gets the first at once and the next only
/// after it read its queue, or after an hour. With `false` the hub forgets the
/// choice and what it noted for it.
#[utoipa::path(
    put,
    path = "/push/messages",
    tag = "notifications",
    request_body = MessageChoice,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The choice as the hub now holds it.", body = MessageChoice),
        (status = 400, description = "`malformed`: the body is no choice, or the request has a query. Or the signature header does not parse.", body = Problem, content_type = PROBLEM_JSON),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = PROBLEM_JSON),
        (status = 409, description = "`revoked`: the device was signed out meanwhile.", body = Problem, content_type = PROBLEM_JSON),
    ),
)]
pub(crate) async fn choose_messages(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<MessageChoice>, Failure> {
    no_query(&signed)?;
    let wanted: MessageChoice =
        serde_json::from_slice(signed.body()).map_err(|_| Failure::Refused {
            code: Code::Malformed,
            detail: "The body is not a choice, or the request has a query.",
        })?;
    let account = signed.caller().account();
    let account = account.as_bytes().as_slice();
    let mut tx = begin_write(state.pool()).await?;
    lock_own_device(&state, &mut tx, &signed).await?;
    if wanted.on {
        sqlx::query(
            "INSERT INTO notifications.message_choices (account) VALUES ($1) ON CONFLICT DO NOTHING",
        )
        .bind(account)
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query("DELETE FROM notifications.message_choices WHERE account = $1")
            .bind(account)
            .execute(&mut *tx)
            .await?;
        sqlx::query(FORGET)
            .bind(None::<&[u8]>)
            .bind(account)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(Json(wanted))
}

/// The pushes for messages, for the messaging module. It asks the first for
/// blocks and the second for closed accounts.
pub struct MessageTargets(pub Box<dyn BlockCheck>, pub Box<dyn AccountStanding>);

impl MessagePushes for MessageTargets {
    fn arrived<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        sender: &'a AccountId,
        devices: &'a [KeyId],
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            let devices: Vec<&[u8]> = devices.iter().map(|d| d.as_bytes().as_slice()).collect();
            // Most messages end here: nobody chose it, or was told already.
            let due: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
                "SELECT t.device, t.account FROM notifications.push_targets t
                 JOIN notifications.message_choices c ON c.account = t.account
                 WHERE t.device = ANY($1) AND t.account <> $2
                     AND t.message_next <= now() AND t.wake IS NULL AND NOT t.ending
                 ORDER BY t.device FOR UPDATE OF t",
            )
            .bind(&devices)
            .bind(sender.as_bytes().as_slice())
            .fetch_all(&mut *conn)
            .await?;
            if due.is_empty() {
                return Ok(());
            }
            let accounts = due
                .iter()
                .map(|(_, account)| <[u8; 16]>::try_from(&account[..]));
            let mut accounts = accounts
                .map(|id| id.map(AccountId::from_bytes))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| LookupError::Internal("a stored account id is broken"))?;
            accounts.sort_unstable();
            accounts.dedup();
            let Self(blocks, standing) = self;
            let mut quiet = blocks.blocked_among(conn, sender, &accounts).await?;
            quiet.extend(standing.hidden(conn, &accounts).await?);
            let is_quiet = |account: &[u8]| quiet.iter().any(|q| q.as_bytes() == account);
            let due: Vec<Vec<u8>> = due
                .into_iter()
                .filter(|(_, account)| !is_quiet(account))
                .map(|(device, _)| device)
                .collect();
            // A device that shows the conversation reads its queue every few
            // seconds, and with that drops the push before it goes.
            sqlx::query(
                "UPDATE notifications.push_targets
                 SET wake = gen_random_uuid(), for_message = true,
                     message_next = now() + interval '1 hour',
                     not_before = greatest(not_before, now() + interval '10 seconds'),
                     news_until = greatest(not_before, now()) + interval '1 hour'
                 WHERE device = ANY($1)",
            )
            .bind(&due)
            .execute(conn)
            .await?;
            Ok(())
        })
    }

    fn read<'a>(&'a self, conn: &'a mut PgConnection, device: &'a KeyId) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            sqlx::query(FORGET)
                .bind(device.as_bytes().as_slice())
                .bind(None::<&[u8]>)
                .execute(conn)
                .await?;
            Ok(())
        })
    }
}
