//! The HTTP routes of a partnership.

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AppState, LimitClass, PaidMonth, PathId, Problem, SignedRequest, hex, limited,
    organisation_query, parse_hex, path_id,
};
use ws_protocol::AccountId;
use ws_protocol::terms::PartKind;

use crate::drafts_routes::CollaborationMoney;
use crate::error::{Code, Failure};
use crate::objections::Objection;
use crate::objections_routes::{CollaborationObjection, objection_view};
use crate::partnership::{self, Counted, Stand};
use crate::routes::ORGANISATION;
use crate::terms_routes::{CollaborationSide, malformed, request_id};

/// The routes with a body.
pub(crate) fn with_body() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(LimitClass::InvitationWrite, routes!(confirm_month)))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(show_partnership),
        ))
}

/// The routes without one.
pub(crate) fn without_body() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(LimitClass::AccountRead, routes!(read_partnership)))
        .routes(limited(LimitClass::AccountRead, routes!(read_partners)))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(end_partnership),
        ))
}

/// Where a partnership stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CollaborationPartnershipState {
    /// Nobody paid a month yet.
    NotPaid,
    /// A paid month runs, and the hub asks for the next one when it is over. In
    /// the hours until the charge comes the newest month is already over.
    Running,
    /// The hub asked for the next month, and it is not paid. The hub tries it again
    /// for up to two weeks. Once the newest month is over no paid one runs until
    /// then, and what is published counts for none. Then it is `running` again or
    /// `over`. Both sides read this state.
    Waiting,
    /// The paid month runs, and none follows.
    Ending,
    /// No paid month runs, and none follows. Also once the money of the newest one
    /// went back.
    Over,
}

impl From<Stand> for CollaborationPartnershipState {
    fn from(stand: Stand) -> Self {
        match stand {
            Stand::NotPaid => Self::NotPaid,
            Stand::Running => Self::Running,
            Stand::Waiting => Self::Waiting,
            Stand::Ending => Self::Ending,
            Stand::Over => Self::Over,
        }
    }
}

/// A post or story that its author published for a partnership. It names one of
/// the two. The hub keeps its id when its author deletes it, and `GET` of it
/// answers 404 then, as it does for a story after its day.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CollaborationMonthPost {
    /// The id of the post, 66 lowercase hex digits, or null for a story.
    pub post_id: Option<String>,
    /// The id of the story, 66 lowercase hex digits, or null for a post.
    pub story_id: Option<String>,
    /// In seconds since the Unix epoch.
    pub published_at: i64,
}

impl From<&Counted> for CollaborationMonthPost {
    fn from(counted: &Counted) -> Self {
        let named = |kind| (counted.kind == kind).then(|| counted.id.to_text());
        Self {
            post_id: named(PartKind::Post),
            story_id: named(PartKind::Story),
            published_at: counted.at,
        }
    }
}

/// A paid month of a partnership.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CollaborationMonth {
    /// Names the month, 64 lowercase hex digits, as `part` does in
    /// `GET /payments/parts`.
    pub id: String,
    /// When it began, in seconds since the Unix epoch.
    pub begins_at: i64,
    /// When it ends. Null in the minutes after the payment.
    pub ends_at: Option<i64>,
    /// Where its money is. It waits until the month is over.
    pub money: CollaborationMoney,
    /// Until when the payer can object, once the month is over. Silence
    /// confirms it then. Null before that and once the money moves.
    pub confirm_by: Option<i64>,
    /// What counts for it, the newest first. The terms say what it owes, and
    /// more than that is no fault.
    pub posts: Vec<CollaborationMonthPost>,
    /// What the side that pays has against it.
    pub objection: Option<CollaborationObjection>,
}

impl CollaborationMonth {
    fn new(
        month: &PaidMonth,
        posts: &[Counted],
        objection: Option<(Objection, Option<i64>)>,
    ) -> Self {
        Self {
            objection: objection.map(|(objection, by)| objection_view(objection, by)),
            posts: posts.iter().map(CollaborationMonthPost::from).collect(),
            id: hex(&month.key),
            begins_at: month.begins_at,
            ends_at: month.ends_at,
            money: CollaborationMoney::of(month.stage, month.asks_since.is_some()),
            confirm_by: month.confirm_by,
        }
    }
}

/// A partnership whose terms hold. The fee and what each month owes are in the
/// terms.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CollaborationPartnership {
    /// The number of the version that holds.
    pub holds: u32,
    /// Where it stands.
    pub state: CollaborationPartnershipState,
    /// Whether the side that pays can pay a first month now, with
    /// `POST /payments/parts` without an `index`.
    pub payable: bool,
    /// The side that ended the version that holds. Null if none did, also when
    /// the hub asks for no further month, for which it gives no reason.
    pub ended_by: Option<CollaborationSide>,
    /// Whether the page of the side that reads shows it while it runs, see
    /// `GET /collaborations/partnerships/{account}`. False until that side says
    /// otherwise. It does not say what the other side chose.
    pub shown: bool,
    /// The paid months, the newest first and at most 24. `GET /payments/parts`
    /// has the older ones.
    pub months: Vec<CollaborationMonth>,
}

/// The body of `POST /collaborations/requests/{id}/partnership/confirm`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CollaborationMonthInput {
    /// The month, 64 lowercase hex digits.
    pub month: String,
}

/// The body of `PUT /collaborations/requests/{id}/partnership/page`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CollaborationPartnershipPage {
    /// Whether the page of the caller shows the partnership while it runs.
    pub shown: bool,
}

