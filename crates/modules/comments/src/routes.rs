//! The HTTP routes of the comments module, mounted under `/comments`.
//!
//! Sending, deleting and reading one's own comments are signed, and act or
//! read for the account that signed. So are hiding a comment under one's
//! own post, showing it again, and listing what one hid. Reading the published comments of a
//! post is not signed: they are public, as posts are, and an unsigned read
//! carries no account or device, so nothing links a reader to what it
//! read.
//!
//! A page of published comments carries, in `directory`, the answers of
//! the key directory a viewer needs to verify them (section 9 of
//! docs/protocol/comments.md), from the [`HubDirectory`] of the app state,
//! once per answer.

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{DefaultBodyLimit, Path, RawQuery, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::map_response;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AccountStanding, AnsweredStanding, AppState, HubDirectory, HubRecordSigner, KeyDirectory,
    LimitClass, Problem, PublishedPosts, ReviewReason, SignedRequest, limited,
};
use ws_protocol::comment::SignedComment;
use ws_protocol::identity::CanonicalQuery;
use ws_protocol::limits::MAX_ENVELOPE_LEN;
use ws_protocol::{ContentId, KeyId, UnixTime};

use crate::error::{Code, Failure};
use crate::store::{
    self, Collaborators, Listed, MinePlace, Own, Readers, Sent, Shown, State as Stored,
};
use crate::text;

/// The largest body the module reads: the JSON of a comment with the
/// largest envelope the protocol allows, in base64url, and room for the
/// member names and the id of the comment it replaces.
pub const BODY_LIMIT_BYTES: usize = MAX_ENVELOPE_LEN.div_ceil(3) * 4 + 160;

/// `Cache-Control` of every answer of the module. A deleted comment must
/// stop being served at once, so no cache may keep one.
pub const NO_STORE: &str = "no-store";

/// How many comments a page holds when the request names no `limit`.
pub const DEFAULT_PAGE_LIMIT: u32 = 20;

/// How many comments a page holds at most.
pub const MAX_PAGE_LIMIT: u32 = 50;

/// The routes.
pub(crate) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        // Rate limit classes, see the README.
        .routes(limited(
            LimitClass::CommentWrite,
            routes!(put_comment, delete_comment),
        ))
        .routes(limited(LimitClass::AccountRead, routes!(get_comment)))
        .routes(limited(LimitClass::AccountRead, routes!(get_withheld)))
        .routes(limited(LimitClass::AccountRead, routes!(list_mine)))
        .routes(limited(LimitClass::PostRead, routes!(list_post_comments)))
        .routes(limited(
            LimitClass::CommentHide,
            routes!(hide_comment, show_comment),
        ))
        .routes(limited(LimitClass::AccountRead, routes!(list_hidden)))
        .routes(limited(
            LimitClass::CommentHide,
            routes!(close_comments, open_comments),
        ))
        .layer(DefaultBodyLimit::max(BODY_LIMIT_BYTES))
        .layer(map_response(no_store))
}

async fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(NO_STORE));
    response
}

// Bodies.

/// A comment to send.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewComment {
    /// The comment envelope the writer's device key signed, structure type
    /// 64 of docs/protocol/comments.md, in base64url without padding.
    pub comment: String,
    /// The comment id of the caller's comment that the reviewer sent back
    /// for rephrasing, or that the hub could not review, and that this one
    /// replaces, 66 lowercase hex digits.
    /// The hub deletes that comment once it accepts this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<String>,
}

/// Where a comment is in its review.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CommentState {
    /// Received, not reviewed yet.
    Waiting,
    /// Passed the review. Everyone sees it under its post.
    Published,
    /// Sent back with a reason. The writer can send a new comment in its
    /// place.
    Rephrase,
    /// Kept from publication with a reason.
    Held,
    /// The hub could not review it: its reviews failed while the reviewer
    /// answered about other comments. No judgement of its manner, and no
    /// reason. The writer can send it again as a new comment, in its place.
    Unreviewable,
    /// Published, then hidden by the post's author: it is out of the
    /// post's list for everyone. No judgement of its manner, and no reason.
    /// The author can show it again, in its place.
    Hidden,
}

/// Why the reviewer sent a comment back or held it: a code about the
/// manner of the comment, which the app shows in the writer's language
/// (section 11.1 of docs/protocol/comments.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CommentReason {
    /// Attacks a person instead of answering what they said or showed.
    PersonalAttack,
    /// Mocks or belittles.
    Mockery,
    /// Demeaning words about a person or a group.
    DemeaningLanguage,
    /// Threatens harm.
    Threat,
    /// A sexual remark about a person.
    SexualRemark,
}

impl From<ReviewReason> for CommentReason {
    fn from(reason: ReviewReason) -> Self {
        match reason {
            ReviewReason::PersonalAttack => Self::PersonalAttack,
            ReviewReason::Mockery => Self::Mockery,
            ReviewReason::DemeaningLanguage => Self::DemeaningLanguage,
            ReviewReason::Threat => Self::Threat,
            ReviewReason::SexualRemark => Self::SexualRemark,
        }
    }
}

