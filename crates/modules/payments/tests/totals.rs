//! What the public cost page may know of the ledger, against the provider
//! double. The first payments are of January 2027.

use crate::common;

use std::sync::Arc;

use common::{Paid, Site, eur};
use sqlx::PgPool;
use time::{Date, Month};
use ws_core::{
    BasisPoints, Currency, DisputeStatus, Earned, FixedRate, PaymentCosts, PaymentProvider,
    PaymentTotals,
};
use ws_payments::{LedgerTotals, Recipient, Seen, apply};
use ws_protocol::AccountId;

const DAY: u64 = 24 * 60 * 60;
const FEBRUARY: u64 = 20 * DAY;
const MARCH: u64 = 50 * DAY;

/// The totals of the months from `first` to `last` of 2027.
async fn totals(site: &Site, first: u8, last: u8) -> PaymentTotals {
    let day = |month: u8| {
        let month = Month::try_from(month).unwrap();
        Date::from_calendar_date(2027, month, 1).unwrap()
    };
    let mut conn = site.pool.acquire().await.unwrap();
    let totals = LedgerTotals.totals(&mut conn, Currency::Eur, day(first), day(last + 1));
    totals.await.unwrap()
}

async fn see(site: &Site, rate: u16, seen: Seen, after: u64) {
    let mut service = site.service.clone();
    service.rates = Arc::new(FixedRate::new(BasisPoints::new(rate).unwrap()));
    let applied = apply(&site.pool, &service, None, &seen, site.at(after));
    applied.await.unwrap();
}

/// A charge of `amount` with a fee of 0.55, which the hub entered in January.
async fn charged(site: &Site, recipient: Recipient, amount: u64, rate: u16) -> Paid {
    let paid = site.pay_to(recipient, eur(amount)).await;
    site.provider.settle_charge(&paid.charge, eur(55)).unwrap();
    let charge = site.provider.read_charge(&paid.charge).await.unwrap();
    see(site, rate, Seen::Charge(charge), 0).await;
    paid
}

const fn person(seed: u8) -> Recipient {
    Recipient::Account(AccountId::from_bytes([seed; 16]))
}

const fn earned(volume: i64, commission: i64) -> Option<Earned> {
    Some(Earned { volume, commission })
}

#[sqlx::test(migrations = false)]
async fn a_total_waits_until_ten_parts_make_it_up_and_none_is_more_than_half(pool: PgPool) {
    let site = Site::start(pool).await;
    let nothing = PaymentTotals {
        earned: earned(0, 0),
        support: Some(0),
        borne: Some(0),
    };
    assert_eq!(totals(&site, 1, 1).await, nothing);
    for seed in 1..=9 {
        charged(&site, person(seed), 1000, 1000).await;
        charged(&site, Recipient::Platform, 500, 1000).await;
    }
    let waiting = PaymentTotals::default();
    assert_eq!(totals(&site, 1, 1).await, waiting, "nine of each");
    // A tenth charge for one of the nine is no tenth recipient. A large
    // tenth gift is one person's gift with small change.
    charged(&site, person(9), 1000, 1000).await;
    charged(&site, Recipient::Platform, 4501, 1000).await;
    let borne = Some(10 * 55);
    let ten_gifts = PaymentTotals { borne, ..waiting };
    assert_eq!(totals(&site, 1, 1).await, ten_gifts, "a large gift");
    charged(&site, person(10), 1000, 1000).await;
    charged(&site, Recipient::Platform, 500, 1000).await;
    let all = PaymentTotals {
        earned: earned(11_000, 1100),
        support: Some(9501),
        borne: Some(11 * 55),
    };
    assert_eq!(totals(&site, 1, 1).await, all);
}

/// Eleven recipients make up the volume, and one of them the commission.
#[sqlx::test(migrations = false)]
async fn the_commission_of_one_person_waits_with_the_volume(pool: PgPool) {
    let site = Site::start(pool).await;
    for seed in 1..=10 {
        charged(&site, person(seed), 1000, 0).await;
    }
    assert_eq!(totals(&site, 1, 1).await.earned, earned(10_000, 0));
    charged(&site, person(11), 1000, 1000).await;
    assert_eq!(totals(&site, 1, 1).await.earned, None);
}

#[sqlx::test(migrations = false)]
async fn what_goes_back_counts_when_it_goes_back(pool: PgPool) {
    let site = Site::start(pool).await;
    let mut charges = Vec::new();
    for seed in 1..=12 {
        // The first charge carried no commission, and is volume all the same.
        let rate = if seed == 1 { 0 } else { 1000 };
        charges.push(charged(&site, person(seed), 1000, rate).await);
    }
    let january = totals(&site, 1, 1).await;
    assert_eq!(january.earned, earned(12_000, 1100));
    assert_eq!(january.borne, Some(0));

    // In February one charge is refunded, and one dispute is lost.
    site.at(FEBRUARY);
    let refund = site.provider.create_refund(&charges[0].charge, "refund");
    see(&site, 0, Seen::Refund(refund.await.unwrap()), FEBRUARY).await;
    let dispute = site.provider.open_dispute(&charges[1].charge, 1000, 2000);
    let dispute = dispute.unwrap();
    let read = || async { site.provider.read_dispute(&dispute).await.unwrap() };
    see(&site, 0, Seen::Dispute(read().await), FEBRUARY).await;
    assert_eq!(totals(&site, 1, 2).await.earned, earned(11_000, 1100),);
    let ended = site.provider.end_dispute(&dispute, DisputeStatus::Lost);
    ended.unwrap();
    see(&site, 0, Seen::Dispute(read().await), FEBRUARY).await;
    assert_eq!(totals(&site, 1, 2).await.earned, earned(10_000, 1000),);
    assert_eq!(totals(&site, 1, 1).await, january, "January stays");
    let alone = totals(&site, 2, 2).await;
    assert_eq!(
        (alone.earned, alone.borne),
        (None, None),
        "one or two people"
    );

    // In March the dispute is won after all.
    site.at(MARCH);
    site.provider
        .end_dispute(&dispute, DisputeStatus::Won)
        .unwrap();
    see(&site, 0, Seen::Dispute(read().await), MARCH).await;
    assert_eq!(totals(&site, 1, 3).await.earned, earned(11_000, 1100),);
    assert_eq!(totals(&site, 1, 2).await.earned, earned(10_000, 1000));
}
