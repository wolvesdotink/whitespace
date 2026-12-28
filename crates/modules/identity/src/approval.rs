//! The routes for the boxes through which a device that is signed in lets a
//! new one in, section 22 of `docs/protocol/identity.md`, with every query on
//! their table.
//!
//! No request here is signed: the hub does not learn who approves whom.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool};
use utoipa::ToSchema;
use ws_core::{AppState, Problem};
use ws_protocol::limits::{
    APPROVAL_LIFETIME_SECS, MAX_APPROVAL_ANSWER_LEN, MAX_APPROVAL_OFFER_LEN,
};

use crate::env::Env;
use crate::error::{Code, Failure, Place};
use crate::routes::{Shared, envelope, json, malformed};
use crate::store::{begin, hub_clock, peek_hub_clock, to_db};
use crate::text;

/// The most messages in a box: an offer, a nonce and an answer.
const MESSAGES: u8 = 3;

const NAME: &str = "The name of the box, 64 lowercase hex digits.";

/// One message for the other device.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewApprovalMessage {
    /// The message, in base64url without padding: at most 4096 bytes for the
    /// first of a box, and 12288 for each later one.
    pub message: String,
}

/// What lies in a box.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ApprovalBoxView {
    /// Every message so far in its order, each in base64url without padding.
    pub messages: Vec<String>,
}

