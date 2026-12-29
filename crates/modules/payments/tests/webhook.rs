//! `POST /payments/webhook` against the provider double.

use crate::common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::{Paid, Site, eur};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;
use ws_core::{
    AppState, BalanceOwner, CreateTransfer, Module, PaymentProvider, PayoutStatus, Problem,
    WebhookEvent,
};
use ws_payments::{INTENT_METADATA, Payments, needs_staff};

const DONE: (u16, &str) = (204, "");
const AGAIN: (u16, &str) = (503, "send_again");

/// Posts a payload and answers the status and the problem code.
async fn post(state: AppState, payload: &[u8], signature: &str) -> (u16, String) {
    let request = Request::post("/webhook")
        .header("stripe-signature", signature)
        .body(Body::from(payload.to_vec()))
        .unwrap();
    let router = Payments::new().routes().split_for_parts().0;
    let response = router.with_state(state).oneshot(request).await.unwrap();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 10_000).await;
    let problem = serde_json::from_slice::<Problem>(&body.unwrap());
    let code = problem.ok().and_then(|p| p.code().map(str::to_owned));
    (status.as_u16(), code.unwrap_or_default())
}

fn state(site: &Site) -> AppState {
    AppState::new(site.pool.clone()).with_extension(site.service.clone())
}

/// Delivers an event once, under a new id.
async fn tell(site: &Site, event: WebhookEvent) -> (u16, String) {
    let (payload, signature) = site.provider.webhook_payload(&event);
    post(state(site), &payload, &signature).await
}

fn is(answer: &(u16, String), expected: (u16, &str), what: &str) {
    assert_eq!((answer.0, answer.1.as_str()), expected, "{what}");
}

fn paid(payment: &Paid) -> WebhookEvent {
    WebhookEvent::CheckoutChanged(payment.checkout.clone())
}

#[sqlx::test(migrations = false)]
async fn an_event_brings_the_ledger_to_what_the_provider_says_of_its_object(pool: PgPool) {
    let site = Site::start(pool).await;
    let payment = site.pay().await;
    let refund = site.provider.create_refund(&payment.charge, "r").await;
    let refund = WebhookEvent::RefundChanged(refund.unwrap().id);

    is(&tell(&site, paid(&payment)).await, AGAIN, "no fee yet");
    let (payload, signature) = site.provider.webhook_payload(&refund);
    let early = post(state(&site), &payload, &signature).await;
    is(&early, AGAIN, "a refund before its charge");
    assert_eq!(site.kinds(payment.id).await, [""; 0]);

    let settled = site.provider.settle_charge(&payment.charge, eur(55));
    settled.unwrap();
    is(&tell(&site, paid(&payment)).await, DONE, "the charge");
    assert_eq!(
        site.kinds(payment.id).await,
        ["charge", "commission", "fee"]
    );
    assert_eq!(site.intents(payment.id).await, ["scheduled"]);

    for what in ["the early refund comes again", "a repeat"] {
        let answer = post(state(&site), &payload, &signature).await;
        is(&answer, DONE, what);
        let kinds = site.kinds(payment.id).await;
        assert_eq!(kinds.iter().filter(|kind| *kind == "refund").count(), 1);
    }
    assert_eq!(site.intents(payment.id).await, ["cancelled"]);

    let dispute = site.provider.open_dispute(&payment.charge, 1000, 2000);
    let dispute = WebhookEvent::DisputeChanged(dispute.unwrap());
    is(&tell(&site, dispute).await, DONE, "a dispute");
    let kinds = site.kinds(payment.id).await;
    assert!(kinds.contains(&"dispute".to_owned()), "{kinds:?}");
}

