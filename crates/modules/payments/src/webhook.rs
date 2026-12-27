//! `POST /payments/webhook`: the provider says that one of its objects
//! changed, and the hub reads that object and applies it.
//!
//! An event is only a hint, see [`WebhookEvent`]. Any answer but a success
//! makes the provider send it again, for days.

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use tracing::{error, warn};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AccountStatus, AppState, BalanceOwner, CheckoutState, LimitClass, Problem, ProviderError,
    WebhookEvent, WebhookEventId, limited,
};
use ws_protocol::UnixTime;

use crate::store::{self, Error, Outcome, Seen, apply_platform_payout, enter};
use crate::transfers::ask;
use crate::{PaymentService, log_word, monthly, payees, payouts, support};

/// The largest event the hub reads. An event names one object and takes a
/// few kilobytes.
const BODY_LIMIT_BYTES: usize = 256 * 1024;

/// The header with the provider's signature.
const SIGNATURE_HEADER: &str = "stripe-signature";

pub(crate) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(LimitClass::PaymentWebhook, routes!(receive_event)))
        .layer(DefaultBodyLimit::max(BODY_LIMIT_BYTES))
}

/// Why an event is not done.
enum Failure {
    /// The hub has no payment provider.
    Off,
    /// The provider did not sign these bytes.
    Signature,
    /// The hub cannot act on the event yet.
    Early,
    /// The provider could not be asked.
    Provider(ProviderError),
    /// The hub could not store what it read.
    Store(Error),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        match error {
            Error::Provider(error) => Self::Provider(error),
            error => Self::Store(error),
        }
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        const LATER: StatusCode = StatusCode::SERVICE_UNAVAILABLE;
        let (status, code, detail) = match self {
            Self::Off => (LATER, "payments_off", "This hub takes no payments."),
            Self::Signature => {
                warn!("payments: a webhook without the provider's signature");
                let detail = "The signature does not verify.";
                (StatusCode::BAD_REQUEST, "bad_webhook_signature", detail)
            }
            Self::Early => {
                let detail = "The hub cannot act on this event yet. Send it again.";
                (LATER, "send_again", detail)
            }
            Self::Provider(error) => {
                let error = log_word(&error);
                warn!(error, "payments: cannot read what an event is about");
                (LATER, "send_again", "The provider did not answer.")
            }
            Self::Store(error) => {
                error!(error = %error.loggable(), "payments: cannot store an event");
                (LATER, "send_again", "The hub could not store the event.")
            }
        };
        let problem = Problem::new(status).with_code(code).with_detail(detail);
        problem.into_response()
    }
}

/// Take an event of the payment provider
///
/// Only the payment provider calls this route. The hub verifies the
/// signature in the header `Stripe-Signature` over the raw body, reads the
/// object the event names from the provider and brings its records to that
/// state, so an event that comes twice, late or in another order does no
/// harm.
#[utoipa::path(
    post,
    path = "/webhook",
    tag = "payments",
    request_body(
        content = String,
        content_type = "application/json",
        description = "The event as the provider signed it, at most 256 KiB.",
    ),
    responses(
        (
            status = 204,
            description = "The hub's records hold what the event is about, or the hub needs \
                           nothing of it.",
        ),
        (
            status = 400,
            description = "`bad_webhook_signature`: the signature does not verify. Nothing was \
                           stored.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The body is larger than 256 KiB.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "`send_again`: the hub cannot act on the event yet, or the provider or \
                           the database did not answer. `payments_off`: the hub has no payment \
                           provider.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn receive_event(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, Failure> {
    let service = state.extension::<PaymentService>().ok_or(Failure::Off)?;
    let signature = headers.get(SIGNATURE_HEADER).and_then(|s| s.to_str().ok());
    let signature = signature.ok_or(Failure::Signature)?;
    let verified = service.provider.verify_webhook(&body, signature).await;
    let webhook = verified.map_err(|error| match error {
        ProviderError::Refused(_) => Failure::Signature,
        error => Failure::Provider(error),
    })?;
    let pool = state.pool();
    let now = store::clock(pool).await.map_err(Error::from)?;
    let is_done = hear(&state, service, Some(&webhook.id), &webhook.event, now).await?;
    is_done
        .then_some(StatusCode::NO_CONTENT)
        .ok_or(Failure::Early)
}

/// Reads what `changed` and applies it. Answers `false` if the hub cannot act
/// on it yet. `event` is as for [`apply`](crate::apply), and without one this is a
/// read that only the time led to.
pub(crate) async fn hear(
    state: &AppState,
    service: &PaymentService,
    event: Option<&WebhookEventId>,
    changed: &WebhookEvent,
    now: UnixTime,
) -> Result<bool, Error> {
    let (pool, provider) = (state.pool(), &*service.provider);
    let is_again = event.is_none();
    let seen = match changed {
        WebhookEvent::CheckoutChanged(id) => {
            let checkout = ask(provider.read_checkout(id)).await?;
            let charge = match checkout.state {
                CheckoutState::Paid { charge_id, .. } => {
                    monthly::look_soon(pool, id.as_str()).await?;
                    ask(provider.read_charge(&charge_id)).await?
                }
                CheckoutState::Expired => {
                    support::end(pool, id).await?;
                    return Ok(true);
                }
                CheckoutState::Open { .. } | CheckoutState::Unpaid => return Ok(true),
            };
            let settled = charge.settled.is_some();
            let seen = Seen::Charge(charge);
            if !settled {
                // The ledger enters a charge with its fee. Until then it
                // notes the charge, and the event has to come again.
                enter(pool, Some(state), service, None, &seen, now, is_again).await?;
                return Ok(false);
            }
            seen
        }
        WebhookEvent::SubscriptionChanged(id) => {
            monthly::look_soon(pool, id.as_str()).await?;
            return Ok(true);
        }
        WebhookEvent::TransferChanged(group) => {
            // One event, several transfers: stored with the first of them,
            // its id would keep a repeat from the rest.
            for transfer in ask(provider.list_transfers(group)).await? {
                let seen = Seen::Transfer(transfer);
                if enter(pool, Some(state), service, None, &seen, now, is_again).await?
                    == Outcome::Waits
                {
                    return Ok(false);
                }
            }
            return Ok(true);
        }
        WebhookEvent::RefundChanged(id) => Seen::Refund(ask(provider.read_refund(id)).await?),
        WebhookEvent::DisputeChanged(id) => Seen::Dispute(ask(provider.read_dispute(id)).await?),
        WebhookEvent::PayoutChanged { owner, payout_id } => {
            // The ledger holds the platform's balance, not a recipient's.
            match owner {
                BalanceOwner::Platform => {
                    let payout = ask(provider.read_payout(owner, payout_id)).await?;
                    apply_platform_payout(pool, event, &payout, now).await?;
                }
                BalanceOwner::Connected(id) => {
                    payouts::look_at(&mut *pool.acquire().await?, id).await?
                }
            }
            return Ok(true);
        }
        WebhookEvent::AccountChanged(id) => {
            if let Some(number) = payees::begin_read(pool, id).await? {
                let state = match ask(provider.read_connected_account(id)).await {
                    // It left the platform.
                    Err(ProviderError::NotFound) => AccountStatus::Disabled,
                    read => read?.status,
                };
                payees::end_read(pool, id, number, state).await?;
                payouts::look_at(&mut *pool.acquire().await?, id).await?;
            }
            return Ok(true);
        }
        WebhookEvent::Other => return Ok(true),
    };
    // An object whose charge the hub has not entered comes too early.
    Ok(enter(pool, Some(state), service, event, &seen, now, is_again).await? != Outcome::Waits)
}
