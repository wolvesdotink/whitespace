//! The client against a server on 127.0.0.1 that answers with the bodies of
//! `tests/bodies`, which are copies of the examples in Stripe's reference:
//! what the hub reads out of them, what each failure means, and what leaves.

mod stub;

use serde_json::{Value, json};
use stub::{SECRET, Stub, body, cut_off, example, list};
use ws_core::{
    BalanceTransactionKind as Kind, Currency, Money, ProviderError, RefundId, RefundStatus,
};
use ws_stripe::{MAX_ANSWER_LEN, Mode, SecretKey, SetupError, Stripe};

fn refund() -> RefundId {
    RefundId::new("re_1Nispe2eZvKYlo2Cd31jOCgZ".to_owned())
}

#[tokio::test]
async fn a_list_is_read_to_its_end_under_the_key_and_the_version() {
    let moved = |id: &str, kind: &str, source: Value| {
        example("balance_transaction", |sent| {
            sent["id"] = json!(id);
            sent["type"] = json!(kind);
            sent["source"] = source;
            sent["new_field"] = json!({"id": 1});
        })
    };
    let known = [
        ("charge", "ch_1", Kind::Charge),
        ("refund", "re_1", Kind::Refund),
        ("refund_failure", "re_1", Kind::Refund),
        ("transfer", "tr_1", Kind::Transfer),
        ("transfer_refund", "trr_1", Kind::TransferReversal),
        ("adjustment", "dp_1", Kind::Dispute),
        ("adjustment", "du_1", Kind::Dispute),
        ("adjustment", "re_1", Kind::Refund),
        ("payout", "po_1", Kind::Payout),
        ("payout_failure", "po_1", Kind::Payout),
        ("topup", "tu_1", Kind::TopUp),
        ("reserve_transaction", "", Kind::ConnectedReserve),
        ("connect_collection_transfer", "", Kind::NegativeBalance),
        ("adjustment", "xx_1", Kind::Other("adjustment".to_owned())),
        ("new_kind", "", Kind::Other("new_kind".to_owned())),
        ("a sentence", "", Kind::Other("unreadable".to_owned())),
    ];
    let first = known
        .iter()
        .enumerate()
        .map(|(n, (kind, source, _))| moved(&format!("txn_{n}"), kind, json!(source)));
    let last = vec![moved("txn_last", "stripe_fee", Value::Null)];
    let stub = Stub::new(vec![
        body(200, &list(first.collect(), true)),
        body(200, &list(last, false)),
    ])
    .await;
    let found = stub.stripe.list_balance_transactions(1_700_000_000).await;
    let found = found.unwrap();
    let kinds: Vec<Kind> = found.iter().map(|moved| moved.kind.clone()).collect();
    let mut expected: Vec<Kind> = known.into_iter().map(|(_, _, kind)| kind).collect();
    expected.push(Kind::Fee);
    assert_eq!(kinds, expected);
    let fee = found.last().unwrap();
    let read = (
        fee.id.as_str(),
        fee.amount,
        fee.fee,
        fee.currency,
        &fee.source,
    );
    assert_eq!(read, ("txn_last", -400, 0, Currency::Usd, &None));

    let asked = stub.asked().await;
    let path = "GET /v1/balance_transactions?created[gt]=1700000000&limit=100";
    assert_eq!(asked[0].line, path);
    assert_eq!(asked[1].line, format!("{path}&starting_after=txn_15"));
    for head in asked.iter().map(|request| &request.head) {
        assert!(head.contains(&format!("\r\nauthorization: Bearer {SECRET}\r\n")));
        assert!(head.contains("\r\nstripe-version: 2026-12-16.endive\r\n"));
    }
}