/// One of the caller's comments, as only its writer sees it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OwnComment {
    /// The comment id, 66 lowercase hex digits.
    pub comment_id: String,
    /// The post the comment answers, 66 lowercase hex digits.
    pub post_id: String,
    /// Where the comment is in its review.
    pub state: CommentState,
    /// Why the reviewer sent it back or held it, for `rephrase` and
    /// `held`. Null otherwise.
    pub reason: Option<CommentReason>,
    /// When the hub received the comment, by the hub clock, in seconds
    /// since the Unix epoch.
    pub received_at: u64,
    /// When the hub published the comment, for `published` and `hidden`.
    /// Null otherwise.
    pub published_at: Option<u64>,
    /// The comment this one replaced, if it replaced one.
    pub replaces: Option<String>,
    /// The comment envelope, in base64url without padding.
    pub comment: String,
    /// The comment record the hub media key signed, structure type 65, in
    /// base64url without padding, for `published`. Null otherwise: the hub
    /// serves a record only with a published comment.
    pub record: Option<String>,
    /// Whether the writer lodged an appeal against the reviewer's verdict:
    /// `open` while a moderator has not decided, `rejected` after
    /// `appeal_rejected`. Absent when no appeal was lodged and once
    /// the comment is published (after `appeal_upheld`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appeal: Option<Appeal>,
}

/// Where a comment's appeal stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Appeal {
    /// The writer lodged an appeal and a moderator has not decided.
    Open,
    /// A moderator rejected the appeal: the reviewer's verdict stands.
    Rejected,
}

/// One of the caller's comments that a moderator removed, as only its
/// writer reads it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct WithheldComment {
    /// The comment id, 66 lowercase hex digits.
    pub comment_id: String,
    /// The post the comment answers, 66 lowercase hex digits.
    pub post_id: String,
    /// The case whose decision withholds the comment, 32 lowercase hex
    /// digits: the `case_id` of its statement of reasons at
    /// `GET /moderation/statements`.
    pub case_id: String,
    /// When the hub received the comment, by the hub clock, in seconds
    /// since the Unix epoch.
    pub received_at: u64,
    /// When the hub published the comment, in seconds since the Unix
    /// epoch.
    pub published_at: u64,
    /// The comment envelope, in base64url without padding.
    pub comment: String,
}

/// One page of the caller's comments that are not published.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MyComments {
    /// The comments of this page, newest first.
    pub comments: Vec<OwnComment>,
    /// The cursor of the next page, or null on the last page. Treat it as
    /// opaque.
    pub next_cursor: Option<String>,
}

/// One published comment as a viewer verifies it: the envelope and the
/// record, exactly as the hub stores them.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PublishedComment {
    /// The comment id, 66 lowercase hex digits.
    pub comment_id: String,
    /// The comment envelope, in base64url without padding.
    pub comment: String,
    /// The comment record, in base64url without padding.
    pub record: String,
    /// Hub data, outside every signature: when the hub published the
    /// comment, by the hub clock, in seconds since the Unix epoch.
    pub published_at: u64,
}

/// The key directory's answers a viewer needs to verify the comments of a
/// page (section 9 of docs/protocol/comments.md), each once.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
pub struct CommentDirectory {
    /// A key standing envelope (structure type 49 of
    /// docs/protocol/directory.md), signed by the hub directory key, for
    /// each device key that signed one of the comments, in ascending order
    /// of key id, each in base64url without padding.
    pub key_standings: Vec<String>,
    /// The hub key certificate envelopes (structure type 48), signed by the
    /// hub root key, of each hub media key that signed one of the records
    /// and, when `key_standings` is not empty, of the hub directory key,
    /// each in base64url without padding.
    pub hub_key_certificates: Vec<String>,
}

/// One page of the published comments of a post.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CommentPage {
    /// The comments of this page, oldest first.
    pub comments: Vec<PublishedComment>,
    /// The directory answers for every comment of the page.
    pub directory: CommentDirectory,
    /// The cursor of the next page, or null on the last page. Treat it as
    /// opaque.
    pub next_cursor: Option<String>,
    /// Whether the post's author turned comments off for this post.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub closed: bool,
}

// Parsing.

fn malformed(detail: &'static str) -> Failure {
    Failure::refuse(Code::Malformed, detail)
}

/// A path parameter as axum extracted it or failed to. A handler takes it
/// as a `Result`, so that a parameter axum cannot extract gets the
/// module's own `malformed`, and on a signed route only after the
/// signature check.
type PathParam = Result<Path<String>, PathRejection>;

fn path_id(path: PathParam, what: &'static str) -> Result<ContentId, Failure> {
    let Ok(Path(text)) = path else {
        return Err(malformed(what));
    };
    text::parse_content_id(&text).ok_or_else(|| malformed(what))
}

const COMMENT_ID: &str = "A comment id is 66 lowercase hex digits with a known hash algorithm.";
const POST_ID: &str = "A post id is 66 lowercase hex digits with a known hash algorithm.";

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
        let slot = values.get_mut(index).ok_or_else(refused)?;
        if slot.replace(value.as_slice()).is_some() {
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
    let text = std::str::from_utf8(value).map_err(|_| refused())?;
    let limit: u32 = text.parse().map_err(|_| refused())?;
    if (1..=MAX_PAGE_LIMIT).contains(&limit) {
        Ok(limit)
    } else {
        Err(refused())
    }
}

/// Refuses a body on a signed route that takes none.
fn no_body(body: &[u8]) -> Result<(), Failure> {
    if body.is_empty() {
        Ok(())
    } else {
        Err(malformed("This route takes no body."))
    }
}

