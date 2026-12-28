//! The HTTP routes of the drafts.

use axum::Json;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AppState, DerivationView, LimitClass, PaidPart, PartStage, PathId, PathIds, Problem,
    SignedRequest, hex, limited, organisation_query, parse_hex,
};
use ws_protocol::ContentId;
use ws_protocol::limits::MAX_ENVELOPE_LEN;
use ws_protocol::post::SignedPost;
use ws_protocol::story::{MentionOpening, SignedStory};
use ws_protocol::terms::PartKind;

use crate::answers::{self, Answer};
use crate::drafts::{self, Draft, PartNow, Whole};
use crate::error::{Code, Failure, unverified};
use crate::figures;
use crate::objections_routes::{CollaborationObjection, objection_view};
use crate::prices;
use crate::routes::ORGANISATION;
use crate::submitted::Submitted;
use crate::terms_routes::{malformed, parse_note, request_id};

/// The largest body: the largest envelope in base64url and the names beside it.
const BODY_LIMIT: usize = MAX_ENVELOPE_LEN.div_ceil(3) * 4 + 256;

/// The routes with a body.
pub(crate) fn with_body() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(submit_collaboration_draft),
        ))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(ask_for_draft_changes),
        ))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(take_back_part_money),
        ))
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
}

/// The routes without one.
pub(crate) fn without_body() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(
            LimitClass::AccountRead,
            routes!(read_collaboration_parts),
        ))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(read_collaboration_draft),
        ))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(approve_collaboration_draft),
        ))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(share_collaboration_figures),
        ))
}

/// The body of `POST /collaborations/requests/{id}/drafts`: a `post` or a
/// `story`, as the part is one.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CollaborationDraftInput {
    /// The number of the version of the terms that holds.
    pub number: u32,
    /// Which part of it, from 0. The caller delivers it.
    pub part: usize,
    /// The signed post as `PUT /posts/{post_id}` takes it, in base64url without
    /// padding.
    pub post: Option<String>,
    /// The signed story, in base64url without padding. For a photo or a video it
    /// names a manifest without an expiry time, unlike one that is published.
    pub story: Option<String>,
    /// The opening of whom the story mentions, as `PUT /stories/{story_id}`
    /// takes it.
    pub mention: Option<String>,
}

/// A draft of a part.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CollaborationDraft {
    /// The id of the post or story, 66 lowercase hex digits.
    pub id: String,
    /// When it was submitted, in seconds since the Unix epoch.
    pub submitted_at: i64,
    /// Until when the other side answers it. Then its silence is a yes. The
    /// reminder comes at least a day before.
    pub answer_by: i64,
    /// What the other side said. Null while the draft waits.
    pub answer: Option<CollaborationAnswer>,
    /// When it said so, in seconds since the Unix epoch.
    pub answered_at: Option<i64>,
    /// What it would have changed. Null for any other answer, and once its
    /// account is deleted.
    pub note: Option<String>,
    /// When the post went live, in seconds since the Unix epoch. It is read
    /// at `GET /posts/{post_id}` from then on.
    pub live_at: Option<i64>,
    /// When the hub looks for the likes and views, in seconds since the Unix epoch.
    /// For a story that is its end, and for a post 7 days after it went live. It
    /// takes them then, unless the part is deleted or a moderator withholds it.
    /// For such a post, and for one whose terms share them only later, it looks
    /// again each day until day 60, and this is the next day. Absent unless the
    /// terms that hold share the figures, and once the hub took them or gave up.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub figures_due: Option<i64>,
    /// When the hub took the likes and views, in seconds since the Unix epoch.
    /// Absent until then.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub figures_at: Option<u64>,
    /// Both numbers, as an envelope of structure type 81 (section 11 of
    /// docs/protocol/collaborations.md) in base64url without padding. Absent
    /// until the hub took them, and while its key may not sign.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub figures_record: Option<String>,
    /// Since when nobody but its author can read it, in seconds since the Unix
    /// epoch. Null while everybody can, for a story that ran to its end and for a
    /// part without a price. One that the hub withholds since its publication names
    /// that time to its author and to staff, and is null for the other side. Once
    /// its money is out or back, the hub looks no more.
    pub gone_at: Option<i64>,
}

