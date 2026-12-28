//! The routes of the drafts that the members of an organisation share.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ws_core::{
    AppState, HeldOriginal, PathId, PathIds, Problem, SignedRequest, created, hex, no_query,
    path_ids,
};

use super::bodies::{
    DraftFile, DraftInput, DraftPlayback, SharedDraftEntry, SharedDraftList, SharedDraftView,
};
use super::voice::open;
use super::{malformed, org_id};
use crate::drafts::{self, Draft, Files, Playback};
use crate::error::{Code, Failure};

fn number(stored: i32) -> Result<u32, Failure> {
    u32::try_from(stored).map_err(|_| Failure::Internal("a stored number is negative"))
}

fn view(draft: Draft, files: Files) -> Result<SharedDraftView, Failure> {
    let file = |file: HeldOriginal| DraftFile {
        original: file.content_id.to_text(),
        size: file.size,
        media_type: file.media_type.to_owned(),
        locations: file.locations,
        removed: file.delisted,
    };
    let texts = |envelopes: Vec<Vec<u8>>| {
        let text = |envelope| URL_SAFE_NO_PAD.encode(envelope);
        envelopes.into_iter().map(text).collect()
    };
    let playback = |playback: Playback| DraftPlayback {
        manifest: URL_SAFE_NO_PAD.encode(playback.manifest),
        manifest_received_at: playback.received_at.as_secs(),
        derivation: playback.derivation,
        key_standings: texts(playback.directory.key_standings),
        hub_key_certificates: texts(playback.directory.hub_key_certificates),
    };
    Ok(SharedDraftView {
        id: hex(&draft.id),
        version: number(draft.version)?,
        ends_at: draft.ends_at(),
        content: draft.content,
        files: files.originals.into_iter().map(file).collect(),
        playback: files.playback.map(playback),
        saved_by: draft.saved_by.map(|by| hex(&by)),
        saved_at: draft.saved_at.unix_timestamp(),
    })
}

/// The drafts that the members of an organisation share.
///
/// Any member reads all of them, the newest save first. An organisation has at
/// most 50, so the list has no pages. A draft ends once a post is published from
/// it, once somebody deletes it, and 184 days after its last save.
#[utoipa::path(
    get, path = "/{id}/drafts", tag = "organisations",
    params(("id" = String, Path, description = "The organisation, 32 hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The drafts.", body = SharedDraftList),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn list_drafts(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<SharedDraftList>, Failure> {
    let org = org_id(path)?;
    no_query::<Code>(&signed)?;
    let found = drafts::list(&state, &signed.caller().account(), &org).await?;
    let entry =
        |(id, version, text, paid_partnership, photos, recording, by, at): drafts::Entry| {
            Ok(SharedDraftEntry {
                id: hex(&id),
                version: number(version)?,
                text,
                paid_partnership,
                photos: number(photos)?,
                recording,
                saved_by: by.map(|by| hex(&by)),
                saved_at: at.unix_timestamp(),
                ends_at: drafts::ends_at(at),
            })
        };
    let drafts = found
        .into_iter()
        .map(entry)
        .collect::<Result<_, Failure>>()?;
    Ok(Json(SharedDraftList { drafts }))
}

/// Read a shared draft.
///
/// Any member reads it, with where its files are and what plays its video or its
/// sound. The draft is unsigned: it is what the hub holds, and a member who
/// publishes it signs what they see.
#[utoipa::path(
    get, path = "/{id}/drafts/{draft}", tag = "organisations",
    params(
        ("id" = String, Path, description = "The organisation, 32 hex digits."),
        ("draft" = String, Path, description = "The draft, 32 hex digits."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The draft.", body = SharedDraftView),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`. `draft_not_found`: somebody published or \
            deleted it, or it ended.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn get_draft(
    State(state): State<AppState>,
    path: PathIds,
    signed: SignedRequest,
) -> Result<Json<SharedDraftView>, Failure> {
    let (org, draft) = path_ids(path)?;
    no_query::<Code>(&signed)?;
    let caller = signed.caller().account();
    let (found, files) = drafts::read(&state, &caller, &org, &draft).await?;
    Ok(Json(view(found, files)?))
}

/// Save a shared draft.
///
/// An editor, admin or owner writes the whole draft, also before the website is
/// verified and while a moderator's decision removes the page: only a publication
/// needs a public page. The app draws the id of a new draft. A save names the
/// version it replaces. If another one stands, nothing changes, and the caller
/// reads it with `GET`. A repeat of a save that the hub took answers 200.
///
/// The files lie in an upload list that an editor, admin or owner registered for
/// the organisation. It stays for as long as the draft names it.
#[utoipa::path(
    put, path = "/{id}/drafts/{draft}", tag = "organisations",
    params(
        ("id" = String, Path, description = "The organisation, 32 hex digits."),
        ("draft" = String, Path, description = "The draft, 32 hex digits that the client drew at random."),
    ),
    request_body = DraftInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The draft is new.", body = SharedDraftView,
         headers(("Location" = String, description = "The path."))),
        (status = 200, description = "The draft has a new version, or stood like this already.",
            body = SharedDraftView),
        (status = 400, description = "`malformed`. `invalid_draft`: it is empty, or no post could \
            show it.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`forbidden`: the caller is a member below editor. \
            `voices_closed`: organisations have no voice on this hub yet.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`. `draft_not_found`: the draft it replaces was \
            published or deleted, or it ended.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`draft_changed`: another version stands. \
            `draft_limit_reached`: the organisation has 50 drafts. `draft_photos_missing`: the hub \
            holds no such upload list of the organisation. Register it again.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn save_draft(
    State(state): State<AppState>,
    path: PathIds,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    let (org, draft) = path_ids(path)?;
    no_query::<Code>(&signed)?;
    open(&state)?;
    let input: DraftInput = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body is not a JSON object with content and replaces."))?;
    let caller = signed.caller().account();
    let saved = drafts::save(
        &state,
        &caller,
        &org,
        &draft,
        input.replaces,
        &input.content,
    );
    let (saved, new) = saved.await?;
    let files = drafts::files(&state, &org, &saved).await?;
    let view = view(saved, files)?;
    if new {
        created(
            &format!("/organisations/{}/drafts/{}", hex(&org), view.id),
            view,
        )
    } else {
        Ok(Json(view).into_response())
    }
}

/// Delete a shared draft.
///
/// An editor, admin or owner deletes any draft of the organisation, whoever saved
/// it, in the version they read. Succeeds for one that is gone.
#[utoipa::path(
    delete, path = "/{id}/drafts/{draft}", tag = "organisations",
    params(
        ("id" = String, Path, description = "The organisation, 32 hex digits."),
        ("draft" = String, Path, description = "The draft, 32 hex digits."),
        ("version" = u32, Query, description = "The version that the caller read."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The organisation has no such draft now."),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`forbidden`: the caller is a member below editor. \
            `account_suspended`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`draft_changed`: another version stands.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn delete_draft(
    State(state): State<AppState>,
    path: PathIds,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let (org, draft) = path_ids(path)?;
    let version = match signed.query_pairs() {
        [(name, value)] if name == b"version" => std::str::from_utf8(value).ok(),
        _ => None,
    };
    let version = version.and_then(|version| version.parse().ok());
    let version = version.ok_or_else(|| malformed("The query names the version that was read."))?;
    // The class lets a suspended person take back what is their own, and a draft is
    // the organisation's.
    signed.caller().refuse_suspended()?;
    let caller = signed.caller().account();
    drafts::delete(&state, &caller, &org, &draft, version).await?;
    Ok(StatusCode::NO_CONTENT)
}