/// Put a message into the box of an approval.
///
/// A new device and one that is signed in find the same box, whose name both
/// know from a QR code (section 22 of the identity protocol). The first
/// message makes the box, which then lasts 600 seconds. Each place takes one
/// message and never another, also after somebody emptied the box: so whoever
/// photographed the code cannot put something else into the place of what one
/// of the two devices sent.
///
/// Not signed: the hub does not learn whose devices these are.
#[utoipa::path(
    put,
    path = "/approval-boxes/{name}/messages/{number}",
    tag = "identity",
    params(
        ("name" = String, Path, description = NAME),
        ("number" = u8, Path, description = "The place of the message, from 1 to 3."),
    ),
    request_body = NewApprovalMessage,
    responses(
        (status = 201, description = "The message lies in the box."),
        (status = 200, description = "The same message already lay there."),
        (
            status = 400,
            description = "`malformed`: the name, the number or the body does not parse. \
                           `over_limit`: the message is too long.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`approval_not_found`: no such box is open, or the message before \
                           this one is missing.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 409,
            description = "`approval_used`: another message had this place.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
pub(crate) async fn put_approval_message(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    Path((name, number)): Path<(String, String)>,
    body: Bytes,
) -> Result<StatusCode, Problem> {
    let name = box_name(&name)?;
    let number = number
        .parse()
        .ok()
        .filter(|number| (1..=MESSAGES).contains(number))
        .ok_or_else(|| malformed("A box has the places 1 to 3."))?;
    let new: NewApprovalMessage = json(&body)?;
    let message = envelope(&new.message, "message")?;
    let most = match number {
        1 => MAX_APPROVAL_OFFER_LEN,
        _ => MAX_APPROVAL_ANSWER_LEN,
    };
    if message.len() > most {
        let detail = "The message is longer than its place takes.";
        return Err(Failure::refuse(Code::OverLimit, Place::Content, detail).into());
    }
    let new = put(state.pool(), &name, number, &message, &shared.env).await?;
    Ok(if new {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    })
}

/// Read the box of an approval.
///
/// Each of the two devices asks again until the other one's message is there.
///
/// Not signed: the hub does not learn whose devices these are. The messages
/// are sealed under a key from the QR code, but for the nonce of the second
/// place, which says nothing.
#[utoipa::path(
    get,
    path = "/approval-boxes/{name}",
    tag = "identity",
    params(("name" = String, Path, description = NAME)),
    responses(
        (status = 200, description = "The messages.", body = ApprovalBoxView),
        (
            status = 400,
            description = "`malformed`: the name does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`approval_not_found`: the box does not exist yet, was emptied or \
                           expired.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
pub(crate) async fn read_approval_box(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    Path(name): Path<String>,
) -> Result<Json<ApprovalBoxView>, Problem> {
    let name = box_name(&name)?;
    let mut conn = state.pool().acquire().await.map_err(Failure::from)?;
    let messages = messages(&mut conn, &name, &shared.env).await?;
    let messages = messages.ok_or_else(not_found)?;
    Ok(Json(ApprovalBoxView {
        messages: messages
            .iter()
            .map(|message| text::base64(message))
            .collect(),
    }))
}

/// Empty the box of an approval.
///
/// The device that read the last message does it, or one that gives up. The
/// name stays taken until the box would have expired. A box that does not
/// exist gets the same answer.
///
/// Not signed: the hub does not learn whose devices these are.
#[utoipa::path(
    delete,
    path = "/approval-boxes/{name}",
    tag = "identity",
    params(("name" = String, Path, description = NAME)),
    responses(
        (status = 204, description = "No message lies in the box."),
        (
            status = 400,
            description = "`malformed`: the name does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
pub(crate) async fn empty_approval_box(
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<StatusCode, Problem> {
    let name = box_name(&name)?;
    sqlx::query("UPDATE identity.approval_boxes SET messages = '{}' WHERE name = $1")
        .bind(&name[..])
        .execute(state.pool())
        .await
        .map_err(Failure::from)?;
    Ok(StatusCode::NO_CONTENT)
}

fn box_name(text: &str) -> Result<[u8; 32], Failure> {
    text::parse_key_id(text)
        .map(|name| *name.as_bytes())
        .ok_or_else(|| malformed("The name of a box is 64 lowercase hex digits."))
}

fn not_found() -> Failure {
    let detail = "No open box has this name, or the message before this one is missing.";
    Failure::refuse(Code::ApprovalNotFound, Place::Content, detail)
}

/// The messages of an open box, and `None` for one that was emptied.
async fn messages(
    conn: &mut PgConnection,
    name: &[u8; 32],
    env: &Env,
) -> Result<Option<Vec<Vec<u8>>>, Failure> {
    let now = peek_hub_clock(conn, env).await?;
    let messages = sqlx::query_scalar(
        "SELECT messages FROM identity.approval_boxes
         WHERE name = $1 AND expires_at > $2 AND messages <> '{}'",
    )
    .bind(&name[..])
    .bind(to_db(now.as_secs())?);
    Ok(messages.fetch_optional(conn).await?)
}

/// Puts `message` into place `number`, and returns whether it is new there.
async fn put(
    pool: &PgPool,
    name: &[u8; 32],
    number: u8,
    message: &[u8],
    env: &Env,
) -> Result<bool, Failure> {
    let mut tx = begin(pool).await?;
    let now = to_db(hub_clock(&mut tx, env).await?.as_secs())?;
    // A box that expired but still lies there keeps its name, too.
    let written = if number == 1 {
        sqlx::query(
            "INSERT INTO identity.approval_boxes (name, messages, expires_at)
             VALUES ($1, ARRAY[$2], $3) ON CONFLICT DO NOTHING",
        )
        .bind(&name[..])
        .bind(message)
        .bind(now.saturating_add(to_db(APPROVAL_LIFETIME_SECS)?))
    } else {
        sqlx::query(
            "UPDATE identity.approval_boxes SET messages = array_append(messages, $2)
             WHERE name = $1 AND expires_at > $3 AND cardinality(messages) = $4 - 1",
        )
        .bind(&name[..])
        .bind(message)
        .bind(now)
        .bind(i32::from(number))
    };
    let written = written.execute(&mut *tx).await?.rows_affected() == 1;
    if !written {
        let open = messages(&mut tx, name, env).await?;
        let there = open.as_ref().and_then(|m| m.get(usize::from(number) - 1));
        match there {
            Some(there) if there == message => {}
            None if number > 1 => return Err(not_found()),
            _ => {
                let detail = "Another message had this place.";
                return Err(Failure::refuse(Code::ApprovalUsed, Place::Content, detail));
            }
        }
    }
    tx.commit().await?;
    Ok(written)
}

/// Deletes the boxes that expired, which ends their names. The device that
/// shows a code counts the time itself and takes no later offer.
pub(crate) async fn delete_expired(pool: &PgPool, env: &Env) -> Result<(), Failure> {
    let clock = peek_hub_clock(&mut *pool.acquire().await?, env).await?;
    sqlx::query("DELETE FROM identity.approval_boxes WHERE expires_at <= $1")
        .bind(to_db(clock.as_secs())?)
        .execute(pool)
        .await?;
    Ok(())
}
