//! The HTTP routes of the social module, mounted under `/social`.
//!
//! Every route is signed, and the account that acts or reads is always
//! the one that signed. A route answers only about the caller's own graph:
//! whom it follows, who follows it, and how many. An account id in a path
//! names the other end of one of the caller's own follows.

use axum::extract::rejection::PathRejection;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::map_response;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{AccountStanding, AppState, LimitClass, Problem, SignedRequest, limited};
use ws_protocol::AccountId;

use crate::env::Env;
use crate::error::{Code, Failure};
use crate::store::{self, FOLLOWING_LIMIT, Follow, List};
use crate::text;

/// The largest body the module reads: none. No route takes a body, and a
/// body of one byte or more gets 413 before the signature is checked.
pub const BODY_LIMIT_BYTES: usize = 0;

/// `Cache-Control` of every answer of the module. Every answer is about
/// the caller's own graph, so no cache may keep it.
pub const NO_STORE: &str = "no-store";

/// How many accounts a page holds when the request names no `limit`.
pub const DEFAULT_PAGE_LIMIT: u32 = 50;

/// How many accounts a page holds at most.
pub const MAX_PAGE_LIMIT: u32 = 100;

/// What every handler needs besides the app state.
#[derive(Clone)]
struct Shared {
    env: Env,
}

/// The routes.
pub(crate) fn router(env: Env) -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        // Rate limit classes, see the README.
        .routes(limited(
            LimitClass::Follow,
            routes!(put_following, delete_following),
        ))
        .routes(limited(LimitClass::AccountRead, routes!(get_following)))
        .routes(limited(LimitClass::AccountRead, routes!(list_following)))
        .routes(limited(LimitClass::AccountRead, routes!(list_followers)))
        .routes(limited(LimitClass::Follow, routes!(delete_follower)))
        .routes(limited(LimitClass::AccountRead, routes!(get_me)))
        .layer(DefaultBodyLimit::max(BODY_LIMIT_BYTES))
        .layer(map_response(no_store))
        .layer(Extension(Shared { env }))
}

/// The account standing of the app. A missing one is a wiring mistake,
/// and the route fails closed.
fn standing(state: &AppState) -> Result<&dyn AccountStanding, Failure> {
    state
        .account_standing()
        .ok_or(Failure::Internal("the app has no account standing"))
}

async fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(NO_STORE));
    response
}

// Response bodies.

/// Whether the caller follows an account.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct FollowView {
    /// The account, 32 lowercase hex digits.
    #[schema(example = "8f14e45fceea167a5a36dedd4bea2543")]
    pub account: String,
    /// Whether the caller follows it.
    pub following: bool,
}

/// One account in a list.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AccountEntry {
    /// The account, 32 lowercase hex digits.
    #[schema(example = "8f14e45fceea167a5a36dedd4bea2543")]
    pub account: String,
}

/// One page of a list of accounts.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AccountPage {
    /// The accounts of this page, newest follow first.
    pub accounts: Vec<AccountEntry>,
    /// The cursor of the next page, or null on the last page. Pass it as
    /// `cursor` to read on. It is a position in this list of the caller,
    /// so it leads only through the caller's own list, and the other list
    /// refuses it. Treat it as opaque: its format may change.
    pub next_cursor: Option<String>,
}

/// The caller's own counts. Nobody else can read them.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CountsView {
    /// How many accounts the caller follows.
    pub following_count: u32,
    /// How many accounts follow the caller.
    pub follower_count: u64,
    /// How many accounts the caller may follow at most: 5,000.
    pub following_limit: u32,
}

// Parsing.

fn malformed(detail: &'static str) -> Failure {
    Failure::refuse(Code::Malformed, detail)
}

/// The account parameter of a path, as axum extracted it or failed to.
///
/// A handler takes it as a `Result`, so that the extraction itself never
/// refuses a request. A parameter that axum cannot extract, such as one
/// that is not UTF-8 once its percent escapes are decoded, then reaches
/// [`path_account`] and gets the module's `malformed`. That happens in the
/// handler, after the signature check, as for any other malformed id. So a
/// request without a valid signature gets the same 401 whatever its path.
type AccountPath = Result<Path<String>, PathRejection>;

/// The account id of a path: exactly 32 lowercase hex digits.
fn path_account(path: AccountPath) -> Result<AccountId, Failure> {
    let refused = || malformed("An account id is 32 lowercase hex digits.");
    let Ok(Path(text)) = path else {
        return Err(refused());
    };
    text::parse_account(&text).ok_or_else(refused)
}

