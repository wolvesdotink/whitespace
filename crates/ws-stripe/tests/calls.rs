//! The client against a server on 127.0.0.1 that answers with the bodies of
//! `tests/bodies`, which are copies of the examples in Stripe's reference,
//! the longest ones shortened:
//! what the hub reads out of them, what each failure means, and what leaves.

mod stub;

use serde_json::{Value, json};
use stub::{SECRET, Stub, body, cut_off, example, list};
use ws_core::{
    AccountHolder, AccountStatus, BalanceOwner, BalanceTransactionKind as Kind, ChargeId,
    CheckoutId, CheckoutState, ConnectedAccount, ConnectedAccountId, CreateCheckout,
    CreateTransfer, Currency, DisputeId, DisputeStatus, Money, PayoutId, PayoutStatus,
    ProviderError, RefundId, RefundStatus, SubscriptionId, SubscriptionState, TransferId,
};
use ws_stripe::{MAX_ANSWER_LEN, Mode, SecretKey, SetupError, Stripe};

const PLATFORM: BalanceOwner = BalanceOwner::Platform;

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

/// A charge of the example, with its balance transaction expanded as the hub
/// asks for it.
fn charge(change: impl FnOnce(&mut Value)) -> Value {
    example("charge", |sent| {
        sent["transfer_group"] = json!("payment");
        sent["balance_transaction"] = example("balance_transaction", |moved| {
            moved["type"] = json!("charge");
            moved["amount"] = json!(1099);
            moved["fee"] = json!(62);
        });
        change(sent);
    })
}

#[tokio::test]
async fn a_charge_has_its_fee_once_the_provider_settled_it() {
    let id = ChargeId::new("ch_3MmlLrLkdIwHu7ix0snN0B15".to_owned());
    let undocumented = "the answer is not what Stripe documents".to_owned();
    let undocumented = || Err(ProviderError::Transient(undocumented.clone()));
    for (sent, fee) in [
        (charge(|_| {}), Ok(Some(62))),
        (
            charge(|sent| sent["balance_transaction"] = Value::Null),
            Ok(None),
        ),
        // The balance took the charge in another currency or another amount.
        (
            charge(|sent| sent["balance_transaction"]["currency"] = json!("eur")),
            undocumented(),
        ),
        (
            charge(|sent| sent["balance_transaction"]["amount"] = json!(1098)),
            undocumented(),
        ),
        (
            charge(|sent| sent["balance_transaction"]["fee"] = json!(-62)),
            undocumented(),
        ),
    ] {
        let stub = Stub::new(vec![body(200, &sent)]).await;
        let read = stub.stripe.read_charge(&id).await;
        if let Ok(read) = &read {
            assert_eq!(read.id, id);
            assert_eq!(read.amount, Money::new(1099, Currency::Usd));
            assert_eq!(read.transfer_group.as_deref(), Some("payment"));
            assert_eq!(read.created_at, 1_679_090_539);
        }
        let read = read.map(|read| read.settled.map(|settled| settled.fee.amount()));
        assert_eq!(read, fee);
        let path = format!("GET /v1/charges/{id}?expand[]=balance_transaction");
        assert_eq!(stub.asked().await[0].line, path);
    }
}

#[tokio::test]
async fn a_transfer_is_read_with_every_reversal() {
    let reversal = |id: &str| example("transfer_reversal", |sent| sent["id"] = json!(id));
    let transfer = |id: &str, has_more: bool| {
        example("transfer", |sent| {
            sent["id"] = json!(id);
            sent["source_transaction"] = json!("ch_1");
            sent["metadata"] = json!({"intent": "1"});
            sent["reversals"] = list(vec![reversal("trr_1")], has_more);
        })
    };
    // One without a charge, which the hub cannot have made.
    let foreign = example("transfer", |_| {});
    let transfers = vec![transfer("tr_1", false), transfer("tr_2", true), foreign];
    let stub = Stub::new(vec![
        body(200, &list(transfers, false)),
        body(
            200,
            &list(vec![reversal("trr_1"), reversal("trr_2")], false),
        ),
    ])
    .await;
    let read = stub.stripe.list_transfers("ORDER_95").await.unwrap();
    let reversals = read
        .iter()
        .map(|sent| (sent.id.as_str(), sent.reversals.len()));
    assert_eq!(reversals.collect::<Vec<_>>(), [("tr_1", 1), ("tr_2", 2)]);
    let first = &read[0];
    assert_eq!(first.amount, Money::new(400, Currency::Usd));
    assert_eq!(first.destination.as_str(), "acct_1MTfjCQ9PRzxEwkZ");
    assert_eq!(first.source_transaction.as_str(), "ch_1");
    assert_eq!(first.metadata, [("intent".to_owned(), "1".to_owned())]);
    assert_eq!(first.reversals[0].amount, Money::new(400, Currency::Usd));
    for group in ["", "a&b=c"] {
        let refused = stub.stripe.list_transfers(group).await;
        assert!(matches!(refused, Err(ProviderError::Refused(_))), "{group}");
    }
    let asked = stub.asked().await;
    assert_eq!(
        asked[0].line,
        "GET /v1/transfers?transfer_group=ORDER_95&limit=100"
    );
    assert_eq!(asked[1].line, "GET /v1/transfers/tr_2/reversals?limit=100");
}

