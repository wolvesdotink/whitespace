//! The HTTP routes of the stories module, mounted under `/stories`.
//!
//! Publishing and deleting are signed and act for the account that signed.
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
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AccountStanding, AnsweredStanding, AppState, FollowGraph, HubDirectory, HubRecordSigner,
    KeyDirectory, LimitClass, ManifestRecords, Problem, SignedRequest, limited,
};
use ws_protocol::limits::MAX_ENVELOPE_LEN;
use ws_protocol::story::SignedStory;
use ws_protocol::{AccountId, ContentId, KeyId, UnixTime};

use crate::error::{Code, Failure};
use crate::store::{self, Outcome, Served};

/// The largest body the module reads: the JSON of a publication with the
/// largest envelope the protocol allows, in base64url, and room for the
/// member name.
pub const BODY_LIMIT_BYTES: usize = MAX_ENVELOPE_LEN
    .div_ceil(3)
    .saturating_mul(4)
    .saturating_add(64);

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
        .routes(limited(LimitClass::PostRead, routes!(account_stories)))
        .routes(limited(LimitClass::Feed, routes!(following_stories)))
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

/// A story to publish.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewStory {
    /// The story envelope the creator's device key signed, structure type
    /// 34 of docs/protocol/stories.md, in base64url without padding.
    pub story: String,
}

/// A published story's id and its publication record.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StoryPublished {
    /// The story id, the content id of the envelope: 66 lowercase hex
    /// digits.
    pub story_id: String,
    /// The publication record the hub media key signed, structure type 33,
    /// in base64url without padding. It states when the hub received and
    /// published the story; the story ends 86400 seconds after the
    /// publication time. A retry of the same story gets the same record.
    pub publication: String,
}

/// One live story as a viewer verifies it, exactly as the hub stores it.
/// For an image story the answer includes the manifest envelope, the
/// display hints of the original and the delisted objects, as the reads
/// of posts do for a post with images.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StoryView {
    /// The story id, 66 lowercase hex digits.
    pub story_id: String,
    /// The story envelope, in base64url without padding.
    pub story: String,
    /// The publication record, in base64url without padding.
    pub publication: String,
    /// The media manifest envelope the story names, in base64url without
    /// padding, or null for a text story.
    pub manifest: Option<String>,
    /// The display hints of the original, as for posts (section 10.4 of
    /// docs/protocol/posts.md). Empty for a text story.
    pub display_hints: Vec<DisplayHints>,
    /// The content ids, 66 lowercase hex digits each, of the manifest's
    /// objects the hub delisted. Empty for a text story.
    pub delisted: Vec<String>,
}

/// The hub's display hints for one image (section 10.4 of
/// docs/protocol/posts.md). Hub data: the creator did not sign them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DisplayHints {
    /// The content id of the original, 66 lowercase hex digits.
    pub original: String,
    /// Width in pixels as the image is shown, after its EXIF orientation.
    #[schema(minimum = 1)]
    pub width: u32,
    /// Height in pixels as the image is shown, after its EXIF orientation.
    #[schema(minimum = 1)]
    pub height: u32,
    /// The blurhash of the image.
    pub blurhash: String,
    /// The dominant colour, `#rrggbb` in lowercase hex.
    pub dominant_colour: String,
    /// The mean relative luminance in thousandths: 0 is black, 1000 white.
    #[schema(minimum = 0, maximum = 1000)]
    pub luminance: u16,
}

/// The key directory's answers a viewer needs to verify the stories of an
/// answer (section 9 of docs/protocol/stories.md), each once.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
pub struct StoryDirectory {
    /// A key standing envelope (structure type 49 of
    /// docs/protocol/directory.md), signed by the hub directory key, for
    /// each device key that signed one of the stories or one of their
    /// manifests, in base64url without padding.
    pub key_standings: Vec<String>,
    /// The hub key certificate envelopes (structure type 48) of each hub
    /// media key that signed one of the records and of the hub directory
    /// key, in base64url without padding.
    pub hub_key_certificates: Vec<String>,
}