/// The query of a request, checked to have no name but `allowed`, and
/// each at most once. Returns the value of each allowed name.
fn query<'a, const N: usize>(
    signed: &'a SignedRequest,
    allowed: [&'static [u8]; N],
) -> Result<[Option<&'a [u8]>; N], Failure> {
    let pairs = signed.query_pairs();
    let refused =
        || malformed("The query has a parameter this endpoint does not take, or one twice.");
    // Bounded first: a query with more pairs than names is refused unread.
    if pairs.len() > N {
        return Err(refused());
    }
    let mut values = [None; N];
    for (name, value) in pairs {
        let index = allowed
            .iter()
            .position(|allowed| allowed == name)
            .ok_or_else(refused)?;
        if values[index].replace(value.as_slice()).is_some() {
            return Err(refused());
        }
    }
    Ok(values)
}

/// A page limit: a whole number from 1 to 100 in decimal digits.
fn page_limit(value: Option<&[u8]>) -> Result<u32, Failure> {
    let Some(value) = value else {
        return Ok(DEFAULT_PAGE_LIMIT);
    };
    let refused = || Failure::refuse(Code::InvalidLimit, "limit is a whole number from 1 to 100.");
    if value.is_empty() || value.len() > 3 || !value.iter().all(u8::is_ascii_digit) {
        return Err(refused());
    }
    let limit = value
        .iter()
        .fold(0u32, |limit, digit| limit * 10 + u32::from(digit - b'0'));
    if (1..=MAX_PAGE_LIMIT).contains(&limit) {
        Ok(limit)
    } else {
        Err(refused())
    }
}

// Cursors.
//
// A cursor is a position in the caller's own list of one kind, nothing
// more. It is not bound to the caller and not signed by the module: any
// well-formed cursor of the right list is accepted, one the caller made up
// included, and it leads only through the caller's own list, which the
// caller may read anyway. Positions are per list, so a position tells the
// caller nothing about another account's lists. The README says what a
// position does tell the owner of the list.

/// The first byte of the cursors of each list, so that a cursor of one
/// list is refused by the other.
const fn cursor_tag(list: List) -> u8 {
    match list {
        List::Following => 0x01,
        List::Followers => 0x02,
    }
}

/// The length of a cursor: 18 lowercase hex digits, the list's tag and the
/// position as 8 bytes in big-endian order.
const CURSOR_LEN: usize = 18;

fn encode_cursor(list: List, position: u64) -> String {
    let mut bytes = [0u8; 9];
    bytes[0] = cursor_tag(list);
    bytes[1..].copy_from_slice(&position.to_be_bytes());
    text::hex(&bytes)
}

/// The position of a `cursor` parameter of `list`: the page holds the
/// accounts below it. Refuses a cursor that is not 18 lowercase hex
/// digits, that has the other list's tag, or whose position is 0 or above
/// the largest position the database can hold. A position above the
/// newest follow is accepted and gives the list from the newest follow, as
/// the first page does.
fn decode_cursor(list: List, value: Option<&[u8]>) -> Result<Option<u64>, Failure> {
    let Some(value) = value else {
        return Ok(None);
    };
    let refused = || {
        Failure::refuse(
            Code::InvalidCursor,
            "cursor is malformed, or it is a cursor of the other list.",
        )
    };
    if value.len() != CURSOR_LEN {
        return Err(refused());
    }
    let bytes = text::parse_hex::<9>(value).ok_or_else(refused)?;
    let mut position = [0u8; 8];
    position.copy_from_slice(&bytes[1..]);
    let position = u64::from_be_bytes(position);
    if bytes[0] != cursor_tag(list) || position == 0 || i64::try_from(position).is_err() {
        return Err(refused());
    }
    Ok(Some(position))
}

/// A request that takes no query.
fn no_query(signed: &SignedRequest) -> Result<(), Failure> {
    query(signed, []).map(|[]| ())
}

fn follow_view(account: &AccountId, following: bool) -> FollowView {
    FollowView {
        account: text::hex(account.as_bytes()),
        following,
    }
}

async fn list(
    state: &AppState,
    signed: &SignedRequest,
    list: List,
) -> Result<AccountPage, Failure> {
    let [cursor, limit] = query(signed, [b"cursor", b"limit"])?;
    let limit = page_limit(limit)?;
    let before = decode_cursor(list, cursor)?;
    let account = signed.caller().account();
    let page = store::page(
        state.pool(),
        standing(state)?,
        &account,
        list,
        before,
        limit,
    )
    .await?;
    Ok(AccountPage {
        accounts: page
            .accounts
            .iter()
            .map(|account| AccountEntry {
                account: text::hex(account.as_bytes()),
            })
            .collect(),
        next_cursor: page.next.map(|position| encode_cursor(list, position)),
    })
}

// Handlers.