// Cursors.
//
// A cursor of a post's comments names the position of the last comment a
// page served: the number of comments the hub had published under the post
// up to and including it, counting those deleted or withheld since. A
// cursor of the caller's own list names the receipt time and the id of the
// last comment a page served. The first byte says which list a cursor is
// for, so one is refused where the other is expected. Any well-formed
// cursor of the right kind is accepted, one the caller made up included: it
// only moves the caller through a list it may read anyway.

/// The first byte of a cursor of a post's published comments.
const POST_CURSOR: u8 = 0x01;
/// The first byte of a cursor of the caller's own list.
const MINE_CURSOR: u8 = 0x02;
/// The first byte of a cursor of the comments hidden under a post.
const HIDDEN_CURSOR: u8 = 0x03;

/// The first byte of a cursor of the list of a post that `listed` names.
fn post_cursor_kind(listed: Listed) -> u8 {
    match listed {
        Listed::Published => POST_CURSOR,
        Listed::HiddenFor(_) => HIDDEN_CURSOR,
    }
}

/// The largest position or time a cursor carries: the largest value of a
/// `bigint` column.
const LARGEST: u64 = i64::MAX.unsigned_abs();

fn invalid_cursor() -> Failure {
    Failure::refuse(
        Code::InvalidCursor,
        "The cursor is malformed, or it belongs to another list.",
    )
}

fn post_cursor(listed: Listed, position: u64) -> String {
    let mut out = vec![post_cursor_kind(listed)];
    out.extend_from_slice(&position.to_be_bytes());
    text::hex(&out)
}

fn read_post_cursor(listed: Listed, value: Option<&[u8]>) -> Result<u64, Failure> {
    let Some(value) = value else {
        return Ok(0);
    };
    let bytes = text::parse_hex::<9>(value).ok_or_else(invalid_cursor)?;
    let (kind, rest) = bytes.split_first().ok_or_else(invalid_cursor)?;
    let position = u64::from_be_bytes(rest.try_into().map_err(|_| invalid_cursor())?);
    if *kind != post_cursor_kind(listed) || position > LARGEST {
        return Err(invalid_cursor());
    }
    Ok(position)
}

fn mine_cursor((at, id): MinePlace) -> String {
    let mut out = vec![MINE_CURSOR];
    out.extend_from_slice(&at.as_secs().to_be_bytes());
    out.extend_from_slice(&id.to_bytes());
    text::hex(&out)
}

fn read_mine_cursor(value: Option<&[u8]>) -> Result<Option<MinePlace>, Failure> {
    let Some(value) = value else {
        return Ok(None);
    };
    let bytes = text::parse_hex::<42>(value).ok_or_else(invalid_cursor)?;
    let (kind, rest) = bytes.split_first().ok_or_else(invalid_cursor)?;
    let (at, id) = rest.split_at_checked(8).ok_or_else(invalid_cursor)?;
    let at = u64::from_be_bytes(at.try_into().map_err(|_| invalid_cursor())?);
    let id = ContentId::from_bytes(id).map_err(|_| invalid_cursor())?;
    if *kind != MINE_CURSOR || at > LARGEST {
        return Err(invalid_cursor());
    }
    Ok(Some((UnixTime::from_secs(at), id)))
}

// Views.

fn own_view(own: &Own) -> Result<OwnComment, Failure> {
    let state = match own.state {
        Stored::Waiting => CommentState::Waiting,
        Stored::Published => CommentState::Published,
        Stored::Rephrase => CommentState::Rephrase,
        Stored::Held => CommentState::Held,
        Stored::Unreviewable => CommentState::Unreviewable,
        Stored::Hidden => CommentState::Hidden,
        Stored::Withheld | Stored::Deleted => {
            return Err(Failure::Internal(
                "a withheld or deleted comment has no writer's view",
            ));
        }
    };
    Ok(OwnComment {
        comment_id: own.comment_id.to_text(),
        post_id: own.post_id.to_text(),
        state,
        reason: own.reason.map(CommentReason::from),
        received_at: own.received_at.as_secs(),
        published_at: own.published_at.map(|at| at.as_secs()),
        replaces: own.replaces.map(|id| id.to_text()),
        comment: text::base64(&own.envelope),
        record: own.record.as_deref().map(text::base64),
        appeal: match own.appeal.as_deref() {
            Some("open") => Some(Appeal::Open),
            Some("rejected") => Some(Appeal::Rejected),
            Some(_) => None,
            None => None,
        },
    })
}

fn published_view(shown: &Shown) -> PublishedComment {
    PublishedComment {
        comment_id: shown.comment_id.to_text(),
        comment: text::base64(&shown.envelope),
        record: text::base64(&shown.record),
        published_at: shown.published_at.as_secs(),
    }
}

/// A read makes at most three attempts to assemble a page whose comments
/// agree with the directory's standings.
const READ_ATTEMPTS: usize = 3;

/// Whether the directory's `standings` let the hub serve `shown`: its
/// signing key acts for its writer, and no revocation is recorded at or
/// before its receipt time.
fn eligible(standings: &[AnsweredStanding], shown: &Shown) -> bool {
    store::may_serve(
        standings
            .iter()
            .find(|standing| standing.key_id == shown.signer_key_id)
            .map(|standing| (&standing.account, standing.revoked_at)),
        &shown.account,
        shown.received_at,
    )
}

