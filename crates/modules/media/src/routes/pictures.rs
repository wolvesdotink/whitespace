//! The pictures of pages, `/media/pictures`.

use axum::http::HeaderMap;
use ws_core::{READING_PASS_HEADER, Reader, sign_in_required};

use super::*;
use crate::store::pictures::{self, Access};

/// `Cache-Control` of a picture. A page names its picture by content id, so a
/// new picture has a new address at once, and a removed one is shown by a
/// browser that holds it for five minutes at most. No shared cache keeps one.
const PICTURE_CACHE: &str = "private, max-age=300";

/// The routes.
pub(super) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(
            LimitClass::ProfileWrite,
            routes!(put_picture, delete_picture),
        ))
        .routes(limited(LimitClass::PictureRead, routes!(get_picture)))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(get_member_picture),
        ))
}

/// The picture of a page.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PictureView {
    /// The content id of the picture, 66 lowercase hex digits. The page names
    /// it as its `picture` from now on.
    pub picture: String,
}

fn page_id(text: &str) -> Option<AccountId> {
    text::parse_hex(text.as_bytes()).map(AccountId::from_bytes)
}

fn page_path(path: PathParam) -> Result<AccountId, Failure> {
    path.ok()
        .and_then(|Path(page)| page_id(&page))
        .ok_or_else(|| malformed("The path takes a page of 32 lowercase hex digits."))
}

fn no_query(signed: &SignedRequest) -> Result<(), Failure> {
    if signed.query_pairs().is_empty() {
        return Ok(());
    }
    Err(malformed("This route takes no query."))
}