/// Follow an account.
///
/// The caller follows the account in the path. Idempotent: 201 when the
/// follow began, 200 when the caller already followed it. Any well-formed
/// account id can be followed, whether or not an account has it: this
/// module cannot tell, and the answer is the same either way. A follow of
/// an id that no account has does nothing until an account has it.
/// An account the hub deleted cannot be followed and gets 410
/// `account_deleted`, which tells nothing that the hub's public deletion
/// status does not.
///
/// An account follows at most 5,000 accounts. Following an account the
/// caller already follows succeeds at the limit too.
#[utoipa::path(
    put,
    path = "/following/{account}",
    tag = "social",
    params(("account" = String, Path, description = "The account to follow, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (
            status = 201,
            description = "The caller follows the account now.",
            body = FollowView,
            headers(("Location" = String, description = "The path of this follow.")),
        ),
        (status = 200, description = "The caller already followed the account.", body = FollowView),
        (
            status = 400,
            description = "`malformed`: the account id is not 32 lowercase hex digits, or \
                           the request has a query. Or the signature header does not parse.",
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
            status = 409,
            description = "`following_limit_reached`: the caller already follows 5,000 \
                           accounts.",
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
            description = "`cannot_follow_self`: the account is the caller's own.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn put_following(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    account: AccountPath,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    let followee = path_account(account)?;
    no_query(&signed)?;
    let follower = signed.caller().account();
    if follower == followee {
        return Err(Failure::refuse(
            Code::CannotFollowSelf,
            "An account cannot follow itself.",
        ));
    }
    let view = follow_view(&followee, true);
    Ok(
        match store::follow(
            state.pool(),
            standing(&state)?,
            &follower,
            &followee,
            &shared.env,
        )
        .await?
        {
            Follow::Started => {
                let location =
                    HeaderValue::from_str(&format!("/social/following/{}", view.account))
                        .map_err(|_| Failure::Internal("an account id is not a header value"))?;
                (
                    StatusCode::CREATED,
                    [(header::LOCATION, location)],
                    Json(view),
                )
                    .into_response()
            }
            Follow::Already => (StatusCode::OK, Json(view)).into_response(),
        },
    )
}

/// Stop following an account.
///
/// Idempotent: 204 whether or not the caller followed the account.
#[utoipa::path(
    delete,
    path = "/following/{account}",
    tag = "social",
    params(("account" = String, Path, description = "The account to stop following, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The caller does not follow the account."),
        (
            status = 400,
            description = "`malformed`: the account id is not 32 lowercase hex digits, or \
                           the request has a query. Or the signature header does not parse.",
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
async fn delete_following(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    account: AccountPath,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let followee = path_account(account)?;
    no_query(&signed)?;
    let follower = signed.caller().account();
    store::unfollow(
        state.pool(),
        standing(&state)?,
        &follower,
        &followee,
        &shared.env,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Whether you follow an account.
///
/// The answer says only whether the caller follows the account, never
/// whether the account follows anyone, or whether an account has the id.
#[utoipa::path(
    get,
    path = "/following/{account}",
    tag = "social",
    params(("account" = String, Path, description = "The account, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "Whether the caller follows the account.", body = FollowView),
        (
            status = 400,
            description = "`malformed`: the account id is not 32 lowercase hex digits, or \
                           the request has a query. Or the signature header does not parse.",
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
async fn get_following(
    State(state): State<AppState>,
    account: AccountPath,
    signed: SignedRequest,
) -> Result<Json<FollowView>, Failure> {
    let followee = path_account(account)?;
    no_query(&signed)?;
    let follower = signed.caller().account();
    let following = store::follows(state.pool(), standing(&state)?, &follower, &followee).await?;
    Ok(Json(follow_view(&followee, following)))
}

/// The accounts you follow.
///
/// Only the caller's own list: nobody can read whom another account
/// follows. The order: newest follow first. A follow that ends and begins
/// again counts as new. Nothing else decides the order: no ranking, no
/// suggestions.
///
/// Pages are read with `cursor`. A walk from the first page to the last
/// shows each account at most once, and it shows every follow that existed
/// when the walk began and still exists when the walk reaches its place.
/// A follow that begins after the first page was read is not in the walk.
///
/// A cursor is a position in the caller's own list of this kind. Any
/// well-formed cursor of this list is accepted, also one the caller made
/// up, and it leads only through the caller's own list. A cursor of the
/// other list, or a malformed one, gets `invalid_cursor`. Clients treat a
/// cursor as opaque: its format may change.
#[utoipa::path(
    get,
    path = "/following",
    tag = "social",
    params(
        ("cursor" = Option<String>, Query, description = "A position in the caller's own list, as the `next_cursor` of the page before gives it. Any well-formed cursor of this list is accepted. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many accounts a page holds at most: 1 to 100, by default 50.", minimum = 1, maximum = 100),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page of the accounts the caller follows, newest follow first.", body = AccountPage),
        (
            status = 400,
            description = "`invalid_cursor`: the cursor is malformed, or it is a cursor of \
                           the other list. \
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
async fn list_following(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<AccountPage>, Failure> {
    Ok(Json(list(&state, &signed, List::Following).await?))
}

/// The accounts that follow you.
///
/// Only the caller's own list: nobody can read who follows another
/// account. The order: newest follow first. A follow that ends and begins
/// again counts as new. Nothing else decides the order: no ranking, no
/// suggestions.
///
/// Pages are read with `cursor`. A walk from the first page to the last
/// shows each account at most once, and it shows every follow that existed
/// when the walk began and still exists when the walk reaches its place.
/// A follow that begins after the first page was read is not in the walk.
///
/// A cursor is a position in the caller's own list of this kind. Any
/// well-formed cursor of this list is accepted, also one the caller made
/// up, and it leads only through the caller's own list. A cursor of the
/// other list, or a malformed one, gets `invalid_cursor`. Clients treat a
/// cursor as opaque: its format may change.
#[utoipa::path(
    get,
    path = "/followers",
    tag = "social",
    params(
        ("cursor" = Option<String>, Query, description = "A position in the caller's own list, as the `next_cursor` of the page before gives it. Any well-formed cursor of this list is accepted. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many accounts a page holds at most: 1 to 100, by default 50.", minimum = 1, maximum = 100),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page of the accounts that follow the caller, newest follow first.", body = AccountPage),
        (
            status = 400,
            description = "`invalid_cursor`: the cursor is malformed, or it is a cursor of \
                           the other list. \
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
async fn list_followers(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<AccountPage>, Failure> {
    Ok(Json(list(&state, &signed, List::Followers).await?))
}

/// Remove one of your followers.
///
/// The account in the path stops following the caller. Idempotent: 204
/// whether or not it followed. It may follow again: removing a follower
/// does not block it.
#[utoipa::path(
    delete,
    path = "/followers/{account}",
    tag = "social",
    params(("account" = String, Path, description = "The follower to remove, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The account does not follow the caller."),
        (
            status = 400,
            description = "`malformed`: the account id is not 32 lowercase hex digits, or \
                           the request has a query. Or the signature header does not parse.",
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
async fn delete_follower(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    account: AccountPath,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let follower = path_account(account)?;
    no_query(&signed)?;
    let followee = signed.caller().account();
    store::remove_follower(
        state.pool(),
        standing(&state)?,
        &followee,
        &follower,
        &shared.env,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Your counts.
///
/// How many accounts the caller follows and how many follow it. Only the
/// account itself can read its counts. They are exact.
#[utoipa::path(
    get,
    path = "/me",
    tag = "social",
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The caller's counts.", body = CountsView),
        (
            status = 400,
            description = "`malformed`: the request has a query. Or the signature header does \
                           not parse.",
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
async fn get_me(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<CountsView>, Failure> {
    no_query(&signed)?;
    let counts = store::counts(state.pool(), standing(&state)?, &signed.caller().account()).await?;
    Ok(Json(CountsView {
        following_count: counts.following,
        follower_count: counts.followers,
        following_limit: FOLLOWING_LIMIT,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cursor_round_trips_in_its_own_list_only() {
        for list in [List::Following, List::Followers] {
            let cursor = encode_cursor(list, 4_711);
            assert_eq!(cursor.len(), CURSOR_LEN);
            assert_eq!(
                decode_cursor(list, Some(cursor.as_bytes())).ok(),
                Some(Some(4_711))
            );
        }
        let following = encode_cursor(List::Following, 7);
        assert!(decode_cursor(List::Followers, Some(following.as_bytes())).is_err());
        for bad in [
            "",
            "01",
            "010000000000000000",
            "01800000000000000000",
            "01800000000000000a",
            "01000000000000000A",
            "01ffffffffffffffff",
            "zz0000000000000001",
        ] {
            assert!(
                decode_cursor(List::Following, Some(bad.as_bytes())).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_limit_is_a_number_from_1_to_100() {
        assert_eq!(page_limit(None).ok(), Some(DEFAULT_PAGE_LIMIT));
        for (text, limit) in [("1", 1), ("100", 100), ("050", 50)] {
            assert_eq!(
                page_limit(Some(text.as_bytes())).ok(),
                Some(limit),
                "{text}"
            );
        }
        for bad in [
            "", "0", "101", "999", "1000", "-1", "+1", " 1", "1.0", "ten",
        ] {
            assert!(page_limit(Some(bad.as_bytes())).is_err(), "{bad}");
        }
    }
}