#[tokio::test]
async fn a_dispute_in_a_state_the_hub_does_not_know_goes_to_staff() {
    let id = DisputeId::new("du_1MtJUT2eZvKYlo2CNaw2HvEv".to_owned());
    let unknown = |word: &str| DisputeStatus::Unknown(word.to_owned());
    for (status, expected) in [
        ("warning_needs_response", DisputeStatus::Inquiry),
        ("warning_under_review", DisputeStatus::Inquiry),
        ("warning_closed", DisputeStatus::InquiryClosed),
        ("needs_response", DisputeStatus::Open),
        ("under_review", DisputeStatus::Open),
        ("appeal_needs_response", DisputeStatus::Open),
        ("appeal_under_review", DisputeStatus::Open),
        ("won", DisputeStatus::Won),
        ("lost", DisputeStatus::Lost),
        ("prevented", unknown("prevented")),
        ("a sentence", unknown("unreadable")),
    ] {
        let moved = example("balance_transaction", |moved| {
            moved["type"] = json!("adjustment");
            moved["source"] = json!(id.as_str());
        });
        let sent = example("dispute", |sent| {
            sent["status"] = json!(status);
            sent["balance_transactions"] = json!([moved]);
        });
        let stub = Stub::new(vec![body(200, &sent)]).await;
        let read = stub.stripe.read_dispute(&id).await.unwrap();
        assert_eq!(read.status, expected);
        assert_eq!(read.amount, Money::new(1000, Currency::Usd));
        assert_eq!(read.balance_transactions[0].kind, Kind::Dispute);
    }
    let page = list(vec![example("dispute", |_| {})], false);
    let stub = Stub::new(vec![body(200, &page)]).await;
    let listed = stub.stripe.list_disputes(5).await.unwrap();
    assert_eq!(listed[0].id, id);
    let line = "GET /v1/disputes?created[gt]=5&limit=10";
    assert_eq!(stub.asked().await[0].line, line);
}

#[tokio::test]
async fn an_account_is_opened_without_payouts_and_debits_of_its_own() {
    let id = "acct_1Nv0FGQ9RKHgCVdK";
    for (holder, kind) in [
        (AccountHolder::Person, "&business_type=individual"),
        (AccountHolder::Organisation, ""),
    ] {
        let stub = Stub::new(vec![body(200, &example("account", |_| {}))]).await;
        let made = stub
            .stripe
            .create_connected_account(holder, "DE", "a b&c=1", "key-1");
        assert_eq!(made.await.unwrap().as_str(), id);
        let asked = stub.asked().await;
        assert_eq!(asked[0].line, "POST /v1/accounts");
        assert!(asked[0].head.contains("\r\nidempotency-key: key-1\r\n"));
        assert!(
            asked[0]
                .head
                .contains("\r\ncontent-type: application/x-www-form-urlencoded\r\n")
        );
        let sent = "country=DE&controller[stripe_dashboard][type]=express\
            &controller[fees][payer]=application&controller[losses][payments]=application\
            &capabilities[transfers][requested]=true\
            &settings[payouts][schedule][interval]=manual\
            &settings[payouts][debit_negative_balances]=false\
            &metadata[reference]=a%20b%26c%3D1";
        assert_eq!(asked[0].body, format!("{sent}{kind}"));
    }
}

/// How an account differs from the one in the example, and what it then is.
type AccountCase<'a> = (&'a dyn Fn(&mut Value), AccountStatus);

