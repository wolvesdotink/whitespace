//! The HTTP routes of the posts module, mounted under `/posts`.
//!
//! Publishing, deleting and the following feed are signed, and act or read
//! for the account that signed. Reading one post and a creator's posts is
//! not signed: posts are public in version 1 of the protocol, and an
//! unsigned read carries no account or device.
//!
//! No answer carries key standing: neither the device key that signed a
//! post nor the hub media key that signed its record. A viewer must take
//! both from signature-authenticated answers (sections 11 and 15 of
//! docs/protocol/posts.md), which the key directory will give. Until it
//! exists, a viewer cannot complete section 11 from these answers alone.

use axum::extract::rejection::PathRejection;
use axum::extract::{DefaultBodyLimit, Path, RawQuery, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::map_response;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{AppState, FollowGraph, KeyDirectory, Problem, SignedRequest};
use ws_protocol::identity::CanonicalQuery;
use ws_protocol::limits::MAX_ENVELOPE_LEN;
use ws_protocol::post::SignedPost;
use ws_protocol::{AccountId, ContentId};

use crate::env::Env;
use crate::error::{Code, Failure};
use crate::keys::HubMediaKey;
use crate::ordering::Rule;
use crate::store::{self, Outcome, Page, Position, Served};
use crate::text;

/// The largest body the module reads: the JSON of a publication with the
/// largest envelope the protocol allows, in base64url, and room for the
/// member name. Every other route takes no body.
pub const BODY_LIMIT_BYTES: usize = MAX_ENVELOPE_LEN.div_ceil(3) * 4 + 64;

/// `Cache-Control` of every answer of the module. A deleted post must stop
/// being served at once, so no cache may keep one.
pub const NO_STORE: &str = "no-store";

/// How many posts a page holds when the request names no `limit`.
pub const DEFAULT_PAGE_LIMIT: u32 = 20;

/// How many posts a page holds at most.
pub const MAX_PAGE_LIMIT: u32 = 50;

/// What every handler needs besides the app state.
#[derive(Clone)]
struct Shared {
    env: Env,
}

/// The routes.
pub(crate) fn router(env: Env) -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(routes!(put_post, get_post, delete_post))
        .routes(routes!(list_account_posts))
        .routes(routes!(get_feed))
        .layer(DefaultBodyLimit::max(BODY_LIMIT_BYTES))
        .layer(map_response(no_store))
        .layer(Extension(Shared { env }))
}

async fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(NO_STORE));
    response
}

// Bodies.

/// A post to publish.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewPost {
    /// The post envelope the creator's device key signed, structure type
    /// 32 of docs/protocol/posts.md, in base64url without padding.
    pub post: String,
}

/// A published post's id and its publication record.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PublishedView {
    /// The post id, the content id of the envelope: 66 lowercase hex
    /// digits.
    pub post_id: String,
    /// The publication record the hub media key signed, structure type 33,
    /// in base64url without padding. It states when the hub received and
    /// published the post. A retry of the same post gets the same record.
    pub publication: String,
}

/// One post as a viewer verifies it: the envelope and the record, exactly
/// as the hub stores them.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PostView {
    /// The post id, 66 lowercase hex digits.
    pub post_id: String,
    /// The post envelope, in base64url without padding.
    pub post: String,
    /// The publication record, in base64url without padding.
    pub publication: String,
}

/// One page of a creator's posts.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PostPage {
    /// The posts of this page, in the order of `rule`.
    pub posts: Vec<PostView>,
    /// The cursor of the next page, or null on the last page. Treat it as
    /// opaque.
    pub next_cursor: Option<String>,
    /// How the list is sorted.
    pub rule: Rule,
}

/// One page of the following feed.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct FeedPage {
    /// The posts of this page, in the order of `rule`.
    pub posts: Vec<PostView>,
    /// The cursor of the next page, or null at the end of the feed. After
    /// the last new post of a walk that began with `since`, it starts the
    /// walk of the older posts. Treat it as opaque.
    pub next_cursor: Option<String>,
    /// On a page read without `cursor`: the mark to pass as `since` next
    /// time, to get exactly the posts published after this page was read.
    /// Null on a page read with `cursor`. The app keeps it on the phone,
    /// and the hub stores nothing about what an account has seen. Treat it
    /// as opaque.
    pub mark: Option<String>,
    /// True on the page that ends the walk: with `since`, the page with
    /// the last new post, or the first page if there is none; without it,
    /// the last page of the feed.
    pub caught_up: bool,
    /// How the feed is sorted.
    pub rule: Rule,
}

// Parsing.

fn malformed(detail: &'static str) -> Failure {
    Failure::refuse(Code::Malformed, detail)
}

/// A path parameter as axum extracted it or failed to. A handler takes it
/// as a `Result`, so that a parameter axum cannot extract, such as one
/// that is not UTF-8 once decoded, gets the module's own `malformed`, and
/// on a signed route only after the signature check.
type PathParam = Result<Path<String>, PathRejection>;

