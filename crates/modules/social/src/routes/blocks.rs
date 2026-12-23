//! The routes of the blocks of the caller, or of an organisation it acts for.

use axum::extract::State;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use ws_core::{ActingRole, AppState, Problem, SignedRequest, reading_account};

use super::{AccountPage, AccountPath, BlockView, Shared, list, path_account, query, standing};
use crate::error::Failure;
use crate::store::{self, Block, List};
use crate::text;

/// Whether you block an account.
///
/// The answer says only whether the caller blocks the account, never
/// whether the account blocks anyone, or whether an account has the id.
#[utoipa::path(
    get,
    path = "/blocks/{account}",
    tag = "social",
    params(
        ("account" = String, Path, description = "The account, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "The id of the organisation to act for, 32 lowercase hex digits. Its admins and owners block for it."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "Whether the caller blocks the account.", body = BlockView),
        (
            status = 400,
            description = "`malformed`: the account id is not 32 lowercase hex digits, or \
                           the request has another query. Or the signature header does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`organisation_not_found`: the caller is no admin or owner of an \
                           organisation with this id that has a voice key.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 410,
            description = "`account_deleted`: the hub deleted the caller's account.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The request has a body. No route of this module takes one.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
pub(super) async fn get_block(
    State(state): State<AppState>,
    account: AccountPath,
    signed: SignedRequest,
) -> Result<Json<BlockView>, Failure> {
    let blocked = path_account(account)?;
    query(&signed, [b"organisation"])?;
    let blocker = reading_account(&state, &signed, ActingRole::Admin).await?;
    let is_blocked = store::blocks(state.pool(), standing(&state)?, &blocker, &blocked).await?;
    Ok(Json(BlockView {
        account: text::hex(blocked.as_bytes()),
        blocked: is_blocked,
    }))
}

/// Block an account.
///
/// The caller blocks the account in the path. From then on neither
/// follows the other, and the blocked account cannot follow the caller
/// until the block is lifted. If either side followed the other, the
/// block ends both follows.
///
/// Idempotent: 201 when the block began, 200 when the caller already
/// blocked it. Any well-formed account id can be blocked, whether or not
/// an account has it.
#[utoipa::path(
    put,
    path = "/blocks/{account}",
    tag = "social",
    params(
        ("account" = String, Path, description = "The account to block, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "The id of the organisation to act for, 32 lowercase hex digits. Its admins and owners block for it."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (
            status = 201,
            description = "The caller blocks the account now.",
            body = BlockView,
            headers(("Location" = String, description = "The path of this block.")),
        ),
        (status = 200, description = "The caller already blocked the account.", body = BlockView),
        (
            status = 400,
            description = "`malformed`: the account id is not 32 lowercase hex digits, or \
                           the request has another query. Or the signature header does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`organisation_not_found`: the caller is no admin or owner of an \
                           organisation with this id that has a voice key.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 409,
            description = "`block_limit_reached`: the caller already has 5,000 blocks.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 410,
            description = "`account_deleted`: the hub deleted the caller's account or the \
                           account in the path.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The request has a body. No route of this module takes one.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 422,
            description = "`cannot_block_self`: the account is the caller's own.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
pub(super) async fn put_block(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    account: AccountPath,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    let blocked = path_account(account)?;
    query(&signed, [b"organisation"])?;
    let view = BlockView {
        account: text::hex(blocked.as_bytes()),
        blocked: true,
    };
    Ok(
        match store::block(&state, standing(&state)?, &signed, &blocked, &shared.env).await? {
            Block::Started => {
                let location =
                    HeaderValue::from_str(&format!("/social/blocks/{}", view.account))
                        .map_err(|_| Failure::Internal("an account id is not a header value"))?;
                (
                    StatusCode::CREATED,
                    [(header::LOCATION, location)],
                    Json(view),
                )
                    .into_response()
            }
            Block::Already => (StatusCode::OK, Json(view)).into_response(),
        },
    )
}

/// Lift a block.
///
/// Idempotent: 204 whether or not the caller blocked the account.
/// Lifting a block restores no follow.
#[utoipa::path(
    delete,
    path = "/blocks/{account}",
    tag = "social",
    params(
        ("account" = String, Path, description = "The account to unblock, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "The id of the organisation to act for, 32 lowercase hex digits. Its admins and owners block for it."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The caller does not block the account."),
        (
            status = 400,
            description = "`malformed`: the account id is not 32 lowercase hex digits, or \
                           the request has another query. Or the signature header does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`organisation_not_found`: the caller is no admin or owner of an \
                           organisation with this id that has a voice key.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 410,
            description = "`account_deleted`: the hub deleted the caller's account.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The request has a body. No route of this module takes one.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
pub(super) async fn delete_block(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    account: AccountPath,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let blocked = path_account(account)?;
    query(&signed, [b"organisation"])?;
    store::unblock(&state, standing(&state)?, &signed, &blocked, &shared.env).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Your blocks.
///
/// Only the caller's own list, or that of an organisation the caller is an
/// admin or owner of: nobody can read whom another account blocks. The order: newest block first. Nothing else decides the order.
///
/// Pages are read with `cursor`. A cursor of another list, or a
/// malformed one, gets `invalid_cursor`.
#[utoipa::path(
    get,
    path = "/blocks",
    tag = "social",
    params(
        ("cursor" = Option<String>, Query, description = "A position in the caller's blocks, as the `next_cursor` of the page before gives it. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many accounts a page holds at most: 1 to 100, by default 50.", minimum = 1, maximum = 100),
        ("organisation" = Option<String>, Query, description = "The id of the organisation to act for, 32 lowercase hex digits. Its admins and owners block for it."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page of the accounts the caller blocks, newest block first.", body = AccountPage),
        (
            status = 400,
            description = "`invalid_cursor`: the cursor is malformed, or it is a cursor of \
                           another list. \
                           `invalid_limit`: the limit is not a whole number from 1 to 100. \
                           `malformed`: the query has another parameter, or one twice. Or \
                           the signature header does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`organisation_not_found`: the caller is no admin or owner of an \
                           organisation with this id that has a voice key.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 410,
            description = "`account_deleted`: the hub deleted the caller's account.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The request has a body. No route of this module takes one.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
pub(super) async fn list_blocks(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<AccountPage>, Failure> {
    let names: [&[u8]; 3] = [b"cursor", b"limit", b"organisation"];
    let [cursor, limit, _] = query(&signed, names)?;
    let account = reading_account(&state, &signed, ActingRole::Admin).await?;
    let page = list(&state, [cursor, limit], &account, List::Blocks).await?;
    Ok(Json(page))
}