#[tokio::test]
async fn an_account_receives_once_stripe_checked_it_and_pays_out() {
    let account = |change: &dyn Fn(&mut Value)| {
        example("account", |sent| {
            sent["requirements"] = json!({"disabled_reason": null, "currently_due": []});
            sent["capabilities"] = json!({"transfers": "active"});
            sent["payouts_enabled"] = json!(true);
            sent["metadata"] = json!({"reference": "1"});
            change(sent);
        })
    };
    let why = |why: &'static str| {
        move |sent: &mut Value| sent["requirements"]["disabled_reason"] = json!(why)
    };
    let due =
        |sent: &mut Value| sent["requirements"]["currently_due"] = json!(["external_account"]);
    let waits = |sent: &mut Value| sent["capabilities"]["transfers"] = json!("pending");
    let cases: [AccountCase<'_>; 8] = [
        (&|_| {}, AccountStatus::Enabled),
        // It is asked for more, but goes on until Stripe stops it.
        (&due, AccountStatus::Enabled),
        (&waits, AccountStatus::InReview),
        (
            &|sent| sent["payouts_enabled"] = json!(false),
            AccountStatus::InReview,
        ),
        (
            &|sent| {
                waits(sent);
                due(sent)
            },
            AccountStatus::Pending,
        ),
        (
            &|sent| sent["capabilities"] = json!({"transfers": "new_state"}),
            AccountStatus::InReview,
        ),
        (&why("rejected.fraud"), AccountStatus::Disabled),
        (
            &|sent| {
                waits(sent);
                why("under_review")(sent)
            },
            AccountStatus::InReview,
        ),
    ];
    let banks = json!({"object": "list", "has_more": false, "data": [
        {"id": "ba_gbp", "currency": "gbp", "default_for_currency": true},
        {"id": "ba_old", "currency": "eur", "default_for_currency": false},
        {"id": "ba_new", "currency": "eur", "default_for_currency": true}]});
    for (n, (change, status)) in cases.into_iter().enumerate() {
        let sent = account(&|sent| {
            sent["external_accounts"] = banks.clone();
            change(sent);
        });
        let stub = Stub::new(vec![body(200, &sent)]).await;
        let id = ConnectedAccountId::new("acct_1Nv0FGQ9RKHgCVdK".to_owned());
        let expected = ConnectedAccount {
            id: id.clone(),
            status,
            reference: Some("1".to_owned()),
            bank: Some("ba_new".to_owned()),
        };
        assert_eq!(
            stub.stripe.read_connected_account(&id).await,
            Ok(expected),
            "{n}"
        );
    }
}

#[tokio::test]
async fn the_bank_is_the_one_for_euros_on_whatever_page_it_stands() {
    let bank = |id: &str, currency: &str| json!({"id": id, "currency": currency, "default_for_currency": true});
    let account = |has_more: bool| {
        let sent = example("account", |sent| {
            sent["external_accounts"] = list(vec![bank("ba_gbp", "gbp")], has_more);
        });
        body(200, &sent)
    };
    let stub = Stub::new(vec![
        account(false),
        account(true),
        body(200, &list(vec![bank("ba_gbp", "gbp")], true)),
        body(200, &list(vec![bank("ba_eur", "eur")], false)),
    ])
    .await;
    let id = ConnectedAccountId::new("acct_1Nv0FGQ9RKHgCVdK".to_owned());
    for expected in [None, Some("ba_eur")] {
        let read = stub.stripe.read_connected_account(&id).await.unwrap();
        assert_eq!(read.bank.as_deref(), expected);
    }
    let asked = stub.asked().await;
    let of = "/v1/accounts/acct_1Nv0FGQ9RKHgCVdK/external_accounts?limit=100";
    for (asked, page) in asked[2..].iter().zip(["", "&starting_after=ba_gbp"]) {
        assert_eq!(asked.line, format!("GET {of}{page}"));
    }
}

#[tokio::test]
async fn a_link_leads_to_a_page_of_the_web_and_nowhere_else() {
    let id = ConnectedAccountId::new("acct_1".to_owned());
    let link = |change: fn(&mut Value)| body(200, &example("account_link", change));
    let stub = Stub::new(vec![
        link(|_| {}),
        link(|sent| sent["url"] = json!("javascript:x")),
    ])
    .await;
    let back = ("https://hub.example/back?a=1", "https://hub.example/again");
    let made = stub.stripe.create_account_link(&id, back.0, back.1).await;
    assert!(
        made.unwrap()
            .starts_with("https://connect.stripe.com/setup/")
    );
    let made = stub.stripe.create_account_link(&id, back.0, back.1).await;
    assert!(matches!(made, Err(ProviderError::Transient(_))));
    let sent = "account=acct_1&type=account_onboarding\
        &return_url=https%3A%2F%2Fhub.example%2Fback%3Fa%3D1\
        &refresh_url=https%3A%2F%2Fhub.example%2Fagain";
    assert_eq!(stub.asked().await[0].body, sent);
}

