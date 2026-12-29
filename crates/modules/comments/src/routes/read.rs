//! The routes that read: a person's own comments, and the pages of a post.

use axum::Json;
use axum::extract::{RawQuery, State};
use ws_core::{
    ActingRole, AnsweredStanding, AppState, Problem, Reader, SignedRequest, reading_account,
};
use ws_protocol::{AccountId, ContentId, KeyId};

use super::bodies::{
    CommentDirectory, CommentPage, MyComments, OwnComment, WithheldComment, own_view,
    published_view,
};
use super::parse::{
    COMMENT_ID, POST_ID, PathParam, device_key, mine_cursor, no_body, page_limit, path_id, pick,
    post_cursor, read_mine_cursor, read_post_cursor, unsigned_query,
};
use super::{cases, directory, hub, posts, standing};
use crate::error::{Code, Failure};
use crate::store::{self, Commenters, Listed, Own, Readers, Shown};
use crate::text;

/// A read makes at most three attempts to assemble a page whose comments
/// agree with the directory's standings.
const READ_ATTEMPTS: usize = 3;

/// The 503 answer of a read of one's own comments.
const NO_ANSWERS: &str = "`hub_key_unusable`: the directory cannot serve with its current \
    configuration or key. `busy`: it reached its work limit. Retry after the number of seconds in \
    `Retry-After`. A database failure can also return 503.";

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
/// into the [`ws_core::HubDirectory`], or `None` if a comment of the page, or the
/// one after it, is no longer eligible by them, and the read must start
/// again.
async fn directory_answers(
    state: &AppState,
    page: &store::Page,
) -> Result<Option<CommentDirectory>, Failure> {
    if page.sent().next().is_none() && page.following.is_none() {
        return Ok(Some(CommentDirectory::default()));
    }
    let hub = hub(state)?;
    let mut signers: Vec<KeyId> = page
        .sent()
        .chain(&page.following)
        .map(|c| c.signer_key_id)
        .collect();
    signers.sort_unstable();
    signers.dedup();
    let mut media: Vec<KeyId> = page.sent().map(|c| c.media_key_id).collect();
    media.sort_unstable();
    media.dedup();
    let answers = hub.answers(state, &signers, &media).await?;
    if !page
        .sent()
        .chain(&page.following)
        .all(|c| eligible(&answers.standings, c))
    {
        return Ok(None);
    }
    let sent: Vec<KeyId> = page.sent().map(|c| c.signer_key_id).collect();
    let key_standings = answers
        .standings
        .iter()
        .zip(&answers.key_standings)
        .filter(|(standing, _)| sent.contains(&standing.key_id))
        .map(|(_, bytes)| text::base64(bytes))
        .collect();
    let hub_key_certificates = if sent.is_empty() {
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

/// The directory answers for the device keys that signed the writer's own
/// comments `own`, revoked ones included.
async fn own_directory(state: &AppState, own: &[Own]) -> Result<CommentDirectory, Failure> {
    if own.is_empty() {
        return Ok(CommentDirectory::default());
    }
    let signers: Vec<KeyId> = own.iter().map(|own| own.signer_key_id).collect();
    let answers = hub(state)?.answers(state, &signers, &[]).await?;
    let encoded = |list: &[Vec<u8>]| list.iter().map(|bytes| text::base64(bytes)).collect();
    Ok(CommentDirectory {
        key_standings: encoded(&answers.key_standings),
        hub_key_certificates: encoded(&answers.hub_key_certificates),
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
        (status = 503, description = NO_ANSWERS, body = Problem, content_type = "application/problem+json", headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only."))),
    ),
)]
pub(super) async fn get_comment(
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
    let directory = Some(own_directory(&state, std::slice::from_ref(&own)).await?);
    let view = own_view(&own)?;
    Ok(Json(OwnComment { directory, ..view }))
}

/// Read one of the caller's comments that a moderator removed.
///
/// A comment a moderator's decision withholds answers as a deleted one on
/// every other route, its writer's included. Its writer reads it here, so
/// they can see which comment a statement of reasons at
/// `GET /moderation/statements` names, with the case id it names. A
/// comment that is not withheld, one of another account, an id the hub
/// never received and one whose writer may not know of the decision yet get the
/// same 404.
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
        (status = 500, description = "Internal error.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = NO_ANSWERS, body = Problem, content_type = "application/problem+json", headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only."))),
    ),
)]
pub(super) async fn get_withheld(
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
        cases(&state)?,
        &signed.caller().account(),
        &comment_id,
    )
    .await?;
    let directory = own_directory(&state, std::slice::from_ref(&own)).await?;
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
        directory,
    }))
}