/// The answer to a draft.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CollaborationAnswer {
    /// The other side approved this very post or story.
    Approved,
    /// The other side did not answer in the agreed days.
    ApprovedBySilence,
    /// It asked for changes, in the words of the note.
    Changes,
    /// It objected, and the part takes no other draft.
    Objected,
}

impl From<Answer> for CollaborationAnswer {
    fn from(answer: Answer) -> Self {
        match answer {
            Answer::Approved => Self::Approved,
            Answer::BySilence => Self::ApprovedBySilence,
            Answer::Changes => Self::Changes,
            Answer::Objected => Self::Objected,
        }
    }
}

/// The body of `POST /collaborations/requests/{id}/drafts/{draft}/changes`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CollaborationChangesInput {
    /// What to change: 1 to 500 characters.
    pub note: String,
}

/// The body of `POST /collaborations/requests/{id}/parts/return`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CollaborationReturnInput {
    /// The number of the version of the terms that holds.
    pub number: u32,
    /// Which part of it, from 0. The caller pays for it.
    pub part: usize,
}

/// Where the money for a part is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CollaborationMoney {
    /// Nobody paid yet.
    NotPaid,
    /// It waits until the part was live for seven days.
    Paid,
    /// The side that paid objected to the part, and staff decide.
    Objected,
    /// As `paid`, but the bank of whoever paid asks for the money. Until it has
    /// decided, the part takes no new draft and nobody publishes one.
    Disputed,
    /// The part is done, and the money goes to the side that delivered it. What
    /// has not left for the bank of that side yet waits while the bank of whoever
    /// paid asks for it.
    Released,
    /// It went back to the side that paid, or is about to. The part is over.
    Returned,
}

impl From<Option<PaidPart>> for CollaborationMoney {
    fn from(paid: Option<PaidPart>) -> Self {
        let Some(paid) = paid else {
            return Self::NotPaid;
        };
        Self::of(paid.stage, paid.asks_since.is_some())
    }
}

impl CollaborationMoney {
    /// Where money that was paid is. `is_disputed` says that the bank of whoever
    /// paid asks for it.
    pub(crate) fn of(stage: PartStage, is_disputed: bool) -> Self {
        match stage {
            PartStage::Waits | PartStage::Live if is_disputed => Self::Disputed,
            PartStage::Waits | PartStage::Live => Self::Paid,
            PartStage::Objected => Self::Objected,
            PartStage::Done => Self::Released,
            PartStage::Back => Self::Returned,
        }
    }
}

/// Where a part stands.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CollaborationPart {
    /// Its drafts, the newest first.
    pub drafts: Vec<CollaborationDraft>,
    /// The key of a part with a price, 64 lowercase hex digits, the same in each
    /// version of the terms. An objection names the part by it. Null without a
    /// price.
    pub key: Option<String>,
    /// Where its money is. Null for a part without a price.
    pub money: Option<CollaborationMoney>,
    /// Its last day, in days since the Unix epoch, if the bank of whoever paid
    /// moved it by the days for which it asked for the money. While it asks the
    /// day moves on. Null if the day in the terms counts, and once the last day is
    /// over, also if it was before the bank asked. The day does not move the
    /// return of the money 62 days after the payment.
    pub last_day: Option<u32>,
    /// Until when the reader, who paid for it, can object to the live part, in
    /// seconds since the Unix epoch: 7 days after its publication, or later if not
    /// everybody could read it from then on. Null otherwise. They can object to a draft
    /// that waits for them too, once they can ask for no more changes.
    pub object_until: Option<i64>,
    /// What the side that paid has against it.
    pub objection: Option<CollaborationObjection>,
}

