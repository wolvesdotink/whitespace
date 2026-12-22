//! The payments on the public cost page and the rate that follows from them,
//! on Postgres, with a stand-in for the payments module.

mod common;

use std::sync::Mutex;

use common::{Site, day, until_statements_wait};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use time::Date;
use ws_core::{
    BasisPoints, CommissionRate, Currency, Earned, LookupFuture, PaymentCosts, PaymentTotals,
};
use ws_costs::{Settled, StoredRate, settle_payments};

/// Payments by the day they were entered: charges at a commission of a tenth,
/// or gifts to the platform. The totals of fewer than two are held back.
#[derive(Default)]
struct Payments(Mutex<Vec<(Date, Kind, i64)>>);

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Charge,
    Gift,
}

impl Payments {
    fn add(&self, on: &str, kind: Kind, amount: i64) {
        self.0.lock().unwrap().push((day(on), kind, amount));
    }

    fn total(&self, of: Kind, from: Date, until: Date) -> Option<i64> {
        let payments = self.0.lock().unwrap();
        let of_period = payments
            .iter()
            .filter(|(on, kind, _)| *kind == of && (from..until).contains(on));
        let amounts: Vec<i64> = of_period.map(|(_, _, amount)| *amount).collect();
        (amounts.len() != 1).then(|| amounts.iter().sum())
    }
}

impl PaymentCosts for Payments {
    fn totals<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        currency: Currency,
        from: Date,
        until: Date,
    ) -> LookupFuture<'a, PaymentTotals> {
        assert_eq!(currency, Currency::Eur);
        let charges = self.total(Kind::Charge, from, until);
        let totals = PaymentTotals {
            earned: charges.map(|volume| Earned {
                volume,
                commission: volume / 10,
            }),
            support: self.total(Kind::Gift, from, until),
            borne: Some(0),
        };
        Box::pin(async move { Ok(totals) })
    }
}

/// What the hub does on `today`, until nothing is due.
async fn settle(site: &Site, payments: &Payments, today: &str) -> Vec<String> {
    site.set_ledger_day(day(today)).await;
    let mut done = Vec::new();
    while let Some(settled) = settle_payments(&site.pool, payments).await.unwrap() {
        done.push(match settled {
            Settled::Month(month) => format!("month {month}"),
            Settled::Rate(quarter, rate) => format!("rate {rate} from {quarter}"),
        });
    }
    done
}

/// Costs of `amount` in each of `months`, entered on `today`.
async fn enter(site: &Site, today: &str, months: &[&str], amount: &str) {
    let lines = months.iter().map(|month| {
        format!(
            r#"{{"id": "{today}-{month}", "month": "{month}", "category": "other", "amount": "{amount}", "currency": "EUR"}}"#
        )
    });
    let lines = lines.collect::<Vec<_>>().join("\n");
    site.take_in_on(day(today), &lines).await.unwrap();
}

async fn rate(site: &Site) -> BasisPoints {
    let mut conn = site.pool.acquire().await.unwrap();
    StoredRate.rate(&mut conn).await.unwrap()
}

/// The payments that the page shows for `month`.
fn shown(page: &Value, month: &str) -> Value {
    let months = page["months"].as_array().unwrap();
    let month = months.iter().find(|shown| shown["month"] == month);
    month.unwrap()["payments"].clone()
}

