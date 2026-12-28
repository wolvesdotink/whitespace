//! The routes of the places a post can be about.

use axum::Json;
use axum::extract::{Path, RawQuery, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AppState, Area, AreaView, LimitClass, Problem, Reader, SignedRequest, limited,
    open_to_suspended,
};

use super::{
    Failure, Kind, Listed, PathParam, PostPage, audience, decode, list_posts, malformed,
    page_limit, path_post_id, pick, unsigned_query,
};
use crate::store::{self, About};

pub(super) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(open_to_suspended(limited(
            LimitClass::PostWrite,
            routes!(put_post_area),
        )))
        .routes(limited(LimitClass::PostRead, routes!(list_areas)))
        .routes(limited(LimitClass::PostRead, routes!(list_area_posts)))
}

/// The places that a post can be about.
#[derive(Debug, Serialize, ToSchema)]
struct Areas {
    /// Every place, in the order of the ids.
    areas: Vec<AreaView>,
    /// The ids of those with at least 10 posts from at least 4 accounts that
    /// everyone reads, posts about the places inside counted. The hub finds them
    /// once an hour.
    with_posts: Vec<String>,
}

/// The place a post is about.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct PostArea {
    /// The id of a place of `GET /posts/areas`, or null for none.
    area: Option<String>,
}

/// Say which place a post is about.
///
/// The author says that the post is about one place of the list, about another
/// one or about none, at any time, and an editor, an admin or an owner of an
/// organisation does so for a post in its voice. It says nothing about where
/// anybody is. The post itself does not change, and no signature of it covers the
/// place. The hub keeps the current place alone, and not the request. Idempotent.
#[utoipa::path(
    put, path = "/{post_id}/area", tag = "posts",
    params(
        ("post_id" = String, Path, description = "The post id, 66 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "The id of the organisation whose post it is, 32 lowercase hex digits."),
    ),
    request_body(content = PostArea, description = "The place the post is about."),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The post is about this place, or about none."),
        (status = 400, description = "`malformed`: the path, the query or the body does not parse, or the list has no such place. Or the signature header does not parse.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`account_suspended`: a suspended person only takes the place off a post of their own.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`post_not_found`: no post of the caller, or of the organisation, has this id, or a moderator removed it. `organisation_not_found`: the caller is no editor, admin or owner of an organisation with this id that has a voice key.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`area_removed`: a moderator took this place off the post, and the decision stands. Any other place, or none, is taken.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted the caller's account.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is larger than any body this module reads.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn put_post_area(
    State(state): State<AppState>,
    post_id: PathParam,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let post_id = path_post_id(post_id)?;
    pick(signed.query_pairs(), [b"organisation"])?;
    let body: PostArea = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body does not name a place, or null."))?;
    let area = body.area.as_deref().map(listed_area).transpose()?;
    if area.is_some() {
        signed.caller().refuse_suspended()?;
    }
    store::set_area(&state, &signed, &post_id, area).await?;
    Ok(StatusCode::NO_CONTENT)
}

fn listed_area(id: &str) -> Result<Area, Failure> {
    Area::from_id(id).ok_or_else(|| malformed("The list has no such place."))
}

/// The places a post can be about.
///
/// Every country, and in 32 European countries their regions and their towns with
/// at least 100,000 people. The whole list at once, so that the hub never learns
/// which place somebody looks for.
#[utoipa::path(
    get, path = "/areas", tag = "posts",
    responses(
        (status = 200, description = "Every place.", body = Areas),
        (status = 400, description = "`malformed`: the request has a query.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn list_areas(
    State(state): State<AppState>,
    query: RawQuery,
) -> Result<Json<Areas>, Failure> {
    pick(unsigned_query(&query)?.pairs(), [])?;
    Ok(Json(Areas {
        areas: Area::all().map(AreaView::from).collect(),
        with_posts: store::areas::with_posts(state.pool()).await?,
    }))
}

/// The posts about one place.
///
/// The posts whose authors said that they are about this place or one inside it,
/// newest first as in `GET /posts/by-account/{account}`, for the same readers as
/// `GET /posts/explore`. A post in a project that is not public is not among them,
/// and no highlight is. The place is its author's word, by the hub, which no
/// signature covers.
#[utoipa::path(
    get, path = "/by-area/{area}", tag = "posts",
    params(
        ("area" = String, Path, description = "The id of a place of `GET /posts/areas`."),
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many posts a page holds at most: 1 to 50, by default 20.", minimum = 1, maximum = 50),
    ),
    security((), ("whitespace_reading_pass" = [])),
    responses(
        (status = 200, description = "One page of the posts about the place, newest first.", body = PostPage),
        (status = 400, description = "`malformed`: the list has no such place, or the query has another parameter, or one twice. `invalid_cursor`: the cursor is malformed or belongs to another list. `invalid_limit`: the limit is not a whole number from 1 to 50.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = ws_core::READING_PASS_REFUSED,
            body = Problem, content_type = "application/problem+json"),
        (status = 500, description = "Internal error.",
            body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`hub_key_unusable` or `busy`, as for `GET /posts/{post_id}`.",
            body = Problem, content_type = "application/problem+json",
            headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only."))),
    ),
)]
async fn list_area_posts(
    State(state): State<AppState>,
    reader: Reader,
    area: PathParam,
    query: RawQuery,
) -> Result<Json<PostPage>, Failure> {
    let Path(area) = area.map_err(|_| malformed("The path does not name a place."))?;
    let area = listed_area(&area)?;
    let query = unsigned_query(&query)?;
    let [cursor, limit] = pick(query.pairs(), [b"cursor", b"limit"])?;
    let place = (
        Listed::About(About::Area(area)),
        decode(Kind::Area, cursor)?,
        page_limit(limit)?,
    );
    let audience = audience(&state, reader)?;
    let page = list_posts(&state, &audience, Some(Kind::Area), place).await?;
    Ok(Json(page))
}