fn session(change: impl FnOnce(&mut Value)) -> Value {
    example("checkout_session", change)
}

fn order() -> CreateCheckout {
    CreateCheckout {
        amount: Money::new(2198, Currency::Usd),
        transfer_group: "payment-1".to_owned(),
        expires_at: 1_700_002_000,
        success_url: "https://hub.example/done".to_owned(),
        cancel_url: "https://hub.example/left".to_owned(),
        monthly: false,
    }
}

#[tokio::test]
async fn a_payment_is_asked_for_by_card_and_for_the_amount_alone() {
    let other_sum = session(|sent| sent["amount_total"] = json!(2199));
    let other_page = session(|sent| sent["url"] = json!("javascript:x"));
    // Cards are switched off at Stripe, or it added a way to pay.
    let no_card = session(|sent| sent["payment_method_types"] = json!([]));
    let more = session(|sent| sent["payment_method_types"] = json!(["card", "link"]));
    let answers = [session(|_| {}), other_sum, other_page, no_card, more];
    let stub = Stub::new(answers.iter().map(|sent| body(200, sent)).collect()).await;
    let made = stub.stripe.create_checkout(&order()).await.unwrap();
    let CheckoutState::Open { url } = made.state else {
        panic!("{made:?}");
    };
    assert!(url.starts_with("https://checkout.stripe.com/c/pay/"));
    for _ in 0..4 {
        let made = stub.stripe.create_checkout(&order()).await;
        assert!(matches!(made, Err(ProviderError::Transient(_))));
    }
    let asked = stub.asked().await;
    assert_eq!(asked[0].line, "POST /v1/checkout/sessions");
    let sent = "allowed_payment_method_types[0]=card&line_items[0][quantity]=1\
        &line_items[0][price_data][currency]=usd&line_items[0][price_data][unit_amount]=2198\
        &line_items[0][price_data][product_data][name]=Support%20%2F%20Unterst%C3%BCtzung\
        &expires_at=1700002000\
        &success_url=https%3A%2F%2Fhub.example%2Fdone\
        &cancel_url=https%3A%2F%2Fhub.example%2Fleft&expand[0]=payment_intent\
        &mode=payment&payment_intent_data[transfer_group]=payment-1";
    assert_eq!(asked[0].body, sent);
}

#[tokio::test]
async fn a_session_is_paid_only_once_stripe_has_the_money() {
    let paid = || CheckoutState::Paid {
        charge_id: ChargeId::new("ch_1".to_owned()),
        subscription: None,
    };
    for (status, payment, expected) in [
        ("complete", "paid", paid()),
        // A way to pay that settles later.
        ("complete", "unpaid", CheckoutState::Unpaid),
        ("expired", "unpaid", CheckoutState::Expired),
        ("new_state", "paid", CheckoutState::Unpaid),
    ] {
        let sent = session(|sent| {
            sent["id"] = json!("cs_test_1");
            sent["status"] = json!(status);
            sent["payment_status"] = json!(payment);
            sent["url"] = Value::Null;
            sent["payment_intent"] = json!({"id": "pi_1", "latest_charge": "ch_1"});
        });
        let stub = Stub::new(vec![body(200, &sent)]).await;
        let id = CheckoutId::new("cs_test_1".to_owned());
        let read = stub.stripe.read_checkout(&id).await.unwrap();
        assert_eq!(read.state, expected, "{status}");
        let path = "GET /v1/checkout/sessions/cs_test_1?expand[]=payment_intent";
        assert_eq!(stub.asked().await[0].line, path);
    }
}

#[tokio::test]
async fn only_an_open_session_can_be_expired() {
    let ended = session(|sent| {
        sent["id"] = json!("cs_test_1");
        sent["status"] = json!("expired");
    });
    let error = json!({"error": {"type": "invalid_request_error", "message": "not open"}});
    let stub = Stub::new(vec![body(200, &ended), body(400, &error)]).await;
    let id = CheckoutId::new("cs_test_1".to_owned());
    let read = stub.stripe.expire_checkout(&id).await.unwrap();
    assert_eq!(read.state, CheckoutState::Expired);
    let refused = stub.stripe.expire_checkout(&id).await;
    assert_eq!(refused, Err(ProviderError::Refused("400 ".to_owned())));
    let line = "POST /v1/checkout/sessions/cs_test_1/expire";
    assert_eq!(stub.asked().await[0].line, line);
}