/// With whom an account has partnerships that its page shows.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CollaborationPartners {
    /// At most 20 accounts, 32 lowercase hex digits each.
    pub accounts: Vec<String>,
}

async fn read(
    state: &AppState,
    signed: &SignedRequest,
    request: &[u8; 16],
) -> Result<Json<CollaborationPartnership>, Failure> {
    let mut now = partnership::read(state, signed, request).await?;
    let months = now.paid.months.iter().zip(&now.posts);
    Ok(Json(CollaborationPartnership {
        holds: now.number,
        state: now.stand.into(),
        payable: now.is_payable,
        ended_by: now.ended_by.map(CollaborationSide::from),
        shown: now.is_shown,
        months: months
            .map(|(month, posts)| {
                CollaborationMonth::new(month, posts, now.objections.remove(&month.key))
            })
            .collect(),
    }))
}

/// Where a partnership stands.
///
/// Whether it goes on, and the paid months with their money, for the two sides
/// alone.
#[utoipa::path(
    get,
    path = "/requests/{id}/partnership",
    tag = "collaborations",
    params(
        ("id" = String, Path, description = "The request, 32 lowercase hex digits. It was accepted."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The partnership.", body = CollaborationPartnership),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`request_not_found`, `organisation_not_found`. `partnership_not_found`: the terms that hold are none.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn read_partnership(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<CollaborationPartnership>, Failure> {
    let request = request_id(path)?;
    organisation_query::<Code>(&signed)?;
    read(&state, &signed, &request).await
}

/// End a partnership.
///
/// Either side does it, and needs no reason. The paid month runs to its end and
/// stays paid, and no other follows. The sides can sign another version and
/// begin anew. A repeat changes nothing.
#[utoipa::path(
    post,
    path = "/requests/{id}/partnership/end",
    tag = "collaborations",
    params(
        ("id" = String, Path, description = "The request, 32 lowercase hex digits. It was accepted."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "No month follows. The partnership as it stands now.", body = CollaborationPartnership),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`request_not_found`, `organisation_not_found`. `partnership_not_found`: the terms that hold are none.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn end_partnership(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<CollaborationPartnership>, Failure> {
    let request = request_id(path)?;
    organisation_query::<Code>(&signed)?;
    partnership::end(&state, &signed, &request).await?;
    read(&state, &signed, &request).await
}

/// Confirm a month of a partnership.
///
/// The side that pays does it once the month is over, and its money goes out.
/// Without a word it goes out 7 days after the end. A repeat changes nothing.
#[utoipa::path(
    post,
    path = "/requests/{id}/partnership/confirm",
    tag = "collaborations",
    params(
        ("id" = String, Path, description = "The request, 32 lowercase hex digits. It was accepted."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    request_body = CollaborationMonthInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The month is confirmed. The partnership as it stands now.", body = CollaborationPartnership),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`request_not_found`, `organisation_not_found`, `partnership_not_found`. `month_not_found`: the caller paid for no such month.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`month_open`: it is not over. `part_not_paid`: its money went back. `part_objected`: the caller objected to it. `part_disputed`: the payer's bank asks for it.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn confirm_month(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<CollaborationPartnership>, Failure> {
    let request = request_id(path)?;
    organisation_query::<Code>(&signed)?;
    let input: Option<CollaborationMonthInput> = serde_json::from_slice(signed.body()).ok();
    let month = input.and_then(|input| parse_hex(input.month.as_bytes()));
    let month = month.ok_or(malformed(
        "The body names a month, 64 lowercase hex digits.",
    ))?;
    partnership::confirm(&state, &signed, &request, &month).await?;
    read(&state, &signed, &request).await
}

/// Choose whether the own page shows a partnership.
///
/// Each side speaks for its own page alone, and that page names the other side
/// also if the other one hides it. A repeat changes nothing.
#[utoipa::path(
    put,
    path = "/requests/{id}/partnership/page",
    tag = "collaborations",
    params(
        ("id" = String, Path, description = "The request, 32 lowercase hex digits. It was accepted."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    request_body = CollaborationPartnershipPage,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The partnership as it stands now.", body = CollaborationPartnership),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`request_not_found`, `organisation_not_found`, `partnership_not_found`.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn show_partnership(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<CollaborationPartnership>, Failure> {
    let request = request_id(path)?;
    organisation_query::<Code>(&signed)?;
    let CollaborationPartnershipPage { shown } = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body says whether the page shows the partnership."))?;
    partnership::show(&state, &signed, &request, shown).await?;
    read(&state, &signed, &request).await
}

/// The partnerships that a page shows.
///
/// With whom the account has one that runs now, if it chose to show it. Whoever
/// is signed in reads it. It leaves out an account that the reader cannot see,
/// and says neither the fee nor what a month owes.
#[utoipa::path(
    get,
    path = "/partnerships/{account}",
    tag = "collaborations",
    params(
        ("account" = String, Path, description = "The account whose page it is, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The other sides. None also for an unknown account.", body = CollaborationPartners),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn read_partners(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<CollaborationPartners>, Failure> {
    let account = path_id(path, "An account id is 32 lowercase hex digits.")?;
    organisation_query::<Code>(&signed)?;
    let account = AccountId::from_bytes(account);
    let partners = partnership::partners(&state, &signed, &account).await?;
    let accounts = partners.iter().map(|account| hex(account.as_bytes()));
    Ok(Json(CollaborationPartners {
        accounts: accounts.collect(),
    }))
}