fn path_post_id(path: PathParam) -> Result<ContentId, Failure> {
    let refused = || malformed("A post id is 66 lowercase hex digits.");
    let Ok(Path(text)) = path else {
        return Err(refused());
    };
    text::parse_post_id(&text).ok_or_else(refused)
}

fn path_account(path: PathParam) -> Result<AccountId, Failure> {
    let refused = || malformed("An account id is 32 lowercase hex digits.");
    let Ok(Path(text)) = path else {
        return Err(refused());
    };
    text::parse_account(&text).ok_or_else(refused)
}

/// The values of the names in `allowed`, from query pairs that have no
/// other name and each name at most once.
fn pick<'a, const N: usize>(
    pairs: &'a [(Vec<u8>, Vec<u8>)],
    allowed: [&'static [u8]; N],
) -> Result<[Option<&'a [u8]>; N], Failure> {
    let refused =
        || malformed("The query has a parameter this endpoint does not take, or one twice.");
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

/// The query of an unsigned request, decoded as a signed request's query
/// is (section 10.4 of docs/protocol/identity.md).
fn unsigned_query(raw: &RawQuery) -> Result<CanonicalQuery, Failure> {
    CanonicalQuery::parse(raw.0.as_deref().unwrap_or_default())
        .map_err(|_| malformed("The query does not parse."))
}

/// A page limit: a whole number from 1 to 50 in decimal digits.
fn page_limit(value: Option<&[u8]>) -> Result<u32, Failure> {
    let Some(value) = value else {
        return Ok(DEFAULT_PAGE_LIMIT);
    };
    let refused = || Failure::refuse(Code::InvalidLimit, "limit is a whole number from 1 to 50.");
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

// Cursors and marks.
//
// A cursor names a place in a list, and a mark a point in the hub's
// sequence of publications, and nothing about who reads them. Any
// well-formed cursor or mark of the right kind is accepted, one the caller
// made up included: it only moves the caller through a list it may read
// anyway. Every cursor and mark an answer carries is one the server
// accepts again: each field is copied from an accepted input, from a post
// the hub served or from the publication counter, all of which lie in the
// accepted range, and no field is computed. A walk that starts at the top
// says so with a flag, not with a made-up place.

/// What a cursor is for. Its first byte, so one kind is refused where
/// another is expected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The `cursor` of a creator's posts.
    Account = 0x01,
    /// The `cursor` of the following feed.
    Feed = 0x02,
    /// The `mark` and `since` of the following feed.
    Mark = 0x03,
}

/// The largest time or sequence number a cursor or mark carries: the
/// largest value of a `bigint` column.
const LARGEST: u64 = i64::MAX.unsigned_abs();

/// A creator's cursor: the kind, the publication time as 8 bytes in
/// big-endian order and the post id, as 84 lowercase hex digits.
const ACCOUNT_CURSOR_BYTES: usize = 1 + 8 + 33;

/// A feed cursor: the kind, a flags byte, the upper and the lower sequence
/// bound, and a place as in a creator's cursor, as 118 lowercase hex
/// digits. Flag 1 says that the lower bound is there, flag 2 that the
/// place is. A field that is not there is all zeros, and no other flag is
/// set, so each cursor has one encoding.
const FEED_CURSOR_BYTES: usize = 1 + 1 + 8 + 8 + 8 + 33;

/// A mark: the kind and a sequence number, as 18 lowercase hex digits.
const MARK_BYTES: usize = 1 + 8;

const HAS_LOWER: u8 = 0x01;
const HAS_POSITION: u8 = 0x02;

/// Where a walk of the feed is: the bounds of the sequence numbers it
/// shows, which it keeps from its first page on, and the last post it
/// served.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FeedCursor {
    /// The highest sequence number the walk shows: the mark of its first
    /// page, or for the walk of older posts, the `since` of the walk of
    /// new posts before it.
    upper: u64,
    /// For a walk of new posts, its `since`: it shows only higher numbers.
    lower: Option<u64>,
    /// The last post served, or `None` before the first.
    position: Option<Position>,
}

fn invalid_cursor() -> Failure {
    Failure::refuse(
        Code::InvalidCursor,
        "The cursor or mark is malformed, or it belongs to another list.",
    )
}

fn put_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_be_bytes());
}

fn put_position(out: &mut Vec<u8>, position: Option<Position>) {
    match position {
        Some(position) => {
            put_u64(out, position.published_at);
            out.extend_from_slice(&position.post_id);
        }
        None => out.extend_from_slice(&[0; 8 + 33]),
    }
}

/// Reads a value up to [`LARGEST`] from 8 bytes in big-endian order.
fn get_u64(bytes: &[u8]) -> Result<u64, Failure> {
    let array: [u8; 8] = bytes.try_into().map_err(|_| invalid_cursor())?;
    let value = u64::from_be_bytes(array);
    if value > LARGEST {
        return Err(invalid_cursor());
    }
    Ok(value)
}

