//! The HTTP routes of the social module, mounted under `/social`.
//!
//! Every route is signed, and the account that acts or reads is the one that
//! signed, or for its blocks and the likes of its posts an organisation the
//! signer acts for ([`ws_core::acting_account`]). A route answers only about the caller's own graph:
//! whom it follows, who follows it, and how many. An account id in a path
//! names the other end of one of the caller's own follows, or a page whose
//! members ask how many follow it. The routes of
//! likes answer only about the caller's own likes, and about the likes of
//! the caller's own posts and stories.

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
use ws_core::{
    AccountStanding, ActingRole, AppState, LimitClass, PageKind, Problem, PublishedPosts,
    SignedRequest, limited, reading_account,
};
use ws_protocol::{AccountId, ContentId};

use crate::env::Env;
use crate::error::{Code, Failure};
use crate::store::{self, FOLLOWING_LIMIT, Follow, List, Page, Work};
use crate::text;

mod blocks;
mod story_likes;

pub use story_likes::{LikedStories, StoryLikeView, StoryLikersPage};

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
        .routes(limited(LimitClass::AccountRead, routes!(get_page)))
        .routes(limited(LimitClass::AccountRead, routes!(blocks::get_block)))
        .routes(limited(
            LimitClass::Block,
            routes!(blocks::put_block, blocks::delete_block),
        ))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(blocks::list_blocks),
        ))
        .routes(limited(LimitClass::Like, routes!(put_like, delete_like)))
        .routes(limited(LimitClass::AccountRead, routes!(get_likes)))
        .routes(limited(LimitClass::AccountRead, routes!(list_likers)))
        .routes(limited(
            LimitClass::Like,
            routes!(story_likes::put_story_like, story_likes::delete_story_like),
        ))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(story_likes::list_liked_stories),
        ))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(story_likes::list_story_likers),
        ))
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

/// The published posts of the app. A missing source is a wiring mistake,
/// and the route fails closed.
fn published_posts(state: &AppState) -> Result<&dyn PublishedPosts, Failure> {
    state.published_posts().ok_or(Failure::Internal(
        "the app has no source of published posts",
    ))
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
    /// What the id is of, in the list of what the caller follows only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<PageKind>,
}

/// One page of a list of accounts.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AccountPage {
    /// The accounts of this page, newest first.
    pub accounts: Vec<AccountEntry>,
    /// The cursor of the next page, or null on the last page. Pass it as
    /// `cursor` to read on. It is a position in this list of the caller,
    /// so it leads only through the caller's own list, and another list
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

/// How many follow an organisation or a project, for its members.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PageView {
    /// The id of the organisation or project, 32 lowercase hex digits.
    #[schema(example = "8f14e45fceea167a5a36dedd4bea2543")]
    pub page: String,
    /// How many accounts follow it.
    pub follower_count: u64,
}

/// Whether the caller blocks an account.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BlockView {
    /// The account, 32 lowercase hex digits.
    #[schema(example = "8f14e45fceea167a5a36dedd4bea2543")]
    pub account: String,
    /// Whether the caller blocks it.
    pub blocked: bool,
}

/// Whether the caller likes a post.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct LikeView {
    /// The post id, 66 lowercase hex digits.
    #[schema(example = "01a3c5e7f9a3c5e7f9a3c5e7f9a3c5e7f9a3c5e7f9a3c5e7f9a3c5e7f9a3c5e7f9")]
    pub post_id: String,
    /// Whether the caller likes it.
    pub liked: bool,
}

/// Whether the caller likes each post it asked about.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct LikesView {
    /// One entry per post id of the request, in the request's order.
    pub likes: Vec<LikeView>,
}

/// The likes of one of the caller's posts: the total and one page of the
/// accounts that like it. Nobody but the post's author can read it. The
/// members of an organisation read the total of its posts, and nobody reads
/// who likes them.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct LikersPage {
    /// The post id, 66 lowercase hex digits.
    #[schema(example = "01a3c5e7f9a3c5e7f9a3c5e7f9a3c5e7f9a3c5e7f9a3c5e7f9a3c5e7f9a3c5e7f9")]
    pub post_id: String,
    /// How many accounts like the post. Until the hub has removed the
    /// likes of a deleted account, it still counts them, and the list
    /// leaves them out.
    pub total: u64,
    /// The accounts of this page, newest like first.
    pub accounts: Vec<AccountEntry>,
    /// The cursor of the next page, or null on the last page. Pass it as
    /// `cursor` to read on. It is a position in the post's list of likes,
    /// so it leads only through the likes of a post the caller wrote.
    /// Treat it as opaque: its format may change.
    pub next_cursor: Option<String>,
}