/// Where the parts of the terms that hold stand.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CollaborationParts {
    /// Whether the hub takes terms with a price now.
    pub paid_work_open: bool,
    /// The commission that the hub would write into a new version with a price
    /// now, in hundredths of a percent. Null while it takes none.
    pub commission: Option<u16>,
    /// The number of the version that holds. Null while there is none.
    pub holds: Option<u32>,
    /// Its parts in their order, whose words are in the terms. Without drafts
    /// after a moderator removed the request.
    pub parts: Vec<CollaborationPart>,
}

/// The directory answers that a viewer verifies a draft with.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CollaborationDraftDirectory {
    /// The key standing envelopes (structure type 49 of
    /// docs/protocol/directory.md) of the device keys that signed the post and
    /// its manifest, in base64url without padding.
    pub key_standings: Vec<String>,
    /// The hub key certificate envelopes (structure type 48) of the hub
    /// directory key and of the hub media key that signed a derivation, in
    /// base64url without padding.
    pub hub_key_certificates: Vec<String>,
}

/// A draft as a side reads it, with what verifies it: section 10 of
/// docs/protocol/collaborations.md.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CollaborationDraftContent {
    /// The post envelope, in base64url without padding. Null for a story.
    pub post: Option<String>,
    /// The story envelope, in base64url without padding. Null for a post.
    pub story: Option<String>,
    /// The opening of whom the story mentions, as in
    /// `GET /stories/by-account/{account}`. Null for a story without a mention,
    /// once the part ran, and once the account it names is deleted.
    pub mention: Option<String>,
    /// When the hub received it, in seconds since the Unix epoch. No record of
    /// the hub signs this.
    pub submitted_at: i64,
    /// The media manifest envelope that it names, in base64url without padding.
    /// Null without media.
    pub manifest: Option<String>,
    /// When the hub received the manifest, in seconds since the Unix epoch.
    /// Null without media.
    pub manifest_received_at: Option<i64>,
    /// The content ids, 66 lowercase hex digits each, of the manifest's objects
    /// that nobody shows, as in `GET /posts/{post_id}`.
    pub delisted: Vec<String>,
    /// What plays its videos and sounds, one for each, as in
    /// `GET /posts/{post_id}`. Empty for the other side while `delisted`
    /// names an object.
    pub derivations: Vec<DerivationView>,
    /// The answers that verify it, its manifest and its derivations.
    pub directory: CollaborationDraftDirectory,
}

fn whole_view(draft: Whole) -> CollaborationDraftContent {
    let encoded = |envelopes: Vec<Vec<u8>>| {
        let envelopes = envelopes.iter();
        envelopes
            .map(|bytes| URL_SAFE_NO_PAD.encode(bytes))
            .collect()
    };
    let manifest = draft.manifest.as_ref();
    let delisted = manifest.map(|manifest| manifest.delisted.iter());
    let content = &draft.content;
    let envelope =
        |kind| (content.kind() == kind).then(|| URL_SAFE_NO_PAD.encode(content.as_bytes()));
    let mention = content.mention();
    CollaborationDraftContent {
        post: envelope(PartKind::Post),
        story: envelope(PartKind::Story),
        mention: mention.map(|opening| URL_SAFE_NO_PAD.encode(opening.to_bytes())),
        submitted_at: draft.submitted_at,
        manifest: manifest.map(|manifest| URL_SAFE_NO_PAD.encode(&manifest.envelope)),
        manifest_received_at: manifest.map(|manifest| manifest.received_at),
        delisted: delisted
            .into_iter()
            .flatten()
            .map(ContentId::to_text)
            .collect(),
        derivations: draft.derivations,
        directory: CollaborationDraftDirectory {
            key_standings: encoded(draft.directory.key_standings),
            hub_key_certificates: encoded(draft.directory.hub_key_certificates),
        },
    }
}

