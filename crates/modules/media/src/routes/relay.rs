//! The routes that bring a photo from somebody's own computer to a viewer. The
//! path after the post or the story is that of a storage provider, so an app
//! asks here as it asks any provider.

use ws_core::Reader;

use super::*;
use crate::relay::{Relayed, Viewer, relayed};

pub(super) fn ids(
    path: Result<Path<(String, String)>, PathRejection>,
) -> Result<[ContentId; 2], Failure> {
    let ids = path.ok().and_then(|Path((content, photo))| {
        Some([
            text::parse_content_id(&content)?,
            text::parse_content_id(&photo)?,
        ])
    });
    ids.ok_or_else(|| malformed("The path takes two ids of 66 lowercase hex digits."))
}

fn answer(relayed: Relayed) -> Result<Response, Failure> {
    let media_type = relayed.media_type.mime();
    let media_type = media_type.ok_or(Failure::Internal("a photo without a media type"))?;
    let headers = [
        (header::CONTENT_TYPE, HeaderValue::from_static(media_type)),
        (header::CONTENT_LENGTH, HeaderValue::from(relayed.size)),
        (
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ),
    ];
    Ok((headers, relayed.body).into_response())
}

/// Load a photo from the computer it is stored on, through the hub.
///
/// For a photo of a post or a story that everyone reads and whose author keeps
/// their photos on a computer of their own. The hub fetches it there, so
/// whoever runs that computer does not see who looks. It checks the size and
/// the content id first and sends nothing else. It stores no copy, and nothing
/// about who asked: the request is not signed.
#[utoipa::path(
    get,
    path = "/relay/{post_or_story_id}/v1/objects/{object_id}",
    tag = "media",
    params(
        ("post_or_story_id" = String, Path, description = "The id of the post or the story that shows the photo, 66 lowercase hex digits."),
        ("object_id" = String, Path, description = "The content id of the photo, 66 lowercase hex digits."),
    ),
    security((), ("whitespace_reading_pass" = [])),
    responses(
        (status = 200, description = "The photo, with the media type its manifest names.", body = [u8], content_type = "application/octet-stream"),
        (status = 400, description = "`malformed`: an id does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = ws_core::SIGN_IN_REQUIRED, body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`relay_off`: this hub relays no photos; load it from its provider. `not_found`: whatever the reason, the hub relays no such photo to this reader: there is no such post or story, or not for everyone, or it does not show this photo, or no such computer holds it.", body = Problem, content_type = "application/problem+json"),
        (
            status = 503,
            description = "`unavailable`: the computer does not answer, or the hub is busy with other photos.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = String, description = "Seconds to wait before asking again.")),
        ),
    ),
)]
async fn get_relayed(
    State(state): State<AppState>,
    path: Result<Path<(String, String)>, PathRejection>,
    reader: Reader,
) -> Result<Response, Failure> {
    let [content, photo] = ids(path)?;
    answer(relayed(&state, content, photo, Viewer::Unknown(reader)).await?)
}

/// Load a photo of a post or a story in a private project through the hub.
///
/// As the unsigned route, and also for what the caller reads as a member of a
/// project. An app asks here only after the unsigned route said `not_found`
/// about something in a project, since the hub learns who asks.
#[utoipa::path(
    get,
    path = "/relay-for-members/{post_or_story_id}/v1/objects/{object_id}",
    tag = "media",
    params(
        ("post_or_story_id" = String, Path, description = "The id of the post or the story that shows the photo, 66 lowercase hex digits."),
        ("object_id" = String, Path, description = "The content id of the photo, 66 lowercase hex digits."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The photo, with the media type its manifest names.", body = [u8], content_type = "application/octet-stream"),
        (status = 400, description = "`malformed`: an id does not parse, or the request has a query or a body. Or the signature header does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`relay_off`: this hub relays no photos; load it from its provider. `not_found`: whatever the reason, the hub relays no such photo to the caller.", body = Problem, content_type = "application/problem+json"),
        (
            status = 503,
            description = "`unavailable`: the computer does not answer, or the hub is busy with other photos.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = String, description = "Seconds to wait before asking again.")),
        ),
    ),
)]
async fn get_relayed_for_member(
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
    answer(relayed(&state, content, photo, viewer).await?)
}

/// The routes, in the relay's rate limit class.
pub(super) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(LimitClass::MediaRelay, routes!(get_relayed)))
        .routes(limited(
            LimitClass::MediaRelay,
            routes!(get_relayed_for_member),
        ))
}
