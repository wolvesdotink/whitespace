//! The HTTP routes of the stories module, mounted under `/stories`.
//!
//! Publishing and deleting are signed and act for the account that signed, or
//! for an organisation it is at least an editor of.
//! Reading an account's live stories is not signed, as a creator's posts
//! are not: an unsigned read carries no account or device, so the hub
//! learns nothing about who reads a story. Which followed accounts have a
//! live story is signed, as the following feed is, since the answer
//! depends on whom the caller follows; it carries no story, and the hub
//! keeps nothing of it.

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{DefaultBodyLimit, Path, RawQuery, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::map_response;
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AccountStanding, ActingRole, AppState, FollowGraph, HubDirectory, HubRecordSigner,
    KeyDirectory, LimitClass, ManifestRecords, ObjectHints, Problem, Reader, SeenContent,
    SignedRequest, ViewCounts, asked_ids, limited, parse_hex, reading_account, seen_ids,
};
use ws_protocol::limits::MAX_ENVELOPE_LEN;
use ws_protocol::story::{MentionOpening, SignedStory};
use ws_protocol::{AccountId, ContentId, KeyId, UnixTime};

use crate::bodies::{
    DisplayHints, FollowedStories, FollowedStory, NewStory, StoryDirectory, StoryOrder, StoryPage,
    StoryPublished, StoryPublisher, StoryView,
};
use crate::error::{Code, Failure};
use crate::store::{self, Outcome, Served};

/// The largest body the module reads: the JSON of a publication with the
/// largest envelope the protocol allows, in base64url, and room for the
/// project and who reads it, the opening of a mention, the draft and the member names.
pub const BODY_LIMIT_BYTES: usize = MAX_ENVELOPE_LEN
    .div_ceil(3)
    .saturating_mul(4)
    .saturating_add(256);

/// The routes, with their rate limit classes: a publication and a deletion
/// spend the budget of posts, `post_write`, since each verifies a signature
/// and a publication is signed by the same hub media key; the read is a
/// public read a viewer makes many of, `post_read`; the followed accounts
/// with a live story are a read of the follow set the app makes next to
/// the following feed, `feed`.
pub(crate) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(
            LimitClass::PostWrite,
            routes!(put_story, delete_story),
        ))
        .routes(limited(LimitClass::PostWrite, routes!(delete_story_page)))
        .routes(limited(
            LimitClass::PostWrite,
            routes!(delete_story_mention),
        ))
        .routes(limited(LimitClass::PostRead, routes!(account_stories)))
        .routes(limited(LimitClass::Feed, routes!(following_stories)))
        .routes(limited(LimitClass::AccountRead, routes!(project_stories)))
        .routes(limited(LimitClass::AccountRead, routes!(device_stories)))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(get_story_publisher),
        ))
        .routes(limited(LimitClass::View, routes!(count_story_views)))
        .routes(limited(LimitClass::AccountRead, routes!(get_story_views)))
        .layer(DefaultBodyLimit::max(BODY_LIMIT_BYTES))
        .layer(map_response(no_store))
}

/// A story must stop being served at its end and at its deletion, so no
/// cache may keep an answer.
async fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn malformed(detail: &'static str) -> Failure {
    Failure::refuse(Code::Malformed, detail)
}

type PathParam = Result<Path<String>, PathRejection>;

fn path_story_id(path: PathParam) -> Result<ContentId, Failure> {
    let refused = || malformed("A story id is 66 lowercase hex digits.");
    let Ok(Path(text)) = path else {
        return Err(refused());
    };
    ContentId::from_text(&text).map_err(|_| refused())
}

fn path_account(path: PathParam) -> Result<AccountId, Failure> {
    let refused = || malformed("An account id is 32 lowercase hex digits.");
    let Ok(Path(text)) = path else {
        return Err(refused());
    };
    let lowercase_hex = |c: u8| matches!(c, b'0'..=b'9' | b'a'..=b'f');
    if text.len() != 32 || !text.bytes().all(lowercase_hex) {
        return Err(refused());
    }
    let mut bytes = [0u8; 16];
    for (byte, pair) in bytes.iter_mut().zip(text.as_bytes().as_chunks::<2>().0) {
        *byte = std::str::from_utf8(pair)
            .ok()
            .and_then(|pair| u8::from_str_radix(pair, 16).ok())
            .ok_or_else(refused)?;
    }
    Ok(AccountId::from_bytes(bytes))
}