#[tokio::test]
async fn a_refund_is_of_the_whole_charge_that_was_asked_for() {
    let charge = ChargeId::new("ch_1NirD82eZvKYlo2CIvbtLWuY".to_owned());
    let sent = || body(200, &example("refund", |_| {}));
    let stub = Stub::new(vec![sent(), sent()]).await;
    let made = stub.stripe.create_refund(&charge, "key-1").await.unwrap();
    assert_eq!((made.id, made.amount.amount()), (refund(), 1000));
    let other = ChargeId::new("ch_other".to_owned());
    let made = stub.stripe.create_refund(&other, "key-2").await;
    assert!(matches!(made, Err(ProviderError::Transient(_))));
    let asked = stub.asked().await;
    assert_eq!(asked[0].line, "POST /v1/refunds");
    assert_eq!(asked[0].body, format!("charge={charge}"));
    assert!(asked[0].head.contains("\r\nidempotency-key: key-1\r\n"));
}

#[tokio::test]
async fn a_transfer_draws_on_its_charge_and_is_the_one_that_was_asked_for() {
    let sent = |change: fn(&mut Value)| {
        let sent = example("transfer", |sent| {
            sent["source_transaction"] = json!("ch_1");
            change(sent);
        });
        body(200, &sent)
    };
    let stub = Stub::new(vec![
        sent(|_| {}),
        sent(|sent| sent["amount"] = json!(401)),
        sent(|sent| sent["currency"] = json!("eur")),
        sent(|sent| sent["destination"] = json!("acct_2")),
        sent(|sent| sent["source_transaction"] = json!("ch_2")),
    ])
    .await;
    let params = CreateTransfer {
        amount: Money::new(400, Currency::Usd),
        destination: ConnectedAccountId::new("acct_1MTfjCQ9PRzxEwkZ".to_owned()),
        source_transaction: ChargeId::new("ch_1".to_owned()),
        transfer_group: "ORDER_95".to_owned(),
        idempotency_key: "key-1".to_owned(),
        metadata: vec![("intent".to_owned(), "1".to_owned())],
    };
    let made = stub.stripe.create_transfer(&params).await.unwrap();
    assert_eq!(made.id.as_str(), "tr_1MiN3gLkdIwHu7ixNCZvFdgA");
    for _ in 0..4 {
        let made = stub.stripe.create_transfer(&params).await;
        assert!(matches!(made, Err(ProviderError::Transient(_))), "{made:?}");
    }
    let asked = stub.asked().await;
    assert_eq!(asked[0].line, "POST /v1/transfers");
    let sent = "amount=400&currency=usd&destination=acct_1MTfjCQ9PRzxEwkZ\
        &source_transaction=ch_1&transfer_group=ORDER_95&metadata[intent]=1";
    assert_eq!(asked[0].body, sent);
    assert!(asked[0].head.contains("\r\nidempotency-key: key-1\r\n"));
}

#[tokio::test]
async fn a_reversal_takes_back_what_was_asked_for() {
    let sent = || body(200, &example("transfer_reversal", |_| {}));
    let stub = Stub::new(vec![sent(), sent(), sent()]).await;
    let of = |id: &str| TransferId::new(id.to_owned());
    let transfer = of("tr_1Mio2dLkdIwHu7ixsUuCxJpu");
    let usd = |amount| Money::new(amount, Currency::Usd);
    let made = stub
        .stripe
        .reverse_transfer(&transfer, usd(400), "key-1")
        .await;
    assert_eq!(made.unwrap().amount, usd(400));
    for (id, amount) in [(&transfer, 399), (&of("tr_2"), 400)] {
        let made = stub.stripe.reverse_transfer(id, usd(amount), "key-2").await;
        assert!(matches!(made, Err(ProviderError::Transient(_))), "{made:?}");
    }
    let asked = stub.asked().await;
    assert_eq!(
        asked[0].line,
        format!("POST /v1/transfers/{transfer}/reversals")
    );
    assert_eq!(asked[0].body, "amount=400");
    assert!(asked[0].head.contains("\r\nidempotency-key: key-1\r\n"));
}