/// The caller's comments that are not published.
///
/// The caller's comments that wait for review, were sent back, were held,
/// could not be reviewed or were hidden by the post's author, newest first by the time the hub received
/// them and, within one second, by comment id descending, with the reason
/// for each one sent back or held. Published and deleted comments are not
/// in this list.
///
/// With `device` every comment that this device key of the caller signed and
/// that is neither deleted nor withheld, so the published ones too, also after
/// the key stopped acting for the account.
#[utoipa::path(
    get,
    path = "/mine",
    tag = "comments",
    params(
        ("device" = Option<String>, Query, description = "The key id of a device of the caller, 64 lowercase hex digits. A key of nobody or of another account signed nothing here."),
        ("cursor" = Option<String>, Query, description = "A place in the list, as the `next_cursor` of the page before gives it. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many comments a page holds at most: 1 to 50, by default 20.", minimum = 1, maximum = 50),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page of the caller's comments that are not published, or that the device signed, newest first.", body = MyComments),
        (
            status = 400,
            description = "`malformed`: the query has another parameter, or one twice, or `device` \
                           is no key id, or the request has a body. `invalid_cursor`: the cursor is malformed or \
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
        (status = 500, description = "Internal error.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = NO_ANSWERS, body = Problem, content_type = "application/problem+json", headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only."))),
    ),
)]
pub(super) async fn list_mine(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<MyComments>, Failure> {
    let allowed: [&[u8]; 3] = [b"cursor", b"limit", b"device"];
    let [cursor, limit, device] = pick(signed.query_pairs(), allowed)?;
    let device = device.map(device_key).transpose()?;
    let before = read_mine_cursor(cursor)?;
    let limit = page_limit(limit)?;
    no_body(signed.body())?;
    let (list, next) = store::mine(
        state.pool(),
        standing(&state)?,
        &signed.caller().account(),
        device,
        before,
        limit,
    )
    .await?;
    Ok(Json(MyComments {
        comments: list.iter().map(own_view).collect::<Result<_, _>>()?,
        directory: own_directory(&state, &list).await?,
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
///
/// The first page also names the comment the post's author pinned, in
/// `pinned`, wherever it stands in the list.
#[utoipa::path(
    get,
    path = "/by-post/{post_id}",
    tag = "comments",
    params(
        ("post_id" = String, Path, description = "The post, 66 lowercase hex digits."),
        ("cursor" = Option<String>, Query, description = "A place in the list, as the `next_cursor` of the page before gives it. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many comments a page holds at most: 1 to 50, by default 20.", minimum = 1, maximum = 50),
    ),
    security((), ("whitespace_reading_pass" = [])),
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
        (status = 401, description = ws_core::SIGN_IN_REQUIRED, body = Problem, content_type = "application/problem+json"),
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
pub(super) async fn list_post_comments(
    State(state): State<AppState>,
    reader: Reader,
    post_id: PathParam,
    query: RawQuery,
) -> Result<Json<CommentPage>, Failure> {
    let post_id = path_id(post_id, POST_ID)?;
    let query = unsigned_query(&query)?;
    let [cursor, limit] = pick(query.pairs(), [b"cursor", b"limit"])?;
    let reader = (&reader, None);
    post_page(&state, reader, &post_id, Listed::Published, cursor, limit).await
}

/// One page of the comments of `post_id` that `listed` names, with a
/// cursor and a limit as the query gave them.
async fn post_page(
    state: &AppState,
    (reader, member): (&Reader, Option<&AccountId>),
    post_id: &ContentId,
    listed: Listed,
    cursor: Option<&[u8]>,
    limit: Option<&[u8]>,
) -> Result<Json<CommentPage>, Failure> {
    let after = read_post_cursor(listed, cursor)?;
    let limit = page_limit(limit)?;
    let pages = state.pages();
    for _ in 0..READ_ATTEMPTS {
        let readers = Readers {
            directory: directory(state)?,
            hub: hub(state)?,
            posts: posts(state)?,
            standing: standing(state)?,
            reader,
            member,
            pages: &pages,
        };
        let page = store::page(state.pool(), &readers, post_id, listed, after, limit)
            .await?
            .ok_or_else(|| {
                Failure::refuse(Code::PostNotFound, "The hub serves no post with this id.")
            })?;
        if let Some(answers) = directory_answers(state, &page).await? {
            let next_cursor = page.next.map(|position| post_cursor(listed, position));
            return Ok(Json(CommentPage {
                comments: page.comments.iter().map(published_view).collect(),
                directory: answers,
                next_cursor,
                pinned: page.pinned.as_ref().map(published_view),
                closed: page.commenters == Commenters::Nobody,
                followers_only: page.commenters == Commenters::Followers,
            }));
        }
    }
    Err(Failure::Busy)
}

/// The published comments of a post in a project, for its members.
///
/// The same page as `GET /comments/by-post/{post_id}`, also while the project
/// is not public, for a member of it and for an owner or admin of an
/// organisation that is one. Everybody else gets what everyone does.
#[utoipa::path(
    get,
    path = "/by-post/{post_id}/in-project",
    tag = "comments",
    params(
        ("post_id" = String, Path, description = "The post, 66 lowercase hex digits."),
        ("cursor" = Option<String>, Query, description = "A place in the list, as the `next_cursor` of the page before gives it. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many comments a page holds at most: 1 to 50, by default 20.", minimum = 1, maximum = 50),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page of the post's published comments, oldest first.", body = CommentPage),
        (status = 400, description = "`malformed`, `invalid_cursor`, `invalid_limit`: as for `GET /comments/by-post/{post_id}`, or the request has a body.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`post_not_found`: the hub serves the caller no post with this id.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is larger than any body this module reads.", body = Problem, content_type = "application/problem+json"),
        (status = 500, description = "Internal error.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`hub_key_unusable` or `busy`, as for `GET /comments/by-post/{post_id}`.", body = Problem, content_type = "application/problem+json", headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only."))),
    ),
)]
pub(super) async fn list_project_comments(
    State(state): State<AppState>,
    post_id: PathParam,
    signed: SignedRequest,
) -> Result<Json<CommentPage>, Failure> {
    let post_id = path_id(post_id, POST_ID)?;
    let [cursor, limit] = pick(signed.query_pairs(), [b"cursor", b"limit"])?;
    no_body(signed.body())?;
    let member = signed.caller().account();
    let listed = Listed::Published;
    let reader = (&Reader::signed_in(), Some(&member));
    post_page(&state, reader, &post_id, listed, cursor, limit).await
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
        ("organisation" = Option<String>, Query, description = "The id of the organisation whose post it is, 32 lowercase hex digits. Its editors, admins and owners act as the post's author."),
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
pub(super) async fn list_hidden(
    State(state): State<AppState>,
    post_id: PathParam,
    signed: SignedRequest,
) -> Result<Json<CommentPage>, Failure> {
    let post_id = path_id(post_id, POST_ID)?;
    let names: [&[u8]; 3] = [b"cursor", b"limit", b"organisation"];
    let [cursor, limit, _] = pick(signed.query_pairs(), names)?;
    no_body(signed.body())?;
    let author = reading_account(&state, &signed, ActingRole::Editor).await?;
    let listed = Listed::HiddenFor(author);
    let member = signed.caller().account();
    let reader = (&Reader::signed_in(), Some(&member));
    post_page(&state, reader, &post_id, listed, cursor, limit).await
}
