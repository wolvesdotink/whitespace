//! What `InMemoryProvider` enforces: a step that tests against it relies on
//! the double refusing what a real provider refuses.

use ws_core::payment_double::InMemoryProvider;
use ws_core::{
    AccountStatus, ChargeId, CheckoutId, ConnectedAccountId, CreateCheckout, CreateTransfer,
    Currency, DisputeStatus, Money, PaymentProvider, PayoutStatus, ProviderError, TransferId,
    WebhookEvent,
};

const FEE: u64 = 55;

fn eur(amount: u64) -> Money {
    Money::new(amount, Currency::Eur)
}

fn usd(amount: u64) -> Money {
    Money::new(amount, Currency::Usd)
}

fn provider() -> InMemoryProvider {
    InMemoryProvider::new(b"test-secret")
}

fn checkout(amount: Money) -> CreateCheckout {
    CreateCheckout {
        amount,
        success_url: "https://example.com/ok".into(),
        cancel_url: "https://example.com/cancel".into(),
    }
}

async fn open_checkout(p: &InMemoryProvider) -> CheckoutId {
    p.create_checkout(&checkout(eur(1000))).await.unwrap().id
}

/// A charge of 10.00 euros with a fee of 0.55.
async fn charge(p: &InMemoryProvider) -> ChargeId {
    let id = p.complete_checkout(&open_checkout(p).await).unwrap();
    p.settle_charge(&id, eur(FEE)).unwrap();
    id
}

/// An account that can receive.
async fn account(p: &InMemoryProvider, key: &str) -> ConnectedAccountId {
    let id = p.create_connected_account("DE", key).await.unwrap();
    p.set_account_status(&id, AccountStatus::Enabled).unwrap();
    id
}

fn transfer(amount: Money, to: &ConnectedAccountId, from: &ChargeId, key: &str) -> CreateTransfer {
    CreateTransfer {
        amount,
        destination: to.clone(),
        source_transaction: from.clone(),
        transfer_group: "payment-1".into(),
        idempotency_key: key.into(),
        metadata: vec![("intent".into(), "1".into())],
    }
}

fn refused(why: &str) -> Option<ProviderError> {
    Some(ProviderError::Refused(why.into()))
}

