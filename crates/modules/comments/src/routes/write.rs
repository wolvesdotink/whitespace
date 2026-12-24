//! The routes that send, delete, hide, show and pin comments, and turn them off and on.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use ws_core::{AppState, Problem, SignedRequest};
use ws_protocol::ContentId;
use ws_protocol::comment::SignedComment;

use super::bodies::{NewComment, OwnComment, own_view};
use super::parse::{COMMENT_ID, POST_ID, PathParam, malformed, no_body, path_id, pick};
use super::{cases, directory, hub, media_key, posts, standing};
use crate::error::{Code, Failure};
use crate::store::{self, Collaborators, Commenters, Sent};
use crate::text;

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
///    post's author turned comments off, `followers_only` if they limited
///    them to followers and the caller is none, and `comment_not_allowed` if a
///    block stands between the caller and that author. Then
///    `too_many_waiting` if the caller has 20 comments waiting for review;
///    a replacement counts.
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
                           review runs. `followers_only`: the same, for a post that takes \
                           comments only from followers of its account, which the caller does \
                           not follow. `comment_not_allowed`: a block between the caller and \
                           the post's author prevents the comment; nothing is stored.",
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
pub(super) async fn put_comment(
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
        blocks: state
            .block_check()
            .ok_or(Failure::Internal("the app has no block check"))?,
        media_key: media_key(&state)?,
    };
    let sent = store::send(
        &state,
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
pub(super) async fn delete_comment(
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
        cases(&state)?,
        &signed.caller().account(),
        &comment_id,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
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
    params(
        ("comment_id" = String, Path, description = "The comment id, 66 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "The id of the organisation whose post it is, 32 lowercase hex digits. Its editors, admins and owners act as the post's author."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The comment is hidden."),
        (
            status = 400,
            description = "`malformed`: the comment id is not 66 lowercase hex digits with a \
                           known hash algorithm, or the request has another query or a body. Or the \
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
                           answers a post of the caller. \
                           `organisation_not_found`: the caller is no editor, admin or owner of an \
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
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
pub(super) async fn hide_comment(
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
    params(
        ("comment_id" = String, Path, description = "The comment id, 66 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "The id of the organisation whose post it is, 32 lowercase hex digits. Its editors, admins and owners act as the post's author."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The comment is published."),
        (
            status = 400,
            description = "`malformed`: the comment id is not 66 lowercase hex digits with a \
                           known hash algorithm, or the request has another query or a body. Or the \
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
                           answers a post of the caller. \
                           `organisation_not_found`: the caller is no editor, admin or owner of an \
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
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
pub(super) async fn show_comment(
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
    pick(signed.query_pairs(), [b"organisation"])?;
    no_body(signed.body())?;
    store::set_hidden(state, standing(state)?, signed, &comment_id, hidden).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Pin a comment under one of the caller's posts.
///
/// The post's author names one published comment, their own or another's,
/// that the first page of the post's list carries in `pinned`. It keeps its
/// place in the list. Pinning another one replaces it. The pin falls when
/// the comment is hidden, deleted or removed, and does not come back when it
/// is shown again. Nobody is told of a pin. Idempotent: 204 also when the
/// comment is pinned already. A comment that is not published, that answers
/// another account's post, or that the hub never received, gets the same 404.
#[utoipa::path(
    put,
    path = "/{comment_id}/pinned",
    tag = "comments",
    params(
        ("comment_id" = String, Path, description = "The comment id, 66 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "The id of the organisation whose post it is, 32 lowercase hex digits. Its editors, admins and owners act as the post's author."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The comment is pinned."),
        (
            status = 400,
            description = "`malformed`: the comment id is not 66 lowercase hex digits with a \
                           known hash algorithm, or the request has another query or a body. Or the \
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
            description = "`comment_not_found`: no published comment with this id \
                           answers a post of the caller. \
                           `organisation_not_found`: the caller is no editor, admin or owner of an \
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
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
pub(super) async fn pin_comment(
    State(state): State<AppState>,
    comment_id: PathParam,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    set_pinned(&state, comment_id, &signed, true).await
}

/// Take the pin of a comment away.
///
/// Idempotent: 204 also when the comment is not pinned, and then another
/// comment's pin stays. The same 404 as for pinning.
#[utoipa::path(
    delete,
    path = "/{comment_id}/pinned",
    tag = "comments",
    params(
        ("comment_id" = String, Path, description = "The comment id, 66 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "The id of the organisation whose post it is, 32 lowercase hex digits. Its editors, admins and owners act as the post's author."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The comment is not pinned."),
        (
            status = 400,
            description = "`malformed`: the comment id is not 66 lowercase hex digits with a \
                           known hash algorithm, or the request has another query or a body. Or the \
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
            description = "`comment_not_found`: no published comment with this id \
                           answers a post of the caller. \
                           `organisation_not_found`: the caller is no editor, admin or owner of an \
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
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
pub(super) async fn unpin_comment(
    State(state): State<AppState>,
    comment_id: PathParam,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    set_pinned(&state, comment_id, &signed, false).await
}

async fn set_pinned(
    state: &AppState,
    comment_id: PathParam,
    signed: &SignedRequest,
    pinned: bool,
) -> Result<StatusCode, Failure> {
    let comment_id = path_id(comment_id, COMMENT_ID)?;
    pick(signed.query_pairs(), [b"organisation"])?;
    no_body(signed.body())?;
    store::set_pinned(state, standing(state)?, signed, &comment_id, pinned).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Turn comments off for one of the caller's posts, or limit them to followers.
///
/// The post's author stops accepting new comments under the post, with
/// `except=followers` from everybody but followers of the post's account, the
/// members of its organisation and the account itself. Comments
/// already published stay where they are, and a comment waiting for review
/// is not published until the post takes comments of its writer again.
/// Idempotent: 204 also when the post is set so already. A post of another account gets the same 404 as
/// a post the hub does not serve.
#[utoipa::path(
    put,
    path = "/by-post/{post_id}/closed",
    tag = "comments",
    params(
        ("post_id" = String, Path, description = "The post, 66 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "The id of the organisation whose post it is, 32 lowercase hex digits. Its editors, admins and owners act as the post's author."),
        ("except" = Option<String>, Query, description = "`followers`: the post still takes comments from followers. Left out, from nobody."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "Comments are off for the post, but for those of `except`."),
        (
            status = 400,
            description = "`malformed`: the post id is not 66 lowercase hex digits with a known \
                           hash algorithm, or the request has another query or a body. Or the \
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
                           is not the caller's. \
                           `organisation_not_found`: the caller is no editor, admin or owner of an \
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
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
pub(super) async fn close_comments(
    State(state): State<AppState>,
    post_id: PathParam,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let [_, except] = pick(signed.query_pairs(), [b"organisation", b"except"])?;
    let commenters = match except {
        None => Commenters::Nobody,
        Some(b"followers") => Commenters::Followers,
        Some(_) => return Err(malformed("except is followers, or left out.")),
    };
    set_commenters(&state, post_id, &signed, commenters).await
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
    params(
        ("post_id" = String, Path, description = "The post, 66 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "The id of the organisation whose post it is, 32 lowercase hex digits. Its editors, admins and owners act as the post's author."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "Comments are on for the post."),
        (
            status = 400,
            description = "`malformed`: the post id is not 66 lowercase hex digits with a known \
                           hash algorithm, or the request has another query or a body. Or the \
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
                           is not the caller's. \
                           `organisation_not_found`: the caller is no editor, admin or owner of an \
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
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
pub(super) async fn open_comments(
    State(state): State<AppState>,
    post_id: PathParam,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    pick(signed.query_pairs(), [b"organisation"])?;
    set_commenters(&state, post_id, &signed, Commenters::Everyone).await
}

async fn set_commenters(
    state: &AppState,
    post_id: PathParam,
    signed: &SignedRequest,
    commenters: Commenters,
) -> Result<StatusCode, Failure> {
    let post_id = path_id(post_id, POST_ID)?;
    no_body(signed.body())?;
    store::set_commenters(
        state,
        posts(state)?,
        standing(state)?,
        signed,
        &post_id,
        commenters,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