/// `draft` as either side reads it.
pub(crate) fn draft_view(draft: Draft) -> CollaborationDraft {
    CollaborationDraft {
        id: draft.id.to_text(),
        submitted_at: draft.submitted_at,
        answer_by: draft.answer_by,
        answer: draft.answer.map(|(answer, _)| answer.into()),
        answered_at: draft.answer.map(|(_, at)| at),
        note: draft.note,
        live_at: draft.live_at,
        figures_due: draft.figures_due,
        figures_at: draft.figures.map(|figures| figures.taken_at),
        figures_record: draft.record.map(|bytes| URL_SAFE_NO_PAD.encode(bytes)),
        gone_at: draft.gone_at,
    }
}

/// The parts of `request` as the caller of `signed` reads them.
pub(crate) async fn read(
    state: &AppState,
    signed: &SignedRequest,
    request: &[u8; 16],
) -> Result<Json<CollaborationParts>, Failure> {
    let now = drafts::read(state, signed, request).await?;
    let part = |part: PartNow| {
        let paid = part.money.and_then(|(_, paid)| paid);
        let waits = paid.filter(|paid| paid.stage == PartStage::Objected);
        let decide_by = waits.and_then(|paid| paid.until);
        let objection = part.objection;
        CollaborationPart {
            drafts: part.drafts.into_iter().map(draft_view).collect(),
            key: part.money.map(|(key, _)| hex(&key)),
            money: part.money.map(|(_, paid)| paid.into()),
            last_day: part.last_day,
            object_until: part.object_until,
            objection: objection.map(|objection| objection_view(objection, decide_by)),
        }
    };
    Ok(Json(CollaborationParts {
        paid_work_open: now.commission.is_some(),
        commission: now.commission,
        holds: now.holds,
        parts: now.parts.into_iter().map(part).collect(),
    }))
}

