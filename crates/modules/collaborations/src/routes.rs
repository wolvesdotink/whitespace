//! The HTTP routes of the module, mounted under `/collaborations`.

use axum::Json;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::map_response;
use axum::response::Response;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::text::{parse_line, parse_text};
use ws_core::{
    AppState, LimitClass, Page, PathId, Problem, SignedRequest, hex, limited,
    organisation_page_query, organisation_query, parse_hex, path_id,
};
use ws_protocol::AccountId;

use crate::directory_routes;
use crate::error::{Code, Failure};
use crate::figures::{RequestFigures, RequestFiguresInput};
use crate::store::{self, Draft, List, Request, RequestState, RequestsFrom};
use crate::{drafts_routes, objections_routes, partnership_routes, terms_routes, thread_routes};

/// The most grapheme clusters of a title.
const TITLE_MAX: usize = 100;
/// The most grapheme clusters of a brief.
const BRIEF_MAX: usize = 2000;
/// The most line breaks of a brief.
const BRIEF_LINE_BREAKS: usize = 60;

/// The largest body a route that takes one reads: above a title of 100 and a
/// brief of 2000 grapheme clusters of 16 characters of 4 bytes, and above the
/// longest terms and a signature under them.
const BODY_LIMIT: usize = 140_000;

/// What the signed query parameter `organisation` does on every route.
pub(crate) const ORGANISATION: &str = "Act for this organisation, 32 lowercase hex digits. The caller is one of its owners or admins.";

/// The routes.
pub(crate) fn router() -> OpenApiRouter<AppState> {
    let with_body = OpenApiRouter::default()
        .routes(limited(LimitClass::Block, routes!(set_requests_from)))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(send_collaboration_request),
        ))
        .merge(terms_routes::with_body())
        .merge(partnership_routes::with_body())
        .merge(directory_routes::with_body())
        .merge(objections_routes::with_body())
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .merge(drafts_routes::with_body());
    // A body of one byte or more gets 413 before the signature is checked.
    let without_body = OpenApiRouter::default()
        .routes(limited(
            LimitClass::AccountRead,
            routes!(read_requests_from),
        ))
        .routes(limited(LimitClass::AccountRead, routes!(read_reach)))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(list_sent_requests),
        ))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(list_received_requests),
        ))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(list_ended_requests),
        ))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(accept_collaboration_request),
        ))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(decline_collaboration_request),
        ))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(withdraw_collaboration_request),
        ))
        .merge(terms_routes::without_body())
        .merge(directory_routes::without_body())
        .merge(drafts_routes::without_body())
        .merge(objections_routes::without_body())
        .merge(partnership_routes::without_body())
        .merge(thread_routes::router())
        .layer(DefaultBodyLimit::max(0));
    with_body.merge(without_body).layer(map_response(no_store))
}

async fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// Who may send the account a request to work together.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
pub struct RequestsFromSetting {
    /// Who may.
    pub requests_from: RequestsFrom,
}

/// Whether the caller may send an account a request.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
pub struct CollaborationReach {
    /// Whether it may.
    pub reachable: bool,
}

/// The body of `POST /collaborations/requests`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CollaborationRequestInput {
    /// The account that is asked, 32 lowercase hex digits.
    pub account: String,
    /// 1 to 100 grapheme clusters, by the rules of a display name.
    pub title: String,
    /// 1 to 2000 grapheme clusters with at most 60 line breaks, by the rules of
    /// a bio.
    pub brief: String,
    /// The figures of the caller that go with the request. None without it.
    #[serde(default)]
    pub figures: Option<RequestFiguresInput>,
    /// 32 lowercase hex digits the client drew at random.
    pub creation_key: String,
}

