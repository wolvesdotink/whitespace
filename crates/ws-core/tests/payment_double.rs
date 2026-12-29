//! What `InMemoryProvider` enforces: a step that tests against it relies on
//! the double refusing what a real provider refuses.

use ws_core::BalanceOwner::{Connected, Platform};
use ws_core::payment_double::{Fault, InMemoryProvider};
use ws_core::{
    AccountHolder, AccountStatus, BalanceOwner, BalanceTransactionKind as Kind, ChargeId,
    CheckoutId, ConnectedAccountId, CreateCheckout, CreateTransfer, Currency, DisputeStatus, Money,
    PaymentProvider, PayoutStatus, ProviderError, TransferId,
};

const FEE: u64 = 55;
const HALF_HOUR: i64 = 30 * 60;
const DAY: i64 = 24 * 60 * 60;

fn eur(amount: u64) -> Money {
    Money::new(amount, Currency::Eur)
}

fn usd(amount: u64) -> Money {
    Money::new(amount, Currency::Usd)
}

fn provider() -> InMemoryProvider {
    InMemoryProvider::new(b"test-secret")
}

/// A provider whose platform balance the owner topped up with 1000.00 euros.
fn funded() -> InMemoryProvider {
    let p = provider();
    p.move_balance(Kind::TopUp, 100_000, Currency::Eur);
    p
}

async fn balance(p: &InMemoryProvider, owner: &BalanceOwner) -> i64 {
    let read = p.read_available_balance(owner, Currency::Eur).await;
    read.unwrap()
}

fn checkout(amount: Money) -> CreateCheckout {
    CreateCheckout {
        amount,
        transfer_group: "payment-1".into(),
        expires_at: HALF_HOUR,
        success_url: "https://example.com/ok".into(),
        cancel_url: "https://example.com/cancel".into(),
        monthly: false,
    }
}

async fn open_checkout(p: &InMemoryProvider) -> CheckoutId {
    p.create_checkout(&checkout(eur(1000))).await.unwrap().id
}

/// A charge of 10.00 euros with a fee of 0.55. The clock must stand at 0.
async fn charge(p: &InMemoryProvider) -> ChargeId {
    let id = p.complete_checkout(&open_checkout(p).await).unwrap();
    p.settle_charge(&id, eur(FEE)).unwrap();
    id
}

