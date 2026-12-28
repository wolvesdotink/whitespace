//! The routes that give a reader the small preview of a photo on somebody's
//! own computer. They ask who reads it as the relay does.

use ws_core::Reader;

use super::relay::ids;
use super::*;
use crate::previews::preview;
use crate::relay::Viewer;

fn answer(preview: Vec<u8>) -> Response {
    let headers = [
        (header::CONTENT_TYPE, "image/webp"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    ];
    (headers, preview).into_response()
}

/// Load the small preview of a photo on somebody's own computer.
///
/// For a photo of a post or a story that everyone reads. An app shows it while
/// the computer that keeps the photo is slow or does not answer. The preview is
/// the hub's word: the author did not sign it. The hub does not ask the
/// computer, and stores nothing about who asked: the request is not signed.
#[utoipa::path(
    get,
    path = "/previews/{post_or_story_id}/{object_id}",
    tag = "media",
    params(
        ("post_or_story_id" = String, Path, description = "The id of the post or the story that shows the photo, 66 lowercase hex digits."),
        ("object_id" = String, Path, description = "The content id of the photo, 66 lowercase hex digits."),
    ),
    security((), ("whitespace_reading_pass" = [])),
    responses(
        (status = 200, description = "The preview, at most 64 KiB.", body = [u8], content_type = "application/octet-stream"),
        (status = 400, description = "`malformed`: an id does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = ws_core::SIGN_IN_REQUIRED, body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`: whatever the reason, the hub has no such preview for this reader: there is no such post or story, or not for everyone, or it does not show this photo, or the photo is not on somebody's own computer.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`hosted_storage_off`: the hub runs without hosted storage, where the previews are.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn get_preview(
    State(state): State<AppState>,
    path: Result<Path<(String, String)>, PathRejection>,
    reader: Reader,
) -> Result<Response, Failure> {
    let [content, photo] = ids(path)?;
    let viewer = Viewer::Unknown(reader);
    Ok(answer(
        preview(&state, hosted(&state)?, content, photo, viewer).await?,
    ))
}

/// Load the small preview of a photo of a post or a story in a private project.
///
/// As the unsigned route, and also for what the caller reads as a member of a
/// project. An app asks here only after the unsigned route said `not_found`
/// about something in a project, since the hub learns who asks.
#[utoipa::path(
    get,
    path = "/previews-for-members/{post_or_story_id}/{object_id}",
    tag = "media",
    params(
        ("post_or_story_id" = String, Path, description = "The id of the post or the story that shows the photo, 66 lowercase hex digits."),
        ("object_id" = String, Path, description = "The content id of the photo, 66 lowercase hex digits."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The preview, at most 64 KiB.", body = [u8], content_type = "application/octet-stream"),
        (status = 400, description = "`malformed`: an id does not parse, or the request has a query or a body. Or the signature header does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`: whatever the reason, the hub has no such preview for the caller.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`hosted_storage_off`: the hub runs without hosted storage, where the previews are.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn get_preview_for_member(
    State(state): State<AppState>,
    path: Result<Path<(String, String)>, PathRejection>,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    let [content, photo] = ids(path)?;
    if !signed.query_pairs().is_empty() {
        return Err(malformed("This route takes no query."));
    }
    no_body(signed.body())?;
    let viewer = Viewer::Person(signed.caller().account());
    Ok(answer(
        preview(&state, hosted(&state)?, content, photo, viewer).await?,
    ))
}

/// The routes, in the relay's rate limit class.
pub(super) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(LimitClass::MediaRelay, routes!(get_preview)))
        .routes(limited(
            LimitClass::MediaRelay,
            routes!(get_preview_for_member),
        ))
}
