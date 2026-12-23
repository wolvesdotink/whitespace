//! The payments a person gave, and those that they, an organisation of theirs
//! or a project they belong to got. Each list is for its owner alone, and none
//! says how many or how much there is in all.

use axum::Json;
use axum::extract::State;
use serde::Serialize;
use sqlx::{PgConnection, Postgres, Transaction};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;
use ws_core::{
    AppState, LimitClass, Page, PathId, Position, Problem, SignedRequest, begin_read_as, hex,
    limited, one_more, organisation_page_query, page_query, path_id,
};
use ws_protocol::AccountId;

use crate::error::{Code, Failure};
use crate::onboarding::{NotItsOwner, Refusals, service, standing};
use crate::payouts::{__path_list_payouts, list_payouts};
use crate::recipients::reading;
use crate::split::{NOT_A_PROJECT, NoSplit, member};
use crate::store;
use crate::support::{Side, Support, SupportView, list};
use crate::words::{BackReason, GoalState, Kind, ReceivedState, Visibility};

pub(crate) fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(LimitClass::AccountRead, routes!(list_given)))
        .routes(limited(LimitClass::AccountRead, routes!(list_received)))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(list_project_received),
        ))
        .routes(limited(LimitClass::AccountRead, routes!(list_payouts)))
}

#[derive(Serialize, ToSchema)]
struct SupportGivenList {
    /// The payments, the newest first.
    payments: Vec<SupportView>,
    /// The cursor of the next page, or `null` on the last one.
    next_cursor: Option<String>,
}

#[derive(Serialize, ToSchema)]
struct SupportReceivedList {
    /// The payments, the newest first.
    payments: Vec<ReceivedView>,
    /// The cursor of the next page, or `null` on the last one.
    next_cursor: Option<String>,
}

/// A payment as its recipient reads it, or one of them for a project.
#[derive(Serialize, ToSchema)]
#[schema(as = SupportReceivedView)]
pub(crate) struct ReceivedView {
    /// The payment, 32 lowercase hex digits.
    id: String,
    /// The account that gave it, 32 lowercase hex digits. `null` if the giver
    /// chose to stay unnamed, or if their account is deleted.
    giver: Option<String>,
    visibility: Visibility,
    /// What the giver paid, in euro cents.
    amount: i64,
    /// The provider's fee for it, in euro cents.
    fee: i64,
    /// The platform's commission, in euro cents.
    commission: i64,
    /// The project it is for, 32 lowercase hex digits.
    project: Option<String>,
    /// What the reader has of it or is to get, in euro cents: nothing once
    /// it went back, and less than the fees leave if the giver's bank took a
    /// part. Of a payment to a project it is their part as a member.
    share: i64,
    /// What the project's fund gets of it, in euro cents, for the project's
    /// owner and for whoever was paid it. `null` for everybody else.
    fund: Option<i64>,
    /// Where `share` and `fund` are.
    state: ReceivedState,
    /// When the transfer to the account at the provider is due, in Unix
    /// seconds.
    due_at: Option<i64>,
    /// Why money of it goes or went back to the giver. `null` if none does,
    /// and if the giver chose to stay unnamed: one reason tells of them.
    gone_back: Option<BackReason>,
    /// The recipient's goal it was given towards. `null` if there was none.
    goal: Option<GoalState>,
    /// When the hub entered the payment, in Unix seconds.
    paid_at: Option<i64>,
}

impl ReceivedView {
    /// The reader owns the projects in `owned`, so they read their fund.
    pub(crate) async fn of(
        support: Support,
        owned: &[[u8; 16]],
        conn: &mut PgConnection,
    ) -> Result<Self, sqlx::Error> {
        let book = store::book(conn, support.id).await?;
        let is_named = support.visibility != Visibility::Unnamed;
        let reads_fund = support
            .project
            .is_some_and(|id| owned.contains(id.as_bytes()));
        let (share, fund, state) = book.received(support.reader, reads_fund);
        Ok(Self {
            id: hex(support.id.as_bytes()),
            giver: support.other,
            visibility: support.visibility,
            amount: support.amount,
            fee: book.taken(Kind::Fee),
            commission: book.taken(Kind::Commission),
            project: support.project.map(|id| hex(id.as_bytes())),
            share,
            fund,
            state,
            due_at: book.due_at(),
            gone_back: book.gone_back().filter(|_| is_named),
            goal: support.goal_state,
            paid_at: support.paid_at,
        })
    }
}