/// Reads a place: a time up to [`LARGEST`] and a post id with a known hash
/// algorithm.
fn get_position(bytes: &[u8]) -> Result<Position, Failure> {
    let published_at = get_u64(&bytes[..8])?;
    let post_id: [u8; 33] = bytes[8..].try_into().map_err(|_| invalid_cursor())?;
    ContentId::from_bytes(&post_id).map_err(|_| invalid_cursor())?;
    Ok(Position {
        published_at,
        post_id,
    })
}

/// The hex digits of `value` as `N` bytes whose first byte is `kind`.
fn get_kind<const N: usize>(kind: Kind, value: &[u8]) -> Result<[u8; N], Failure> {
    let bytes = text::parse_hex::<N>(value).ok_or_else(invalid_cursor)?;
    if bytes[0] != kind as u8 {
        return Err(invalid_cursor());
    }
    Ok(bytes)
}

fn encode_account_cursor(position: Position) -> String {
    let mut out = vec![Kind::Account as u8];
    put_position(&mut out, Some(position));
    text::hex(&out)
}

fn decode_account_cursor(value: Option<&[u8]>) -> Result<Option<Position>, Failure> {
    value
        .map(|value| {
            let bytes = get_kind::<ACCOUNT_CURSOR_BYTES>(Kind::Account, value)?;
            get_position(&bytes[1..])
        })
        .transpose()
}

fn encode_feed_cursor(cursor: FeedCursor) -> String {
    let mut flags = 0;
    if cursor.lower.is_some() {
        flags |= HAS_LOWER;
    }
    if cursor.position.is_some() {
        flags |= HAS_POSITION;
    }
    let mut out = vec![Kind::Feed as u8, flags];
    put_u64(&mut out, cursor.upper);
    put_u64(&mut out, cursor.lower.unwrap_or(0));
    put_position(&mut out, cursor.position);
    text::hex(&out)
}

fn decode_feed_cursor(value: Option<&[u8]>) -> Result<Option<FeedCursor>, Failure> {
    let Some(value) = value else {
        return Ok(None);
    };
    let bytes = get_kind::<FEED_CURSOR_BYTES>(Kind::Feed, value)?;
    let flags = bytes[1];
    if flags & !(HAS_LOWER | HAS_POSITION) != 0 {
        return Err(invalid_cursor());
    }
    let upper = get_u64(&bytes[2..10])?;
    let lower = get_u64(&bytes[10..18])?;
    let place = &bytes[18..];
    let lower = if flags & HAS_LOWER != 0 {
        Some(lower)
    } else if lower == 0 {
        None
    } else {
        return Err(invalid_cursor());
    };
    let position = if flags & HAS_POSITION != 0 {
        Some(get_position(place)?)
    } else if place.iter().all(|b| *b == 0) {
        None
    } else {
        return Err(invalid_cursor());
    };
    Ok(Some(FeedCursor {
        upper,
        lower,
        position,
    }))
}

fn encode_mark(seq: u64) -> String {
    let mut out = vec![Kind::Mark as u8];
    put_u64(&mut out, seq);
    text::hex(&out)
}

fn decode_mark(value: Option<&[u8]>) -> Result<Option<u64>, Failure> {
    value
        .map(|value| {
            let bytes = get_kind::<MARK_BYTES>(Kind::Mark, value)?;
            get_u64(&bytes[1..])
        })
        .transpose()
}

/// The walk a feed request asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FeedWalk {
    /// Where the walk goes on, or `None` at the top.
    position: Option<Position>,
    /// For a walk of new posts, the mark it shows only higher numbers than.
    lower: Option<u64>,
    /// The highest number the walk shows, or `None` for the first page of
    /// a walk, which takes the highest number of its snapshot.
    upper: Option<u64>,
}

/// The walk of a request with `cursor` and `since`. A cursor carries its
/// walk, so `since` goes only with the first page.
fn feed_walk(cursor: Option<FeedCursor>, since: Option<u64>) -> Result<FeedWalk, Failure> {
    match (cursor, since) {
        (Some(_), Some(_)) => Err(malformed(
            "since starts a walk, and a cursor goes on with one: send one of them.",
        )),
        (Some(cursor), None) => Ok(FeedWalk {
            position: cursor.position,
            lower: cursor.lower,
            upper: Some(cursor.upper),
        }),
        (None, since) => Ok(FeedWalk {
            position: None,
            lower: since,
            upper: None,
        }),
    }
}

/// What a feed page links to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FeedLinks {
    next_cursor: Option<FeedCursor>,
    mark: Option<u64>,
    caught_up: bool,
}