/// How the stories of an answer, or the accounts by their newest story,
/// are sorted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum StoryOrder {
    /// Newest first by the hub's publication time, and among stories of
    /// the same second by story id, highest first. A list of accounts
    /// sorts each account by its newest live story. Nothing else counts.
    NewestFirst,
}

/// An account's live stories.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StoryPage {
    /// The live stories, in the order of `rule`, at most 50.
    pub stories: Vec<StoryView>,
    /// The directory answers for every story of the answer.
    pub directory: StoryDirectory,
    /// How the list is sorted.
    pub rule: StoryOrder,
}

/// A followed account with a live story.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct FollowedStory {
    /// The account, 32 lowercase hex digits.
    pub account: String,
    /// The story id of the account's newest live story, 66 lowercase hex
    /// digits, for the app to tell whether the person has opened it.
    pub newest_story_id: String,
}

/// The accounts the caller follows that have a live story.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct FollowedStories {
    /// The accounts, in the order of `rule` by their newest live story, at
    /// most 500.
    pub accounts: Vec<FollowedStory>,
    /// How the list is sorted.
    pub rule: StoryOrder,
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

fn hex(bytes: &[u8]) -> String {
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
/// binds the story id in its path. For a text story, the hub checks the
/// publish rule of the text. For an image story, the manifest must
/// already be published (`PUT /media/manifests/{id}`), must have an
/// expiry time, must be as fresh as the story, and its original must
/// match 9:16 with no other original in the manifest. Then the hub signs
/// the publication record with P and stores it with the story. The story
/// is served until P plus 86400 seconds.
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
                           key is not a device key of the request's account, its revocation is \
                           recorded at or before the receipt time, or a hub key certificate names \
                           it; for an image story, the same for the manifest's signing key. \
                           `bad_signature`: the signature does not verify. `wrong_account`: \
                           the story names another account than the request, or the manifest \
                           names another account than the story.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 409,
            description = "`manifest_mismatch`: an image story names a manifest the hub does not \
                           hold, or whose account deleted it. `story_deleted`: the story id was \
                           deleted and is never published again. `media_not_scanned`: the hub \
                           holds no pixel size for the image.",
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
            description = "`unsupported_block`: the story's block is one this version cannot \
                           show. `not_yet_valid`: created at is more than 300 seconds after the \
                           hub clock. `expired`: created at is 300 seconds or more before the hub \
                           clock, the manifest is too old, or the story of a retry has ended. \
                           `unknown_source`: the image block names no original of the manifest. \
                           `media_mismatch`: the original has a known type that is not an image. \
                           `lasting_manifest`: the manifest has no expiry time. \
                           `aspect_mismatch`: the original's pixel size does not match 9:16. \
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
    let body: NewStory = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body is not a JSON object with only a story member."))?;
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
        state.pool(),
        directory(&state)?,
        hub(&state)?,
        media_key(&state)?,
        manifest_records(&state)?,
        signed.caller().account(),
        &story,
    )
    .await?;
    let (status, record) = match outcome {
        Outcome::Published(record) => (StatusCode::CREATED, record),
        Outcome::Existing(record) => (StatusCode::OK, record),
    };
    let view = StoryPublished {
        story_id: story_id.to_text(),
        publication: b64(&record),
    };
    Ok((status, Json(view)).into_response())
}