/// How many post ids `GET /social/post-likes` takes at most: a page of the
/// feed or of a creator's posts, which hold at most 50.
pub const MAX_LIKE_QUERY: usize = 50;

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

/// The post id parameter of a path, as axum extracted it or failed to. See
/// [`AccountPath`] for why it is a `Result`.
type PostPath = Result<Path<String>, PathRejection>;

/// The post id of a path: the text form of a content id, 66 lowercase hex
/// digits.
fn path_post(path: PostPath) -> Result<ContentId, Failure> {
    path_content(path).ok_or_else(|| malformed("A post id is 66 lowercase hex digits."))
}

fn path_content(path: PostPath) -> Option<ContentId> {
    let Path(text) = path.ok()?;
    text::parse_post_id(text.as_bytes())
}

/// The `post_ids` parameter: 1 to [`MAX_LIKE_QUERY`] post ids, separated
/// by commas.
fn post_ids(value: Option<&[u8]>) -> Result<Vec<ContentId>, Failure> {
    let refused = || {
        malformed("post_ids is 1 to 50 post ids of 66 lowercase hex digits, separated by commas.")
    };
    let value = value.ok_or_else(refused)?;
    // Every id has 66 digits, so 50 ids and their commas take 50 * 67 - 1
    // bytes and 51 take more. The length alone caps the count, and a
    // longer value is refused unread.
    if value.len() > MAX_LIKE_QUERY * 67 - 1 {
        return Err(refused());
    }
    value
        .split(|&byte| byte == b',')
        .map(|id| text::parse_post_id(id).ok_or_else(refused))
        .collect()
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
//
// A cursor of the likes of a post is a position in that post's list of
// likes. It is accepted only on a post the caller wrote, so it too leads
// only through a list the caller may read.

/// The first byte of the cursors of each list, so that a cursor of one
/// list is refused by the others.
const fn cursor_tag(list: Cursor) -> u8 {
    match list {
        Cursor::OfAccount(List::Following) => 0x01,
        Cursor::OfAccount(List::Followers) => 0x02,
        Cursor::Likes => 0x03,
        Cursor::OfAccount(List::Blocks) => 0x04,
    }
}

/// The list a cursor leads through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cursor {
    /// One of the caller's own lists.
    OfAccount(List),
    /// The likes of a post of the caller.
    Likes,
}

/// The length of a cursor: 18 lowercase hex digits, the list's tag and the
/// position as 8 bytes in big-endian order.
const CURSOR_LEN: usize = 18;

fn encode_cursor(list: Cursor, position: u64) -> String {
    let mut bytes = [0u8; 9];
    bytes[0] = cursor_tag(list);
    bytes[1..].copy_from_slice(&position.to_be_bytes());
    text::hex(&bytes)
}

