//! Whether a person can support another, and on which terms.

use axum::Json;
use axum::extract::State;
use serde::Serialize;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AppState, LimitClass, PathId, Problem, SignedRequest, begin_read_as, limited, no_query, path_id,
};
use ws_protocol::AccountId;

use crate::error::{Code, Failure};
use crate::onboarding::{Refusals, service, standing};
use crate::support::MINIMUM;

pub(crate) fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::default().routes(limited(LimitClass::AccountRead, routes!(read_recipient)))
}

/// Whether the caller can support an account now, and on which terms.
#[derive(Serialize, ToSchema)]
struct RecipientView {
    /// Whether the caller can support this account. `false` never says why.
    can_receive: bool,
    /// The smallest amount in euro cents.
    minimum: u32,
    /// The most an account can give in 24 hours, in euro cents.
    maximum: u32,
    /// The commission a payment made now carries, in hundredths of a percent.
    commission_basis_points: u16,
}

/// Read whether an account can be supported.
///
/// `can_receive` is one answer for an unknown, deleted or closed account, the
/// caller's own, one that cannot receive money, and one with a block in either
/// direction. A recipient who reached the limit of a day still counts as able.
#[utoipa::path(
    get, path = "/recipients/{account}", tag = "payments",
    params(("account" = String, Path, description = "The account, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The answer and the terms.", body = RecipientView),
        (status = 503, description = "`payments_off`: the hub has no payment provider.",
            body = Problem, content_type = "application/problem+json"),
        Refusals,
    ),
)]
async fn read_recipient(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<RecipientView>, Failure> {
    let service = service(&state)?;
    no_query::<Code>(&signed)?;
    let recipient = path_id(path, "An account id is 32 lowercase hex digits.")?;
    let recipient = AccountId::from_bytes(recipient);
    let caller = signed.caller().account();
    let missing = Failure::Internal("the app has no block check");
    let blocks = state.block_check().ok_or(missing)?;
    let standing = standing(&state)?;
    let mut tx = begin_read_as::<Code>(state.pool(), standing, &caller).await?;
    let enabled: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM payments.payees \
             WHERE account = $1 AND state = 'enabled' AND NOT suspended)",
    )
    .bind(&recipient.as_bytes()[..])
    .fetch_one(&mut *tx)
    .await?;
    let hidden = standing.hidden(&mut tx, std::slice::from_ref(&recipient));
    let can_receive = hidden.await?.is_empty()
        && enabled
        && caller != recipient
        && !blocks.blocked_between(&mut tx, &caller, &recipient).await?;
    Ok(Json(RecipientView {
        can_receive,
        minimum: MINIMUM,
        maximum: service.giver_cap,
        commission_basis_points: service.rates.rate(&mut tx).await?.value(),
    }))
}