/// The hub may hear of a transfer whose answer its worker never got. What it
/// cannot place stays with staff, whatever it hears later.
#[sqlx::test(migrations = false)]
async fn an_event_about_transfers_brings_each_of_them(pool: PgPool) {
    let site = Site::start(pool).await;
    let payment = site.pay().await;
    let settled = site.provider.settle_charge(&payment.charge, eur(55));
    settled.unwrap();
    let transfers = WebhookEvent::TransferChanged(payment.id.to_string());
    is(&tell(&site, paid(&payment)).await, DONE, "the charge");
    let id = "SELECT id FROM payments.transfer_intents WHERE payment_id = $1";
    let id = sqlx::query_scalar(id).bind(payment.id);
    let id: Uuid = id.fetch_one(&site.pool).await.unwrap();
    // The first is not one the hub asked for.
    for (amount, intent) in [(10, "none".to_owned()), (845, id.to_string())] {
        let transfer = CreateTransfer {
            amount: eur(amount),
            destination: site.connected.clone(),
            source_transaction: payment.charge.clone(),
            transfer_group: payment.id.to_string(),
            idempotency_key: intent.clone(),
            metadata: vec![(INTENT_METADATA.to_owned(), intent)],
        };
        site.provider.create_transfer(&transfer).await.unwrap();
    }
    for event in [transfers, paid(&payment)] {
        is(&tell(&site, event).await, DONE, "transfers");
        assert_eq!(site.intents(payment.id).await, ["confirmed"]);
        let mut conn = site.pool.acquire().await.unwrap();
        let cases = needs_staff(&mut conn, None, site.at(0)).await.unwrap();
        assert!(matches!(&cases[..], [(id, _)] if *id == payment.id));
    }
}

#[sqlx::test(migrations = false)]
async fn an_event_the_provider_did_not_sign_writes_nothing(pool: PgPool) {
    let site = Site::start(pool).await;
    let payment = site.pay().await;
    let settled = site.provider.settle_charge(&payment.charge, eur(55));
    settled.unwrap();
    let (payload, signature) = site.provider.webhook_payload(&paid(&payment));
    let mut other = payload.clone();
    other.push(b' ');
    let refused = (400, "bad_webhook_signature");
    let forged = post(state(&site), &payload, "forged").await;
    is(&forged, refused, "another signature");
    let changed = post(state(&site), &other, &signature).await;
    is(&changed, refused, "another byte");
    assert_eq!(site.kinds(payment.id).await, [""; 0]);

    let large = vec![b' '; 256 * 1024 + 1];
    let (status, _) = post(state(&site), &large, &signature).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    let off = AppState::new(site.pool.clone());
    let off = post(off, &payload, &signature).await;
    is(&off, (503, "payments_off"), "a hub without a provider");
}

#[sqlx::test(migrations = false)]
async fn an_event_the_ledger_does_not_need_is_done(pool: PgPool) {
    let site = Site::start(pool).await;
    let connected = BalanceOwner::Connected(site.connected.clone());
    let platform = BalanceOwner::Platform;
    let payout = site
        .provider
        .create_payout(&platform, None, &eur(500), "p")
        .await;
    let payout_id = payout.unwrap().id;
    let failed = site.provider.move_payout(&payout_id, PayoutStatus::Failed);
    failed.unwrap();
    // Only the platform's own payout moves the platform's balance.
    for (owner, entries) in [(connected, 0), (platform, 2)] {
        let payout_id = payout_id.clone();
        let event = WebhookEvent::PayoutChanged { owner, payout_id };
        is(&tell(&site, event.clone()).await, DONE, "a payout");
        let count = sqlx::query_scalar("SELECT count(*) FROM payments.entries");
        let count: i64 = count.fetch_one(&site.pool).await.unwrap();
        assert_eq!(count, entries);
    }
    is(
        &tell(&site, WebhookEvent::Other).await,
        DONE,
        "another kind",
    );
    let unpaid = WebhookEvent::CheckoutChanged(site.checkout("nobody", eur(1000)).await);
    is(&tell(&site, unpaid).await, DONE, "a checkout nobody paid");
}