/// Set the picture of a page.
///
/// The page is the caller's own, by their account id, or that of an
/// organisation or a project the caller is an owner or an admin of, a project
/// also through an organisation that they act for there. The body is the picture
/// itself: a baseline JPEG, square, 64 to 384 pixels on a side, at most
/// 128 KiB, without metadata that names a place, a person or a device. The app
/// crops it. The hub checks it as an image of a post and keeps it for no
/// account, so it counts to nobody's storage. Setting the picture the page has
/// changes nothing.
#[utoipa::path(
    put,
    path = "/pictures/{page}",
    tag = "media",
    params(("page" = String, Path, description = "The account, organisation or project, 32 lowercase hex digits.")),
    request_body(content = [u8], content_type = "application/octet-stream", description = "The JPEG file."),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The page shows this picture.", body = PictureView),
        (status = 400, description = "`malformed`: the path does not parse, or the request has a query. `over_limit`: more than 128 KiB. Or the signature header does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`delisted`: the hub delisted these bytes.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`: the caller edits no page with this id.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`picture_removed`: a moderation decision removed these bytes from this page.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted the caller's account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is larger than any body this module reads.", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`picture_dimensions`: no square, or fewer than 64 or more than 384 pixels on a side. Or a code that starts with `image_`, as for an image of a post.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`hosted_storage_off`: the hub runs without hosted storage. `unavailable`: the hosted provider is not ready, with `Retry-After`.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn put_picture(
    State(state): State<AppState>,
    page: PathParam,
    signed: SignedRequest,
) -> Result<Json<PictureView>, Failure> {
    let page = page_path(page)?;
    no_query(&signed)?;
    let bytes = signed.body().to_vec();
    let picture = pictures::set(&state, &signed, &page, bytes).await?;
    Ok(Json(PictureView {
        picture: picture.to_text(),
    }))
}

/// Remove the picture of a page.
///
/// For who may set it. Succeeds for a page without one.
#[utoipa::path(
    delete,
    path = "/pictures/{page}",
    tag = "media",
    params(("page" = String, Path, description = "The account, organisation or project, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The page has no picture."),
        (status = 400, description = "`malformed`: the path does not parse, or the request has a query or a body. Or the signature header does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`: the caller edits no page with this id.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted the caller's account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is larger than any body this module reads.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn delete_picture(
    State(state): State<AppState>,
    page: PathParam,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let page = page_path(page)?;
    no_query(&signed)?;
    no_body(signed.body())?;
    pictures::remove(&state, &signed, &page).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Read the picture of a page.
///
/// For whoever reads the page: the picture of an organisation or a project
/// needs a reading pass, and so does that of a person who shows their page only
/// to people who are signed in. Only the picture the page names now is
/// answered. The hub writes nothing about who read it.
#[utoipa::path(
    get,
    path = "/pictures/{page}/{content_id}",
    tag = "media",
    params(
        ("page" = String, Path, description = "The account, organisation or project, 32 lowercase hex digits."),
        ("content_id" = String, Path, description = "The `picture` that the page names, 66 lowercase hex digits."),
    ),
    security((), ("whitespace_reading_pass" = [])),
    responses(
        (status = 200, description = "The JPEG file.", body = [u8], content_type = "application/octet-stream", headers(
            ("Cache-Control" = String, description = "`private, max-age=300`"),
            ("ETag" = String, description = "The content id in quotes."),
            ("Vary" = String, description = "`whitespace-reading-pass`"),
        )),
        (status = 304, description = "The picture is the one `If-None-Match` names."),
        (status = 400, description = "`malformed`: the path does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = ws_core::SIGN_IN_REQUIRED, body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`: the page does not show this picture, or the hub shows no such page.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`hosted_storage_off`: the hub runs without hosted storage. `unavailable`: the hosted provider is not ready, with `Retry-After`.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn get_picture(
    State(state): State<AppState>,
    reader: Reader,
    path: PicturePath,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    answer(&state, &reader, None, path, &headers).await
}

/// Read the picture of a page as one of its members.
///
/// As `GET /media/pictures/{page}/{content_id}`, and also for a page that only
/// its members read: a private project, an organisation that is not verified,
/// a page that a decision removed, and the caller's own.
#[utoipa::path(
    get,
    path = "/member-pictures/{page}/{content_id}",
    tag = "media",
    params(
        ("page" = String, Path, description = "The account, organisation or project, 32 lowercase hex digits."),
        ("content_id" = String, Path, description = "The `picture` that the page names, 66 lowercase hex digits."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The JPEG file, with `Cache-Control: private, max-age=300`.", body = [u8], content_type = "application/octet-stream"),
        (status = 304, description = "The picture is the one `If-None-Match` names."),
        (status = 400, description = "`malformed`: the path does not parse, or the request has a query or a body. Or the signature header does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`: the page does not show this picture, or the hub does not show the caller this page.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is larger than any body this module reads.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`hosted_storage_off`: the hub runs without hosted storage. `unavailable`: the hosted provider is not ready, with `Retry-After`.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn get_member_picture(
    State(state): State<AppState>,
    path: PicturePath,
    headers: HeaderMap,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    no_query(&signed)?;
    no_body(signed.body())?;
    let member = signed.caller().account();
    answer(&state, &Reader::signed_in(), Some(&member), path, &headers).await
}

/// The page and the content id of a path, as [`PathParam`].
type PicturePath = Result<Path<(String, String)>, PathRejection>;

async fn answer(
    state: &AppState,
    reader: &Reader,
    member: Option<&AccountId>,
    path: PicturePath,
    asked: &HeaderMap,
) -> Result<Response, Failure> {
    let ids = path
        .ok()
        .and_then(|Path((page, picture))| page_id(&page).zip(text::parse_content_id(&picture)));
    let (page, picture) = ids.ok_or_else(|| {
        malformed("The path takes a page of 32 and a content id of 66 lowercase hex digits.")
    })?;
    let not_found = || Failure::refuse(Code::NotFound, "The page does not show this picture.");
    let size = match pictures::access(state, reader, member, &page, &picture).await? {
        Access::Open(size) => size,
        Access::SignedIn => return Ok(sign_in_required()),
        Access::Closed => return Err(not_found()),
    };
    let tag = format!("\"{}\"", picture.to_text());
    let held = asked.get(header::IF_NONE_MATCH);
    let mut response = if held.is_some_and(|held| held.as_bytes() == tag.as_bytes()) {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        let bytes = pictures::bytes(hosted(state)?, picture, size).await?;
        let bytes = bytes.ok_or(Failure::Internal("the provider lost the picture of a page"))?;
        ([(header::X_CONTENT_TYPE_OPTIONS, "nosniff")], bytes).into_response()
    };
    let tag = HeaderValue::from_str(&tag).map_err(|_| Failure::Internal("an id is no header"))?;
    let headers = response.headers_mut();
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(PICTURE_CACHE),
    );
    headers.insert(header::ETAG, tag);
    headers.append(header::VARY, HeaderValue::from_static(READING_PASS_HEADER));
    Ok(response)
}