/// The directory answers for one read attempt of `page`, from one call
/// into the [`HubDirectory`], or `None` if a comment of the page, or the
/// one after it, is no longer eligible by them, and the read must start
/// again.
async fn directory_answers(
    state: &AppState,
    page: &store::Page,
) -> Result<Option<CommentDirectory>, Failure> {
    if page.comments.is_empty() && page.following.is_none() {
        return Ok(Some(CommentDirectory::default()));
    }
    let hub = hub(state)?;
    let mut signers: Vec<KeyId> = page
        .comments
        .iter()
        .chain(&page.following)
        .map(|c| c.signer_key_id)
        .collect();
    signers.sort_unstable();
    signers.dedup();
    let mut media: Vec<KeyId> = page.comments.iter().map(|c| c.media_key_id).collect();
    media.sort_unstable();
    media.dedup();
    let answers = hub.answers(state, &signers, &media).await?;
    if !page
        .comments
        .iter()
        .chain(&page.following)
        .all(|c| eligible(&answers.standings, c))
    {
        return Ok(None);
    }
    let sent: Vec<KeyId> = page.comments.iter().map(|c| c.signer_key_id).collect();
    let key_standings = answers
        .standings
        .iter()
        .zip(&answers.key_standings)
        .filter(|(standing, _)| sent.contains(&standing.key_id))
        .map(|(_, bytes)| text::base64(bytes))
        .collect();
    let hub_key_certificates = if page.comments.is_empty() {
        Vec::new()
    } else {
        answers
            .hub_key_certificates
            .iter()
            .map(|b| text::base64(b))
            .collect()
    };
    Ok(Some(CommentDirectory {
        key_standings,
        hub_key_certificates,
    }))
}

fn directory(state: &AppState) -> Result<&dyn KeyDirectory, Failure> {
    state
        .key_directory()
        .ok_or(Failure::Internal("the app has no key directory"))
}

fn standing(state: &AppState) -> Result<&dyn AccountStanding, Failure> {
    state
        .account_standing()
        .ok_or(Failure::Internal("the app has no account standing"))
}

fn hub(state: &AppState) -> Result<&dyn HubDirectory, Failure> {
    state
        .hub_directory()
        .ok_or(Failure::Internal("the app has no key directory that signs"))
}

fn posts(state: &AppState) -> Result<&dyn PublishedPosts, Failure> {
    state
        .published_posts()
        .ok_or(Failure::Internal("the app has no published posts"))
}

fn media_key(state: &AppState) -> Result<&dyn HubRecordSigner, Failure> {
    state
        .record_signer()
        .ok_or(Failure::Internal("the app has no signer of records"))
}

// Handlers.