#[tokio::test]
async fn a_payout_leaves_the_balance_of_its_owner() {
    let to = |bank: &'static str| {
        let sent = example("payout", |sent| sent["destination"] = json!(bank));
        body(200, &sent)
    };
    let stub = Stub::new(vec![to("ba_1"), to("ba_1"), to("ba_1"), to("ba_2")]).await;
    let owner = BalanceOwner::Connected(ConnectedAccountId::new("acct_1".to_owned()));
    let usd = |amount| Money::new(amount, Currency::Usd);
    let made = stub
        .stripe
        .create_payout(&owner, Some("ba_1"), &usd(1100), "key-1")
        .await;
    assert_eq!(made.unwrap().status, PayoutStatus::InTransit);
    let made = stub
        .stripe
        .create_payout(&PLATFORM, None, &usd(1100), "key-2")
        .await;
    assert!(made.is_ok());
    // It is another sum, or goes to another bank account.
    for amount in [1099, 1100] {
        let made = stub
            .stripe
            .create_payout(&owner, Some("ba_1"), &usd(amount), "key-3")
            .await;
        assert!(matches!(made, Err(ProviderError::Transient(_))));
    }
    let asked = stub.asked().await;
    assert_eq!(asked[0].line, "POST /v1/payouts");
    let body = "amount=1100&currency=usd&destination=ba_1";
    assert_eq!(asked[0].body, body);
    assert_eq!(asked[1].body, "amount=1100&currency=usd");
    assert!(asked[0].head.contains("\r\nstripe-account: acct_1\r\n"));
    assert!(asked[0].head.contains("\r\nidempotency-key: key-1\r\n"));
    assert!(!asked[1].head.contains("stripe-account"));
}

#[tokio::test]
async fn a_payout_is_read_on_the_account_it_leaves() {
    let id = PayoutId::new("po_1OaFDbEcg9tTZuTgNYmX0PKB".to_owned());
    let owner = BalanceOwner::Connected(ConnectedAccountId::new("acct_1".to_owned()));
    for (status, expected) in [
        ("paid", PayoutStatus::Paid),
        ("failed", PayoutStatus::Failed),
        ("canceled", PayoutStatus::Failed),
        ("pending", PayoutStatus::InTransit),
        ("in_transit", PayoutStatus::InTransit),
        ("new_state", PayoutStatus::InTransit),
    ] {
        let sent = example("payout", |sent| sent["status"] = json!(status));
        let stub = Stub::new(vec![body(200, &sent)]).await;
        let read = stub.stripe.read_payout(&owner, &id).await.unwrap();
        let seen = (read.status, read.amount.amount(), read.created_at);
        assert_eq!(seen, (expected, 1100, 1_680_648_691), "{status}");
        assert!(
            stub.asked().await[0]
                .head
                .contains("\r\nstripe-account: acct_1\r\n")
        );
    }
}

#[tokio::test]
async fn a_balance_is_that_of_its_owner_and_only_what_is_available() {
    let sent = || body(200, &example("balance", |_| {}));
    let stub = Stub::new(vec![sent(), sent()]).await;
    let of = |id: &str| BalanceOwner::Connected(ConnectedAccountId::new(id.to_owned()));
    let connected = of("acct_1");
    let read = stub
        .stripe
        .read_available_balance(&connected, Currency::Usd);
    assert_eq!(read.await, Ok(666_670));
    let read = stub.stripe.read_available_balance(&PLATFORM, Currency::Eur);
    assert_eq!(read.await, Ok(0));
    let asked = stub.asked().await;
    assert!(asked[0].head.contains("\r\nstripe-account: acct_1\r\n"));
    assert!(!asked[1].head.contains("stripe-account"));
}

fn subscription(change: impl FnOnce(&mut Value)) -> Value {
    example("subscription", |sent| {
        sent["cancel_at"] = json!(MONTH_ENDS);
        change(sent);
    })
}

/// The answers that name the newest paid month: its invoice and its charge.
fn paid_month() -> [Vec<u8>; 2] {
    let invoice = example("invoice", |sent| {
        sent["lines"]["data"] =
            json!([{"id": "il_1", "period": {"start": 1_679_609_767, "end": MONTH_ENDS}}]);
    });
    [
        body(200, &list(vec![invoice], true)),
        charge_of_an_invoice(),
    ]
}

fn charge_of_an_invoice() -> Vec<u8> {
    let paid = example("invoice_payment", |sent| {
        sent["payment"]["payment_intent"] = json!({"id": "pi_1", "latest_charge": "ch_1"});
    });
    body(200, &list(vec![paid], false))
}