/// The payments the caller gave.
#[utoipa::path(
    get, path = "/support", tag = "payments",
    params(
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before."),
        ("limit" = Option<u8>, Query, description = "How many payments at most, 1 to 100. 50 without it."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "A page of the payments.", body = SupportGivenList),
        (status = 503, description = "`payments_off`: the hub has no payment provider.",
            body = Problem, content_type = "application/problem+json"),
        Refusals,
    ),
)]
async fn list_given(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<SupportGivenList>, Failure> {
    service(&state)?;
    let of = page_query::<Code>(&signed, 'g')?;
    let mut tx = begin(&state, &signed.caller().account()).await?;
    let whose = (&signed.caller().account(), Side::Gave);
    let page = page(&state, &mut tx, whose, 'g', of).await?;
    let mut payments = Vec::new();
    for support in page.items {
        payments.push(SupportView::of(support, &mut tx).await?);
    }
    Ok(Json(SupportGivenList {
        payments,
        next_cursor: page.next,
    }))
}

/// The payments the caller got, or an organisation of theirs.
///
/// One that nobody paid is in no list. The hub names no giver who chose to
/// stay unnamed.
#[utoipa::path(
    get, path = "/received", tag = "payments",
    params(
        ("organisation" = Option<String>, Query, description = "An organisation the caller owns, whose list to read, 32 lowercase hex digits."),
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before."),
        ("limit" = Option<u8>, Query, description = "How many payments at most, 1 to 100. 50 without it."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "A page of the payments.", body = SupportReceivedList),
        (status = 503, description = "`payments_off`: the hub has no payment provider.",
            body = Problem, content_type = "application/problem+json"),
        Refusals,
        NotItsOwner,
    ),
)]
async fn list_received(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<SupportReceivedList>, Failure> {
    service(&state)?;
    let of = organisation_page_query::<Code>(&signed, 'r')?;
    let account = reading(&state, &signed).await?;
    let mut tx = begin(&state, &account).await?;
    let owned = match state.published_projects() {
        Some(projects) => projects.owned(&mut tx, &account).await?,
        None => Vec::new(),
    };
    let page = page(&state, &mut tx, (&account, Side::Got(&owned)), 'r', of).await?;
    received(page, &owned, &mut tx).await
}

/// The payments a project got, for its members.
///
/// Each member reads who gave, unless they chose to stay unnamed, how much,
/// and their own part. The owner also reads that of the fund, and so can tell
/// when the part of a member went there. No other member learns where the part
/// of another is.
#[utoipa::path(
    get, path = "/projects/{id}/received", tag = "payments",
    params(
        ("id" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before."),
        ("limit" = Option<u8>, Query, description = "How many payments at most, 1 to 100. 50 without it."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "A page of the payments.", body = SupportReceivedList),
        Refusals,
        NoSplit,
    ),
)]
async fn list_project_received(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<SupportReceivedList>, Failure> {
    let service = service(&state)?;
    let project = path_id(path, NOT_A_PROJECT)?;
    let of = page_query::<Code>(&signed, 'p')?;
    let (caller, project) = (signed.caller().account(), Uuid::from_bytes(project));
    let mut tx = begin(&state, &caller).await?;
    let ((me, _), _) = member(&mut tx, service, project, &caller).await?;
    let whose = (&caller, Side::Project(project));
    let page = page(&state, &mut tx, whose, 'p', of).await?;
    let owned = me.owner.then_some(*project.as_bytes());
    received(page, owned.as_slice(), &mut tx).await
}

async fn received(
    page: Page<Support>,
    owned: &[[u8; 16]],
    conn: &mut PgConnection,
) -> Result<Json<SupportReceivedList>, Failure> {
    let mut payments = Vec::new();
    for support in page.items {
        payments.push(ReceivedView::of(support, owned, conn).await?);
    }
    Ok(Json(SupportReceivedList {
        payments,
        next_cursor: page.next,
    }))
}

/// The transaction in which `account` reads a list.
async fn begin(
    state: &AppState,
    account: &AccountId,
) -> Result<Transaction<'static, Postgres>, Failure> {
    begin_read_as::<Code>(state.pool(), standing(state)?, account).await
}

/// A page of a side of an account. `mark` starts the cursors of the list.
async fn page(
    state: &AppState,
    conn: &mut PgConnection,
    whose: (&AccountId, Side<'_>),
    mark: char,
    (after, limit): (Option<Position>, usize),
) -> Result<Page<Support>, Failure> {
    let rows = list(
        conn,
        standing(state)?,
        whose,
        (after, None),
        one_more(limit),
    )
    .await?;
    Ok(Page::new(rows, limit, mark, Support::position))
}