#[tokio::test]
async fn the_double_refuses_what_a_provider_refuses() {
    let p = provider();
    let to = account(&p, "to").await;
    let pending = p.create_connected_account("DE", "pending").await.unwrap();
    let disabled = account(&p, "disabled").await;
    p.set_account_status(&disabled, AccountStatus::Disabled)
        .unwrap();
    let paid = charge(&p).await;
    let nothing = ChargeId::new("ch_none".into());

    let refunded = charge(&p).await;
    p.create_refund(&refunded, "refund").await.unwrap();
    let reversed = charge(&p).await;
    let sent = transfer(eur(500), &to, &reversed, "sent");
    let sent = p.create_transfer(&sent).await.unwrap().id;
    p.reverse_transfer(&sent, "reversal").await.unwrap();

    let open = charge(&p).await;
    let open_dispute = p.open_dispute(&open, eur(1500)).unwrap();
    let lost = charge(&p).await;
    let lost_dispute = p.open_dispute(&lost, eur(1500)).unwrap();
    p.end_dispute(&lost_dispute, DisputeStatus::Lost).unwrap();
    let won_dispute = p.open_dispute(&charge(&p).await, eur(1500)).unwrap();
    p.end_dispute(&won_dispute, DisputeStatus::Won).unwrap();

    let completed = open_checkout(&p).await;
    let unsettled = p.complete_checkout(&completed).unwrap();
    let failed = open_checkout(&p).await;
    p.fail_checkout(&failed).unwrap();
    let returned = p.create_platform_payout(&eur(1), "po").await.unwrap().id;
    p.move_payout(&returned, PayoutStatus::Failed).unwrap();

    let zero = "the amount is zero";
    let currency = "the currency is not the charge's";
    let above = "the fee is above the charge";
    let disputed = "the charge has an open or lost dispute";
    let over = "a dispute does not move this way";
    let ended = "the checkout has ended";
    let less = "the charge has less left";
    let closed = "the account cannot receive";

    let unknown = Some(ProviderError::NotFound);
    let no_fee = "the fee of the charge is not settled";

    // A transfer of `amount` to `to` from `from`, and why it is refused.
    let transfers = [
        ("of zero", eur(0), &to, &paid, refused(zero)),
        ("from no charge", eur(1), &to, &nothing, unknown),
        ("in dollars", usd(1), &to, &paid, refused(currency)),
        ("under a dispute", eur(1), &to, &open, refused(disputed)),
        (
            "after a lost dispute",
            eur(1),
            &to,
            &lost,
            refused(disputed),
        ),
        ("above the charge", eur(946), &to, &paid, refused(less)),
        ("after a refund", eur(1), &to, &refunded, refused(less)),
        ("before the fee", eur(1), &to, &unsettled, refused(no_fee)),
        ("to pending", eur(1), &pending, &paid, refused(closed)),
        ("to disabled", eur(1), &disabled, &paid, refused(closed)),
    ];
    for (label, amount, to, from, why) in transfers {
        let call = transfer(amount, to, from, label);
        let answer = p.create_transfer(&call).await;
        assert_eq!(answer.err(), why, "a transfer {label}");
    }

    let calls = [
        (
            "a checkout of zero",
            p.create_checkout(&checkout(eur(0))).await.err(),
            refused(zero),
        ),
        (
            "a payout of zero",
            p.create_platform_payout(&eur(0), "a").await.err(),
            refused(zero),
        ),
        (
            "a refund under a dispute",
            p.create_refund(&open, "b").await.err(),
            refused(disputed),
        ),
        (
            "a refund after a lost dispute",
            p.create_refund(&lost, "c").await.err(),
            refused(disputed),
        ),
        (
            "a second refund",
            p.create_refund(&refunded, "d").await.err(),
            refused("the charge is refunded"),
        ),
        (
            "a second reversal",
            p.reverse_transfer(&sent, "e").await.err(),
            refused("the transfer is reversed"),
        ),
        (
            "to lose a won dispute",
            p.end_dispute(&won_dispute, DisputeStatus::Lost).err(),
            refused(over),
        ),
        (
            "to win a lost dispute",
            p.end_dispute(&lost_dispute, DisputeStatus::Won).err(),
            refused(over),
        ),
        (
            "a dispute fee in dollars",
            p.open_dispute(&paid, usd(1500)).err(),
            refused(currency),
        ),
        (
            "to complete a failed checkout",
            p.complete_checkout(&failed).err(),
            refused(ended),
        ),
        (
            "to complete a checkout twice",
            p.complete_checkout(&completed).err(),
            refused(ended),
        ),
        (
            "to fail a completed checkout",
            p.fail_checkout(&completed).err(),
            refused(ended),
        ),
        (
            "a fee in dollars",
            p.settle_charge(&unsettled, usd(1)).err(),
            refused(currency),
        ),
        (
            "a fee above the charge",
            p.settle_charge(&unsettled, eur(1001)).err(),
            refused(above),
        ),
        (
            "to settle twice",
            p.settle_charge(&paid, eur(1)).err(),
            refused("the charge is settled"),
        ),
        (
            "to pay a returned payout",
            p.move_payout(&returned, PayoutStatus::Paid).err(),
            refused("a payout does not move this way"),
        ),
    ];
    for (label, answer, why) in calls {
        assert_eq!(answer, why, "{label}");
    }

    // The refusals took nothing with them, and an open dispute can still end.
    p.settle_charge(&unsettled, eur(FEE)).unwrap();
    p.end_dispute(&open_dispute, DisputeStatus::Won).unwrap();
    p.create_refund(&open, "after winning").await.unwrap();
}

#[tokio::test]
async fn a_charge_has_left_what_was_not_taken_by_fee_transfers_and_refund() {
    let p = provider();
    let to = account(&p, "to").await;
    let from = p.complete_checkout(&open_checkout(&p).await).unwrap();
    assert_eq!(p.read_charge(&from).await.unwrap().settled, None);
    p.settle_charge(&from, eur(FEE)).unwrap();
    let settled = p.read_charge(&from).await.unwrap().settled.unwrap();
    assert_eq!(settled.fee, eur(FEE));

    let send = async |amount, key| {
        let call = transfer(eur(amount), &to, &from, key);
        p.create_transfer(&call).await.map(|t| t.id)
    };
    let first = send(500, "1").await.unwrap();
    assert!(send(446, "2").await.is_err(), "more than is left");
    let second = send(445, "3").await.unwrap();
    assert!(send(1, "4").await.is_err(), "nothing is left");
    p.reverse_transfer(&first, "5").await.unwrap();
    assert!(send(501, "6").await.is_err(), "more than came back");
    send(500, "7").await.unwrap();

    // A lost dispute takes the money back from the recipient.
    let dispute = p.open_dispute(&from, eur(1500)).unwrap();
    p.end_dispute(&dispute, DisputeStatus::Lost).unwrap();
    let read = p.read_dispute(&dispute).await.unwrap();
    assert_eq!(read.status, DisputeStatus::Lost);
    p.reverse_transfer(&second, "8").await.unwrap();
}