/// Send a comment.
///
/// The body carries the comment envelope the writer's device key signed.
/// The request must be signed by a device key of the comment's account,
/// any one, and binds the comment id in its path. The hub runs the checks
/// of section 10 of docs/protocol/comments.md in this order, and the first
/// that fails decides the answer:
///
/// 1. The path, the query (none) and the body.
/// 2. The comment id in the path against the content id of the
///    envelope's raw bytes: `comment_id_mismatch`.
/// 3. The envelope layout.
/// 4. The post the comment answers: `post_not_found` if the hub serves no
///    such post. The caller's account: `account_deleted`.
/// 5. Steps 4 to 9 of section 9 with the hub's receipt time, its record
///    of the signing key and the hub clock: `wrong_signer`,
///    `wrong_structure_type`, `unsupported_algorithm`, `bad_signature`,
///    the payload's parse errors, `wrong_account`, `not_yet_valid`.
/// 6. A comment the hub holds: `comment_deleted` if the writer deleted or
///    replaced it, otherwise 200 with its state now.
/// 7. `unreviewed_extension` for a comment with any extension. Then the
///    publish rule: `invalid_characters`, `not_normalized`,
///    `invalid_format`, `cluster_too_long`, `too_long` above 2000
///    grapheme clusters or 10000 bytes. Then `comments_closed` if the
///    post's author turned comments off. Then `too_many_waiting` if the
///    caller has 20 comments waiting for review; a replacement counts.
/// 8. With `replaces`: `comment_not_found` if the caller has no comment
///    of that id, `not_replaceable` unless it was sent back or is
///    unreviewable, and answers the same post. The hub deletes it.
///
/// The hub then signs the comment record with the hub media key and keeps
/// the comment waiting for review. The answer shows only the caller's own
/// comment: nobody else sees it until it is published. The review runs
/// later, outside this request.
#[utoipa::path(
    put,
    path = "/{comment_id}",
    tag = "comments",
    params(("comment_id" = String, Path, description = "The comment id, 66 lowercase hex digits: the content id of the envelope in the body.")),
    request_body(content = NewComment, description = "The signed comment envelope, and the comment it replaces, if any."),
    security(("whitespace_signature" = [])),
    responses(
        (
            status = 202,
            description = "The hub accepted the comment now. It waits for review.",
            body = OwnComment,
            headers(("Location" = String, description = "The path of the comment.")),
        ),
        (status = 200, description = "The hub held the comment before. The answer has its state now.", body = OwnComment),
        (
            status = 400,
            description = "`malformed`: the path, the query or the body does not parse, or the \
                           comment breaks the format. `comment_id_mismatch`: the path names \
                           another comment id than the envelope's. `over_limit`, \
                           `unknown_version`, `unknown_critical_extension`, \
                           `unsupported_algorithm`, `wrong_structure_type`: the envelope or \
                           comment. Or the signature header does not parse.",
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
            description = "`wrong_signer`: the hub has no record of the comment's signing key, \
                           the key is not a device key of the request's account, or its \
                           revocation is recorded at or before the receipt time. \
                           `bad_signature`: the signature does not verify. `wrong_account`: the \
                           comment names another account than the request.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`post_not_found`: the hub serves no post with the id the comment \
                           names. `comment_not_found`: the caller has no comment with the id in \
                           `replaces`.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 409,
            description = "`comment_deleted`: the writer deleted or replaced this comment, and \
                           the hub never accepts it again. `not_replaceable`: the comment in \
                           `replaces` is neither sent back nor unreviewable, or answers \
                           another post. `too_many_waiting`: the caller has 20 comments \
                           waiting for review; nothing is stored, and the caller can delete \
                           one or wait until one is reviewed. `comments_closed`: the post's \
                           author turned comments off for the post; nothing is stored and no \
                           review runs.",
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
            description = "The body is larger than the largest comment envelope in base64url.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 422,
            description = "`not_yet_valid`: created at is more than 300 seconds after the hub \
                           clock. `invalid_characters`, `not_normalized`, `invalid_format`, \
                           `cluster_too_long`: the text breaks the publish rule. `too_long`: the \
                           text has more than 2000 grapheme clusters or more than 10000 bytes. \
                           `unreviewed_extension`: the comment carries an extension, which the \
                           reviewer would not read.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "`hub_key_unusable`: the hub media key cannot sign at the receipt \
                           time, or this process's hub key configuration is not the active one. \
                           The hub stores nothing. Signed-request acceptance has already \
                           recorded the request's nonce, so a retry needs a fresh signed \
                           request. A database failure can also return 503.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn put_comment(
    State(state): State<AppState>,
    comment_id: PathParam,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    let comment_id = path_id(comment_id, COMMENT_ID)?;
    pick(signed.query_pairs(), [])?;
    let body: NewComment = serde_json::from_slice(signed.body()).map_err(|_| {
        malformed(
            "The body is not a JSON object with a comment member and at most a replaces member.",
        )
    })?;
    let envelope = text::parse_base64(&body.comment)
        .ok_or_else(|| malformed("comment is not base64url without padding."))?;
    if ContentId::of(&envelope) != comment_id {
        return Err(Failure::refuse(
            Code::CommentIdMismatch,
            "The comment id in the path is not the content id of the envelope.",
        ));
    }
    let replaces = body
        .replaces
        .as_deref()
        .map(|id| text::parse_content_id(id).ok_or_else(|| malformed(COMMENT_ID)))
        .transpose()?;
    let comment = SignedComment::from_bytes(&envelope).map_err(Failure::protocol)?;
    let with = Collaborators {
        directory: directory(&state)?,
        hub: hub(&state)?,
        posts: posts(&state)?,
        standing: standing(&state)?,
        media_key: media_key(&state)?,
    };
    let sent = store::send(
        state.pool(),
        &with,
        &signed.caller().account(),
        &comment,
        replaces.as_ref(),
    )
    .await?;
    Ok(match sent {
        Sent::New(own) => {
            let location = HeaderValue::from_str(&format!("/comments/{}", comment_id.to_text()))
                .map_err(|_| Failure::Internal("a comment id is not a header value"))?;
            (
                StatusCode::ACCEPTED,
                [(header::LOCATION, location)],
                Json(own_view(&own)?),
            )
                .into_response()
        }
        Sent::Existing(own) => (StatusCode::OK, Json(own_view(&own)?)).into_response(),
    })
}

/// Read one of the caller's comments.
///
/// The caller's own comment in any state, with the reviewer's reason for a
/// comment sent back or held. Only its writer reads it this way: the
/// post's author and everyone else get the same 404 as for a comment id
/// the hub never received, and see the comment only once it is published,
/// through the post's list.
#[utoipa::path(
    get,
    path = "/{comment_id}",
    tag = "comments",
    params(("comment_id" = String, Path, description = "The comment id, 66 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The comment as its writer sees it.", body = OwnComment),
        (
            status = 400,
            description = "`malformed`: the comment id is not 66 lowercase hex digits with a \
                           known hash algorithm, or the request has a query or a body. Or the \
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
            description = "`comment_not_found`: the caller has no comment with this id, or \
                           deleted it.",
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
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn get_comment(
    State(state): State<AppState>,
    comment_id: PathParam,
    signed: SignedRequest,
) -> Result<Json<OwnComment>, Failure> {
    let comment_id = path_id(comment_id, COMMENT_ID)?;
    pick(signed.query_pairs(), [])?;
    no_body(signed.body())?;
    let own = store::read_own(
        state.pool(),
        standing(&state)?,
        &signed.caller().account(),
        &comment_id,
    )
    .await?;
    Ok(Json(own_view(&own)?))
}

/// Read one of the caller's comments that a moderator removed.
///
/// A comment a moderator's decision withholds answers as a deleted one on
/// every other route, its writer's included. Its writer reads it here, so
/// they can see which comment a statement of reasons at
/// `GET /moderation/statements` names, with the case id it names. A
/// comment that is not withheld, one of another account and an id the hub
/// never received get the same 404.
#[utoipa::path(
    get,
    path = "/withheld/{comment_id}",
    tag = "comments",
    params(("comment_id" = String, Path, description = "The comment id, 66 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The withheld comment and the case that withholds it.", body = WithheldComment),
        (
            status = 400,
            description = "`malformed`: the comment id is not 66 lowercase hex digits with a \
                           known hash algorithm, or the request has a query or a body. Or the \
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
            description = "`comment_not_found`: the caller has no withheld comment with this id.",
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
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn get_withheld(
    State(state): State<AppState>,
    comment_id: PathParam,
    signed: SignedRequest,
) -> Result<Json<WithheldComment>, Failure> {
    let comment_id = path_id(comment_id, COMMENT_ID)?;
    pick(signed.query_pairs(), [])?;
    no_body(signed.body())?;
    let (own, case_id) = store::read_withheld(
        state.pool(),
        standing(&state)?,
        &signed.caller().account(),
        &comment_id,
    )
    .await?;
    Ok(Json(WithheldComment {
        comment_id: own.comment_id.to_text(),
        post_id: own.post_id.to_text(),
        case_id: text::hex(&case_id),
        received_at: own.received_at.as_secs(),
        published_at: own
            .published_at
            .ok_or(Failure::Internal(
                "a withheld comment has no publication time",
            ))?
            .as_secs(),
        comment: text::base64(&own.envelope),
    }))
}

/// Delete one of the caller's comments.
///
/// The caller deletes one of its own comments, in any state: waiting,
/// published, sent back, held, unreviewable, hidden or withheld by a
/// moderator. Idempotent: 204 also when the comment was
/// deleted before. The hub never accepts the comment id again. A comment
/// id the hub never received and a comment of another account get the
/// same 404.
#[utoipa::path(
    delete,
    path = "/{comment_id}",
    tag = "comments",
    params(("comment_id" = String, Path, description = "The comment id, 66 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The comment is deleted."),
        (
            status = 400,
            description = "`malformed`: the comment id is not 66 lowercase hex digits with a \
                           known hash algorithm, or the request has a query or a body. Or the \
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
            description = "`comment_not_found`: the caller has no comment with this id.",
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
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn delete_comment(
    State(state): State<AppState>,
    comment_id: PathParam,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let comment_id = path_id(comment_id, COMMENT_ID)?;
    pick(signed.query_pairs(), [])?;
    no_body(signed.body())?;
    store::delete(
        state.pool(),
        standing(&state)?,
        &signed.caller().account(),
        &comment_id,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The caller's comments that are not published.
///
/// The caller's comments that wait for review, were sent back, were held,
/// could not be reviewed or were hidden by the post's author, newest first by the time the hub received
/// them and, within one second, by comment id descending, with the reason
/// for each one sent back or held. Published and deleted comments are not
/// in this list.
#[utoipa::path(
    get,
    path = "/mine",
    tag = "comments",
    params(
        ("cursor" = Option<String>, Query, description = "A place in the list, as the `next_cursor` of the page before gives it. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many comments a page holds at most: 1 to 50, by default 20.", minimum = 1, maximum = 50),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page of the caller's comments that are not published, newest first.", body = MyComments),
        (
            status = 400,
            description = "`malformed`: the query has another parameter, or one twice, or the \
                           request has a body. `invalid_cursor`: the cursor is malformed or \
                           belongs to another list. `invalid_limit`: the limit is not a whole \
                           number from 1 to 50. Or the signature header does not parse.",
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
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn list_mine(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<MyComments>, Failure> {
    let [cursor, limit] = pick(signed.query_pairs(), [b"cursor", b"limit"])?;
    let before = read_mine_cursor(cursor)?;
    let limit = page_limit(limit)?;
    no_body(signed.body())?;
    let (list, next) = store::mine(
        state.pool(),
        standing(&state)?,
        &signed.caller().account(),
        before,
        limit,
    )
    .await?;
    Ok(Json(MyComments {
        comments: list.iter().map(own_view).collect::<Result<_, _>>()?,
        next_cursor: next.map(mine_cursor),
    }))
}

/// The published comments of a post.
///
/// The comments the hub published under a post, oldest first by the order
/// in which the hub published them, with the key directory's answers a
/// viewer needs to verify them. The same answer for every caller: the
/// request is not signed, and nothing in it names an account.
///
/// Pages are read with `cursor`. A walk shows each comment at most once,
/// and a comment published during the walk comes after every comment the
/// walk has seen, so the walk reaches it. A page holds `limit` comments
/// unless the list ends, also when the hub withholds comments in between.
/// The cursor holds the position of the last comment of the page: the
/// number of comments the hub published under the post up to it, counting
/// comments deleted or withheld since. No answer carries a count.
#[utoipa::path(
    get,
    path = "/by-post/{post_id}",
    tag = "comments",
    params(
        ("post_id" = String, Path, description = "The post, 66 lowercase hex digits."),
        ("cursor" = Option<String>, Query, description = "A place in the list, as the `next_cursor` of the page before gives it. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many comments a page holds at most: 1 to 50, by default 20.", minimum = 1, maximum = 50),
    ),
    responses(
        (status = 200, description = "One page of the post's published comments, oldest first.", body = CommentPage),
        (
            status = 400,
            description = "`malformed`: the post id is not 66 lowercase hex digits with a known \
                           hash algorithm, or the query has another parameter, or one twice. \
                           `invalid_cursor`: the cursor is malformed or belongs to another list. \
                           `invalid_limit`: the limit is not a whole number from 1 to 50.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`post_not_found`: the hub serves no post with this id: it never \
                           published one, deleted it, or deleted its account.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 500,
            description = "Internal error.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "`hub_key_unusable`: the directory cannot serve with its current \
                           configuration or key, or a record's media key is missing, revoked or \
                           outside its certificate window. `busy`: the directory reached its \
                           work limit or comment eligibility changed during all three read \
                           attempts. Retry after the number of seconds in `Retry-After`. A \
                           database failure can also return 503.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only.")),
        ),
    ),
)]
async fn list_post_comments(
    State(state): State<AppState>,
    post_id: PathParam,
    query: RawQuery,
) -> Result<Json<CommentPage>, Failure> {
    let post_id = path_id(post_id, POST_ID)?;
    let query = unsigned_query(&query)?;
    let [cursor, limit] = pick(query.pairs(), [b"cursor", b"limit"])?;
    post_page(&state, &post_id, Listed::Published, cursor, limit).await
}

/// One page of the comments of `post_id` that `listed` names, with a
/// cursor and a limit as the query gave them.
async fn post_page(
    state: &AppState,
    post_id: &ContentId,
    listed: Listed,
    cursor: Option<&[u8]>,
    limit: Option<&[u8]>,
) -> Result<Json<CommentPage>, Failure> {
    let after = read_post_cursor(listed, cursor)?;
    let limit = page_limit(limit)?;
    for _ in 0..READ_ATTEMPTS {
        let readers = Readers {
            directory: directory(state)?,
            hub: hub(state)?,
            posts: posts(state)?,
            standing: standing(state)?,
        };
        let page = store::page(state.pool(), &readers, post_id, listed, after, limit)
            .await?
            .ok_or_else(|| {
                Failure::refuse(Code::PostNotFound, "The hub serves no post with this id.")
            })?;
        if let Some(answers) = directory_answers(state, &page).await? {
            let next_cursor = page
                .following
                .as_ref()
                .and(page.comments.last())
                .map(|last| post_cursor(listed, last.position));
            return Ok(Json(CommentPage {
                comments: page.comments.iter().map(published_view).collect(),
                directory: answers,
                next_cursor,
                closed: page.closed,
            }));
        }
    }
    Err(Failure::Busy)
}

/// Hide a comment under one of the caller's posts.
///
/// The post's author takes a published comment out of the post's list,
/// for everyone, the author included. The comment keeps its place: shown
/// again, it comes back where it was. Its writer still sees it, in the
/// state `hidden`, and may delete it. Hiding is no judgement of the
/// comment's manner and carries no reason. Idempotent: 204 also when the
/// comment was hidden before. A comment that is not published or hidden,
/// that answers another account's post, or that the hub never received,
/// gets the same 404.
#[utoipa::path(
    put,
    path = "/{comment_id}/hidden",
    tag = "comments",
    params(("comment_id" = String, Path, description = "The comment id, 66 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The comment is hidden."),
        (
            status = 400,
            description = "`malformed`: the comment id is not 66 lowercase hex digits with a \
                           known hash algorithm, or the request has a query or a body. Or the \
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
            description = "`comment_not_found`: no published or hidden comment with this id \
                           answers a post of the caller.",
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
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn hide_comment(
    State(state): State<AppState>,
    comment_id: PathParam,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    set_hidden(&state, comment_id, &signed, true).await
}

/// Show a hidden comment again.
///
/// The post's author puts a comment they hid back into the post's list, at
/// the place it had. Idempotent: 204 also when the comment is published.
/// The same 404 as for hiding.
#[utoipa::path(
    delete,
    path = "/{comment_id}/hidden",
    tag = "comments",
    params(("comment_id" = String, Path, description = "The comment id, 66 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The comment is published."),
        (
            status = 400,
            description = "`malformed`: the comment id is not 66 lowercase hex digits with a \
                           known hash algorithm, or the request has a query or a body. Or the \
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
            description = "`comment_not_found`: no published or hidden comment with this id \
                           answers a post of the caller.",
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
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn show_comment(
    State(state): State<AppState>,
    comment_id: PathParam,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    set_hidden(&state, comment_id, &signed, false).await
}

async fn set_hidden(
    state: &AppState,
    comment_id: PathParam,
    signed: &SignedRequest,
    hidden: bool,
) -> Result<StatusCode, Failure> {
    let comment_id = path_id(comment_id, COMMENT_ID)?;
    pick(signed.query_pairs(), [])?;
    no_body(signed.body())?;
    store::set_hidden(
        state.pool(),
        standing(state)?,
        &signed.caller().account(),
        &comment_id,
        hidden,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The comments the caller hid under one of its posts.
///
/// The post's author reads the comments they hid, to show one again: the
/// same page as the post's list, oldest first by position, with the
/// directory answers to verify them. A post of another account gets the
/// same 404 as a post the hub does not serve.
#[utoipa::path(
    get,
    path = "/by-post/{post_id}/hidden",
    tag = "comments",
    params(
        ("post_id" = String, Path, description = "The post, 66 lowercase hex digits."),
        ("cursor" = Option<String>, Query, description = "A place in the list, as the `next_cursor` of the page before gives it. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many comments a page holds at most: 1 to 50, by default 20.", minimum = 1, maximum = 50),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page of the comments the caller hid under the post, oldest first.", body = CommentPage),
        (
            status = 400,
            description = "`malformed`: the post id is not 66 lowercase hex digits with a known \
                           hash algorithm, or the query has another parameter, or one twice, or \
                           the request has a body. `invalid_cursor`: the cursor is malformed or \
                           belongs to another list. `invalid_limit`: the limit is not a whole \
                           number from 1 to 50. Or the signature header does not parse.",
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
            description = "`post_not_found`: the hub serves no post with this id, or the post \
                           is not the caller's.",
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
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 500,
            description = "Internal error.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "`hub_key_unusable`: the directory cannot serve with its current \
                           configuration or key, or a record's media key is missing, revoked or \
                           outside its certificate window. `busy`: the directory reached its \
                           work limit or comment eligibility changed during all three read \
                           attempts. Retry after the number of seconds in `Retry-After`. A \
                           database failure can also return 503.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only.")),
        ),
    ),
)]
async fn list_hidden(
    State(state): State<AppState>,
    post_id: PathParam,
    signed: SignedRequest,
) -> Result<Json<CommentPage>, Failure> {
    let post_id = path_id(post_id, POST_ID)?;
    let [cursor, limit] = pick(signed.query_pairs(), [b"cursor", b"limit"])?;
    no_body(signed.body())?;
    let listed = Listed::HiddenFor(signed.caller().account());
    post_page(&state, &post_id, listed, cursor, limit).await
}

/// Turn comments off for one of the caller's posts.
///
/// The post's author stops accepting new comments under the post. Comments
/// already published stay where they are, and a comment waiting for review
/// is not published until comments are on again. Idempotent: 204 also when
/// comments are already off. A post of another account gets the same 404 as
/// a post the hub does not serve.
#[utoipa::path(
    put,
    path = "/by-post/{post_id}/closed",
    tag = "comments",
    params(("post_id" = String, Path, description = "The post, 66 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "Comments are off for the post."),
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
            description = "`post_not_found`: the hub serves no post with this id, or the post \
                           is not the caller's.",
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
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn close_comments(
    State(state): State<AppState>,
    post_id: PathParam,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let post_id = path_id(post_id, POST_ID)?;
    pick(signed.query_pairs(), [])?;
    no_body(signed.body())?;
    store::close_comments(
        state.pool(),
        posts(&state)?,
        standing(&state)?,
        &signed.caller().account(),
        &post_id,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Turn comments on again for one of the caller's posts.
///
/// The post's author accepts new comments under the post again. The
/// review takes up comments that waited while comments were off again
/// within an hour of the reopening. Idempotent: 204 also when comments
/// are already on. The same 404 as for turning them off.
#[utoipa::path(
    delete,
    path = "/by-post/{post_id}/closed",
    tag = "comments",
    params(("post_id" = String, Path, description = "The post, 66 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "Comments are on for the post."),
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
            description = "`post_not_found`: the hub serves no post with this id, or the post \
                           is not the caller's.",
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
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn open_comments(
    State(state): State<AppState>,
    post_id: PathParam,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let post_id = path_id(post_id, POST_ID)?;
    pick(signed.query_pairs(), [])?;
    no_body(signed.body())?;
    store::open_comments(
        state.pool(),
        posts(&state)?,
        standing(&state)?,
        &signed.caller().account(),
        &post_id,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursors_read_back_and_refuse_the_other_kind() {
        let (published, hidden) = (
            Listed::Published,
            Listed::HiddenFor(ws_protocol::AccountId::from_bytes([7; 16])),
        );
        let post = post_cursor(published, 41);
        assert_eq!(
            read_post_cursor(published, Some(post.as_bytes())).ok(),
            Some(41)
        );
        assert!(read_post_cursor(hidden, Some(post.as_bytes())).is_err());
        let of_hidden = post_cursor(hidden, 41);
        assert_eq!(
            read_post_cursor(hidden, Some(of_hidden.as_bytes())).ok(),
            Some(41)
        );
        assert!(read_post_cursor(published, Some(of_hidden.as_bytes())).is_err());
        let id = ContentId::of(b"a comment");
        let mine = mine_cursor((UnixTime::from_secs(7), id));
        assert_eq!(
            read_mine_cursor(Some(mine.as_bytes())).ok().flatten(),
            Some((UnixTime::from_secs(7), id))
        );
        assert!(read_post_cursor(published, Some(mine.as_bytes())).is_err());
        assert!(read_mine_cursor(Some(post.as_bytes())).is_err());
        let mut forged = post.clone().into_bytes();
        forged[2] = b'8';
        assert!(read_post_cursor(published, Some(&forged)).is_err());
        assert!(read_post_cursor(published, Some(b"01")).is_err());
    }

    #[test]
    fn limits_are_whole_numbers_from_one_to_fifty() {
        assert_eq!(page_limit(None).ok(), Some(DEFAULT_PAGE_LIMIT));
        assert_eq!(page_limit(Some(b"1")).ok(), Some(1));
        assert_eq!(page_limit(Some(b"50")).ok(), Some(50));
        for bad in [&b"0"[..], b"51", b"", b"-1", b"1000", b"a"] {
            assert!(page_limit(Some(bad)).is_err(), "{bad:?}");
        }
    }
}