/// Delete a story.
///
/// The caller deletes one of its own stories, live or ended. The request
/// is signed by a device key of the account and binds the story id in its
/// path. Idempotent: 204 also when the story was deleted before. The hub
/// never publishes the story id again. A story id the hub does not hold,
/// and another account's story, get the same 404.
#[utoipa::path(
    delete,
    path = "/{story_id}",
    tag = "stories",
    params(("story_id" = String, Path, description = "The story id, 66 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The story is deleted."),
        (
            status = 400,
            description = "`malformed`: the story id is not 66 lowercase hex digits with a known \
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
            description = "`story_not_found`: the hub holds no story of the caller with this id.",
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
    nothing_else(!signed.query_pairs().is_empty(), signed.body())?;
    store::delete(
        state.pool(),
        standing(&state)?,
        signed.caller().account(),
        &story_id,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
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
    let mut signers: Vec<KeyId> = stories.iter().map(|s| s.signer_key_id).collect();
    // Include the manifest's signing key so a viewer can verify it.
    signers.extend(
        stories
            .iter()
            .filter_map(|s| s.manifest.as_ref().map(|m| m.signer_key_id)),
    );
    signers.sort_unstable();
    signers.dedup();
    let mut media: Vec<KeyId> = stories.iter().map(|s| s.media_key_id).collect();
    media.sort_unstable();
    media.dedup();
    let answers = hub(state)?.answers(state, &signers, &media).await?;
    let key_of = |key_id: KeyId, account: &AccountId, at: UnixTime| {
        answers
            .standings
            .iter()
            .find(|standing: &&AnsweredStanding| standing.key_id == key_id)
            .map(|standing| (&standing.account, standing.revoked_at))
            .is_some_and(|(key_account, revoked_at)| {
                key_account == account && revoked_at.is_none_or(|r| r > at)
            })
    };
    for story in stories {
        if !key_of(story.signer_key_id, &story.account, story.published_at) {
            return Ok(None);
        }
        if let Some(ref manifest) = story.manifest
            && !key_of(manifest.signer_key_id, &story.account, manifest.received_at)
        {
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
/// stories and for an id no account has.
#[utoipa::path(
    get,
    path = "/by-account/{account}",
    tag = "stories",
    params(("account" = String, Path, description = "The account, 32 lowercase hex digits.")),
    responses(
        (status = 200, description = "The account's live stories, newest first.", body = StoryPage),
        (
            status = 400,
            description = "`malformed`: the account id is not 32 lowercase hex digits, or the \
                           request has a query.",
            body = Problem,
            content_type = "application/problem+json",
        ),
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
    account: PathParam,
    query: RawQuery,
) -> Result<Json<StoryPage>, Failure> {
    let account = path_account(account)?;
    nothing_else(query.0.is_some_and(|q| !q.is_empty()), &[])?;
    let records = manifest_records(&state)?;
    for _ in 0..READ_ATTEMPTS {
        let stories = store::live(
            state.pool(),
            directory(&state)?,
            hub(&state)?,
            records,
            account,
        )
        .await?;
        if let Some(directory) = directory_answers(&state, &stories).await? {
            return Ok(Json(StoryPage {
                stories: stories.iter().map(story_view).collect(),
                directory,
                rule: StoryOrder::NewestFirst,
            }));
        }
    }
    Err(Failure::Busy)
}

fn story_view(story: &Served) -> StoryView {
    StoryView {
        story_id: story.story_id.to_text(),
        story: b64(&story.envelope),
        publication: b64(&story.record),
        manifest: story.manifest.as_ref().map(|m| b64(&m.envelope)),
        display_hints: story
            .hints
            .iter()
            .map(|(content_id, hints)| DisplayHints {
                original: content_id.to_text(),
                width: hints.width,
                height: hints.height,
                blurhash: hints.blurhash.clone(),
                dominant_colour: format!(
                    "#{:02x}{:02x}{:02x}",
                    hints.dominant_colour[0], hints.dominant_colour[1], hints.dominant_colour[2]
                ),
                luminance: hints.luminance,
            })
            .collect(),
        delisted: story.delisted.iter().map(|id| id.to_text()).collect(),
    }
}

/// The accounts you follow that have a live story.
///
/// Each account the caller follows of which `GET
/// /stories/by-account/{account}` would serve at least one story by the
/// same reading of the hub clock, with the story id of the newest of them,
/// newest first by that story's publication time, and among stories of
/// the same second by story id, highest first. At most 500. The caller's
/// own stories are not in it. The answer holds no story: the app reads and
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
        state.pool(),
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
            .map(|story| FollowedStory {
                account: hex(story.account.as_bytes()),
                newest_story_id: story.story_id.to_text(),
            })
            .collect(),
        rule: StoryOrder::NewestFirst,
    }))
}
