//! The HTTP routes of the posts module, mounted under `/posts`.
//!
//! Publishing, deleting and the following feed are signed, and act or read
//! for the account that signed. Reading one post, a creator's posts and
//! the hub media keys is not signed: posts are public in version 1 of the
//! protocol, and an unsigned read carries no account or device.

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
use crate::store::{self, Bounds, Outcome, Page, Position, Served};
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
        .routes(routes!(list_media_keys))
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

/// What kind of key a key standing is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum KeyRole {
    /// A device key of an account, which signs posts.
    Device,
    /// A hub media key, which signs publication records.
    HubMedia,
}

/// The standing of one key, as the hub records it: the answer a viewer
/// needs at the signer lookups of section 11 of docs/protocol/posts.md.
/// The hub supplies these answers until the key directory document exists.
/// They are not signed: a viewer pins the hub media keys it trusts, and
/// takes a device key's standing from the hub.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct KeyView {
    /// The key id, 64 lowercase hex digits.
    pub key_id: String,
    /// What the key is.
    pub role: KeyRole,
    /// For a device key, the account it acts for, 32 lowercase hex digits.
    /// Null for a hub media key.
    pub account: Option<String>,
    /// The encoded verifying key, in base64url without padding.
    pub key: String,
    /// When the hub recorded the key's revocation, in seconds since the
    /// Unix epoch, or null if it recorded none.
    pub revoked_at: Option<u64>,
}

/// One post with the key standings a viewer needs to verify it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PostRead {
    /// The post id, 66 lowercase hex digits.
    pub post_id: String,
    /// The post envelope, in base64url without padding.
    pub post: String,
    /// The publication record, in base64url without padding.
    pub publication: String,
    /// The standing of the device key that signed the post and of the hub
    /// media key that signed the record.
    pub keys: Vec<KeyView>,
}

/// One page of a creator's posts.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PostPage {
    /// The posts of this page, in the order of `rule`.
    pub posts: Vec<PostView>,
    /// The standing of every key that signed a post or record of this
    /// page, each once.
    pub keys: Vec<KeyView>,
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
    /// The standing of every key that signed a post or record of this
    /// page, each once.
    pub keys: Vec<KeyView>,
    /// The cursor of the next page, older posts, or null at the end of the
    /// feed. Treat it as opaque.
    pub next_cursor: Option<String>,
    /// The place of the first post of this page, or null for an empty
    /// page. The app keeps the mark of the newest post it showed, on the
    /// phone, and passes it as `since` next time. The hub stores nothing
    /// about what an account has seen.
    pub mark: Option<String>,
    /// True when no newer post than `since` is left below this page, or,
    /// without `since`, when the feed ends here. With `since`, the
    /// `next_cursor` of the page that catches up leads on to the posts at
    /// and below the mark, which the app showed before.
    pub caught_up: bool,
    /// How the feed is sorted.
    pub rule: Rule,
}

/// A hub media key and its standing.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MediaKeyView {
    /// The key id, 64 lowercase hex digits.
    pub key_id: String,
    /// The encoded verifying key, in base64url without padding.
    pub key: String,
    /// Whether the hub signs new records with this key.
    pub current: bool,
    /// When the hub recorded the key's revocation, or null if it recorded
    /// none. A viewer refuses every record of a revoked key.
    pub revoked_at: Option<u64>,
}

/// The hub media keys.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MediaKeysView {
    /// The current key and every earlier key that signed a record the hub
    /// still stores, oldest first.
    pub keys: Vec<MediaKeyView>,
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

// Cursors.
//
// A cursor is a place in the order of the rule, the publication time and
// the post id of a post, and nothing more. It names no account and counts
// nothing, so it tells nobody how many posts came before. Any well-formed
// cursor of the right kind is accepted, one the caller made up included:
// it only moves the caller through a list it may read anyway.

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

/// A cursor: the kind, the publication time as 8 bytes in big-endian
/// order and the post id, as 84 lowercase hex digits.
const CURSOR_BYTES: usize = 1 + 8 + 33;

fn encode_cursor(kind: Kind, position: Position) -> String {
    let mut bytes = [0u8; CURSOR_BYTES];
    bytes[0] = kind as u8;
    bytes[1..9].copy_from_slice(&position.published_at.to_be_bytes());
    bytes[9..].copy_from_slice(&position.post_id);
    text::hex(&bytes)
}