/// The position of a `cursor` parameter of `list`: the page holds the
/// accounts below it. Refuses a cursor that is not 18 lowercase hex
/// digits, that has another list's tag, or whose position is 0 or above
/// the largest position the database can hold. A position above the
/// newest entry is accepted and gives the list from the newest entry, as
/// the first page does.
fn decode_cursor(list: Cursor, value: Option<&[u8]>) -> Result<Option<u64>, Failure> {
    let Some(value) = value else {
        return Ok(None);
    };
    let refused = || {
        Failure::refuse(
            Code::InvalidCursor,
            "cursor is malformed, or it is a cursor of another list.",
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
    [cursor, limit]: [Option<&[u8]>; 2],
    account: &AccountId,
    list: List,
) -> Result<AccountPage, Failure> {
    let limit = page_limit(limit)?;
    let before = decode_cursor(Cursor::OfAccount(list), cursor)?;
    let page = store::page(
        state.pool(),
        standing(state)?,
        &state.pages(),
        account,
        list,
        before,
        limit,
    )
    .await?;
    Ok(AccountPage {
        accounts: entries(&page, list == List::Following),
        next_cursor: page
            .next
            .map(|position| encode_cursor(Cursor::OfAccount(list), position)),
    })
}

fn entries(page: &Page, followed: bool) -> Vec<AccountEntry> {
    page.accounts
        .iter()
        .map(|(account, kind)| AccountEntry {
            account: text::hex(account.as_bytes()),
            kind: followed.then_some(*kind),
        })
        .collect()
}

// Handlers.

/// Follow a person, an organisation or a project.
///
/// The caller follows the id in the path. Idempotent: 201 when the follow
/// began, 200 when the caller already followed it. An organisation or a
/// project can be followed while its page is public. Otherwise it gets the
/// same 404 as an id that nothing has, also from its own members and from
/// those who followed it before. While voices are not open on the hub, no
/// organisation can be followed.
///
/// A follow stays when its page stops being public, is left out of every
/// answer, and shows again with the page. It ends with the organisation or
/// project. An account the hub deleted cannot be followed and gets 410
/// `account_deleted`, which tells nothing that the hub's public deletion
/// status does not. One a moderator's decision closed gets the same.
///
/// An account follows at most 5,000 accounts. Following an account the
/// caller already follows succeeds at the limit too.
#[utoipa::path(
    put,
    path = "/following/{account}",
    tag = "social",
    params(("account" = String, Path, description = "The account, organisation or project to follow, 32 lowercase hex digits.")),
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
            status = 404,
            description = "`page_not_found`: no person, public organisation or public \
                           project has this id.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 409,
            description = "`following_limit_reached`: the caller already follows 5,000 \
                           accounts. \
                           `follow_not_allowed`: a block between the two accounts prevents \
                           the follow.",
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
            &state.open_pages(),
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
/// whether the account follows anyone, or whether an account has the id. It
/// is false for a page that is not public.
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
    let following = store::follows(
        state.pool(),
        standing(&state)?,
        &state.pages(),
        &follower,
        &followee,
    )
    .await?;
    Ok(Json(follow_view(&followee, following)))
}

/// The accounts, organisations and projects you follow.
///
/// Each with its kind. A page that is not public is left out.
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
    let page = query(&signed, [b"cursor", b"limit"])?;
    let account = signed.caller().account();
    Ok(Json(list(&state, page, &account, List::Following).await?))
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
    let page = query(&signed, [b"cursor", b"limit"])?;
    let account = signed.caller().account();
    Ok(Json(list(&state, page, &account, List::Followers).await?))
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
/// account itself can read its counts. They are exact, and count no page that
/// is not public.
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
    let counts = store::counts(
        state.pool(),
        standing(&state)?,
        &state.pages(),
        &signed.caller().account(),
    )
    .await?;
    Ok(Json(CountsView {
        following_count: counts.following,
        follower_count: counts.followers,
        following_limit: FOLLOWING_LIMIT,
    }))
}