/// The links of a page of `walk` whose highest sequence number is `upper`,
/// and whose last post is `next` if more follow:
///
/// - More follow: the next page of the same walk.
/// - A walk of new posts that ends here: caught up, and the next cursor
///   starts the walk of the older posts, from the top, with every number
///   at or below the walk's `since`. The two walks together show every
///   post of the feed up to the new mark once.
/// - Any other walk that ends here: caught up, and no next cursor.
///
/// A page that starts a walk carries the mark, its `upper`, for the next
/// `since`.
fn feed_links(walk: &FeedWalk, upper: u64, next: Option<Position>) -> FeedLinks {
    let next_cursor = match (next, walk.lower) {
        (Some(position), lower) => Some(FeedCursor {
            upper,
            lower,
            position: Some(position),
        }),
        (None, Some(lower)) => Some(FeedCursor {
            upper: lower,
            lower: None,
            position: None,
        }),
        (None, None) => None,
    };
    FeedLinks {
        next_cursor,
        mark: walk.upper.is_none().then_some(upper),
        caught_up: next.is_none(),
    }
}

// Views.

fn post_views(served: &Served) -> Vec<PostView> {
    served
        .posts
        .iter()
        .map(|post| PostView {
            post_id: post.post_id.to_text(),
            post: text::base64(&post.envelope),
            publication: text::base64(&post.record),
        })
        .collect()
}

fn directory(state: &AppState) -> Result<&dyn KeyDirectory, Failure> {
    state
        .key_directory()
        .ok_or(Failure::Internal("the app has no key directory"))
}

fn graph(state: &AppState) -> Result<&dyn FollowGraph, Failure> {
    state
        .follow_graph()
        .ok_or(Failure::Internal("the app has no follow graph"))
}

fn media_key(state: &AppState) -> Result<&HubMediaKey, Failure> {
    state
        .extension::<HubMediaKey>()
        .ok_or(Failure::Internal("the app has no hub media key"))
}

// Handlers.