/// An account that can receive.
async fn account(p: &InMemoryProvider, key: &str) -> ConnectedAccountId {
    let id = p
        .create_connected_account(AccountHolder::Person, "DE", "", key)
        .await
        .unwrap();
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
    let p = funded();
    let to = account(&p, "to").await;
    let pending = p
        .create_connected_account(AccountHolder::Person, "DE", "", "pending")
        .await
        .unwrap();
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
    p.reverse_transfer(&sent, eur(200), "part").await.unwrap();
    p.reverse_transfer(&sent, eur(300), "rest").await.unwrap();

    let open = charge(&p).await;
    let open_dispute = p.open_dispute(&open, 1000, 1500).unwrap();
    let lost = charge(&p).await;
    let lost_dispute = p.open_dispute(&lost, 1000, 1500).unwrap();
    p.end_dispute(&lost_dispute, DisputeStatus::Lost).unwrap();
    let won_dispute = p.open_dispute(&charge(&p).await, 1000, 1500).unwrap();
    p.end_dispute(&won_dispute, DisputeStatus::Won).unwrap();

    let completed = open_checkout(&p).await;
    let unsettled = p.complete_checkout(&completed).unwrap();
    let expired = open_checkout(&p).await;
    p.expire_checkout(&expired).await.unwrap();
    let returned = p
        .create_payout(&Platform, None, &eur(1), "po")
        .await
        .unwrap()
        .id;
    p.move_payout(&returned, PayoutStatus::Failed).unwrap();

    let zero = "the amount is zero";
    let currency = "the currency is not the charge's";
    let above = "the fee is above the charge";
    let disputed = "the charge has an open or lost dispute";
    let undecided = "the charge has an open dispute";
    let over = "a dispute does not move this way";
    let ended = "the checkout has ended";
    let lifetime = "the expiry is not 30 minutes to 24 hours away";
    let lifetimes = async |expires_at| {
        let params = CreateCheckout {
            expires_at,
            ..checkout(eur(1))
        };
        p.create_checkout(&params).await.err()
    };
    let low = "the balance is too low";
    let less = "the charge has less left";
    let closed = "the account is not enabled";

    let unknown = Some(ProviderError::NotFound);
    let no_fee = "the fee of the charge is not settled";

    // A transfer of `amount` to `to` from `from`, and why it is refused.
    let transfers = [
        ("of zero", eur(0), &to, &paid, refused(zero)),
        ("from no charge", eur(1), &to, &nothing, unknown),
        ("in dollars", usd(1), &to, &paid, refused(currency)),
        ("under a dispute", eur(1), &to, &open, refused(undecided)),
        ("after a lost dispute", eur(1), &to, &lost, refused(less)),
        ("above the charge", eur(1001), &to, &paid, refused(less)),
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
            p.create_payout(&Platform, None, &eur(0), "a").await.err(),
            refused(zero),
        ),
        (
            "a payout from an account that is not enabled",
            p.create_payout(&Connected(pending), Some("ba_1"), &eur(1), "a1")
                .await
                .err(),
            refused(closed),
        ),
        (
            "a payout to a bank that is not there any more",
            p.create_payout(&Connected(to.clone()), Some("ba_0"), &eur(1), "a3")
                .await
                .err(),
            refused("the account has no such bank"),
        ),
        (
            "a payout in a currency without a balance",
            p.create_payout(&Platform, None, &usd(1), "a2").await.err(),
            refused(low),
        ),
        (
            "a checkout that expires too early",
            lifetimes(HALF_HOUR - 1).await,
            refused(lifetime),
        ),
        (
            "a checkout that expires too late",
            lifetimes(DAY + 1).await,
            refused(lifetime),
        ),
        (
            "to expire a paid checkout",
            p.expire_checkout(&completed).await.err(),
            refused("the checkout is not open"),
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
            "a reversal of what went back",
            p.reverse_transfer(&sent, eur(1), "e").await.err(),
            refused("the transfer has less left"),
        ),
        (
            "to lose a won dispute",
            p.end_dispute(&won_dispute, DisputeStatus::Lost).err(),
            refused(over),
        ),
        (
            "to complete an expired checkout",
            p.complete_checkout(&expired).err(),
            refused(ended),
        ),
        (
            "to complete a checkout twice",
            p.complete_checkout(&completed).err(),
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
        (
            "to read a payout as another owner's",
            p.read_payout(&Connected(to.clone()), &returned).await.err(),
            Some(ProviderError::NotFound),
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
async fn transfers_draw_at_most_the_charge_and_what_the_platform_has() {
    let p = provider();
    let to = account(&p, "to").await;
    let from = p.complete_checkout(&open_checkout(&p).await).unwrap();
    assert_eq!(p.read_charge(&from).await.unwrap().settled, None);
    assert_eq!(balance(&p, &Platform).await, 0, "before the fee is known");
    p.settle_charge(&from, eur(FEE)).unwrap();
    let settled = p.read_charge(&from).await.unwrap().settled.unwrap();
    assert_eq!(settled.fee, eur(FEE));

    let send = async |amount, key| {
        let call = transfer(eur(amount), &to, &from, key);
        p.create_transfer(&call).await.map(|t| t.id)
    };
    let low = refused("the balance is too low");
    assert_eq!(send(946, "1").await.err(), low, "more than the balance");
    let first = send(945, "2").await.unwrap();
    p.move_balance(Kind::TopUp, 1000, Currency::Eur);
    let less = refused("the charge has less left");
    assert_eq!(send(56, "3").await.err(), less, "more than the charge");
    send(55, "4").await.unwrap();
    p.reverse_transfer(&first, eur(945), "5").await.unwrap();
    send(945, "6").await.unwrap();
}

/// A call that takes an idempotency key.
#[derive(Debug)]
enum Call {
    Account(&'static str),
    Transfer(CreateTransfer),
    Reversal(TransferId, Money),
    Refund(ChargeId),
    Payout(BalanceOwner, Money),
}

/// Makes the call under `key` and answers the id of its object.
async fn make(p: &InMemoryProvider, call: &Call, key: &str) -> Result<String, ProviderError> {
    let id = match call {
        Call::Account(country) => p
            .create_connected_account(AccountHolder::Person, country, "", key)
            .await?
            .to_string(),
        Call::Transfer(params) => {
            let mut params = params.clone();
            params.idempotency_key = key.into();
            p.create_transfer(&params).await?.id.to_string()
        }
        Call::Reversal(transfer, amount) => p
            .reverse_transfer(transfer, *amount, key)
            .await?
            .id
            .to_string(),
        Call::Refund(charge) => p.create_refund(charge, key).await?.id.to_string(),
        Call::Payout(owner, amount) => {
            let bank = matches!(owner, Connected(_)).then_some("ba_1");
            let payout = p.create_payout(owner, bank, amount, key).await?;
            payout.id.to_string()
        }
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
        sent.push(p.create_transfer(&call).await.unwrap().id);
    }
    let reversal = |at: usize, amount| Call::Reversal(sent[at].clone(), eur(amount));
    let (one, two) = (charge(p).await, charge(p).await);
    vec![
        (Call::Account("DE"), vec![Call::Account("FR")]),
        (Call::Transfer(base), transfers),
        (reversal(0, 100), vec![reversal(1, 100), reversal(0, 50)]),
        (Call::Refund(one), vec![Call::Refund(two)]),
        (
            Call::Payout(Platform, eur(100)),
            vec![
                Call::Payout(Platform, eur(101)),
                Call::Payout(Platform, usd(100)),
                Call::Payout(Connected(to), eur(100)),
            ],
        ),
    ]
}

#[tokio::test]
async fn an_idempotency_key_keeps_the_first_answer_to_one_call() {
    let p = funded();
    for (day, (call, others)) in (0..).zip(keyed_calls(&p).await) {
        // Each row uses the same keys: the provider forgot them overnight.
        p.set_time(day * DAY);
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
        p.fail_next(Fault::Refused);
        let first = make(&p, other, "refused").await;
        assert!(first.is_err(), "{other:?}");
        let again = make(&p, other, "refused").await;
        assert_eq!(again, first, "{other:?} under the key of its refusal");
        let retried = make(&p, other, "new").await;
        assert!(retried.is_ok(), "{other:?} under a new key: {retried:?}");
    }
}

#[tokio::test]
async fn a_failed_call_may_have_run_and_its_key_may_keep_the_error() {
    let p = funded();
    // (fault, payouts made by the call, whether a repeat under its key works)
    for (fault, made, repeats) in [
        (Fault::Refused, 0, false),
        (Fault::AnswerLost, 1, true),
        (Fault::ErrorAfterEffect, 1, false),
        (Fault::ErrorWithoutEffect, 0, false),
        (Fault::NotBegun, 0, true),
    ] {
        let payouts = async || p.list_payouts(&Platform, -1).await.unwrap().len();
        let before = payouts().await;
        let key = format!("{fault:?}");
        let call = Call::Payout(Platform, eur(100));
        p.fail_next(fault);
        let error = make(&p, &call, &key).await.unwrap_err();
        let unknown = matches!(error, ProviderError::Transient(_));
        assert_eq!(unknown, fault != Fault::Refused, "{fault:?}: {error}");
        assert_eq!(payouts().await - before, made, "{fault:?}");
        let again = make(&p, &call, &key).await;
        assert_eq!(again.is_ok(), repeats, "{fault:?} again: {again:?}");
        let total = payouts().await - before;
        assert_eq!(total, made.max(usize::from(repeats)), "{fault:?} again");
    }
}