/// When the first month of the example ends, and the second.
const MONTH_ENDS: i64 = 1_682_288_167;
const NEXT_ENDS: i64 = 1_684_880_167;

fn subscribed() -> SubscriptionId {
    SubscriptionId::new("sub_1MowQVLkdIwHu7ixeRlqHVzs".to_owned())
}

#[tokio::test]
async fn a_monthly_payment_is_the_first_month_of_a_subscription() {
    let paid = session(|sent| {
        sent["status"] = json!("complete");
        sent["payment_status"] = json!("paid");
        sent["subscription"] = json!(subscribed().as_str());
        sent["invoice"] = json!("in_1");
    });
    let endless = subscription(|sent| sent["cancel_at"] = Value::Null);
    let answers = vec![
        body(200, &session(|_| {})),
        body(200, &paid),
        body(200, &endless),
        body(200, &subscription(|_| {})),
        charge_of_an_invoice(),
    ];
    let stub = Stub::new(answers).await;
    let monthly = CreateCheckout {
        monthly: true,
        ..order()
    };
    let made = stub.stripe.create_checkout(&monthly).await.unwrap();
    let read = stub.stripe.read_checkout(&made.id).await.unwrap();
    let expected = CheckoutState::Paid {
        charge_id: ChargeId::new("ch_1".to_owned()),
        subscription: Some(subscribed()),
    };
    assert_eq!(read.state, expected);
    let asked = stub.asked().await;
    assert!(asked[0].body.contains("&mode=subscription&"));
    assert!(
        asked[0]
            .body
            .contains("&line_items[0][price_data][recurring][interval]=month&")
    );
    assert!(
        asked[0]
            .body
            .ends_with("&subscription_data[metadata][transfer_group]=payment-1")
    );
    assert!(!asked[0].body.contains("payment_intent_data"));
    // Its end is set before the hub hears that it is paid.
    let line = format!("POST /v1/subscriptions/{}", subscribed());
    let end = format!("cancel_at={MONTH_ENDS}&proration_behavior=none");
    assert_eq!((&asked[3].line, &asked[3].body), (&line, &end));
}

#[tokio::test]
async fn a_subscription_without_an_end_gets_one_when_it_is_read() {
    let [invoice, charge] = paid_month();
    let endless = subscription(|sent| sent["cancel_at"] = Value::Null);
    let stub = Stub::new(vec![
        body(200, &endless),
        body(200, &subscription(|_| {})),
        invoice,
        charge,
    ])
    .await;
    let read = stub.stripe.read_subscription(&subscribed()).await.unwrap();
    assert_eq!((read.id, read.paid_until), (subscribed(), MONTH_ENDS));
    assert_eq!(read.charge_id.as_str(), "ch_1");
    let asked = stub.asked().await;
    assert_eq!(
        asked[1].line,
        format!("POST /v1/subscriptions/{}", subscribed())
    );
    assert_eq!(
        asked[1].body,
        format!("cancel_at={MONTH_ENDS}&proration_behavior=none")
    );
}

#[tokio::test]
async fn a_subscription_charges_on_only_while_stripe_calls_it_active() {
    for (status, expected) in [
        ("active", SubscriptionState::Active),
        ("past_due", SubscriptionState::Failing),
        ("new_state", SubscriptionState::Failing),
        ("canceled", SubscriptionState::Ended),
        ("unpaid", SubscriptionState::Ended),
    ] {
        let [invoice, charge] = paid_month();
        let sent = subscription(|sent| {
            sent["status"] = json!(status);
            // One that is over is asked for no end.
            if expected == SubscriptionState::Ended {
                sent["cancel_at"] = Value::Null;
            }
        });
        let stub = Stub::new(vec![body(200, &sent), invoice, charge]).await;
        let read = stub.stripe.read_subscription(&subscribed()).await.unwrap();
        assert_eq!(read.state, expected, "{status}");
    }
}