/// Publish a post.
///
/// The body carries the post envelope the creator's device key signed. The
/// request must be signed by a device key of the post's account, any one,
/// and binds the post id in its path. The hub runs the checks of section
/// 12.1 of docs/protocol/posts.md in this order, and the first that fails
/// decides the answer:
///
/// 1. The path, the query (none) and the body.
/// 2. The post id in the path against the content id of the envelope's
///    raw bytes: `post_id_mismatch`.
/// 3. The envelope layout.
/// 4. Steps 4 to 11 of section 11 with the hub's own receipt time, its
///    record of the signing key's standing and the hub clock:
///    `wrong_signer`, `wrong_structure_type`, `unsupported_algorithm`,
///    `bad_signature`, the payload's parse errors, `wrong_account`, then
///    `media_not_supported` for a post that names a media manifest, then
///    `not_yet_valid`.
/// 5. A post id that was deleted: `post_deleted`. One that was published:
///    200 with the first record, whose times never change.
/// 6. The publish rule for every text block, in block order, with the
///    block's index in `block`, then `too_long` for all text together.
///
/// The hub then records the receipt and publication time, both the hub
/// clock's reading, and signs the publication record with the hub media
/// key in the same step.
///
/// Posts with images are refused with `media_not_supported` for now: the
/// hub side of the storage protocol does not exist yet.
#[utoipa::path(
    put,
    path = "/{post_id}",
    tag = "posts",
    params(("post_id" = String, Path, description = "The post id, 66 lowercase hex digits: the content id of the envelope in the body.")),
    request_body(content = NewPost, description = "The signed post envelope."),
    security(("whitespace_signature" = [])),
    responses(
        (
            status = 201,
            description = "The hub published the post now.",
            body = PublishedView,
            headers(("Location" = String, description = "The path of the post.")),
        ),
        (status = 200, description = "The hub had published the post before. The answer has the first record.", body = PublishedView),
        (
            status = 400,
            description = "`malformed`: the path, the query or the body does not parse, or the \
                           post breaks the format, with the block's index from 0 in `block` when \
                           one block does. `post_id_mismatch`: the path names another \
                           post id than the envelope's. `over_limit`, `unknown_version`, \
                           `unknown_critical_extension`, `unsupported_algorithm`, \
                           `wrong_structure_type`: the envelope or post. Or the signature header \
                           does not parse.",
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
            status = 403,
            description = "`wrong_signer`: the hub has no record of the post's signing key, the \
                           key is not a device key of the request's account, or its revocation \
                           is recorded at or before the receipt time. `bad_signature`: the post's \
                           signature does not verify. `wrong_account`: the post names another \
                           account than the request.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 409,
            description = "`post_deleted`: the post id was deleted and is never published again.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The body is larger than the largest post envelope in base64url.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 422,
            description = "`not_yet_valid`: created at is more than 300 seconds after the hub \
                           clock. `media_not_supported`: the post names a media manifest, which \
                           the hub does not publish yet. `unsupported_block`, \
                           `invalid_characters`, `not_normalized`, `invalid_format`, \
                           `cluster_too_long`: a text block breaks the publish rule, with the \
                           block's index from 0 in `block`. `too_long`: the text blocks together \
                           have more than 5000 grapheme clusters.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn put_post(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    post_id: PathParam,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    let post_id = path_post_id(post_id)?;
    pick(signed.query_pairs(), [])?;
    let body: NewPost = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body is not a JSON object with only a post member."))?;
    let envelope = text::parse_base64(&body.post)
        .ok_or_else(|| malformed("post is not base64url without padding."))?;
    if ContentId::of(&envelope) != post_id {
        return Err(Failure::refuse(
            Code::PostIdMismatch,
            "The post id in the path is not the content id of the envelope.",
        ));
    }
    let post = SignedPost::from_bytes(&envelope).map_err(Failure::protocol)?;
    let outcome = store::publish(
        state.pool(),
        directory(&state)?,
        media_key(&state)?,
        &signed.caller(),
        &signed.signed_parts(),
        &post,
        &shared.env,
    )
    .await?;
    let view = |record: &[u8]| PublishedView {
        post_id: post_id.to_text(),
        publication: text::base64(record),
    };
    Ok(match outcome {
        Outcome::Published(record) => {
            let location = HeaderValue::from_str(&format!("/posts/{}", post_id.to_text()))
                .map_err(|_| Failure::Internal("a post id is not a header value"))?;
            (
                StatusCode::CREATED,
                [(header::LOCATION, location)],
                Json(view(&record)),
            )
                .into_response()
        }
        Outcome::Existing(record) => (StatusCode::OK, Json(view(&record))).into_response(),
    })
}

/// Read a post.
///
/// The exact post envelope and its publication record. The answer holds no
/// key standing: a viewer takes the standing of the post's device key and
/// of the hub media key from signature-authenticated answers, as section 11
/// of docs/protocol/posts.md requires, which the key directory will give.
/// A post id the hub never published, one that was deleted, and one whose
/// signing key was revoked at or before its receipt time all get the same
/// 404.
#[utoipa::path(
    get,
    path = "/{post_id}",
    tag = "posts",
    params(("post_id" = String, Path, description = "The post id, 66 lowercase hex digits.")),
    responses(
        (status = 200, description = "The post and its record.", body = PostView),
        (
            status = 400,
            description = "`malformed`: the post id is not 66 lowercase hex digits with a known \
                           hash algorithm, or the request has a query.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`post_not_found`: the hub serves no post with this id.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn get_post(
    State(state): State<AppState>,
    post_id: PathParam,
    query: RawQuery,
) -> Result<Json<PostView>, Failure> {
    let post_id = path_post_id(post_id)?;
    pick(unsigned_query(&query)?.pairs(), [])?;
    let served = store::read(state.pool(), directory(&state)?, &post_id)
        .await?
        .ok_or_else(|| {
            Failure::refuse(Code::PostNotFound, "The hub serves no post with this id.")
        })?;
    let view = post_views(&served)
        .into_iter()
        .next()
        .ok_or(Failure::Internal("a read served no post"))?;
    Ok(Json(view))
}

/// Refuses a body on a signed route that takes none.
fn no_body(body: &[u8]) -> Result<(), Failure> {
    if body.is_empty() {
        Ok(())
    } else {
        Err(malformed("This route takes no body."))
    }
}

/// Delete a post.
///
/// The caller deletes one of its own posts. The request is signed by a
/// device key of the account, binds the post id in its path, and is
/// accepted only if the post's publication record names the caller's
/// account (section 5.3 of docs/protocol/posts.md). Idempotent: 204 also
/// when the post was deleted before. The hub never publishes the post id
/// again. A post id the hub never published, and a post of another
/// account, get the same 404.
#[utoipa::path(
    delete,
    path = "/{post_id}",
    tag = "posts",
    params(("post_id" = String, Path, description = "The post id, 66 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The post is deleted."),
        (
            status = 400,
            description = "`malformed`: the post id is not 66 lowercase hex digits with a known \
                           hash algorithm, or the request has a query or a body. Or the \
                           signature header does not parse.",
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
            description = "`post_not_found`: no post of the caller has this id.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn delete_post(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    post_id: PathParam,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let post_id = path_post_id(post_id)?;
    pick(signed.query_pairs(), [])?;
    no_body(signed.body())?;
    store::delete(
        state.pool(),
        &signed.caller().account(),
        &post_id,
        &shared.env,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// A creator's posts.
///
/// The posts of one account, newest first by the hub's publication time,
/// and by post id, larger first, among posts of the same second. Nothing
/// else decides the order. The answer names the rule in `rule`.
///
/// Pages are read with `cursor`. A walk shows each post at most once and
/// never skips a post that existed when the walk began and still exists
/// when the walk reaches its place. A page holds `limit` posts unless the
/// list ends, also when the hub withholds posts in between, and the
/// cursor names only a post the hub served. No answer says how many posts an account has, and the same
/// answer comes for an account without posts and for an id no account has.
#[utoipa::path(
    get,
    path = "/by-account/{account}",
    tag = "posts",
    params(
        ("account" = String, Path, description = "The account, 32 lowercase hex digits."),
        ("cursor" = Option<String>, Query, description = "A place in the list, as the `next_cursor` of the page before gives it. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many posts a page holds at most: 1 to 50, by default 20.", minimum = 1, maximum = 50),
    ),
    responses(
        (status = 200, description = "One page of the account's posts, newest first.", body = PostPage),
        (
            status = 400,
            description = "`malformed`: the account id is not 32 lowercase hex digits, or the \
                           query has another parameter, or one twice. `invalid_cursor`: the \
                           cursor is malformed or belongs to another list. `invalid_limit`: the \
                           limit is not a whole number from 1 to 50.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn list_account_posts(
    State(state): State<AppState>,
    account: PathParam,
    query: RawQuery,
) -> Result<Json<PostPage>, Failure> {
    let account = path_account(account)?;
    let query = unsigned_query(&query)?;
    let [cursor, limit] = pick(query.pairs(), [b"cursor", b"limit"])?;
    let before = decode_account_cursor(cursor)?;
    let limit = page_limit(limit)?;
    let page =
        store::account_page(state.pool(), directory(&state)?, &account, before, limit).await?;
    Ok(Json(PostPage {
        posts: post_views(&page.served),
        next_cursor: page.next.map(encode_account_cursor),
        rule: Rule::NewestFirst,
    }))
}

/// Your following feed.
///
/// The posts of the accounts the caller follows, strictly newest first by
/// the hub's publication time, and by post id, larger first, among posts
/// of the same second. Nothing is inserted: no recommendation, no paid
/// placement. The caller's own posts are not in it. The answer names the
/// rule in `rule`.
///
/// A page read without `cursor` starts a walk and carries a `mark`. Pages
/// are then read with `cursor`, as for a creator's posts. A walk shows
/// only posts published before its first page was read: a post published
/// during the walk is in the next refresh instead.
///
/// To refresh, the app passes the `mark` it kept as `since`. That walk
/// holds exactly the posts of followed accounts published after the mark,
/// newest first by the same rule, wherever they land in that order: also
/// a post of the same second with a smaller post id, and a post whose
/// publication read the clock earlier but committed later. The page with
/// the last of them has `caught_up` true, and its `next_cursor` starts the
/// walk of the older posts, all posts published up to the mark, from the
/// top. The two walks together show every post of the feed once, so the
/// app can show the new posts, then a marker, then the older posts. The
/// new mark comes with the first page of the walk of new posts. Without
/// `since`, `caught_up` is true at the end of the feed. The hub stores
/// nothing about what the caller has seen.
///
/// Following or unfollowing an account changes the pages read after it.
/// The posts an account published before the mark, followed after it, are
/// not new: they are in the walk of the older posts.
#[utoipa::path(
    get,
    path = "/feed",
    tag = "posts",
    params(
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before. Without it, a new walk from the newest posts."),
        ("since" = Option<String>, Query, description = "The `mark` of an earlier first page. The walk then holds the posts published after it. Only without `cursor`."),
        ("limit" = Option<u32>, Query, description = "How many posts a page holds at most: 1 to 50, by default 20.", minimum = 1, maximum = 50),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page of the feed, newest first.", body = FeedPage),
        (
            status = 400,
            description = "`malformed`: the query has another parameter, or one twice, or both \
                           `cursor` and `since`, or the request has a body. `invalid_cursor`: the cursor or the mark is \
                           malformed or of another kind. `invalid_limit`: the limit is not a \
                           whole number from 1 to 50. Or the signature header does not parse.",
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
            status = 413,
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn get_feed(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<FeedPage>, Failure> {
    let [cursor, since, limit] = pick(signed.query_pairs(), [b"cursor", b"since", b"limit"])?;
    no_body(signed.body())?;
    let cursor = decode_feed_cursor(cursor)?;
    let since = decode_mark(since)?;
    let limit = page_limit(limit)?;
    let walk = feed_walk(cursor, since)?;
    let (page, upper): (Page, u64) = store::feed_page(
        state.pool(),
        directory(&state)?,
        graph(&state)?,
        &signed.caller().account(),
        store::FeedBounds {
            before: walk.position,
            seq_above: walk.lower.unwrap_or(0),
            seq_at_most: walk.upper,
        },
        limit,
    )
    .await?;
    let links = feed_links(&walk, upper, page.next);
    Ok(Json(FeedPage {
        posts: post_views(&page.served),
        next_cursor: links.next_cursor.map(encode_feed_cursor),
        mark: links.mark.map(encode_mark),
        caught_up: links.caught_up,
        rule: Rule::NewestFirst,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn position(at: u64, fill: u8) -> Position {
        let mut post_id = [fill; 33];
        post_id[0] = 0x01;
        Position {
            published_at: at,
            post_id,
        }
    }

    #[test]
    fn a_cursor_round_trips_in_its_own_kind_only() {
        let at = position(1_800_000_000, 0x42);
        let account = encode_account_cursor(at);
        assert_eq!(account.len(), 2 * ACCOUNT_CURSOR_BYTES);
        assert_eq!(
            decode_account_cursor(Some(account.as_bytes())).ok(),
            Some(Some(at))
        );
        let walk = FeedCursor {
            upper: 9,
            lower: Some(4),
            position: Some(at),
        };
        let feed = encode_feed_cursor(walk);
        assert_eq!(feed.len(), 2 * FEED_CURSOR_BYTES);
        assert_eq!(
            decode_feed_cursor(Some(feed.as_bytes())).ok(),
            Some(Some(walk))
        );
        let mark = encode_mark(7);
        assert_eq!(mark.len(), 2 * MARK_BYTES);
        assert_eq!(decode_mark(Some(mark.as_bytes())).ok(), Some(Some(7)));
        for (text, kind) in [(&account, 1), (&feed, 2), (&mark, 3)] {
            assert_eq!(
                decode_account_cursor(Some(text.as_bytes())).is_ok(),
                kind == 1
            );
            assert_eq!(decode_feed_cursor(Some(text.as_bytes())).is_ok(), kind == 2);
            assert_eq!(decode_mark(Some(text.as_bytes())).is_ok(), kind == 3);
        }
    }

    #[test]
    fn a_malformed_cursor_is_refused() {
        let at = position(5, 0xab);
        let feed = encode_feed_cursor(FeedCursor {
            upper: 9,
            lower: None,
            position: Some(at),
        });
        let mut bad_algorithm = at;
        bad_algorithm.post_id[0] = 0x02;
        let too_late = Position {
            published_at: u64::MAX,
            ..at
        };
        let unknown_flag = format!("{}{:02x}{}", &feed[..2], 0x06, &feed[4..]);
        let lower_without_flag = format!("{}{:016x}{}", &feed[..20], 1, &feed[36..]);
        let place_without_flag = encode_feed_cursor(FeedCursor {
            upper: 9,
            lower: None,
            position: None,
        })
        .replace(&"0".repeat(82), &format!("{:0>82}", "1"));
        for bad in [
            String::new(),
            feed.to_uppercase(),
            feed[..116].to_owned(),
            format!("{feed}00"),
            encode_feed_cursor(FeedCursor {
                upper: 9,
                lower: None,
                position: Some(bad_algorithm),
            }),
            encode_feed_cursor(FeedCursor {
                upper: 9,
                lower: None,
                position: Some(too_late),
            }),
            encode_feed_cursor(FeedCursor {
                upper: u64::MAX,
                lower: None,
                position: None,
            }),
            encode_feed_cursor(FeedCursor {
                upper: 1,
                lower: Some(LARGEST + 1),
                position: None,
            }),
            unknown_flag,
            lower_without_flag,
            place_without_flag,
        ] {
            assert!(decode_feed_cursor(Some(bad.as_bytes())).is_err(), "{bad}");
        }
        assert!(decode_mark(Some(encode_mark(LARGEST + 1).as_bytes())).is_err());
        assert!(decode_account_cursor(Some(encode_account_cursor(too_late).as_bytes())).is_err());
    }

    #[test]
    fn since_goes_with_the_first_page_only() {
        let cursor = FeedCursor {
            upper: 3,
            lower: None,
            position: None,
        };
        assert!(feed_walk(Some(cursor), Some(1)).is_err());
        assert_eq!(
            feed_walk(None, Some(1)).ok(),
            Some(FeedWalk {
                position: None,
                lower: Some(1),
                upper: None,
            })
        );
    }

    #[test]
    fn the_walk_of_new_posts_leads_on_to_the_older_ones() {
        let at = position(5, 0x42);
        let new = feed_walk(None, Some(4)).unwrap_or_else(|_| panic!("walk"));
        // More new posts follow.
        let links = feed_links(&new, 9, Some(at));
        assert_eq!(links.mark, Some(9));
        assert!(!links.caught_up);
        assert_eq!(
            links.next_cursor,
            Some(FeedCursor {
                upper: 9,
                lower: Some(4),
                position: Some(at),
            })
        );
        // The last new post: the older posts follow, from the top.
        let links = feed_links(&new, 9, None);
        assert!(links.caught_up);
        assert_eq!(
            links.next_cursor,
            Some(FeedCursor {
                upper: 4,
                lower: None,
                position: None,
            })
        );
        // The older walk ends at the end of the feed.
        let older = feed_walk(links.next_cursor, None).unwrap_or_else(|_| panic!("walk"));
        let links = feed_links(&older, 4, None);
        assert_eq!(links.mark, None);
        assert!(links.caught_up);
        assert_eq!(links.next_cursor, None);
    }

    mod accepted_again {
        use proptest::prelude::*;

        use super::*;

        /// A time or sequence number in the accepted range, with its edges
        /// often.
        fn value() -> impl Strategy<Value = u64> {
            prop_oneof![
                Just(0),
                Just(1),
                Just(LARGEST - 1),
                Just(LARGEST),
                0..=LARGEST,
            ]
        }

        /// A place a cursor may name: any accepted time, and a post id
        /// with a known hash algorithm and any digest, all ones included.
        fn place() -> impl Strategy<Value = Position> {
            let digest = prop_oneof![Just([0xff; 32]), Just([0; 32]), any::<[u8; 32]>()];
            (value(), digest).prop_map(|(published_at, digest)| {
                let mut post_id = [0u8; 33];
                post_id[0] = 0x01;
                post_id[1..].copy_from_slice(&digest);
                Position {
                    published_at,
                    post_id,
                }
            })
        }

        fn feed_cursor() -> impl Strategy<Value = FeedCursor> {
            (
                value(),
                proptest::option::of(value()),
                proptest::option::of(place()),
            )
                .prop_map(|(upper, lower, position)| FeedCursor {
                    upper,
                    lower,
                    position,
                })
        }

        #[track_caller]
        fn accepted_feed_cursor(text: &str) -> FeedCursor {
            decode_feed_cursor(Some(text.as_bytes()))
                .ok()
                .flatten()
                .unwrap_or_else(|| panic!("refused: {text}"))
        }

        proptest! {
            #![proptest_config(ProptestConfig::with_cases(2000))]

            /// For any accepted `cursor`, `since` and `limit`, and any page
            /// the store can answer with, every cursor and mark in the
            /// answer is accepted again.
            #[test]
            fn every_cursor_and_mark_of_an_answer_is_accepted_again(
                cursor in proptest::option::of(feed_cursor()),
                since in proptest::option::of(value()),
                limit in 1u32..=MAX_PAGE_LIMIT,
                snapshot in value(),
                next in proptest::option::of(place()),
            ) {
                // The request as the client sends it, and as the server
                // reads it.
                let cursor = cursor.map(|c| accepted_feed_cursor(&encode_feed_cursor(c)));
                let since = since.map(|s| {
                    decode_mark(Some(encode_mark(s).as_bytes()))
                        .ok()
                        .flatten()
                        .unwrap_or_else(|| panic!("mark refused"))
                });
                let limit = page_limit(Some(limit.to_string().as_bytes()))
                    .unwrap_or_else(|_| panic!("limit refused"));
                prop_assert!((1..=MAX_PAGE_LIMIT).contains(&limit));
                let Ok(walk) = feed_walk(cursor, since) else {
                    prop_assert!(cursor.is_some() && since.is_some());
                    return Ok(());
                };
                // The store takes the snapshot's number on a first page,
                // and `next` is the last post it served.
                let upper = walk.upper.unwrap_or(snapshot);
                let links = feed_links(&walk, upper, next);
                if let Some(next_cursor) = links.next_cursor {
                    let text = encode_feed_cursor(next_cursor);
                    prop_assert_eq!(accepted_feed_cursor(&text), next_cursor);
                }
                if let Some(mark) = links.mark {
                    let text = encode_mark(mark);
                    prop_assert_eq!(decode_mark(Some(text.as_bytes())).ok(), Some(Some(mark)));
                }
                // A creator's list: the cursor names the last post served.
                if let Some(next) = next {
                    let text = encode_account_cursor(next);
                    prop_assert_eq!(
                        decode_account_cursor(Some(text.as_bytes())).ok(),
                        Some(Some(next))
                    );
                }
            }

            /// A cursor has one encoding: whatever the server accepts, it
            /// writes back as it was.
            #[test]
            fn an_accepted_cursor_is_written_back_as_it_came(
                cursor in feed_cursor(),
                flip in 0usize..FEED_CURSOR_BYTES * 8,
            ) {
                let mut bytes = text::parse_hex::<FEED_CURSOR_BYTES>(
                    encode_feed_cursor(cursor).as_bytes(),
                )
                .unwrap_or_else(|| panic!("hex"));
                bytes[flip / 8] ^= 1 << (flip % 8);
                let changed = text::hex(&bytes);
                if let Ok(Some(decoded)) = decode_feed_cursor(Some(changed.as_bytes())) {
                    prop_assert_eq!(encode_feed_cursor(decoded), changed);
                }
            }
        }
    }

    #[test]
    fn a_limit_is_a_number_from_1_to_50() {
        assert_eq!(page_limit(None).ok(), Some(DEFAULT_PAGE_LIMIT));
        for (text, limit) in [("1", 1), ("50", 50), ("020", 20)] {
            assert_eq!(page_limit(Some(text.as_bytes())).ok(), Some(limit));
        }
        for bad in ["", "0", "51", "100", "-1", " 1", "ten"] {
            assert!(page_limit(Some(bad.as_bytes())).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_body_limit_fits_the_largest_envelope() {
        let largest = text::base64(&vec![0u8; MAX_ENVELOPE_LEN]);
        let body = serde_json::to_vec(&NewPost { post: largest }).unwrap_or_default();
        assert!(body.len() <= BODY_LIMIT_BYTES, "{}", body.len());
    }
}