/// A request to work together, as one of its two sides reads it.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CollaborationRequest {
    /// The id, 32 lowercase hex digits.
    pub id: String,
    /// The other side. Missing once the hub deleted its account: the request
    /// stays if both sides signed terms.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// Whether the other side is an organisation. Absent when false.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_organisation: bool,
    /// The title. Empty if the account that wrote it is deleted, or if
    /// `removed`.
    pub title: String,
    /// What the work is about. Empty like the title.
    pub brief: String,
    /// What the sender attached. Absent if that is nothing, and where the title
    /// is empty.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub figures: Option<RequestFigures>,
    /// Where it stands.
    pub state: RequestState,
    /// Whether both sides signed a version of the terms, so that one holds.
    /// Absent when false.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub agreed: bool,
    /// When it was sent, in seconds since the Unix epoch.
    pub sent_at: i64,
    /// When it expires if nobody answers.
    pub expires_at: i64,
    /// When it was answered or withdrawn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<i64>,
    /// Whether a moderator removed it. Neither side writes or signs terms any
    /// more. Absent when false.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
}

/// One page of requests, newest first.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CollaborationRequestPage {
    /// The requests.
    pub requests: Vec<CollaborationRequest>,
    /// The cursor of the next page, or null on the last one.
    pub next_cursor: Option<String>,
}

/// A request that the account received and can answer no more. It names no
/// reason and no time of its end.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct EndedCollaborationRequest {
    /// The id, 32 lowercase hex digits.
    pub id: String,
    /// Who sent it, 32 lowercase hex digits.
    pub account: String,
    /// Whether that is an organisation. Absent when false.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_organisation: bool,
    /// The title.
    pub title: String,
    /// What the work was about.
    pub brief: String,
    /// When it was sent, in seconds since the Unix epoch.
    pub sent_at: i64,
}

impl EndedCollaborationRequest {
    /// `request` of the list of the ended ones.
    pub(crate) fn of(request: Request) -> Self {
        Self {
            id: hex(&request.id),
            account: hex(request.sender.as_bytes()),
            is_organisation: List::Ended.other_is_organisation(&request),
            title: request.title,
            brief: request.brief,
            sent_at: request.sent_at.unix_timestamp(),
        }
    }
}

/// One page of requests that ended, the last one sent first.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct EndedCollaborationRequestPage {
    /// The requests.
    pub requests: Vec<EndedCollaborationRequest>,
    /// The cursor of the next page, or null on the last one.
    pub next_cursor: Option<String>,
}

/// `request` as the account reads it in its `list`.
pub(crate) fn view(list: List, request: Request) -> CollaborationRequest {
    CollaborationRequest {
        id: hex(&request.id),
        account: (!request.other_gone).then(|| hex(list.other(&request).as_bytes())),
        is_organisation: list.other_is_organisation(&request),
        title: request.title,
        brief: request.brief,
        figures: request.figures,
        state: request.state,
        agreed: request.agreed,
        sent_at: request.sent_at.unix_timestamp(),
        expires_at: request.expires_at.unix_timestamp(),
        ended_at: request.ended_at.map(OffsetDateTime::unix_timestamp),
        removed: request.removed,
    }
}

pub(crate) fn malformed(detail: &'static str) -> Failure {
    Failure::refuse(Code::Malformed, detail)
}

fn parse_account(text: &str) -> Result<AccountId, Failure> {
    parse_hex(text.as_bytes())
        .map(AccountId::from_bytes)
        .ok_or_else(|| malformed("account is 32 lowercase hex digits."))
}

fn title(input: &str) -> Result<String, Failure> {
    let refused = "A title has 1 to 100 characters, one of them visible, and no line break.";
    parse_line(input, TITLE_MAX).map_err(|_| Failure::refuse(Code::InvalidTitle, refused))
}

fn brief(input: &str) -> Result<String, Failure> {
    parse_text(input, BRIEF_MAX, BRIEF_LINE_BREAKS)
        .ok()
        .filter(|brief| !brief.is_empty())
        .ok_or_else(|| {
            Failure::refuse(
                Code::InvalidBrief,
                "A brief has 1 to 2000 characters, at most 60 line breaks and no control characters.",
            )
        })
}