/// A call that takes an idempotency key.
#[derive(Debug)]
enum Call {
    Account(&'static str),
    Transfer(CreateTransfer),
    Reversal(TransferId),
    Refund(ChargeId),
    Payout(Money),
}

/// Makes the call under `key` and answers the id of its object.
async fn make(p: &InMemoryProvider, call: &Call, key: &str) -> Result<String, ProviderError> {
    let id = match call {
        Call::Account(country) => p.create_connected_account(country, key).await?.to_string(),
        Call::Transfer(params) => {
            let mut params = params.clone();
            params.idempotency_key = key.into();
            p.create_transfer(&params).await?.id.to_string()
        }
        Call::Reversal(transfer) => p.reverse_transfer(transfer, key).await?.id.to_string(),
        Call::Refund(charge) => p.create_refund(charge, key).await?.id.to_string(),
        Call::Payout(amount) => p.create_platform_payout(amount, key).await?.id.to_string(),
    };
    Ok(id)
}

/// Every keyed call with calls that differ from it in one parameter. The
/// first of them can succeed.
async fn keyed_calls(p: &InMemoryProvider) -> Vec<(Call, Vec<Call>)> {
    let (to, other_to) = (account(p, "to").await, account(p, "other").await);
    let (from, other_from) = (charge(p).await, charge(p).await);
    let base = transfer(eur(100), &to, &from, "");
    let differing = |change: &dyn Fn(&mut CreateTransfer)| {
        let mut params = base.clone();
        change(&mut params);
        Call::Transfer(params)
    };
    let transfers = vec![
        differing(&|t| t.amount = eur(101)),
        differing(&|t| t.amount = usd(100)),
        differing(&|t| t.destination = other_to.clone()),
        differing(&|t| t.source_transaction = other_from.clone()),
        differing(&|t| t.transfer_group = "payment-2".into()),
        differing(&|t| t.metadata = vec![("intent".into(), "2".into())]),
    ];
    let mut sent = Vec::new();
    for key in ["sent 1", "sent 2"] {
        let call = transfer(eur(100), &to, &from, key);
        sent.push(Call::Reversal(p.create_transfer(&call).await.unwrap().id));
    }
    let (one, two) = (charge(p).await, charge(p).await);
    let reversal = sent.remove(0);
    vec![
        (Call::Account("DE"), vec![Call::Account("FR")]),
        (Call::Transfer(base), transfers),
        (reversal, sent),
        (Call::Refund(one), vec![Call::Refund(two)]),
        (
            Call::Payout(eur(100)),
            vec![Call::Payout(eur(101)), Call::Payout(usd(100))],
        ),
    ]
}

#[tokio::test]
async fn an_idempotency_key_stands_for_one_call_that_succeeded() {
    let p = provider();
    for (day, (call, others)) in (0..).zip(keyed_calls(&p).await) {
        // Each row uses the same keys: the provider forgot them overnight.
        p.set_time(day * 24 * 60 * 60);
        let made = make(&p, &call, "key").await.unwrap();
        // An equal object under another key, where a second one can exist.
        let _ = make(&p, &call, "equal").await;
        assert_eq!(make(&p, &call, "key").await, Ok(made), "{call:?} again");
        for other in others.iter().chain([&Call::Account("AT")]) {
            assert_eq!(
                make(&p, other, "key").await,
                Err(ProviderError::IdempotencyConflict),
                "{other:?} under the key of {call:?}"
            );
        }

        let other = others.first().unwrap();
        p.refuse_next();
        assert!(make(&p, other, "free").await.is_err(), "{other:?}");
        let retried = make(&p, other, "free").await;
        assert!(retried.is_ok(), "{other:?} after a refusal: {retried:?}");
    }
}

#[tokio::test]
async fn a_call_that_times_out_took_effect() {
    let timed_out = Some(ProviderError::Transient("timed out".into()));
    let p = provider();
    for (n, (call, _)) in keyed_calls(&p).await.iter().enumerate() {
        let key = format!("timeout {n}");
        p.timeout_after_effect();
        assert_eq!(make(&p, call, &key).await.err(), timed_out, "{call:?}");
        // A call that created something now would be refused.
        p.refuse_next();
        let retried = make(&p, call, &key).await;
        assert!(retried.is_ok(), "{call:?} again: {retried:?}");
        let unspent = make(&p, &Call::Account("AT"), "refused").await;
        assert!(unspent.is_err(), "the repeat created nothing");
    }

    let p = provider();
    p.timeout_after_effect();
    let answer = p.create_checkout(&checkout(eur(1))).await;
    assert_eq!(answer.err(), timed_out, "a checkout");
}

/// The ids of what each list with a time answers.
async fn listed(p: &InMemoryProvider, created_after: i64) -> [Vec<String>; 5] {
    fn ids<T>(list: Result<Vec<T>, ProviderError>, id: impl Fn(&T) -> String) -> Vec<String> {
        list.unwrap().iter().map(id).collect()
    }
    let t = created_after;
    [
        ids(p.list_charges(t).await, |c| c.id.to_string()),
        ids(p.list_transfer_reversals(t).await, |r| r.id.to_string()),
        ids(p.list_refunds(t).await, |r| r.id.to_string()),
        ids(p.list_disputes(t).await, |d| d.id.to_string()),
        ids(p.list_platform_payouts(t).await, |o| o.id.to_string()),
    ]
}

#[tokio::test]
async fn a_list_holds_what_was_created_after_the_time() {
    let p = provider();
    let to = account(&p, "to").await;
    let mut made = Vec::new();
    for time in [100, 200] {
        p.set_time(time);
        let from = charge(&p).await;
        let call = transfer(eur(100), &to, &from, &format!("transfer {time}"));
        let sent = p.create_transfer(&call).await.unwrap().id;
        let key = format!("call {time}");
        let reversal = p.reverse_transfer(&sent, &format!("back {time}")).await;
        let refund = p.create_refund(&from, &format!("refund {time}")).await;
        let payout = p.create_platform_payout(&eur(1), &key).await;
        made.push([
            from.to_string(),
            reversal.unwrap().id.to_string(),
            refund.unwrap().id.to_string(),
            p.open_dispute(&from, eur(1500)).unwrap().to_string(),
            payout.unwrap().id.to_string(),
        ]);
    }
    let second = made.pop().unwrap().map(|id| vec![id]);
    assert_eq!(listed(&p, 100).await, second, "after the first time");
    let none: [Vec<String>; 5] = Default::default();
    assert_eq!(listed(&p, 200).await, none, "after the second time");
    let counts = listed(&p, 99).await.map(|ids| ids.len());
    assert_eq!(counts, [2; 5], "before both");
}

#[tokio::test]
async fn a_webhook_is_taken_only_as_it_was_signed() {
    let p = provider();
    let event = WebhookEvent::TransferCreated {
        transfer_id: TransferId::new("tr_1".into()),
        destination: ConnectedAccountId::new("acct_1".into()),
        amount: eur(845),
        transfer_group: "payment-1".into(),
        metadata: vec![("intent".into(), "1".into())],
    };
    let (payload, signature) = p.webhook_payload(&event);
    let taken = p.verify_webhook(&payload, &signature).await.unwrap();
    assert_eq!(taken.event, event);
    let again = p.verify_webhook(&payload, &signature).await.unwrap();
    assert_eq!(again.id, taken.id, "a repeated delivery");
    let (payload_2, signature_2) = p.webhook_payload(&event);
    let next = p.verify_webhook(&payload_2, &signature_2).await.unwrap();
    assert_ne!(next.id, taken.id, "another event");

    let changed = String::from_utf8(payload.clone()).unwrap();
    let changed = changed.replace("845", "945").into_bytes();
    let stranger = InMemoryProvider::new(b"other-secret");
    let (_, strange) = stranger.webhook_payload(&event);
    for (label, payload, signature) in [
        ("a changed payload", &changed, signature.as_str()),
        ("the signature of another event", &payload, &signature_2),
        ("no signature", &payload, ""),
        ("the signature of another secret", &payload, &strange),
    ] {
        let answer = p.verify_webhook(payload, signature).await;
        assert_eq!(answer.err(), refused("the signature is wrong"), "{label}");
    }
}