#[tokio::test]
async fn one_more_month_is_asked_for_once() {
    let renewed = |group: &str| {
        let group = group.to_owned();
        subscription(|sent| {
            sent["cancel_at"] = json!(NEXT_ENDS);
            sent["metadata"] = json!({"transfer_group": group, "after": MONTH_ENDS.to_string()});
        })
    };
    let answers = [
        subscription(|_| {}),
        renewed("month-2"),
        renewed("month-2"),
        renewed("other"),
        subscription(|_| {}),
        subscription(|_| {}),
    ];
    let stub = Stub::new(answers.iter().map(|sent| body(200, sent)).collect()).await;
    let id = subscribed();
    let renew = || stub.stripe.renew_subscription(&id, MONTH_ENDS, "month-2");
    assert_eq!(renew().await, Ok(()));
    // The repeat finds it done, and another group has the month.
    assert_eq!(renew().await, Ok(()));
    assert!(matches!(renew().await, Err(ProviderError::Refused(_))));
    // Stripe answers with the end it had before.
    assert!(matches!(renew().await, Err(ProviderError::Transient(_))));
    let asked = stub.asked().await;
    let sent = format!(
        "cancel_at={NEXT_ENDS}&proration_behavior=none\
         &metadata[transfer_group]=month-2&metadata[after]={MONTH_ENDS}"
    );
    assert_eq!(asked[1].body, sent);
    let methods = asked.iter().map(|asked| &asked.line[..4]);
    assert_eq!(
        methods.collect::<Vec<_>>(),
        ["GET ", "POST", "GET ", "GET ", "GET ", "POST"]
    );
}

#[tokio::test]
async fn a_month_that_cannot_follow_is_refused() {
    for (status, paid_until) in [
        ("past_due", MONTH_ENDS),
        ("canceled", MONTH_ENDS),
        ("active", NEXT_ENDS),
    ] {
        let sent = subscription(|sent| sent["status"] = json!(status));
        let stub = Stub::new(vec![body(200, &sent)]).await;
        let renewed = stub
            .stripe
            .renew_subscription(&subscribed(), paid_until, "month-2")
            .await;
        assert!(
            matches!(renewed, Err(ProviderError::Refused(_))),
            "{status}"
        );
    }
}

#[tokio::test]
async fn an_end_is_one_only_when_stripe_says_so() {
    let gone = json!({"error": {"type": "invalid_request_error", "code": "resource_missing"}});
    for (deleted, status, is_ended) in [
        (200, "canceled", true),
        // It had ended before.
        (404, "canceled", true),
        (200, "active", false),
    ] {
        let [invoice, charge] = paid_month();
        let sent = subscription(|sent| sent["status"] = json!(status));
        let first = if deleted == 200 { &sent } else { &gone };
        let stub = Stub::new(vec![
            body(deleted, first),
            body(200, &sent),
            invoice,
            charge,
        ])
        .await;
        let ended = stub.stripe.cancel_subscription(&subscribed()).await;
        let state = ended.map(|read| read.state).ok();
        assert_eq!(
            state,
            is_ended.then_some(SubscriptionState::Ended),
            "{status}"
        );
        if is_ended {
            let line = format!("DELETE /v1/subscriptions/{}", subscribed());
            assert_eq!(stub.asked().await[0].line, line);
        }
    }
}

#[tokio::test]
async fn the_charge_of_a_month_gets_the_group_of_its_invoice() {
    let bare = charge(|sent| {
        sent["transfer_group"] = Value::Null;
        sent["payment_intent"] = json!("pi_1");
    });
    let paid = example("invoice_payment", |sent| sent["invoice"] = json!("in_1"));
    let invoice = example("invoice", |sent| {
        sent["parent"] = json!({"type": "subscription_details", "subscription_details":
            {"subscription": "sub_1", "metadata": {"transfer_group": "month-2"}}});
    });
    let grouped = charge(|sent| sent["transfer_group"] = json!("month-2"));
    let of_nothing = list(vec![], false);
    let id = ChargeId::new("ch_3MmlLrLkdIwHu7ix0snN0B15".to_owned());
    let answers = [
        &bare,
        &list(vec![paid], false),
        &invoice,
        &grouped,
        &bare,
        &of_nothing,
    ];
    let stub = Stub::new(answers.iter().map(|sent| body(200, sent)).collect()).await;
    let read = stub.stripe.read_charge(&id).await.unwrap();
    assert_eq!(read.transfer_group.as_deref(), Some("month-2"));
    // One that no invoice names, which the hub did not ask for.
    let read = stub.stripe.read_charge(&id).await.unwrap();
    assert_eq!(read.transfer_group, None);
    let asked = stub.asked().await;
    assert_eq!(
        asked[3].line,
        "POST /v1/charges/ch_3MmlLrLkdIwHu7ix0snN0B15"
    );
    assert_eq!(
        asked[3].body,
        "transfer_group=month-2&expand[0]=balance_transaction"
    );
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
        let stripe = Stripe::with_base("http://127.0.0.1:1", key, Vec::new()).unwrap();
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
