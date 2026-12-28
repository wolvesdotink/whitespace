//! The HTTP routes of the terms of a request.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::text::{parse_name, parse_text};
use ws_core::{
    AppState, LimitClass, PathId, Problem, SignedRequest, hex, limited, organisation_query, path_id,
};
use ws_protocol::AccountId;
use ws_protocol::terms::{Monthly, Part, PartKind, Payment, Side, SignedTerms, TermsFields};

use crate::error::{Code, Failure, unverified};
use crate::routes::ORGANISATION;
use crate::terms::{self, Version, Versions};

/// The most grapheme clusters of a note.
const NOTE_MAX: usize = 500;
/// The most of what else the sides agree on, and of what a part shows, as in
/// section 6 of the protocol.
const AGREED_MAX: usize = 2000;
const SHOWS_MAX: usize = 500;
/// The most line breaks of any of these texts.
const LINE_BREAKS: usize = 60;

/// The routes with a body.
pub(crate) fn with_body() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(write_collaboration_terms),
        ))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(sign_collaboration_terms),
        ))
}

/// The route without one.
pub(crate) fn without_body() -> OpenApiRouter<AppState> {
    OpenApiRouter::default().routes(limited(
        LimitClass::AccountRead,
        routes!(read_collaboration_terms),
    ))
}

/// One of the two sides of a request, as in the terms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CollaborationSide {
    /// Who sent the request.
    First,
    /// Who was asked.
    Second,
}

impl From<Side> for CollaborationSide {
    fn from(side: Side) -> Self {
        match side {
            Side::First => Self::First,
            Side::Second => Self::Second,
        }
    }
}

impl From<CollaborationSide> for Side {
    fn from(side: CollaborationSide) -> Self {
        match side {
            CollaborationSide::First => Self::First,
            CollaborationSide::Second => Self::Second,
        }
    }
}

/// What a part of the terms becomes.
#[derive(Debug, Clone, Copy, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CollaborationPartKind {
    /// A post.
    Post,
    /// A story.
    Story,
}

/// One part of the terms.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CollaborationPartInput {
    /// What it becomes.
    pub kind: CollaborationPartKind,
    /// Who delivers it.
    pub by: CollaborationSide,
    /// The last day on which it goes live, in days since 1970-01-01, in UTC. It
    /// has not passed and is at most 366 days ahead, unless the version that
    /// holds has the same part. 0 in a partnership, which owes the part in each
    /// month.
    pub last_day: u32,
    /// What it shows, 1 to 500 grapheme clusters.
    pub shows: String,
    /// What the side in `payer` pays for it, in euro cents, 1000 to 200000.
    /// Absent without a price. A part that is paid or has a draft keeps the
    /// price that the version that holds has.
    pub price: Option<u32>,
}

/// What makes the terms a partnership.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CollaborationMonthlyInput {
    /// What the side in `payer` pays for each month in advance, in euro cents,
    /// 1000 to 200000.
    pub fee: u32,
    /// The last day on which a month begins, in days since 1970-01-01, in UTC.
    /// It has not passed and is at most 366 days ahead, unless the version that
    /// holds has the same day. Absent for a partnership without an end.
    pub last_start: Option<u32>,
}

/// The body of `POST /collaborations/requests/{id}/terms`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CollaborationTermsInput {
    /// The number of the new version: 1, or one more than the newest that the
    /// caller read.
    pub number: u32,
    /// The side that will own the project. Once the project is there, the side
    /// that the version that holds names. A partnership has no project, and
    /// names the side in `payer`.
    pub owner: CollaborationSide,
    /// In how many days the other side answers a draft, 3 to 14. 0 in a
    /// partnership, which has no drafts.
    pub answer_days: u8,
    /// How often it may ask for changes, 0 to 5. 0 in a partnership.
    pub change_rounds: u8,
    /// How many days a post stays public at least, 0 to 365.
    pub public_days: u16,
    /// Whether the side that delivers a part shares its likes and views.
    pub shares_figures: bool,
    /// The title, by the rules of the name of a project, which it becomes.
    pub title: String,
    /// What else they agree on, up to 2000 grapheme clusters. May be empty.
    pub agreed: String,
    /// 1 to 10 parts.
    pub parts: Vec<CollaborationPartInput>,
    /// The side that pays for the parts with a price, an organisation, which
    /// delivers none of them. Absent if no part has a price. The hub writes the
    /// commission beside the prices: that of the version that holds if it has
    /// prices, otherwise its rate of now. In a partnership it pays the fee, and
    /// a person delivers every part.
    pub payer: Option<CollaborationSide>,
    /// There if the terms are a partnership: `parts` is what the other side
    /// delivers in each month, and none has a price of its own. Later versions
    /// are partnerships too, and those of other terms never are.
    pub monthly: Option<CollaborationMonthlyInput>,
    /// What the writer says about this version, up to 500 grapheme clusters.
    /// May be empty. Both sides read it, and neither signs it.
    pub note: String,
}

