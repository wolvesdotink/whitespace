//! Tests of the in-memory payment provider double.

use ws_core::payment_double::InMemoryProvider;
use ws_core::{
    AccountStatus, BasisPoints, CreateCheckout, CreateTransfer, Currency, DisputeStatus, Money,
    PaymentProvider, ProviderError, WebhookEvent,
};

fn eur(amount: u64) -> Money {
    Money::new(amount, Currency::Eur)
}

fn provider() -> InMemoryProvider {
    InMemoryProvider::new(b"test-secret")
}

async fn checkout_with_charge(
    p: &InMemoryProvider,
    amount: u64,
    fee: u64,
) -> (ws_core::CheckoutId, ws_core::ChargeId) {
    let co = p
        .create_checkout(&CreateCheckout {
            amount: eur(amount),
            success_url: "https://example.com/ok".into(),
            cancel_url: "https://example.com/cancel".into(),
        })
        .await
        .unwrap();
    let charge_id = p.complete_checkout(&co.id, eur(fee)).unwrap();
    (co.id, charge_id)
}

// --- Idempotency ---

#[tokio::test]
async fn idempotent_transfer_with_same_params_returns_first_result() {
    let p = provider();
    let acct = p.create_connected_account("DE").await.unwrap();
    p.enable_account(&acct);
    let (_, charge_id) = checkout_with_charge(&p, 1000, 55).await;

    let params = CreateTransfer {
        amount: eur(845),
        destination: acct.clone(),
        source_transaction: charge_id.clone(),
        transfer_group: "pg_1".into(),
        idempotency_key: "ik_1".into(),
        metadata: vec![("intent".into(), "i1".into())],
    };
    let t1 = p.create_transfer(&params).await.unwrap();
    let t2 = p.create_transfer(&params).await.unwrap();
    assert_eq!(t1.id, t2.id);
}

#[tokio::test]
async fn idempotent_transfer_with_different_params_is_conflict() {
    let p = provider();
    let acct = p.create_connected_account("DE").await.unwrap();
    p.enable_account(&acct);
    let (_, charge_id) = checkout_with_charge(&p, 1000, 55).await;

    let params = CreateTransfer {
        amount: eur(845),
        destination: acct.clone(),
        source_transaction: charge_id.clone(),
        transfer_group: "pg_1".into(),
        idempotency_key: "ik_1".into(),
        metadata: vec![],
    };
    p.create_transfer(&params).await.unwrap();

    let mut params2 = params.clone();
    params2.amount = eur(500);
    assert_eq!(
        p.create_transfer(&params2).await.unwrap_err(),
        ProviderError::IdempotencyConflict
    );
}

// --- Transfer bounds ---

#[tokio::test]
async fn transfer_cannot_exceed_charge_balance() {
    let p = provider();
    let acct = p.create_connected_account("DE").await.unwrap();
    p.enable_account(&acct);
    let (_, charge_id) = checkout_with_charge(&p, 1000, 55).await;

    let result = p
        .create_transfer(&CreateTransfer {
            amount: eur(946),
            destination: acct,
            source_transaction: charge_id,
            transfer_group: "pg_1".into(),
            idempotency_key: "ik_too_much".into(),
            metadata: vec![],
        })
        .await;
    assert!(matches!(result, Err(ProviderError::Refused(_))));
}

#[tokio::test]
async fn transfer_to_disabled_account_is_refused() {
    let p = provider();
    let acct = p.create_connected_account("DE").await.unwrap();
    let (_, charge_id) = checkout_with_charge(&p, 1000, 55).await;

    let result = p
        .create_transfer(&CreateTransfer {
            amount: eur(845),
            destination: acct,
            source_transaction: charge_id,
            transfer_group: "pg_1".into(),
            idempotency_key: "ik_dis".into(),
            metadata: vec![],
        })
        .await;
    assert!(matches!(result, Err(ProviderError::Refused(_))));
}

// --- Reversal bounds ---

#[tokio::test]
async fn reversal_cannot_exceed_transfer() {
    let p = provider();
    let acct = p.create_connected_account("DE").await.unwrap();
    p.enable_account(&acct);
    let (_, charge_id) = checkout_with_charge(&p, 1000, 55).await;

    let transfer = p
        .create_transfer(&CreateTransfer {
            amount: eur(845),
            destination: acct,
            source_transaction: charge_id,
            transfer_group: "pg_1".into(),
            idempotency_key: "ik_tr".into(),
            metadata: vec![],
        })
        .await
        .unwrap();

    p.reverse_transfer(&transfer.id, "ik_rev1").await.unwrap();
    let result = p.reverse_transfer(&transfer.id, "ik_rev2").await;
    assert!(matches!(result, Err(ProviderError::Refused(_))));
}

// --- Refund bounds ---

#[tokio::test]
async fn refund_cannot_exceed_charge() {
    let p = provider();
    let (_, charge_id) = checkout_with_charge(&p, 1000, 55).await;

    p.create_refund(&charge_id, "ik_ref1").await.unwrap();
    let result = p.create_refund(&charge_id, "ik_ref2").await;
    assert!(matches!(result, Err(ProviderError::Refused(_))));
}

// --- Timeout after effect ---

