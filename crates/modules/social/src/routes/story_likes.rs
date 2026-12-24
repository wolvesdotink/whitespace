//! The routes of the likes of stories: as for posts, but the caller reads its
//! own likes as one list. Asking about single stories would tell the hub which
//! stories a person opens.

use axum::extract::State;
use axum::http::StatusCode;
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use ws_core::{AppState, Problem, PublishedStories, SignedRequest};
use ws_protocol::ContentId;

use super::{
    AccountEntry, PostPath, Shared, malformed, no_query, path_content, query, read_likers, standing,
};
use crate::error::{Code, Failure};
use crate::store::{self, Work};
use crate::text;

/// Whether the caller likes a story.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StoryLikeView {
    /// The story id, 66 lowercase hex digits.
    #[schema(example = "01a3c5e7f9a3c5e7f9a3c5e7f9a3c5e7f9a3c5e7f9a3c5e7f9a3c5e7f9a3c5e7f9")]
    pub story_id: String,
    /// Whether the caller likes it.
    pub liked: bool,
}

/// One page of the live stories the caller likes.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct LikedStories {
    /// The story ids, in the order of the ids, which says nothing about when
    /// the caller liked them.
    pub story_ids: Vec<String>,
    /// The cursor of the next page, or null on the last one. A page before it
    /// can be short or empty. Treat it as opaque: its format may change.
    pub next_cursor: Option<String>,
}

/// The likes of one of the caller's live stories: the total and one page of the
/// accounts that like it. Nobody but the story's author can read it. The
/// members of an organisation read the total of its stories, and nobody reads
/// who likes them.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StoryLikersPage {
    /// The story id, 66 lowercase hex digits.
    #[schema(example = "01a3c5e7f9a3c5e7f9a3c5e7f9a3c5e7f9a3c5e7f9a3c5e7f9a3c5e7f9a3c5e7f9")]
    pub story_id: String,
    /// How many accounts like the story. Until the hub has removed the likes
    /// of a deleted account, it still counts them, and the list leaves them
    /// out.
    pub total: u64,
    /// The accounts of this page, newest like first.
    pub accounts: Vec<AccountEntry>,
    /// The cursor of the next page, or null on the last page, as for the likes
    /// of a post.
    pub next_cursor: Option<String>,
}

/// The published stories of the app. A missing source is a wiring mistake, and
/// the route fails closed.
fn published_stories(state: &AppState) -> Result<&dyn PublishedStories, Failure> {
    state.published_stories().ok_or(Failure::Internal(
        "the app has no source of published stories",
    ))
}

fn path_story(path: PostPath) -> Result<ContentId, Failure> {
    path_content(path).ok_or_else(|| malformed("A story id is 66 lowercase hex digits."))
}