/// Refuses a body, and any query but one `organisation`, whose value
/// [`ws_core::acting_account`] and [`reading_account`] check. Returns whether
/// it is there.
fn for_organisation(signed: &SignedRequest) -> Result<bool, Failure> {
    let pairs = signed.query_pairs();
    if pairs
        .iter()
        .any(|(name, _)| name.as_slice() != b"organisation")
    {
        return Err(malformed("This route takes no query but organisation."));
    }
    nothing_else(false, signed.body())?;
    Ok(!pairs.is_empty())
}

/// Refuses a query or a body on a route that takes neither.
fn nothing_else(query: bool, body: &[u8]) -> Result<(), Failure> {
    if query {
        return Err(malformed("This route takes no query."));
    }
    if !body.is_empty() {
        return Err(malformed("This route takes no body."));
    }
    Ok(())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn wired<'a, T: ?Sized>(found: Option<&'a T>, what: &'static str) -> Result<&'a T, Failure> {
    found.ok_or(Failure::Internal(what))
}

fn directory(state: &AppState) -> Result<&dyn KeyDirectory, Failure> {
    wired(state.key_directory(), "the app has no key directory")
}

fn hub(state: &AppState) -> Result<&dyn HubDirectory, Failure> {
    wired(
        state.hub_directory(),
        "the app has no key directory that signs",
    )
}

fn standing(state: &AppState) -> Result<&dyn AccountStanding, Failure> {
    wired(state.account_standing(), "the app has no account standing")
}

fn graph(state: &AppState) -> Result<&dyn FollowGraph, Failure> {
    wired(state.follow_graph(), "the app has no follow graph")
}

fn media_key(state: &AppState) -> Result<&dyn HubRecordSigner, Failure> {
    wired(state.record_signer(), "the app has no signer of records")
}

fn manifest_records(state: &AppState) -> Result<&dyn ManifestRecords, Failure> {
    wired(state.manifest_records(), "the app has no manifest records")
}

/// Publish a story.
///
/// The body carries the story envelope the creator's device key signed.
/// The request must be signed by a device key of the story's account, and
/// binds the story id in its path. A story can name an organisation as its
/// account, signed with its voice key: then the request is signed by a device
/// key of an editor, an admin or an owner of it, whom no public read names.
/// With `project` the story is in that project and not on its account's page:
/// of a member of it, or of an organisation that is one, for which its owners
/// and admins ask. One sent while the project is private is for its members
/// alone, also once the project is public. A retry that names another project,
/// or none, changes nothing: the story stays where its first publication put it.
/// A story signed with a mention comes with its opening in `mention`, which the
/// hub serves beside the story until the mentioned person takes their name out;
/// a retry does not put it back.
/// With `draft` it is the part of a collaboration whose approved draft that is:
/// it shows the same, and mentions the same account. The hub reads `draft` when
/// it publishes the story: one that is published already stays what it was, and
/// sending it again with `draft` does not make the part live.
/// With `partnership` it counts for the paid month of that partnership, and names
/// who paid. A retry changes nothing there either.
/// For a text story, the hub checks the
/// publish rule of the text. For an image or a video story, the manifest
/// must already be published (`PUT /media/manifests/{id}`), must have an
/// expiry time, must be as fresh as the story, and must list no original the
/// story does not show; the image or the video must match 9:16. A video needs
/// a poster and an accepted scan. A hub takes video stories only when its
/// operator turned them on. Then the hub signs the publication record with P
/// and stores it with the story. The story is served until P plus 86400
/// seconds, one with media no longer than until its manifest expires.
///
/// A retry of a live story gets the record of its first publication, a
/// retry of an ended one `expired`. A deleted story id is never published
/// again.
#[utoipa::path(
    put,
    path = "/{story_id}",
    tag = "stories",
    params(("story_id" = String, Path, description = "The story id, 66 lowercase hex digits: the content id of the envelope in the body.")),
    request_body(content = NewStory, description = "The signed story envelope."),
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The hub published the story now.", body = StoryPublished),
        (status = 200, description = "The hub had published the story before, and it is live. The answer has the first record.", body = StoryPublished),
        (
            status = 400,
            description = "`malformed`: the path, the query or the body does not parse, or the \
                           story breaks the format. `story_id_mismatch`: the path names another \
                           story id than the envelope's. `over_limit`, `unknown_version`, \
                           `unknown_critical_extension`, `unsupported_algorithm`, \
                           `wrong_structure_type`: the envelope or the story. Or the signature \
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
            status = 403,
            description = "`wrong_signer`: the hub has no record of the story's signing key, the \
                           key is no device or voice key of the story's account, its revocation is \
                           recorded at or before the receipt time, or a hub key certificate names \
                           it; for a story with media, the same for the manifest's signing key. \
                           `bad_signature`: the signature does not verify. `wrong_account`: \
                           the story names another account than the request, which is no \
                           organisation the caller may publish for, or the manifest \
                           names another account than the story.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`page_not_found`: the caller, or the organisation the story names, is \
                           in no open project with this id, or the caller is no admin or owner of \
                           the organisation.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 410,
            description = "`account_deleted`: the hub deleted the caller's account, asked for a \
                           story in a project.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 409,
            description = "`manifest_mismatch`: a story names a manifest the hub does not \
                           hold, or whose account deleted it. `story_deleted`: the story id was \
                           deleted and is never published again. `page_not_public`: the website \
                           of the organisation the story names is not verified, a moderator \
                           removed its page, or none of its owners has an open account. \
                           `project_public`: the body says `members_only`, and the project is \
                           public or goes public with this paid part. \
                           `mention_refused`: the story cannot mention this account, which \
                           is the story's own, no person with an open account, not on the \
                           list of members of the private project the story is for, or in a block with whoever \
                           publishes. The answer does not say which. \
                           `draft_not_approved`: the other side of the collaboration did \
                           not approve `draft`, the story shows something else, or the story \
                           is a draft itself. \
                           `project_opens_later`: the story is a part with a price, and its \
                           project is public only from the time in `until` on. \
                           `partnership_not_running`: no paid month runs in `partnership`, or \
                           the story's account does not deliver in it. \
                           `media_not_scanned`: the hub \
                           holds no pixel size for the image or the poster, or has not finished \
                           with the video.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The body is larger than the largest story envelope in base64url.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 422,
            description = "`missing_partnership_label`: a story with `partnership` lacks the \
                           paid-partnership label. \
                           `unsupported_block`: the story's block is one this version cannot \
                           show, or a video while the hub takes no video stories. \
                           `not_yet_valid`: created at is more than 300 seconds after the hub \
                           clock. `expired`: created at is 300 seconds or more before the hub \
                           clock, the manifest is too old, or the story of a retry has ended. \
                           `unknown_source`: the block names no original of the manifest. \
                           `media_mismatch`: an original has a known type that is not what the \
                           block shows it as. `poster_missing`: the video has none. \
                           `media_refused`: the scan refused the video, or the hub delisted it. \
                           `duration_mismatch`: the video does not play for as long as the block \
                           states. \
                           `lasting_manifest`: the manifest has no expiry time. \
                           `aspect_mismatch`: the image does not match 9:16, the video is not \
                           shown at the size its block states, or the poster has another shape. \
                           `unused_media`: the manifest lists an original the story does not \
                           show. `invalid_characters`, `not_normalized`, `invalid_format`, \
                           `cluster_too_long`: the text or alt text breaks the publish rule. \
                           `too_long`: the text or alt text exceeds its limit.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "`hub_key_unusable`: the hub media key cannot sign now, a verifier \
                           cannot use the key that signed the record of a retry, or this \
                           process's hub key configuration is not the active one. A database \
                           failure can also return 503.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn put_story(
    State(state): State<AppState>,
    story_id: PathParam,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    let story_id = path_story_id(story_id)?;
    nothing_else(!signed.query_pairs().is_empty(), &[])?;
    let body: NewStory = serde_json::from_slice(signed.body()).map_err(|_| {
        malformed(
            "The body is not a JSON object with only a story, a project and who reads it, a \
             mention, a draft and a partnership.",
        )
    })?;
    if body.members_only && body.project.is_none() {
        return Err(malformed(
            "members_only is about a project, and the body names none.",
        ));
    }
    let project = body
        .project
        .map(|id| path_account(Ok(Path(id))))
        .transpose()?;
    let mention = body
        .mention
        .map(|opening| {
            let bytes = URL_SAFE_NO_PAD.decode(opening).ok();
            bytes.and_then(|bytes| MentionOpening::from_bytes(&bytes).ok())
        })
        .map(|opening| opening.ok_or_else(|| malformed("mention is not 48 bytes in base64url.")))
        .transpose()?;
    let draft = body
        .draft
        .map(|id| ContentId::from_text(&id))
        .transpose()
        .map_err(|_| malformed("draft is not a content id."))?;
    let partnership = body.partnership.map(|id| parse_hex(id.as_bytes()));
    let partnership = partnership
        .map(|id| id.ok_or_else(|| malformed("partnership is not 32 lowercase hex digits.")))
        .transpose()?;
    if partnership.is_some() && (project.is_some() || draft.is_some()) {
        return Err(malformed(
            "A story for a partnership is on its account's page, and no draft.",
        ));
    }
    let envelope = URL_SAFE_NO_PAD
        .decode(&body.story)
        .map_err(|_| malformed("story is not base64url without padding."))?;
    if ContentId::of(&envelope) != story_id {
        return Err(Failure::refuse(
            Code::StoryIdMismatch,
            "The story id in the path is not the content id of the envelope.",
        ));
    }
    let story = SignedStory::from_bytes(&envelope).map_err(Failure::protocol)?;
    let outcome = store::publish(
        &state,
        store::Hub {
            keys: directory(&state)?,
            directory: hub(&state)?,
            media_key: Some(media_key(&state)?),
            manifests: manifest_records(&state)?,
            videos: state.extension().copied().unwrap_or_default(),
        },
        &signed,
        &story,
        store::Beside {
            project,
            members_only: body.members_only,
            mention: mention.as_ref(),
            draft: draft.as_ref(),
            partnership: partnership.as_ref(),
        },
    )
    .await?;
    let (status, record) = match outcome {
        Outcome::Published(record) => (StatusCode::CREATED, record),
        Outcome::Existing(record) => (StatusCode::OK, record),
        Outcome::Draft(_) => return Err(Failure::Internal("a publication was a check alone")),
    };
    let view = StoryPublished {
        story_id: story_id.to_text(),
        publication: b64(&record),
    };
    Ok((status, Json(view)).into_response())
}

/// For [`ws_core::StoryDrafts::check_draft`].
pub(crate) async fn check_draft(
    state: &AppState,
    asked: &SignedRequest,
    story: &SignedStory,
    mention: Option<&MentionOpening>,
) -> Result<Option<UnixTime>, Failure> {
    let hub = store::Hub {
        keys: directory(state)?,
        directory: hub(state)?,
        media_key: None,
        manifests: manifest_records(state)?,
        videos: state.extension().copied().unwrap_or_default(),
    };
    let beside = store::Beside {
        project: None,
        members_only: false,
        mention,
        draft: None,
        partnership: None,
    };
    let outcome = store::publish(state, hub, asked, story, beside).await?;
    Ok(match outcome {
        Outcome::Draft(passed_at) => Some(passed_at),
        Outcome::Published(_) | Outcome::Existing(_) => None,
    })
}

/// Delete a story.
///
/// The caller deletes one of its own stories, live or ended. The request
/// is signed by a device key of the account and binds the story id in its
/// path. Idempotent: 204 also when the story was deleted before. The hub
/// never publishes the story id again. A story id the hub does not hold,
/// and another account's story, get the same 404.
///
/// With `organisation` an editor, an admin or an owner deletes a story of the
/// organisation, whoever published it.
#[utoipa::path(
    delete,
    path = "/{story_id}",
    tag = "stories",
    params(
        ("story_id" = String, Path, description = "The story id, 66 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "The id of the organisation whose story to delete, 32 lowercase hex digits."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The story is deleted."),
        (
            status = 400,
            description = "`malformed`: the story id is not 66 lowercase hex digits with a known \
                           hash algorithm, or the request has another query than \
                           `organisation`, or a body. Or the signature header does not parse.",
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
            description = "`account_suspended`: a suspended person deletes nothing for an \
                           organisation.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`story_not_found`: the hub holds no story of the caller, or of the \
                           organisation, with this id. `organisation_not_found`: the caller is \
                           no editor, admin or owner of an organisation with this id that has a \
                           voice key.",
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
async fn delete_story(
    State(state): State<AppState>,
    story_id: PathParam,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let story_id = path_story_id(story_id)?;
    for_organisation(&signed)?;
    store::delete(
        &state,
        standing(&state)?,
        wired(
            state.content_cases(),
            "the app cannot tell which stories a case needs",
        )?,
        &signed,
        &story_id,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Take a story off a project.
///
/// The owner or an admin of the project takes a story off it, which its author
/// alone reads from then on, until it ends, and nobody if it is in the voice of
/// an organisation. Idempotent: 204 also when the story is not in the project,
/// or no story has this id.
#[utoipa::path(
    delete,
    path = "/{story_id}/pages/{project}",
    tag = "stories",
    params(
        ("story_id" = String, Path, description = "The story id, 66 lowercase hex digits."),
        ("project" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "The id of an organisation that owns the project or is an admin of it, 32 lowercase hex digits. The caller is an owner or admin of the organisation, or a member it named for the project."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The story does not show in the project."),
        (status = 400, description = "`malformed`: the path does not parse, or the request has a body or another query than `organisation`. Or the signature header does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`account_suspended`: a suspended person takes nothing off for an organisation.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`page_not_found`: the caller is neither owner nor admin of a project with this id. `organisation_not_found`: the caller is no owner or admin of an organisation with this id, and it did not name them for the project.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted the caller's account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is larger than any body this module reads.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn delete_story_page(
    State(state): State<AppState>,
    path: Result<Path<(String, String)>, PathRejection>,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let Ok(Path((story, project))) = path else {
        return Err(malformed(
            "The path names a story id and a project id, in hex.",
        ));
    };
    let story_id = path_story_id(Ok(Path(story)))?;
    let project = path_account(Ok(Path(project)))?;
    for_organisation(&signed)?;
    store::take_off(&state, standing(&state)?, &signed, &story_id, &project).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Take your name out of a story.
///
/// The person the story mentions takes their name out of it, for good, and the
/// hub forgets it: the story stays, and names nobody. Also while a moderation
/// case about the story is open. Nobody is told, its author included.
/// Idempotent: 204 also for a story that does not mention the caller and for an
/// id no story has, so the answer tells nothing of a story.
#[utoipa::path(
    delete,
    path = "/{story_id}/mention",
    tag = "stories",
    params(("story_id" = String, Path, description = "The story id, 66 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The story does not mention the caller."),
        (status = 400, description = "`malformed`: the story id does not parse, or the request has a query or a body. Or the signature header does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is larger than any body this module reads.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn delete_story_mention(
    State(state): State<AppState>,
    story_id: PathParam,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let story_id = path_story_id(story_id)?;
    nothing_else(!signed.query_pairs().is_empty(), signed.body())?;
    store::end_mention(state.pool(), &signed.caller().account(), &story_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Read who published a story of an organisation.
///
/// Its owners and admins read which member published the story in its voice,
/// until the story goes. Nobody else does, the member included, and no other
/// answer names them.
#[utoipa::path(
    get,
    path = "/{story_id}/publisher",
    tag = "stories",
    params(
        ("story_id" = String, Path, description = "The story id, 66 lowercase hex digits."),
        ("organisation" = String, Query, description = "The id of the organisation whose story it is, 32 lowercase hex digits."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "Who published the story.", body = StoryPublisher),
        (
            status = 400,
            description = "`malformed`: the story id is not 66 lowercase hex digits with a known \
                           hash algorithm, the query is not one `organisation`, or the request \
                           has a body. Or the signature header does not parse.",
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
            description = "`story_not_found`: the hub holds no story of the organisation with \
                           this id. `organisation_not_found`: the caller is no admin or owner of \
                           an organisation with this id that has a voice key.",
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
async fn get_story_publisher(
    State(state): State<AppState>,
    story_id: PathParam,
    signed: SignedRequest,
) -> Result<Json<StoryPublisher>, Failure> {
    let story_id = path_story_id(story_id)?;
    if !for_organisation(&signed)? {
        return Err(malformed("The query names the organisation."));
    }
    let organisation = reading_account(&state, &signed, ActingRole::Admin).await?;
    let cases = wired(
        state.content_cases(),
        "the app cannot tell which stories a case needs",
    )?;
    let found = store::publisher(state.pool(), cases, &organisation, &story_id).await?;
    let person = found.ok_or(Failure::refuse(
        Code::StoryNotFound,
        "The organisation has no story with this id.",
    ))?;
    Ok(Json(StoryPublisher {
        published_by: person.map(|person| hex(person.as_bytes())),
    }))
}

/// Report the stories this device showed.
///
/// Adds one to the views of each story of the list that everyone can read, but
/// not to a story of the caller, to one they published for an organisation, or
/// to one of an account with a block between the two. A story that the same
/// device key reported less than ten minutes ago gets no second view.
///
/// The hub stores the numbers alone. It knows the account and the device while
/// it handles the request, and keeps a keyed hash of the device key and the
/// story in memory for those ten minutes. It writes the views of all reports
/// together, about every half minute. The answer is the same whatever
/// counted, so it tells nothing about a story. An app sends a report once: a
/// view whose report failed is lost.
#[utoipa::path(
    post,
    path = "/views",
    tag = "stories",
    request_body(content = SeenContent, description = "The ids of the stories."),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The views are counted, as far as they count."),
        (
            status = 400,
            description = "`malformed`: the body is not a JSON object with 1 to 50 story ids, or \
                           the request has a query. Or the signature header does not parse.",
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
async fn count_story_views(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let ids = seen_ids(&signed)
        .ok_or_else(|| malformed("The body names 1 to 50 story ids, and there is no query."))?;
    let caller = signed.caller();
    let new = state.recent_views().first(caller.key_id(), ids);
    if !new.is_empty() {
        let blocks = wired(state.block_check(), "the app has no source of blocks")?;
        let viewer = caller.account();
        let (keys, standing) = (directory(&state)?, standing(&state)?);
        let counted = store::views::counted(&state, keys, standing, blocks, &viewer, &new).await?;
        state.waiting_story_views().add(counted);
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Read how often your stories were viewed.
///
/// The number of each story of `ids` that is the caller's, and nothing for
/// any other id, whether it names a story or not. It counts views and not
/// viewers, and nobody can read who viewed a story: the hub does not store it.
/// A view shows in the number about half a minute after its report.
/// With `organisation`, its editors, admins and owners read the numbers of its
/// stories. A story that ended has no number any more.
#[utoipa::path(
    get,
    path = "/views",
    tag = "stories",
    params(
        ("ids" = String, Query, description = "1 to 50 story ids, each 66 lowercase hex digits, separated by commas."),
        ("organisation" = Option<String>, Query, description = "The id of the organisation whose stories they are, 32 lowercase hex digits."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The views of the caller's stories among them.", body = ViewCounts),
        (
            status = 400,
            description = "`malformed`: `ids` is missing or not 1 to 50 story ids, the query \
                           has another parameter, or one twice, or the request has a body. Or the \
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
            description = "`organisation_not_found`: the caller is no editor, admin or owner of \
                           an organisation with this id that has a voice key.",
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
async fn get_story_views(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<ViewCounts>, Failure> {
    let ids = asked_ids(&signed)
        .ok_or_else(|| malformed("The query names 1 to 50 story ids, and there is no body."))?;
    let author = reading_account(&state, &signed, ActingRole::Editor).await?;
    let mut conn = state.pool().acquire().await?;
    let now = directory(&state)?.peek_hub_clock(&mut conn).await?;
    let found = store::views::of(&mut conn, &author, &ids, Some(now)).await?;
    Ok(Json(ViewCounts::new(&ids, &found)))
}

/// How many times a read assembles its answer at most before it gives up
/// with `busy`: the directory's standings are read after the stories, and
/// a revocation in between makes the read start again, as for posts.
const READ_ATTEMPTS: usize = 3;

/// The directory answers for `stories`, from one call into the
/// [`HubDirectory`], or `None` if a story is no longer eligible by them.
async fn directory_answers(
    state: &AppState,
    stories: &[Served],
) -> Result<Option<StoryDirectory>, Failure> {
    if stories.is_empty() {
        return Ok(Some(StoryDirectory::default()));
    }
    // Each signature a viewer checks: its key, its account and when the
    // hub received what it signs.
    let mut signatures: Vec<(KeyId, AccountId, UnixTime)> = Vec::new();
    for Served { story, .. } in stories {
        signatures.push((story.signer_key_id, story.account, story.published_at));
        if let Some(manifest) = &story.manifest {
            signatures.push((manifest.signer_key_id, story.account, manifest.received_at));
        }
    }
    let mut signers: Vec<KeyId> = signatures.iter().map(|(key, ..)| *key).collect();
    signers.sort_unstable();
    signers.dedup();
    let mut media: Vec<KeyId> = stories.iter().map(|s| s.media_key_id).collect();
    media.sort_unstable();
    media.dedup();
    let answers = hub(state)?.answers(state, &signers, &media).await?;
    for (key, account, at) in &signatures {
        let standing = answers.standings.iter().find(|s| s.key_id == *key);
        if !store::may_serve(standing.map(|s| (&s.account, s.revoked_at)), account, *at) {
            return Ok(None);
        }
    }
    Ok(Some(StoryDirectory {
        key_standings: answers.key_standings.iter().map(|b| b64(b)).collect(),
        hub_key_certificates: answers
            .hub_key_certificates
            .iter()
            .map(|b| b64(b))
            .collect(),
    }))
}

/// An account's live stories.
///
/// The account's stories that have not ended by the hub clock, newest
/// first by the hub's publication time, at most 50, each with its
/// publication record, and the key directory's answers a viewer needs to
/// verify them (section 9 of docs/protocol/stories.md). A story ends 86400
/// seconds after the publication time in its record: from then on no
/// answer holds it. No answer says how many stories an account has or who
/// read them, and the same answer comes for an account without live
/// stories, for an organisation while its page is not public, and for an id
/// no account has.
#[utoipa::path(
    get,
    path = "/by-account/{account}",
    tag = "stories",
    params(("account" = String, Path, description = "The account, 32 lowercase hex digits.")),
    security((), ("whitespace_reading_pass" = [])),
    responses(
        (status = 200, description = "The account's live stories, newest first.", body = StoryPage),
        (
            status = 400,
            description = "`malformed`: the account id is not 32 lowercase hex digits, or the \
                           request has a query.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (status = 401, description = ws_core::SIGN_IN_REQUIRED, body = Problem, content_type = "application/problem+json"),
        (
            status = 500,
            description = "Internal error, also when a recorded device certificate, revocation or \
                           sign-out of a signing key does not verify at the time the hub recorded \
                           it.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "`hub_key_unusable`: the directory cannot serve with its current \
                           configuration or key, or a record's media key is outside its \
                           certificate window. `busy`: the directory reached its work limit, or \
                           a story's eligibility changed during all three read attempts. Retry \
                           after the number of seconds in `Retry-After`. A database failure can \
                           also return 503.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only.")),
        ),
    ),
)]
async fn account_stories(
    State(state): State<AppState>,
    reader: Reader,
    account: PathParam,
    query: RawQuery,
) -> Result<Json<StoryPage>, Failure> {
    let account = path_account(account)?;
    nothing_else(query.0.is_some_and(|q| !q.is_empty()), &[])?;
    let of = Of::Page((&reader, None), account);
    Ok(Json(live_page(&state, of).await?))
}

/// The live stories of a project, for its members.
///
/// As `GET /stories/by-account/{account}`, also while the project is not
/// public, and with those sent while it was not. The caller is a member of it,
/// or acts there for an organisation that is one. Everybody else reads
/// what everyone does. The caller's own story that was taken off the project is
/// there too, with `taken_off`.
#[utoipa::path(
    get,
    path = "/by-project/{project}",
    tag = "stories",
    params(("project" = String, Path, description = "The project, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The live stories, newest first.", body = StoryPage),
        (status = 400, description = "`malformed`: the project id does not parse, or the request has a query or a body. Or the signature header does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is larger than any body this module reads.", body = Problem, content_type = "application/problem+json"),
        (status = 500, description = "Internal error.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`hub_key_unusable` or `busy`, as for `GET /stories/by-account/{account}`.", body = Problem, content_type = "application/problem+json", headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only."))),
    ),
)]
async fn project_stories(
    State(state): State<AppState>,
    project: PathParam,
    signed: SignedRequest,
) -> Result<Json<StoryPage>, Failure> {
    let project = path_account(project)?;
    nothing_else(!signed.query_pairs().is_empty(), signed.body())?;
    let member = signed.caller().account();
    let reader = (&Reader::signed_in(), Some(&member));
    Ok(Json(live_page(&state, Of::Page(reader, project)).await?))
}

/// The caller's live stories that one of their devices signed.
///
/// Every story of the caller that this device key signed and that is neither
/// ended, deleted nor removed by a moderator, newest first, at most 50, as in
/// `GET /stories/by-account/{account}`. Also those in a project and those taken
/// off one, and also after the key stopped acting for the account. Whoever
/// blocked a device sees here what it published. What it published for an
/// organisation is signed with the voice key, so it is not there. The same
/// answer comes for a key of nobody and for one of another account.
#[utoipa::path(
    get,
    path = "/by-device/{device}",
    tag = "stories",
    params(("device" = String, Path, description = "The key id of a device of the caller, 64 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The live stories, newest first.", body = StoryPage),
        (status = 400, description = "`malformed`: the key id does not parse, or the request has a query or a body. Or the signature header does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted the caller's account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is larger than any body this module reads.", body = Problem, content_type = "application/problem+json"),
        (status = 500, description = "Internal error.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`hub_key_unusable` or `busy`, as for `GET /stories/by-account/{account}`.", body = Problem, content_type = "application/problem+json", headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only."))),
    ),
)]
async fn device_stories(
    State(state): State<AppState>,
    device: PathParam,
    signed: SignedRequest,
) -> Result<Json<StoryPage>, Failure> {
    let device = (device.ok())
        .and_then(|Path(text)| parse_hex(text.as_bytes()))
        .map(KeyId::from_bytes)
        .ok_or_else(|| malformed("A device is named by 64 lowercase hex digits."))?;
    nothing_else(!signed.query_pairs().is_empty(), signed.body())?;
    let of = Of::Device(signed.caller().account(), device);
    Ok(Json(live_page(&state, of).await?))
}

/// Whose live stories an answer holds.
#[derive(Clone, Copy)]
enum Of<'a> {
    /// Those of a page that this reader, or this member, reads.
    Page((&'a Reader, Option<&'a AccountId>), AccountId),
    /// Those of the caller that this device key signed.
    Device(AccountId, KeyId),
}

async fn live_page(state: &AppState, of: Of<'_>) -> Result<StoryPage, Failure> {
    let records = manifest_records(state)?;
    for _ in 0..READ_ATTEMPTS {
        let (directory, hub, standing) = (directory(state)?, hub(state)?, standing(state)?);
        let stories = match of {
            Of::Page(reader, account) => {
                store::live(state, directory, hub, records, standing, reader, account).await?
            }
            Of::Device(account, device) => {
                let of = (&account, &device);
                store::live_by_device(state, directory, hub, records, standing, of).await?
            }
        };
        if let Some(directory) = directory_answers(state, &stories).await? {
            let mut views: Vec<_> = stories.iter().map(story_view).collect();
            for (view, served) in views.iter_mut().zip(&stories) {
                if let Some(manifest) = served.video_manifest() {
                    view.derivations = records.derivations(state, manifest).await?;
                }
            }
            return Ok(StoryPage {
                stories: views,
                directory,
                rule: StoryOrder::NewestFirst,
            });
        }
    }
    Err(Failure::Busy)
}

fn story_view(served: &Served) -> StoryView {
    StoryView {
        story_id: served.story.story_id.to_text(),
        story: b64(&served.envelope),
        publication: b64(&served.record),
        project: served.story.project.map(|id| hex(id.as_bytes())),
        taken_off: served.story.taken_off,
        marked_as_ad: served.story.marked_as_ad,
        paid_by: served.paid_by.map(|id| hex(id.as_bytes())),
        mention: served.mention.as_deref().map(b64),
        manifest: served.story.manifest.as_ref().map(|m| b64(&m.envelope)),
        display_hints: served
            .hints
            .iter()
            .map(
                |ObjectHints {
                     content_id, hints, ..
                 }| DisplayHints {
                    original: content_id.to_text(),
                    width: hints.width,
                    height: hints.height,
                    blurhash: hints.blurhash.clone(),
                    dominant_colour: format!("#{}", hex(&hints.dominant_colour)),
                    luminance: hints.luminance,
                },
            )
            .collect(),
        delisted: served.delisted.iter().map(|id| id.to_text()).collect(),
        derivations: Vec::new(),
    }
}

/// The accounts and projects you follow that have a live story.
///
/// Each account or project the caller follows of which `GET
/// /stories/by-account/{account}` would serve at least one story by the
/// same reading of the hub clock, with the story id of the newest of them,
/// newest first by that story's publication time, and among stories of
/// the same second by story id, highest first. At most 500. The caller's
/// own stories are not in it, and in a project those of an account that one of
/// the two blocks do not count either. The answer holds no story: the app reads and
/// verifies an account's stories by account when the person opens them,
/// so this answer is a hint. The hub stores nothing about the call.
#[utoipa::path(
    get,
    path = "/following",
    tag = "stories",
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The followed accounts with a live story, newest story first.", body = FollowedStories),
        (
            status = 400,
            description = "`malformed`: the request has a query or a body. Or the signature \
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
            description = "A database failure.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn following_stories(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<FollowedStories>, Failure> {
    nothing_else(!signed.query_pairs().is_empty(), signed.body())?;
    let found = store::following(
        &state,
        directory(&state)?,
        hub(&state)?,
        manifest_records(&state)?,
        graph(&state)?,
        standing(&state)?,
        &signed.caller().account(),
    )
    .await?;
    Ok(Json(FollowedStories {
        accounts: found
            .iter()
            .map(|(story, kind)| FollowedStory {
                account: hex(story.page().as_bytes()),
                kind: *kind,
                newest_story_id: story.story_id.to_text(),
            })
            .collect(),
        rule: StoryOrder::NewestFirst,
    }))
}