#[tokio::test]
async fn timeout_after_effect_leaves_transfer_findable_by_group() {
    let p = provider();
    let acct = p.create_connected_account("DE").await.unwrap();
    p.enable_account(&acct);
    let (_, charge_id) = checkout_with_charge(&p, 1000, 55).await;

    p.timeout_after_effect();
    let result = p
        .create_transfer(&CreateTransfer {
            amount: eur(845),
            destination: acct,
            source_transaction: charge_id,
            transfer_group: "pg_timeout".into(),
            idempotency_key: "ik_timeout".into(),
            metadata: vec![("intent".into(), "i1".into())],
        })
        .await;
    assert!(matches!(result, Err(ProviderError::Transient(_))));

    let transfers = p.list_transfers("pg_timeout").await.unwrap();
    assert_eq!(transfers.len(), 1);
    assert_eq!(transfers[0].metadata, vec![("intent".into(), "i1".into())]);
}

// --- Webhooks ---

#[tokio::test]
async fn webhook_with_wrong_signature_is_refused() {
    let p = provider();
    let (_, charge_id) = checkout_with_charge(&p, 1000, 55).await;
    let event = WebhookEvent::CheckoutCompleted {
        checkout_id: ws_core::CheckoutId::new("cs_1".into()),
        charge_id,
    };
    let (payload, _sig) = p.webhook_payload(&event);

    let result = p.verify_webhook(&payload, "wrong_signature").await;
    assert!(matches!(result, Err(ProviderError::Refused(_))));
}

#[tokio::test]
async fn each_webhook_event_round_trips_through_sign_and_verify() {
    let p = provider();
    let acct = p.create_connected_account("DE").await.unwrap();
    p.enable_account(&acct);
    let (co_id, charge_id) = checkout_with_charge(&p, 1000, 55).await;

    let transfer = p
        .create_transfer(&CreateTransfer {
            amount: eur(845),
            destination: acct.clone(),
            source_transaction: charge_id.clone(),
            transfer_group: "pg_1".into(),
            idempotency_key: "ik_wh".into(),
            metadata: vec![("intent".into(), "i1".into())],
        })
        .await
        .unwrap();

    let dispute_id = p.open_dispute(&charge_id, eur(1500)).unwrap();

    let payout = p.create_platform_payout(&eur(100), "ik_po").await.unwrap();

    let events = vec![
        WebhookEvent::CheckoutCompleted {
            checkout_id: co_id,
            charge_id: charge_id.clone(),
        },
        WebhookEvent::TransferCreated {
            transfer_id: transfer.id,
            destination: acct,
            amount: eur(845),
            transfer_group: "pg_1".into(),
            metadata: vec![("intent".into(), "i1".into())],
        },
        WebhookEvent::DisputeCreated {
            dispute_id: dispute_id.clone(),
            charge_id: charge_id.clone(),
            amount: eur(1000),
            fee: eur(1500),
        },
        WebhookEvent::DisputeWon {
            dispute_id: dispute_id.clone(),
            charge_id: charge_id.clone(),
            amount: eur(1000),
        },
        WebhookEvent::DisputeLost {
            dispute_id,
            charge_id,
            amount: eur(1000),
        },
        WebhookEvent::PayoutPaid {
            payout_id: payout.id.clone(),
            amount: eur(100),
        },
        WebhookEvent::PayoutFailed {
            payout_id: payout.id,
            amount: eur(100),
        },
    ];

    for event in &events {
        let (payload, sig) = p.webhook_payload(event);
        let parsed = p.verify_webhook(&payload, &sig).await.unwrap();
        assert_eq!(&parsed, event, "event did not round-trip");
    }
}

// --- Dispute controls ---

#[tokio::test]
async fn dispute_status_changes_through_controls() {
    let p = provider();
    let (_, charge_id) = checkout_with_charge(&p, 1000, 55).await;

    let dispute_id = p.open_dispute(&charge_id, eur(1500)).unwrap();
    let d = p.read_dispute(&dispute_id).await.unwrap();
    assert_eq!(d.status, DisputeStatus::Open);

    p.win_dispute(&dispute_id).unwrap();
    let d = p.read_dispute(&dispute_id).await.unwrap();
    assert_eq!(d.status, DisputeStatus::Won);

    p.lose_dispute(&dispute_id).unwrap();
    let d = p.read_dispute(&dispute_id).await.unwrap();
    assert_eq!(d.status, DisputeStatus::Lost);
}

// --- Connected accounts ---

#[tokio::test]
async fn connected_account_starts_pending() {
    let p = provider();
    let acct = p.create_connected_account("DE").await.unwrap();
    let read = p.read_connected_account(&acct).await.unwrap();
    assert_eq!(read.status, AccountStatus::Pending);

    p.enable_account(&acct);
    let read = p.read_connected_account(&acct).await.unwrap();
    assert_eq!(read.status, AccountStatus::Enabled);
}

// --- Commission split (property test via table) ---

#[test]
fn commission_split_parts_always_sum_to_the_amount() {
    let cases: &[(u16, u64)] = &[
        (0, 0),
        (0, 1),
        (0, u64::MAX),
        (10_000, 0),
        (10_000, 1),
        (10_000, u64::MAX),
        (1000, 0),
        (1000, 1),
        (1000, 999),
        (1000, 1000),
        (1000, u64::MAX),
        (1, 1),
        (1, 10_000),
        (5000, 7),
        (3333, 100),
        (9999, 1),
    ];
    for &(rate_bp, amount) in cases {
        let rate = BasisPoints::new(rate_bp).unwrap();
        let (commission, remainder) = rate.split(amount);
        assert_eq!(
            commission.checked_add(remainder),
            Some(amount),
            "rate={rate_bp}, amount={amount}"
        );
        assert!(commission <= amount, "commission exceeds amount");
    }
}