/// The body of `POST /collaborations/requests/{id}/signatures`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CollaborationSignatureInput {
    /// The number of the version, which is the newest.
    pub number: u32,
    /// The envelope of section 7 of docs/protocol/collaborations.md, signed by
    /// a device key of the caller, in base64url without padding.
    pub signature: String,
}

/// The signature of a side under a version.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CollaborationSignature {
    /// The side.
    pub side: CollaborationSide,
    /// The account of the person who signed: the side itself, or who signed for
    /// the organisation that is the side.
    pub account: String,
    /// The envelope, in base64url without padding.
    pub signature: String,
    /// When the hub received it, in seconds since the Unix epoch.
    pub received_at: i64,
}

/// One version of the terms.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CollaborationVersion {
    /// Its number, from 1.
    pub number: u32,
    /// The side that wrote it.
    pub written_by: CollaborationSide,
    /// When, in seconds since the Unix epoch.
    pub written_at: i64,
    /// What the writer said about it. Nobody signs it.
    pub note: String,
    /// The exact bytes that a side signs: section 5 of
    /// docs/protocol/collaborations.md, in base64url without padding. An app
    /// shows the terms from these bytes.
    pub terms: String,
    /// The signatures under it, that of the first side first.
    pub signatures: Vec<CollaborationSignature>,
}

/// The terms of a request.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CollaborationTerms {
    /// The side that reads.
    pub side: CollaborationSide,
    /// The number of the version that holds: the newest that both sides
    /// signed. Null while there is none.
    pub holds: Option<u32>,
    /// The project that the second signature under the first version that held
    /// created, 32 lowercase hex digits. Null while there is none. It names the
    /// project also after that is gone.
    pub project: Option<String>,
    /// Whether a moderator removed the request. Neither side writes or signs
    /// any more, and `versions` holds only what both signed. Absent when false.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    /// The sides that are organisations. Somebody else signs for such a side,
    /// and for any other one the side itself: an app refuses a signature that
    /// breaks this (section 8 of docs/protocol/collaborations.md).
    pub organisations: Vec<CollaborationSide>,
    /// The newest version, the one before it and the one that holds, newest
    /// first, each once.
    pub versions: Vec<CollaborationVersion>,
}

fn view(terms: Versions) -> CollaborationTerms {
    CollaborationTerms {
        side: terms.side.into(),
        holds: terms.holds,
        project: terms.project.map(|project| hex(&project)),
        removed: terms.removed,
        organisations: terms.organisations.into_iter().map(Into::into).collect(),
        versions: terms.versions.into_iter().map(version_view).collect(),
    }
}

/// `version` as either side reads it.
pub(crate) fn version_view(version: Version) -> CollaborationVersion {
    let signatures = version.signatures.into_iter();
    let signatures = signatures.map(|signature| CollaborationSignature {
        side: signature.side.into(),
        account: hex(signature.signer.as_bytes()),
        signature: URL_SAFE_NO_PAD.encode(signature.envelope),
        received_at: signature.received_at,
    });
    CollaborationVersion {
        number: version.number,
        written_by: version.written_by.into(),
        written_at: version.written_at.unix_timestamp(),
        note: version.note,
        terms: URL_SAFE_NO_PAD.encode(version.terms),
        signatures: signatures.collect(),
    }
}

pub(crate) fn malformed(detail: &'static str) -> Failure {
    Failure::refuse(Code::Malformed, detail)
}

pub(crate) fn request_id(path: PathId) -> Result<[u8; 16], Failure> {
    path_id(path, "A request id is 32 lowercase hex digits.")
}

fn text(input: &str, max: usize) -> Result<String, Failure> {
    parse_text(input, max, LINE_BREAKS)
        .map_err(|error| Failure::refuse(Code::InvalidTerms, error.detail()))
}

/// The terms that `input` gives, with texts trimmed and in NFC. The store sets
/// the sides and the commission.
fn fields(input: CollaborationTermsInput, request: [u8; 16]) -> Result<TermsFields, Failure> {
    let title = parse_name(&input.title);
    let payer = input.payer.map(Side::from);
    let monthly = match (input.monthly, payer) {
        (None, _) => None,
        (Some(monthly), Some(payer)) => Some(Monthly {
            payer,
            commission_rate: 0,
            fee: monthly.fee,
            last_start: monthly.last_start,
        }),
        (Some(_), None) => {
            let detail = "A partnership names the side that pays.";
            return Err(Failure::refuse(Code::InvalidTerms, detail));
        }
    };
    let part = |part: CollaborationPartInput| {
        Ok(Part {
            kind: match part.kind {
                CollaborationPartKind::Post => PartKind::Post,
                CollaborationPartKind::Story => PartKind::Story,
            },
            by: part.by.into(),
            last_day: part.last_day,
            shows: text(&part.shows, SHOWS_MAX)?,
            price: part.price,
        })
    };
    Ok(TermsFields {
        request,
        number: input.number,
        sides: [AccountId::from_bytes([0; 16]); 2],
        owner: input.owner.into(),
        answer_days: input.answer_days,
        change_rounds: input.change_rounds,
        public_days: input.public_days,
        shares_figures: input.shares_figures,
        title: title.map_err(|error| Failure::refuse(Code::InvalidTitle, error.detail()))?,
        agreed: text(&input.agreed, AGREED_MAX)?,
        parts: input
            .parts
            .into_iter()
            .map(part)
            .collect::<Result<_, Failure>>()?,
        payment: payer.filter(|_| monthly.is_none()).map(|payer| Payment {
            payer,
            commission_rate: 0,
        }),
        monthly,
        extensions: Vec::new(),
    })
}