/// Like a story.
///
/// The caller likes the story in the path while it is live. Idempotent: 200
/// whether the like is new or not. A like is a statement to the story's author:
/// only the author sees who liked, and only the liker sees its own like. It
/// publishes no event, and it goes with the story.
#[utoipa::path(
    put,
    path = "/story-likes/{story_id}",
    tag = "social",
    params(("story_id" = String, Path, description = "The story to like, 66 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The caller likes the story.", body = StoryLikeView),
        (
            status = 400,
            description = "`malformed`: the story id is not 66 lowercase hex digits, or the \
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
            description = "`story_not_found`: no live story has this id, the same for one that \
                           ended, was deleted or is withheld, one in a private project the \
                           caller is not in, or one whose account the hub deleted or closed.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 409,
            description = "`like_not_allowed`: a block between the caller and the story's \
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
pub(super) async fn put_story_like(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    story: PostPath,
    signed: SignedRequest,
) -> Result<Json<StoryLikeView>, Failure> {
    let story_id = path_story(story)?;
    no_query(&signed)?;
    let pages = state.pages();
    let stories = Work::Story(published_stories(&state)?, &pages);
    let liker = signed.caller().account();
    store::like(
        state.pool(),
        standing(&state)?,
        stories,
        &liker,
        &story_id,
        &shared.env,
    )
    .await?;
    Ok(Json(StoryLikeView {
        story_id: story_id.to_text(),
        liked: true,
    }))
}

/// Take back a like of a story.
///
/// Idempotent: 204 whether or not the caller liked the story, and whether or
/// not it exists.
#[utoipa::path(
    delete,
    path = "/story-likes/{story_id}",
    tag = "social",
    params(("story_id" = String, Path, description = "The story, 66 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The caller does not like the story."),
        (
            status = 400,
            description = "`malformed`: the story id is not 66 lowercase hex digits, or the \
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
pub(super) async fn delete_story_like(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    story: PostPath,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let story_id = path_story(story)?;
    no_query(&signed)?;
    let liker = signed.caller().account();
    store::unlike(
        state.pool(),
        standing(&state)?,
        true,
        &liker,
        &story_id,
        &shared.env,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Which stories you like.
///
/// Every live story the caller likes and may read, in pages, so that a viewer
/// of stories asks once and does not name the stories it opens. The answer
/// tells nothing about anyone else's likes.
#[utoipa::path(
    get,
    path = "/story-likes",
    tag = "social",
    params(
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before. Without it, the first page."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page of the live stories the caller likes.", body = LikedStories),
        (
            status = 400,
            description = "`invalid_cursor`: the cursor is malformed. \
                           `malformed`: the query has another parameter, or one twice. Or the \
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
pub(super) async fn list_liked_stories(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<LikedStories>, Failure> {
    let [cursor] = query(&signed, [b"cursor"])?;
    let refused = || Failure::refuse(Code::InvalidCursor, "cursor is malformed.");
    let after = cursor
        .map(|cursor| text::parse_post_id(cursor).ok_or_else(refused))
        .transpose()?;
    let pages = state.pages();
    let (stories, next) = store::liked_stories(
        state.pool(),
        standing(&state)?,
        Work::Story(published_stories(&state)?, &pages),
        &signed.caller().account(),
        after,
    )
    .await?;
    Ok(Json(LikedStories {
        story_ids: stories.iter().map(ContentId::to_text).collect(),
        next_cursor: next.map(|story| story.to_text()),
    }))
}

/// Who likes your story.
///
/// The total and one page of the accounts that like a live story the caller
/// published, newest like first, as for a post. Nobody else can read them: for
/// any other story the answer is the same 404 as for one that does not exist.
/// Once the story ended its author gets that answer too. For a story of an
/// organisation, its members read the total, and nobody reads who likes it.
#[utoipa::path(
    get,
    path = "/story-likes/{story_id}/likers",
    tag = "social",
    params(
        ("story_id" = String, Path, description = "A story of the caller, 66 lowercase hex digits."),
        ("cursor" = Option<String>, Query, description = "A position in the story's list of likes, as the `next_cursor` of the page before gives it. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many accounts a page holds at most: 1 to 100, by default 50.", minimum = 1, maximum = 100),
        ("organisation" = Option<String>, Query, description = "The id of the organisation whose story it is, 32 lowercase hex digits, and no other parameter. Every member reads the total, and `accounts` is empty."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The total and one page of the accounts that like the story, newest like first.", body = StoryLikersPage),
        (
            status = 400,
            description = "`invalid_cursor`: the cursor is malformed, or it is a cursor of \
                           another list. \
                           `invalid_limit`: the limit is not a whole number from 1 to 100. \
                           `malformed`: the story id is not 66 lowercase hex digits, or the \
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
            description = "`story_not_found`: no live story of the caller has this id, or it is \
                           in a private project the caller left. \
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
pub(super) async fn list_story_likers(
    State(state): State<AppState>,
    story: PostPath,
    signed: SignedRequest,
) -> Result<Json<StoryLikersPage>, Failure> {
    let story_id = path_story(story)?;
    let pages = state.pages();
    let stories = Work::Story(published_stories(&state)?, &pages);
    let (total, accounts, next_cursor) = read_likers(&state, &signed, stories, &story_id).await?;
    Ok(Json(StoryLikersPage {
        story_id: story_id.to_text(),
        total,
        accounts,
        next_cursor,
    }))
}