#[tokio::test]
async fn a_failure_says_whether_the_call_can_have_happened() {
    let failed = |status, kind: &str, code: &str| {
        let message = "No such customer: a name nobody may log";
        let error = json!({"error": {"type": kind, "code": code, "message": message}});
        body(status, &error)
    };
    let request = "invalid_request_error";
    let refused = |why: &str| ProviderError::Refused(why.to_owned());
    let unknown = |why: &str| ProviderError::Transient(why.to_owned());
    let undocumented = || unknown("the answer is not what Stripe documents");
    let changed = |change: fn(&mut Value)| body(200, &example("refund", change));
    for (answer, expected) in [
        (
            failed(400, request, "charge_already_refunded"),
            refused("400 charge_already_refunded"),
        ),
        (failed(402, "card_error", "a sentence"), refused("402 ")),
        (
            failed(400, "idempotency_error", ""),
            ProviderError::IdempotencyConflict,
        ),
        (
            failed(404, request, "resource_missing"),
            ProviderError::NotFound,
        ),
        (
            failed(403, request, "account_invalid"),
            ProviderError::NotFound,
        ),
        (failed(401, request, ""), unknown("401 ")),
        (
            failed(403, request, "more_permissions_required"),
            unknown("403 more_permissions_required"),
        ),
        (
            failed(409, request, "idempotency_key_in_use"),
            unknown("409 idempotency_key_in_use"),
        ),
        (
            failed(429, request, "rate_limit"),
            unknown("429 rate_limit"),
        ),
        (failed(500, "api_error", ""), unknown("500 ")),
        // No answer of Stripe's, which says nothing about the call.
        (body(302, &json!("a proxy's page")), unknown("302")),
        (body(400, &json!("a proxy's page")), unknown("400")),
        (body(404, &json!("a proxy's page")), unknown("404")),
        (cut_off(&example("refund", |_| {})), unknown("unavailable")),
        (
            body(200, &json!("x".repeat(MAX_ANSWER_LEN))),
            unknown("too_large"),
        ),
        (body(200, &json!({})), undocumented()),
        (changed(|sent| sent["id"] = json!("re_2")), undocumented()),
        (changed(|sent| sent["amount"] = json!(-1)), undocumented()),
        (changed(|sent| sent["amount"] = json!(10.5)), undocumented()),
        (
            changed(|sent| sent["currency"] = json!("jpy")),
            undocumented(),
        ),
        (changed(|sent| sent["charge"] = Value::Null), undocumented()),
    ] {
        let stub = Stub::new(vec![answer]).await;
        assert_eq!(stub.stripe.read_refund(&refund()).await, Err(expected));
    }
    // One that says there is more and names nothing to go on from.
    let stub = Stub::new(vec![body(200, &list(vec![], true))]).await;
    assert_eq!(stub.stripe.list_refunds(0).await, Err(undocumented()));
}

#[tokio::test]
async fn a_refund_in_a_state_the_hub_does_not_know_is_read_again() {
    for (status, expected) in [
        (json!("succeeded"), RefundStatus::Succeeded),
        (json!("failed"), RefundStatus::Failed),
        (json!("canceled"), RefundStatus::Failed),
        (json!("pending"), RefundStatus::Pending),
        (json!("requires_action"), RefundStatus::Pending),
        (json!("new_state"), RefundStatus::Pending),
        (Value::Null, RefundStatus::Pending),
    ] {
        let sent = example("refund", |sent| sent["status"] = status.clone());
        let stub = Stub::new(vec![body(200, &sent)]).await;
        let read = stub.stripe.read_refund(&refund()).await.unwrap();
        assert_eq!(read.status, expected, "{status}");
        assert_eq!(read.id, refund());
        assert_eq!(read.amount, Money::new(1000, Currency::Usd));
        assert_eq!(read.charge_id.as_str(), "ch_1NirD82eZvKYlo2CIvbtLWuY");
        let moved = read.balance_transaction_id.unwrap();
        assert_eq!(moved.as_str(), "txn_1Nispe2eZvKYlo2CYezqFhEx");
        assert_eq!(
            stub.asked().await[0].line,
            format!("GET /v1/refunds/{}", refund())
        );
    }
}

#[tokio::test]
async fn an_id_that_would_lead_to_another_path_is_asked_for_nowhere() {
    let stub = Stub::new(vec![]).await;
    for id in [
        "",
        "re_1/../../charges",
        "re_1?expand[]=charge",
        "re_1\r\nx: y",
    ] {
        let read = stub.stripe.read_refund(&RefundId::new(id.to_owned())).await;
        assert_eq!(read, Err(ProviderError::NotFound), "{id}");
    }
}

#[test]
fn a_key_says_whether_it_moves_money_and_never_prints() {
    for (text, mode) in [
        ("sk_test_made_up", Mode::Test),
        ("rk_test_made_up", Mode::Test),
        ("sk_live_made_up", Mode::Live),
        ("rk_live_made_up", Mode::Live),
    ] {
        let key = SecretKey::new(text).unwrap();
        assert_eq!(key.mode(), mode);
        let stripe = Stripe::with_base("http://127.0.0.1:1", key).unwrap();
        assert!(!format!("{stripe:?}").contains("made_up"));
    }
    for text in [
        "",
        "pk_test_made_up",
        "sk_test_made up",
        "sk_test_made_up\n",
    ] {
        assert_eq!(SecretKey::new(text).err(), Some(SetupError::Key), "{text}");
    }
}