/// How many follow an organisation or a project of yours.
///
/// Every member reads the number, in any role, also while the page is not
/// public, and nobody reads who follows. For anyone else the answer is the
/// same 404 as for an id that nothing has.
#[utoipa::path(
    get,
    path = "/pages/{page}",
    tag = "social",
    params(
        ("page" = String, Path, description = "The id of the organisation or project, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "The id of an organisation that is a member of the project, 32 lowercase hex digits. The caller is an owner or admin of the organisation, else 404 `organisation_not_found`."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "How many follow the page.", body = PageView),
        (
            status = 400,
            description = "`malformed`: the id is not 32 lowercase hex digits, or the request \
                           has a query. Or the signature header does not parse.",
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
            description = "`page_not_found`: the caller belongs to no organisation or project \
                           with this id. `organisation_not_found`: the caller is no owner or \
                           admin of an organisation with this id.",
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
async fn get_page(
    State(state): State<AppState>,
    page: AccountPath,
    signed: SignedRequest,
) -> Result<Json<PageView>, Failure> {
    let page = path_account(page)?;
    query(&signed, [b"organisation"])?;
    let member = reading_account(&state, &signed, ActingRole::Admin).await?;
    let follower_count = store::page_followers(
        state.pool(),
        standing(&state)?,
        &state.open_pages(),
        &member,
        &page,
    )
    .await?;
    Ok(Json(PageView {
        page: text::hex(page.as_bytes()),
        follower_count,
    }))
}

// Likes of posts.

/// The 404 of the likes routes, see `store::likes_page`.
const POST_NOT_FOUND: &str = "`post_not_found`: the hub never published the post, deleted it, \
                              or deleted or closed its account.";

/// Like a post.
///
/// The caller likes the post in the path. Idempotent: 200 whether the like
/// is new or the caller liked the post before, so a retry after a lost
/// answer gets the same answer. Any account may like a post the hub
/// publishes, its author too. A like is a statement to the post's author:
/// only the author sees who liked, and only the liker sees its own like.
/// It publishes no event.
#[utoipa::path(
    put,
    path = "/post-likes/{post_id}",
    tag = "social",
    params(("post_id" = String, Path, description = "The post to like, 66 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The caller likes the post.", body = LikeView),
        (
            status = 400,
            description = "`malformed`: the post id is not 66 lowercase hex digits, or the \
                           request has a query. Or the signature header does not parse.",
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
            description = POST_NOT_FOUND,
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 409,
            description = "`like_not_allowed`: a block between the caller and the post's \
                           account prevents the like.",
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
async fn put_like(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    post: PostPath,
    signed: SignedRequest,
) -> Result<Json<LikeView>, Failure> {
    let post_id = path_post(post)?;
    no_query(&signed)?;
    let liker = signed.caller().account();
    store::like(
        state.pool(),
        standing(&state)?,
        Work::Post(published_posts(&state)?),
        &liker,
        &post_id,
        &shared.env,
    )
    .await?;
    Ok(Json(LikeView {
        post_id: post_id.to_text(),
        liked: true,
    }))
}

/// Take back a like.
///
/// Idempotent: 204 whether or not the caller liked the post, and whether
/// or not the post exists.
#[utoipa::path(
    delete,
    path = "/post-likes/{post_id}",
    tag = "social",
    params(("post_id" = String, Path, description = "The post, 66 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The caller does not like the post."),
        (
            status = 400,
            description = "`malformed`: the post id is not 66 lowercase hex digits, or the \
                           request has a query. Or the signature header does not parse.",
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
async fn delete_like(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    post: PostPath,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let post_id = path_post(post)?;
    no_query(&signed)?;
    let liker = signed.caller().account();
    store::unlike(
        state.pool(),
        standing(&state)?,
        false,
        &liker,
        &post_id,
        &shared.env,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Whether you like posts.
///
/// For each post id of `post_ids`, whether the caller likes it: one
/// request for a page of the feed or of a creator's posts. The answer
/// tells nothing about anyone else's likes, and nothing about whether a
/// post exists: a post the hub does not publish is not liked.
#[utoipa::path(
    get,
    path = "/post-likes",
    tag = "social",
    params(
        ("post_ids" = String, Query, description = "1 to 50 post ids, each 66 lowercase hex digits, separated by commas."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "Whether the caller likes each post, in the order of the request.", body = LikesView),
        (
            status = 400,
            description = "`malformed`: `post_ids` is missing, holds no post id, more than 50, \
                           or one that is not 66 lowercase hex digits, or the query has \
                           another parameter, or one twice. Or the signature header does not \
                           parse.",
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
async fn get_likes(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<LikesView>, Failure> {
    let [ids] = query(&signed, [b"post_ids"])?;
    let post_ids = post_ids(ids)?;
    let liker = signed.caller().account();
    let liked = store::liked(
        state.pool(),
        standing(&state)?,
        published_posts(&state)?,
        &liker,
        &post_ids,
    )
    .await?;
    Ok(Json(LikesView {
        likes: post_ids
            .iter()
            .zip(liked)
            .map(|(post, liked)| LikeView {
                post_id: post.to_text(),
                liked,
            })
            .collect(),
    }))
}

/// Who likes your post.
///
/// The total and one page of the accounts that like a post the caller
/// wrote. Nobody else can read them: for any other post the answer is the
/// same 404 as for a post that does not exist. The order: newest like
/// first. A like that is taken back and given again counts as new.
/// Nothing else decides the order. For a post of an organisation, its
/// members read the total, and nobody reads who likes it.
///
/// Pages are read with `cursor` as in the caller's lists of follows: a
/// walk shows each account at most once, and shows every like that existed
/// when the walk began and still exists when the walk reaches its place.
/// A cursor of another list, or a malformed one, gets `invalid_cursor`.
#[utoipa::path(
    get,
    path = "/post-likes/{post_id}/likers",
    tag = "social",
    params(
        ("post_id" = String, Path, description = "A post of the caller, 66 lowercase hex digits."),
        ("cursor" = Option<String>, Query, description = "A position in the post's list of likes, as the `next_cursor` of the page before gives it. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many accounts a page holds at most: 1 to 100, by default 50.", minimum = 1, maximum = 100),
        ("organisation" = Option<String>, Query, description = "The id of the organisation whose post it is, 32 lowercase hex digits, and no other parameter. Every member reads the total, and `accounts` is empty."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The total and one page of the accounts that like the post, newest like first.", body = LikersPage),
        (
            status = 400,
            description = "`invalid_cursor`: the cursor is malformed, or it is a cursor of \
                           another list. \
                           `invalid_limit`: the limit is not a whole number from 1 to 100. \
                           `malformed`: the post id is not 66 lowercase hex digits, or the \
                           query has another parameter, or one twice. Or the signature \
                           header does not parse.",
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
            description = "`post_not_found`: the hub never published the post, deleted it, or \
                           published it for another account than the caller. \
                           `organisation_not_found`: the caller belongs to no organisation with \
                           this id that has a voice key.",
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
async fn list_likers(
    State(state): State<AppState>,
    post: PostPath,
    signed: SignedRequest,
) -> Result<Json<LikersPage>, Failure> {
    let post_id = path_post(post)?;
    let posts = Work::Post(published_posts(&state)?);
    let (total, accounts, next_cursor) = read_likers(&state, &signed, posts, &post_id).await?;
    Ok(Json(LikersPage {
        post_id: post_id.to_text(),
        total,
        accounts,
        next_cursor,
    }))
}

/// The total and one page of the accounts that like `id`, by the query of the
/// request, and the cursor of the next page. For an organisation the total
/// alone.
async fn read_likers(
    state: &AppState,
    signed: &SignedRequest,
    work: Work<'_>,
    id: &ContentId,
) -> Result<(u64, Vec<AccountEntry>, Option<String>), Failure> {
    let (pool, accounts) = (state.pool(), standing(state)?);
    if signed.query_values(b"organisation").next().is_some() {
        query(signed, [b"organisation"])?;
        let author = reading_account(state, signed, ActingRole::Member).await?;
        let asks = (&author, &signed.caller().account());
        let total = store::likes_total(pool, accounts, work, asks, id).await?;
        return Ok((total, Vec::new(), None));
    }
    let [cursor, limit] = query(signed, [b"cursor", b"limit"])?;
    let limit = page_limit(limit)?;
    let before = decode_cursor(Cursor::Likes, cursor)?;
    let author = signed.caller().account();
    let likes = store::likes_page(pool, accounts, work, &author, id, before, limit).await?;
    let next = likes.page.next;
    let next = next.map(|position| encode_cursor(Cursor::Likes, position));
    Ok((likes.total, entries(&likes.page, false), next))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cursor_round_trips_in_its_own_list_only() {
        let lists = [
            Cursor::OfAccount(List::Following),
            Cursor::OfAccount(List::Followers),
            Cursor::Likes,
            Cursor::OfAccount(List::Blocks),
        ];
        for list in lists {
            let cursor = encode_cursor(list, 4_711);
            assert_eq!(cursor.len(), CURSOR_LEN);
            assert_eq!(
                decode_cursor(list, Some(cursor.as_bytes())).ok(),
                Some(Some(4_711))
            );
        }
        for (from, to) in lists.iter().flat_map(|a| lists.iter().map(move |b| (a, b))) {
            let cursor = encode_cursor(*from, 7);
            assert_eq!(
                decode_cursor(*to, Some(cursor.as_bytes())).is_ok(),
                from == to,
                "{from:?} in {to:?}"
            );
        }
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
                decode_cursor(Cursor::OfAccount(List::Following), Some(bad.as_bytes())).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn post_ids_are_1_to_50_ids_separated_by_commas() {
        let ids: Vec<String> = (0..51u8).map(|n| ContentId::of(&[n]).to_text()).collect();
        let joined = |n: usize| ids[..n].join(",");
        for n in [1, 2, 50] {
            assert_eq!(
                post_ids(Some(joined(n).as_bytes()))
                    .ok()
                    .map(|ids| ids.len()),
                Some(n)
            );
        }
        let one = &ids[0];
        for bad in [
            String::new(),
            joined(51),
            format!("{one},"),
            format!(",{one}"),
            format!("{one},,{one}"),
            one.to_uppercase(),
            one[..64].to_owned(),
            format!("02{}", &one[2..]),
            format!("{one} "),
        ] {
            assert!(post_ids(Some(bad.as_bytes())).is_err(), "{bad}");
        }
        assert!(post_ids(None).is_err());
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
