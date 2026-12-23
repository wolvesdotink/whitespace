//! The payments a person gave, and those they got. Each list is for its
//! owner alone, and none says how many or how much there is in all.

use axum::Json;
use axum::extract::State;
use serde::Serialize;
use sqlx::PgConnection;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AppState, LimitClass, Page, Problem, SignedRequest, begin_read_as, hex, limited, one_more,
    page_query,
};

use crate::error::{Code, Failure};
use crate::onboarding::{Refusals, service, standing};
use crate::payouts::{__path_list_payouts, list_payouts};
use crate::store;
use crate::support::{Support, SupportView, list};
use crate::words::{BackReason, Kind, ReceivedState, Visibility};

pub(crate) fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(LimitClass::AccountRead, routes!(list_given)))
        .routes(limited(LimitClass::AccountRead, routes!(list_received)))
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

/// A payment as its recipient reads it.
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
    /// What the recipient has of it or is to get, in euro cents: nothing once
    /// it went back, and less than the fees leave if the giver's bank took a
    /// part.
    share: i64,
    state: ReceivedState,
    /// When the transfer to the recipient's account at the provider is due,
    /// in Unix seconds.
    due_at: Option<i64>,
    /// Why money of it goes or went back to the giver. `null` if none does,
    /// and if the giver chose to stay unnamed: one reason tells of them.
    gone_back: Option<BackReason>,
    /// When the hub entered the payment, in Unix seconds.
    paid_at: Option<i64>,
}

impl ReceivedView {
    pub(crate) async fn of(support: Support, conn: &mut PgConnection) -> Result<Self, sqlx::Error> {
        let book = store::book(conn, support.id).await?;
        let is_named = support.visibility != Visibility::Unnamed;
        Ok(Self {
            id: hex(support.id.as_bytes()),
            giver: support.other,
            visibility: support.visibility,
            amount: support.amount,
            fee: book.taken(Kind::Fee),
            commission: book.taken(Kind::Commission),
            share: book.entitled(),
            state: book.received_state(),
            due_at: book.due_at(),
            gone_back: book.gone_back().filter(|_| is_named),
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
    let (page, mut conn) = page(&state, &signed, 'g').await?;
    let mut payments = Vec::new();
    for support in page.items {
        payments.push(SupportView::of(support, &mut conn).await?);
    }
    Ok(Json(SupportGivenList {
        payments,
        next_cursor: page.next,
    }))
}

/// The payments the caller got.
///
/// One that nobody paid is in no list. The hub names no giver who chose to
/// stay unnamed.
#[utoipa::path(
    get, path = "/received", tag = "payments",
    params(
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before."),
        ("limit" = Option<u8>, Query, description = "How many payments at most, 1 to 100. 50 without it."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "A page of the payments.", body = SupportReceivedList),
        (status = 503, description = "`payments_off`: the hub has no payment provider.",
            body = Problem, content_type = "application/problem+json"),
        Refusals,
    ),
)]
async fn list_received(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<SupportReceivedList>, Failure> {
    let (page, mut conn) = page(&state, &signed, 'r').await?;
    let mut payments = Vec::new();
    for support in page.items {
        payments.push(ReceivedView::of(support, &mut conn).await?);
    }
    Ok(Json(SupportReceivedList {
        payments,
        next_cursor: page.next,
    }))
}

/// A page of what the caller gave, `g`, or got, `r`, and the transaction that
/// read it.
async fn page(
    state: &AppState,
    signed: &SignedRequest,
    side: char,
) -> Result<(Page<Support>, sqlx::Transaction<'static, sqlx::Postgres>), Failure> {
    service(state)?;
    let (after, limit) = page_query::<Code>(signed, side)?;
    let (caller, standing) = (signed.caller().account(), standing(state)?);
    let mut tx = begin_read_as::<Code>(state.pool(), standing, &caller).await?;
    let whose = (&caller, side == 'g');
    let rows = list(&mut tx, standing, whose, (after, None), one_more(limit)).await?;
    Ok((Page::new(rows, limit, side, Support::position), tx))
}