#[sqlx::test(migrations = false)]
async fn the_page_shows_the_payments_and_the_rate_that_follows_from_them(pool: PgPool) {
    let site = Site::start(pool).await;
    let payments = Payments::default();
    // No cost, no currency: nothing to settle.
    assert!(settle(&site, &payments, "2026-10-20").await.is_empty());
    enter(&site, "2026-10-20", &["2026-09", "2026-10"], "100.00").await;
    let page = site.months("").await.body;
    assert_eq!(page["commission"], Value::Null, "no payments yet");
    assert_eq!(shown(&page, "2026-09"), Value::Null);

    payments.add("2026-10-21", Kind::Charge, 100_000);
    payments.add("2026-10-31", Kind::Charge, 100_000);
    payments.add("2026-10-31", Kind::Gift, 700);
    payments.add("2026-11-01", Kind::Gift, 300);
    assert_eq!(rate(&site).await, BasisPoints::new(1000).unwrap());
    let start = settle(&site, &payments, "2026-10-21").await;
    assert_eq!(start, ["month 2026-09"]);
    // The day after a month is for what was being entered as it ended.
    assert!(settle(&site, &payments, "2026-11-01").await.is_empty());
    let october = settle(&site, &payments, "2026-11-02").await;
    assert_eq!(october, ["month 2026-10"]);
    let page = site.months("").await.body;
    assert_eq!(
        page["commission"],
        json!({"rate_basis_points": 1000, "ceiling_basis_points": 1000, "reserve_months": 6,
               "next": null, "calculation": null})
    );
    // One gift waits, and the difference is one of the numbers beside it.
    assert_eq!(
        shown(&page, "2026-10"),
        json!({"volume_minor": "200000", "commission_minor": "20000", "support_minor": null,
               "borne_minor": "0", "difference_minor": "10000"})
    );

    // The hub was off over the end of November and December.
    payments.add("2026-12-31", Kind::Charge, -500);
    payments.add("2026-12-31", Kind::Charge, 500_500);
    enter(&site, "2027-01-10", &["2026-11"], "100.00").await;
    let caught_up = settle(&site, &payments, "2027-01-20").await;
    assert_eq!(caught_up, ["month 2026-11", "month 2026-12"]);
    // The gift that waited in October counts in November, with the second.
    let page = site.months("").await.body;
    assert_eq!(shown(&page, "2026-11")["support_minor"], "1000");

    // No rate as long as a month of its quarter has no costs.
    enter(&site, "2027-01-20", &["2026-07", "2026-08"], "100.00").await;
    let rates = settle(&site, &payments, "2027-01-20").await;
    assert_eq!(rates, ["rate 1000 from 2026-07"]);
    enter(&site, "2027-01-20", &["2026-12"], "100.00").await;
    let rates = settle(&site, &payments, "2027-01-20").await;
    assert_eq!(rates, ["rate 685 from 2026-10"]);
    // All charges of a month have one rate.
    assert_eq!(rate(&site).await, BasisPoints::new(1000).unwrap());
    let page = site.months("").await.body;
    let next = json!({"quarter": "2026-10", "from": "2027-02-01", "rate_basis_points": 685});
    assert_eq!(page["commission"]["next"], next);
    assert_eq!(page["commission"]["rate_basis_points"], 1000);
    site.set_ledger_day(day("2027-02-01")).await;
    assert_eq!(rate(&site).await, BasisPoints::new(685).unwrap());
    let calculation = json!({
        "quarter": "2026-10", "calculated_on": "2027-01-20", "since": "2027-02-01",
        "costs_minor": "30000", "borne_minor": "0", "late_costs_minor": "0",
        "commission_minor": "70000", "support_minor": "1000", "volume_minor": "700000",
        "reserve_before_minor": "0", "founders_minor": "0", "reserve_minor": "41000",
        "reserve_target_minor": "60000", "reserve_top_up_minor": "19000", "needed_minor": "48000",
    });
    let page = site.months("").await.body;
    assert_eq!(page["commission"]["calculation"], calculation);
    assert_eq!(page["commission"]["rate_basis_points"], 685);
    let next = json!({"quarter": "2027-01", "from": "2027-05-01", "rate_basis_points": null});
    assert_eq!(page["commission"]["next"], next);

    // The next rate has a late cost.
    let months = ["2026-12", "2027-01", "2027-02", "2027-03"];
    enter(&site, "2027-04-10", &months, "40.00").await;
    let months = settle(&site, &payments, "2027-04-14").await;
    assert_eq!(months, ["month 2027-01", "month 2027-02", "month 2027-03"]);
    let rates = settle(&site, &payments, "2027-04-15").await;
    assert_eq!(rates, ["rate 1000 from 2027-01"]);
    site.set_ledger_day(day("2027-08-03")).await;
    let page = site.months("").await.body;
    // The next quarter has no costs yet, so August keeps this rate too.
    assert_eq!(page["commission"]["next"]["from"], "2027-09-01");
    let calculation = &page["commission"]["calculation"];
    assert_eq!(calculation["late_costs_minor"], "4000");
    assert_eq!(calculation["reserve_minor"], "25000");

    for sql in [
        "UPDATE costs.rates SET set_on = set_on",
        "DELETE FROM costs.rates",
        "TRUNCATE costs.rates",
        "UPDATE costs.month_payments SET borne = borne",
        "DELETE FROM costs.month_payments",
        "TRUNCATE costs.month_payments",
    ] {
        let refused = sqlx::query(sql).execute(&site.pool).await.unwrap_err();
        assert!(refused.to_string().contains("cannot change or go"), "{sql}");
    }
}

/// The quarter of the start never gets all its costs. What its payments left
/// is in the reserve, so nobody's commission is lost.
#[sqlx::test(migrations = false)]
async fn a_hub_that_starts_within_a_quarter_gets_its_rate_from_the_next(pool: PgPool) {
    let site = Site::start(pool).await;
    let payments = Payments::default();
    payments.add("2026-12-10", Kind::Charge, 100_000);
    payments.add("2026-12-11", Kind::Charge, 100_000);
    enter(&site, "2027-01-15", &["2026-12", "2027-01"], "100.00").await;
    let start = settle(&site, &payments, "2027-01-15").await;
    assert_eq!(start, ["month 2026-12"]);
    payments.add("2027-02-10", Kind::Charge, 300_000);
    payments.add("2027-02-11", Kind::Charge, 300_000);
    enter(&site, "2027-04-10", &["2027-02", "2027-03"], "100.00").await;
    let rates = settle(&site, &payments, "2027-04-15").await;
    assert_eq!(rates.last().unwrap(), "rate 833 from 2027-01");
    site.set_ledger_day(day("2027-05-01")).await;
    let first = &site.months("").await.body["commission"]["calculation"];
    assert_eq!(first["reserve_before_minor"], "10000");
    assert_eq!(first["founders_minor"], "0");
}

/// Both see that the rate is due, and both wait for whoever has the ledger.
#[sqlx::test(migrations = false)]
async fn two_processes_set_one_rate(pool: PgPool) {
    let site = Site::start(pool).await;
    let payments = Payments::default();
    let months = ["2026-10", "2026-11", "2026-12"];
    enter(&site, "2026-12-02", &months, "1.00").await;
    settle(&site, &payments, "2027-01-14").await;
    site.set_ledger_day(day("2027-01-15")).await;
    let mut other = site.pool.begin().await.unwrap();
    let lock = "LOCK TABLE costs.ledger_entries IN SHARE ROW EXCLUSIVE MODE";
    sqlx::query(lock).execute(&mut *other).await.unwrap();
    let step = || settle_payments(&site.pool, &payments);
    let (a, b, ()) = tokio::join!(step(), step(), async {
        until_statements_wait(&site.pool, 2).await;
        other.commit().await.unwrap();
    });
    let set = [a, b].map(Result::unwrap);
    assert_eq!(set.iter().flatten().count(), 1, "{set:?}");
}