/// The terms of a request you sent or received.
///
/// The newest version, the one before it and the one that holds.
#[utoipa::path(
    get,
    path = "/requests/{id}/terms",
    tag = "collaborations",
    params(
        ("id" = String, Path, description = "The request, 32 lowercase hex digits. It was accepted."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The terms. Without a version while nobody wrote one.", body = CollaborationTerms),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`request_not_found`, `organisation_not_found`.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn read_collaboration_terms(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<CollaborationTerms>, Failure> {
    let request = request_id(path)?;
    organisation_query::<Code>(&signed)?;
    let terms = terms::read(&state, &signed, &request).await?;
    Ok(Json(view(terms)))
}

/// Write a new version of the terms.
///
/// Either side writes one, and it takes the place of the newest. What both
/// signed goes on holding until both sign a newer one. A retry with the same
/// words finds the version.
#[utoipa::path(
    post,
    path = "/requests/{id}/terms",
    tag = "collaborations",
    params(
        ("id" = String, Path, description = "The request, 32 lowercase hex digits. It was accepted."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    request_body = CollaborationTermsInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The version is written. The terms as they stand now.", body = CollaborationTerms),
        (status = 200, description = "The version was written before.", body = CollaborationTerms),
        (status = 400, description = "`malformed`, `invalid_title`, `invalid_terms`, `invalid_note`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`paid_work_closed`: the hub takes neither prices nor partnerships.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`request_not_found`, `organisation_not_found`.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`terms_changed`, `version_limit_reached`, `request_removed`, `page_not_public`, `price_fixed`: a part that is paid or has a draft has another price, or one that somebody paid or drafted before comes back with a price.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`not_reachable`, `last_day_passed`.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn write_collaboration_terms(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<(StatusCode, Json<CollaborationTerms>), Failure> {
    let request = request_id(path)?;
    organisation_query::<Code>(&signed)?;
    let input: CollaborationTermsInput = serde_json::from_slice(signed.body()).map_err(|_| {
        malformed("The body is a JSON object with the terms, their number and a note.")
    })?;
    let note = parse_note(&input.note)?;
    let fields = fields(input, request)?;
    let status = if terms::write(&state, &signed, fields, &note).await? {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    let terms = terms::read(&state, &signed, &request).await?;
    Ok((status, Json(view(terms))))
}

/// Sign the newest version of the terms.
///
/// The signature holds once the hub has it, and nobody takes it back. A new
/// version keeps the other side from signing this one. The version holds once
/// both sides signed it. The first one that holds creates the project, private
/// and with its title as the name: the side that the terms name owns it, and the
/// other is an admin. A partnership creates none. The money of a paid part that the version leaves out goes
/// back to whoever paid.
#[utoipa::path(
    post,
    path = "/requests/{id}/signatures",
    tag = "collaborations",
    params(
        ("id" = String, Path, description = "The request, 32 lowercase hex digits. It was accepted."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    request_body = CollaborationSignatureInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The side signed this version, now or before. The terms as they stand now.", body = CollaborationTerms),
        (status = 400, description = "`malformed`, `over_limit`, `unknown_version`, `unknown_critical_extension`, `unsupported_algorithm`, `wrong_structure_type`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature of the request is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`wrong_signer`: the key is no device key of the caller, or was revoked. `bad_signature`, `wrong_account`, `paid_work_closed`.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`request_not_found`, `organisation_not_found`.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`terms_changed`, `page_not_public`, `request_removed`, `price_fixed`.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`not_reachable`, `last_day_passed`, `terms_mismatch`, `not_yet_valid`.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn sign_collaboration_terms(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<CollaborationTerms>, Failure> {
    let request = request_id(path)?;
    organisation_query::<Code>(&signed)?;
    let refused = || {
        malformed(
            "The body is a JSON object with number, and with signature in base64url without padding.",
        )
    };
    let input: CollaborationSignatureInput =
        serde_json::from_slice(signed.body()).map_err(|_| refused())?;
    let envelope = URL_SAFE_NO_PAD.decode(&input.signature);
    let envelope =
        SignedTerms::from_bytes(&envelope.map_err(|_| refused())?).map_err(unverified)?;
    terms::sign(&state, &signed, &request, input.number, &envelope).await?;
    let terms = terms::read(&state, &signed, &request).await?;
    Ok(Json(view(terms)))
}

/// The text of a note, which may be empty.
pub(crate) fn parse_note(note: &str) -> Result<String, Failure> {
    parse_text(note, NOTE_MAX, LINE_BREAKS)
        .map_err(|error| Failure::refuse(Code::InvalidNote, error.detail()))
}