fn decode_cursor(kind: Kind, value: Option<&[u8]>) -> Result<Option<Position>, Failure> {
    let Some(value) = value else {
        return Ok(None);
    };
    let refused = || {
        Failure::refuse(
            Code::InvalidCursor,
            "The cursor is malformed, or it belongs to another list.",
        )
    };
    let bytes = text::parse_hex::<CURSOR_BYTES>(value).ok_or_else(refused)?;
    let mut time = [0u8; 8];
    time.copy_from_slice(&bytes[1..9]);
    let published_at = u64::from_be_bytes(time);
    let mut post_id = [0u8; 33];
    post_id.copy_from_slice(&bytes[9..]);
    if bytes[0] != kind as u8
        || i64::try_from(published_at).is_err()
        || ContentId::from_bytes(&post_id).is_err()
    {
        return Err(refused());
    }
    Ok(Some(Position {
        published_at,
        post_id,
    }))
}

/// The place just above `position`, so that a page below it starts with
/// the post at `position`. The post id's digest grows by one. Only if the
/// digest is all ones does the time grow instead, with the smallest digest.
fn just_above(position: Position) -> Position {
    let mut next = position;
    for byte in next.post_id[1..].iter_mut().rev() {
        let (value, carry) = byte.overflowing_add(1);
        *byte = value;
        if !carry {
            return next;
        }
    }
    Position {
        published_at: position.published_at.saturating_add(1),
        post_id: {
            let mut smallest = [0u8; 33];
            smallest[0] = position.post_id[0];
            smallest
        },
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

fn key_views(served: &Served) -> Vec<KeyView> {
    let devices = served.devices.iter().map(|(key_id, record)| KeyView {
        key_id: text::hex(key_id.as_bytes()),
        role: KeyRole::Device,
        account: Some(text::hex(record.account.as_bytes())),
        key: text::base64(&record.key),
        revoked_at: record.revoked_at.map(|at| at.as_secs()),
    });
    let media = served.media.iter().map(|key| KeyView {
        key_id: text::hex(key.key_id.as_bytes()),
        role: KeyRole::HubMedia,
        account: None,
        key: text::base64(&key.verifying_key),
        revoked_at: None,
    });
    devices.chain(media).collect()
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
                           post breaks the format. `post_id_mismatch`: the path names another \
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
/// The exact post envelope, its publication record and the key standings
/// a viewer needs to verify both by section 11 of docs/protocol/posts.md:
/// the device key that signed the post and the hub media key that signed
/// the record. A post id the hub never published, one that was deleted,
/// and one whose signing key was revoked at or before its receipt time all
/// get the same 404.
#[utoipa::path(
    get,
    path = "/{post_id}",
    tag = "posts",
    params(("post_id" = String, Path, description = "The post id, 66 lowercase hex digits.")),
    responses(
        (status = 200, description = "The post, its record and the key standings.", body = PostRead),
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
) -> Result<Json<PostRead>, Failure> {
    let post_id = path_post_id(post_id)?;
    pick(unsigned_query(&query)?.pairs(), [])?;
    let served = store::read(state.pool(), directory(&state)?, &post_id)
        .await?
        .ok_or_else(|| {
            Failure::refuse(Code::PostNotFound, "The hub serves no post with this id.")
        })?;
    let keys = key_views(&served);
    let mut posts = post_views(&served).into_iter();
    let view = posts
        .next()
        .ok_or(Failure::Internal("a read served no post"))?;
    Ok(Json(PostRead {
        post_id: view.post_id,
        post: view.post,
        publication: view.publication,
        keys,
    }))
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
/// when the walk reaches its place. A page can hold fewer posts than
/// `limit` while more follow, when the hub may not serve a post it
/// selected. No answer says how many posts an account has, and the same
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
    let before = decode_cursor(Kind::Account, cursor)?;
    let limit = page_limit(limit)?;
    let page =
        store::account_page(state.pool(), directory(&state)?, &account, before, limit).await?;
    Ok(Json(PostPage {
        posts: post_views(&page.served),
        keys: key_views(&page.served),
        next_cursor: page.next.map(|next| encode_cursor(Kind::Account, next)),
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
/// Pages are read with `cursor`, as for a creator's posts. To learn where
/// the new posts end, the app keeps the `mark` of the first post it showed
/// last time, on the phone, and passes it as `since`: pages then hold only
/// posts above the mark, and the page that reaches it has `caught_up`
/// true. Its `next_cursor` leads on to the posts at and below the mark.
/// Without `since`, `caught_up` is true at the end of the feed. The hub
/// stores nothing about what the caller has seen.
///
/// Following or unfollowing an account changes the pages read after it.
#[utoipa::path(
    get,
    path = "/feed",
    tag = "posts",
    params(
        ("cursor" = Option<String>, Query, description = "A place in the feed, as the `next_cursor` of the page before gives it. Without it, the newest posts."),
        ("since" = Option<String>, Query, description = "A `mark` of an earlier page. Pages then end where the posts reach it."),
        ("limit" = Option<u32>, Query, description = "How many posts a page holds at most: 1 to 50, by default 20.", minimum = 1, maximum = 50),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page of the feed, newest first.", body = FeedPage),
        (
            status = 400,
            description = "`malformed`: the query has another parameter, or one twice, or the \
                           request has a body. `invalid_cursor`: the cursor or the mark is \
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
    let before = decode_cursor(Kind::Feed, cursor)?;
    let since = decode_cursor(Kind::Mark, since)?;
    let limit = page_limit(limit)?;
    // A mark at or below the cursor is behind the walk already.
    let since = since.filter(|mark| before.is_none_or(|before| *mark < before));
    let bounds = Bounds {
        before,
        after: since,
    };
    let page: Page = store::feed_page(
        state.pool(),
        directory(&state)?,
        graph(&state)?,
        &signed.caller().account(),
        bounds,
        limit,
    )
    .await?;
    let (next_cursor, caught_up) = match (page.next, since) {
        (Some(next), _) => (Some(encode_cursor(Kind::Feed, next)), false),
        (None, Some(mark)) => (Some(encode_cursor(Kind::Feed, just_above(mark))), true),
        (None, None) => (None, true),
    };
    Ok(Json(FeedPage {
        mark: page
            .served
            .posts
            .first()
            .map(|post| encode_cursor(Kind::Mark, post.position)),
        posts: post_views(&page.served),
        keys: key_views(&page.served),
        next_cursor,
        caught_up,
        rule: Rule::NewestFirst,
    }))
}

/// The hub media keys.
///
/// The keys that sign publication records, for the app to pin: the
/// current key, and every earlier key that signed a record the hub still
/// stores. A record of a key not in this list does not verify.
#[utoipa::path(
    get,
    path = "/media-keys",
    tag = "posts",
    responses(
        (status = 200, description = "The hub media keys, oldest first.", body = MediaKeysView),
        (
            status = 400,
            description = "`malformed`: the request has a query.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn list_media_keys(
    State(state): State<AppState>,
    query: RawQuery,
) -> Result<Json<MediaKeysView>, Failure> {
    pick(unsigned_query(&query)?.pairs(), [])?;
    let current = media_key(&state)?;
    let current_id = current.key_id();
    let mut keys: Vec<MediaKeyView> = store::media_keys(state.pool())
        .await?
        .into_iter()
        .map(|key| MediaKeyView {
            key_id: text::hex(key.key_id.as_bytes()),
            key: text::base64(&key.verifying_key),
            current: key.key_id == current_id,
            revoked_at: None,
        })
        .collect();
    if !keys.iter().any(|key| key.current) {
        keys.push(MediaKeyView {
            key_id: text::hex(current_id.as_bytes()),
            key: text::base64(current.verifying_key().as_bytes()),
            current: true,
            revoked_at: None,
        });
    }
    Ok(Json(MediaKeysView { keys }))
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
        for kind in [Kind::Account, Kind::Feed, Kind::Mark] {
            let cursor = encode_cursor(kind, at);
            assert_eq!(cursor.len(), 2 * CURSOR_BYTES);
            assert_eq!(
                decode_cursor(kind, Some(cursor.as_bytes())).ok(),
                Some(Some(at))
            );
        }
        let feed = encode_cursor(Kind::Feed, at);
        assert!(decode_cursor(Kind::Mark, Some(feed.as_bytes())).is_err());
        assert!(decode_cursor(Kind::Account, Some(feed.as_bytes())).is_err());
        let mut bad_algorithm = position(5, 0x42);
        bad_algorithm.post_id[0] = 0x02;
        let too_late = Position {
            published_at: u64::MAX,
            ..at
        };
        for bad in [
            String::new(),
            feed.to_uppercase(),
            feed[..82].to_owned(),
            format!("{feed}00"),
            encode_cursor(Kind::Feed, bad_algorithm),
            encode_cursor(Kind::Feed, too_late),
        ] {
            assert!(
                decode_cursor(Kind::Feed, Some(bad.as_bytes())).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn just_above_is_the_next_place_up() {
        let at = position(10, 0x42);
        let above = just_above(at);
        assert!(above > at);
        assert_eq!(above.published_at, 10);
        assert_eq!(above.post_id[32], 0x43);
        let last = position(10, 0xff);
        let above = just_above(last);
        assert_eq!(above.published_at, 11);
        assert_eq!(above.post_id[0], 0x01);
        assert!(above.post_id[1..].iter().all(|b| *b == 0));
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