/// Where the parts of a request stand.
///
/// The drafts of the terms that hold and where the money for each part is, for
/// the two sides alone.
#[utoipa::path(
    get,
    path = "/requests/{id}/parts",
    tag = "collaborations",
    params(
        ("id" = String, Path, description = "The request, 32 lowercase hex digits. It was accepted."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The parts. None while no version holds.", body = CollaborationParts),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`request_not_found`, `organisation_not_found`.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn read_collaboration_parts(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<CollaborationParts>, Failure> {
    let request = request_id(path)?;
    organisation_query::<Code>(&signed)?;
    read(&state, &signed, &request).await
}

/// The ids of a request and of a draft of it.
fn ids(path: PathIds) -> Result<([u8; 16], ContentId), Failure> {
    let named = path.ok().and_then(|Path((request, draft))| {
        parse_hex(request.as_bytes()).zip(ContentId::from_text(&draft).ok())
    });
    named.ok_or_else(|| malformed("A request id is 32 lowercase hex digits, and a draft 66."))
}

/// Read a draft.
///
/// The signed post or story, for the two sides alone. No record of the hub stands beside
/// it, because nobody published it.
#[utoipa::path(
    get,
    path = "/requests/{id}/drafts/{draft}",
    tag = "collaborations",
    params(
        ("id" = String, Path, description = "The request, 32 lowercase hex digits. It was accepted."),
        ("draft" = String, Path, description = "The id of the draft, 66 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The draft.", body = CollaborationDraftContent),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`request_not_found`, `organisation_not_found`. `draft_not_found`: the request has no such draft, or a moderator removed the request.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "The hub cannot answer for a key now. Ask again.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn read_collaboration_draft(
    State(state): State<AppState>,
    path: PathIds,
    signed: SignedRequest,
) -> Result<Json<CollaborationDraftContent>, Failure> {
    let (request, draft) = ids(path)?;
    organisation_query::<Code>(&signed)?;
    let draft = drafts::read_one(&state, &signed, &request, &draft).await?;
    Ok(Json(whole_view(draft)))
}

/// Submit a draft of a part.
///
/// A draft is the signed post that would go live, or a signed story that shows
/// what would. The hub checks it as it checks a publication, publishes nothing,
/// and keeps it for the two sides. A retry with the same envelope finds the
/// draft, also when the hub would no longer take a story signed at that time.
#[utoipa::path(
    post,
    path = "/requests/{id}/drafts",
    tag = "collaborations",
    params(
        ("id" = String, Path, description = "The request, 32 lowercase hex digits. It was accepted."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    request_body = CollaborationDraftInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The draft waits for the other side. The parts as they stand now.", body = CollaborationParts),
        (status = 200, description = "The draft was submitted before.", body = CollaborationParts),
        (status = 400, description = "`malformed`, and what `PUT /posts/{post_id}` or `PUT /stories/{story_id}` answers with this status.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature of the request is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`wrong_account`: the draft names another account than the side that submits it. And what `PUT /posts/{post_id}` or `PUT /stories/{story_id}` answers with this status.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`request_not_found`, `organisation_not_found`. `part_not_found`: the caller delivers no such part by the terms that hold.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`terms_changed`: another version holds. `draft_waits`: the part has a draft that waits for its answer. `draft_used`: it is public, or the draft of another part. `part_live`. `part_objected`: staff decide about the part. `part_disputed`: the bank of whoever paid asks for the money for this part. `part_not_paid`: the part has a price, and its money is not there. `request_removed`. And what `PUT /posts/{post_id}` or `PUT /stories/{story_id}` answers with this status.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`, `post_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`not_reachable`, `last_day_passed`. `missing_partnership_label`: the part has a price, and the draft lacks the paid-partnership label. `video_too_long`: the video of a story plays for more than 60 seconds. And what `PUT /posts/{post_id}` or `PUT /stories/{story_id}` answers with this status.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "The hub cannot check the draft now. Ask again.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn submit_collaboration_draft(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<(StatusCode, Json<CollaborationParts>), Failure> {
    let request = request_id(path)?;
    organisation_query::<Code>(&signed)?;
    let refused = || {
        malformed(
            "The body is a JSON object with number and part, and with a post, or a story and the \
             48 bytes of its mention, in base64url without padding.",
        )
    };
    let input: CollaborationDraftInput =
        serde_json::from_slice(signed.body()).map_err(|_| refused())?;
    let bytes = |text: &str| URL_SAFE_NO_PAD.decode(text).map_err(|_| refused());
    let content = match (input.post, input.story, input.mention) {
        (Some(post), None, None) => {
            Submitted::Post(SignedPost::from_bytes(&bytes(&post)?).map_err(unverified)?)
        }
        (None, Some(story), mention) => {
            let story = SignedStory::from_bytes(&bytes(&story)?).map_err(unverified)?;
            let mention = mention.map(|text| bytes(&text)).transpose()?;
            let opening = mention.map(|bytes| MentionOpening::from_bytes(&bytes));
            Submitted::Story(story, opening.transpose().map_err(|_| refused())?)
        }
        _ => return Err(refused()),
    };
    let part = (input.number, input.part);
    let status = if drafts::submit(&state, &signed, &request, part, &content).await? {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, read(&state, &signed, &request).await?))
}

/// Approve a draft.
///
/// A yes to this very post or story, which names it by its id: the side that submitted it
/// may publish it, and nothing else. It cannot be taken back. A repeat changes
/// nothing.
#[utoipa::path(
    post,
    path = "/requests/{id}/drafts/{draft}/approval",
    tag = "collaborations",
    params(
        ("id" = String, Path, description = "The request, 32 lowercase hex digits. It was accepted."),
        ("draft" = String, Path, description = "The id of the draft, 66 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The draft is approved. The parts as they stand now.", body = CollaborationParts),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`request_not_found`, `organisation_not_found`. `draft_not_found`: the other side submitted no such draft.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`draft_changed`: the caller asked for changes already, or the terms that hold have its part no more. `terms_changed`: no version holds. `request_removed`.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`not_reachable`.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn approve_collaboration_draft(
    State(state): State<AppState>,
    path: PathIds,
    signed: SignedRequest,
) -> Result<Json<CollaborationParts>, Failure> {
    let (request, draft) = ids(path)?;
    organisation_query::<Code>(&signed)?;
    answers::answer(&state, &signed, &request, &draft, None).await?;
    read(&state, &signed, &request).await
}

/// Share the figures of a part.
///
/// The side that delivered a part shows the other side how often its post was
/// liked and viewed. The hub takes both numbers now and once, and signs them.
/// Nothing changes them or takes them back. A repeat changes nothing.
#[utoipa::path(
    post,
    path = "/requests/{id}/drafts/{draft}/figures",
    tag = "collaborations",
    params(
        ("id" = String, Path, description = "The request, 32 lowercase hex digits. It was accepted."),
        ("draft" = String, Path, description = "The post id of the draft that went live, 66 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The hub took the figures. The parts as they stand now.", body = CollaborationParts),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`request_not_found`, `organisation_not_found`. `draft_not_found`: the caller delivered no such draft that went live. `post_not_found`: its post is deleted, or a moderator withholds it.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`figures_agreed`: the terms that hold share the figures, so the hub takes them when `figures_due` says. `request_removed`.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`not_reachable`.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn share_collaboration_figures(
    State(state): State<AppState>,
    path: PathIds,
    signed: SignedRequest,
) -> Result<Json<CollaborationParts>, Failure> {
    let (request, draft) = ids(path)?;
    organisation_query::<Code>(&signed)?;
    figures::share(&state, &signed, &request, &draft).await?;
    read(&state, &signed, &request).await
}

/// Ask for changes to a draft.
///
/// The side that submitted it reads the note and submits another draft. The
/// terms say how often a part goes back this way.
#[utoipa::path(
    post,
    path = "/requests/{id}/drafts/{draft}/changes",
    tag = "collaborations",
    params(
        ("id" = String, Path, description = "The request, 32 lowercase hex digits. It was accepted."),
        ("draft" = String, Path, description = "The id of the draft, 66 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    request_body = CollaborationChangesInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The other side reads the note. The parts as they stand now.", body = CollaborationParts),
        (status = 400, description = "`malformed`, `invalid_note`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`request_not_found`, `organisation_not_found`. `draft_not_found`: the other side submitted no such draft.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`draft_changed`: the draft was answered already, also by silence, or the terms that hold have its part no more. `no_rounds_left`: the part went back as often as the terms say. `terms_changed`: no version holds. `request_removed`.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`not_reachable`.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn ask_for_draft_changes(
    State(state): State<AppState>,
    path: PathIds,
    signed: SignedRequest,
) -> Result<Json<CollaborationParts>, Failure> {
    let (request, draft) = ids(path)?;
    organisation_query::<Code>(&signed)?;
    let input: CollaborationChangesInput = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body is a JSON object with a note."))?;
    let note = parse_note(&input.note)?;
    if note.is_empty() {
        let detail = "A note says what to change.";
        return Err(Failure::refuse(Code::InvalidNote, detail));
    }
    answers::answer(&state, &signed, &request, &draft, Some(&note)).await?;
    read(&state, &signed, &request).await
}

/// Take back the money for a part that did not come.
///
/// The side that pays does it from the day after the last day of the part,
/// unless a draft waits for its answer or was approved in the last 3 days. The
/// part is over then. A repeat changes nothing.
#[utoipa::path(
    post,
    path = "/requests/{id}/parts/return",
    tag = "collaborations",
    params(
        ("id" = String, Path, description = "The request, 32 lowercase hex digits. It was accepted."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    request_body = CollaborationReturnInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The money goes back. The parts as they stand now.", body = CollaborationParts),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`request_not_found`, `organisation_not_found`. `part_not_found`: the caller pays for no such part by the terms that hold.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`terms_changed`: another version holds. `part_open`: the part can still come. `part_live`. `part_objected`: staff decide about the part.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn take_back_part_money(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<CollaborationParts>, Failure> {
    let request = request_id(path)?;
    organisation_query::<Code>(&signed)?;
    let input: CollaborationReturnInput = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body is a JSON object with number and part."))?;
    prices::take_back(&state, &signed, &request, (input.number, input.part)).await?;
    read(&state, &signed, &request).await
}