/// Who may send you requests.
#[utoipa::path(
    get,
    path = "/requests-from",
    tag = "collaborations",
    params(("organisation" = Option<String>, Query, description = ORGANISATION)),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The setting. An account that never chose has `verified_organisations`.", body = RequestsFromSetting),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn read_requests_from(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<RequestsFromSetting>, Failure> {
    organisation_query::<Code>(&signed)?;
    let requests_from = store::read_setting(&state, &signed).await?;
    Ok(Json(RequestsFromSetting { requests_from }))
}

/// Set who may send you requests.
#[utoipa::path(
    put,
    path = "/requests-from",
    tag = "collaborations",
    request_body = RequestsFromSetting,
    params(("organisation" = Option<String>, Query, description = ORGANISATION)),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The setting holds."),
        (status = 400, description = "`malformed`, also for `following` by an organisation, which follows nobody.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn set_requests_from(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    organisation_query::<Code>(&signed)?;
    let input: RequestsFromSetting = serde_json::from_slice(signed.body()).map_err(|_| {
        malformed("requests_from is everyone, verified_organisations, following or nobody.")
    })?;
    store::set_setting(&state, &signed, input.requests_from).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Whether you may send an account a request.
#[utoipa::path(
    get,
    path = "/reach/{account}",
    tag = "collaborations",
    params(
        ("account" = String, Path, description = "The account, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "Whether the caller may.", body = CollaborationReach),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn read_reach(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<CollaborationReach>, Failure> {
    let to = path_id(path, "An account id is 32 lowercase hex digits.")?;
    let to = AccountId::from_bytes(to);
    organisation_query::<Code>(&signed)?;
    let reachable = store::reachable(&state, &signed, &to).await?;
    Ok(Json(CollaborationReach { reachable }))
}

/// Ask an account to work together.
///
/// A retry with the same `creation_key` returns the request that is there.
#[utoipa::path(
    post,
    path = "/requests",
    tag = "collaborations",
    request_body = CollaborationRequestInput,
    params(("organisation" = Option<String>, Query, description = ORGANISATION)),
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The request was sent.", body = CollaborationRequest),
        (status = 200, description = "The request that this creation key made before.", body = CollaborationRequest),
        (status = 400, description = "`malformed`, `invalid_title`, `invalid_brief`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`, `post_not_found`.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`request_open`, `asked_recently`, `open_request_limit_reached`, `daily_request_limit_reached`, `page_not_public`.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`not_reachable`.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn send_collaboration_request(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<(StatusCode, Json<CollaborationRequest>), Failure> {
    organisation_query::<Code>(&signed)?;
    let input: CollaborationRequestInput = serde_json::from_slice(signed.body()).map_err(|_| {
        malformed("The body is a JSON object with account, title, brief, creation_key and, if any, figures.")
    })?;
    let draft = Draft {
        to: parse_account(&input.account)?,
        client_key: parse_hex(input.creation_key.as_bytes())
            .ok_or_else(|| malformed("creation_key is 32 lowercase hex digits."))?,
        title: title(&input.title)?,
        brief: brief(&input.brief)?,
        figures: match input.figures {
            Some(figures) => figures.chosen()?,
            None => None,
        },
    };
    let (request, new) = store::send(&state, &signed, draft).await?;
    let status = if new {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(view(List::Sent, request))))
}

async fn page(
    state: &AppState,
    signed: &SignedRequest,
    list: List,
) -> Result<Page<Request>, Failure> {
    let (after, limit) = organisation_page_query::<Code>(signed, list.cursor())?;
    store::page(state, signed, list, after, limit).await
}

async fn list(
    state: &AppState,
    signed: &SignedRequest,
    list: List,
) -> Result<Json<CollaborationRequestPage>, Failure> {
    let page = page(state, signed, list).await?;
    Ok(Json(CollaborationRequestPage {
        requests: page.items.into_iter().map(|r| view(list, r)).collect(),
        next_cursor: page.next,
    }))
}

/// The requests you sent.
///
/// Without those that were withdrawn or expired, newest first.
#[utoipa::path(
    get,
    path = "/requests/sent",
    tag = "collaborations",
    params(
        ("organisation" = Option<String>, Query, description = ORGANISATION),
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many entries a page holds at most, by default 50.", minimum = 1, maximum = 100),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page.", body = CollaborationRequestPage),
        (status = 400, description = "`invalid_cursor`, `invalid_limit`, `malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn list_sent_requests(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<CollaborationRequestPage>, Failure> {
    list(&state, &signed, List::Sent).await
}

/// The requests you received.
///
/// Without those that were withdrawn or expired, and open ones whose sender is
/// closed or behind a block, newest first.
#[utoipa::path(
    get,
    path = "/requests/received",
    tag = "collaborations",
    params(
        ("organisation" = Option<String>, Query, description = ORGANISATION),
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many entries a page holds at most, by default 50.", minimum = 1, maximum = 100),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page.", body = CollaborationRequestPage),
        (status = 400, description = "`invalid_cursor`, `invalid_limit`, `malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn list_received_requests(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<CollaborationRequestPage>, Failure> {
    list(&state, &signed, List::Received).await
}

/// The requests you received and can answer no more.
///
/// For 60 days from their sending, the last one sent first. Such a request was
/// taken back, it expired, or its sender is closed or behind a block. Nothing
/// says which. They are there to be read and reported.
#[utoipa::path(
    get,
    path = "/requests/ended",
    tag = "collaborations",
    params(
        ("organisation" = Option<String>, Query, description = ORGANISATION),
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many entries a page holds at most, by default 50.", minimum = 1, maximum = 100),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page.", body = EndedCollaborationRequestPage),
        (status = 400, description = "`invalid_cursor`, `invalid_limit`, `malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn list_ended_requests(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<EndedCollaborationRequestPage>, Failure> {
    let page = page(&state, &signed, List::Ended).await?;
    let requests = page.items.into_iter().map(EndedCollaborationRequest::of);
    Ok(Json(EndedCollaborationRequestPage {
        requests: requests.collect(),
        next_cursor: page.next,
    }))
}

/// The request of a path, whose query names nothing but an organisation.
fn act_on(path: PathId, signed: &SignedRequest) -> Result<[u8; 16], Failure> {
    let request = path_id(path, "A request id is 32 lowercase hex digits.")?;
    organisation_query::<Code>(signed)?;
    Ok(request)
}

/// Accept a request you received.
#[utoipa::path(
    post,
    path = "/requests/{id}/accept",
    tag = "collaborations",
    params(
        ("id" = String, Path, description = "The request, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The request is accepted."),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`request_not_found`, `organisation_not_found`.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`request_answered`.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn accept_collaboration_request(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let request = act_on(path, &signed)?;
    store::answer(&state, &signed, &request, true).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Decline a request you received.
#[utoipa::path(
    post,
    path = "/requests/{id}/decline",
    tag = "collaborations",
    params(
        ("id" = String, Path, description = "The request, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The request is declined."),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`request_not_found`, `organisation_not_found`.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`request_answered`.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn decline_collaboration_request(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let request = act_on(path, &signed)?;
    store::answer(&state, &signed, &request, false).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Take back a request you sent.
#[utoipa::path(
    delete,
    path = "/requests/{id}",
    tag = "collaborations",
    params(
        ("id" = String, Path, description = "The request, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "No request of the caller with this id is open any more."),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`request_answered`.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn withdraw_collaboration_request(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let request = act_on(path, &signed)?;
    store::withdraw(&state, &signed, &request).await?;
    Ok(StatusCode::NO_CONTENT)
}
