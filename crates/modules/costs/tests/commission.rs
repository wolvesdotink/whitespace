//! The payments of each month and the rate that follows from them, on Postgres,
//! with a stand-in for the payments module.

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

/// The rows of `table`, oldest first.
async fn stored(site: &Site, table: &str) -> Vec<Value> {
    let query = format!("SELECT to_jsonb(t) FROM costs.{table} t ORDER BY t");
    let rows = sqlx::query_scalar(sqlx::AssertSqlSafe(query));
    rows.fetch_all(&site.pool).await.unwrap()
}

#[sqlx::test(migrations = false)]
async fn the_rate_follows_from_the_costs_and_payments_of_the_finished_quarter(pool: PgPool) {
    let site = Site::start(pool).await;
    let payments = Payments::default();
    // No cost, no currency: nothing to settle.
    assert!(settle(&site, &payments, "2026-10-20").await.is_empty());
    let months = ["2026-07", "2026-08", "2026-09", "2026-10"];
    enter(&site, "2026-10-20", &months, "100.00").await;

    payments.add("2026-10-21", Kind::Charge, 100_000);
    payments.add("2026-10-31", Kind::Charge, 100_000);
    payments.add("2026-10-31", Kind::Gift, 700);
    payments.add("2026-11-01", Kind::Gift, 300);
    assert_eq!(rate(&site).await, BasisPoints::new(1000).unwrap());
    let start = settle(&site, &payments, "2026-10-21").await;
    assert_eq!(start, ["month 2026-09", "rate 1000 from 2026-07"]);
    // The day after a month is for what was being entered as it ended.
    assert!(settle(&site, &payments, "2026-11-01").await.is_empty());
    let october = settle(&site, &payments, "2026-11-02").await;
    assert_eq!(october, ["month 2026-10"]);

    // The hub was off over the end of November and December. No rate as long
    // as a month has no costs.
    payments.add("2026-12-31", Kind::Charge, -500);
    payments.add("2026-12-31", Kind::Charge, 500_500);
    enter(&site, "2027-01-10", &["2026-11"], "100.00").await;
    let caught_up = settle(&site, &payments, "2027-01-20").await;
    assert_eq!(caught_up, ["month 2026-11", "month 2026-12"]);
    // The gift that waited in October counts in November, with the second.
    let support = stored(&site, "month_payments").await;
    let support: Vec<&Value> = support.iter().map(|month| &month["support"]).collect();
    assert_eq!(support, [&json!(0), &Value::Null, &json!(1000), &json!(0)]);

    enter(&site, "2027-01-20", &["2026-12"], "100.00").await;
    let rates = settle(&site, &payments, "2027-01-20").await;
    assert_eq!(rates, ["rate 482 from 2026-10"]);
    // All charges of a month have one rate.
    assert_eq!(rate(&site).await, BasisPoints::new(1000).unwrap());
    site.set_ledger_day(day("2027-02-01")).await;
    assert_eq!(rate(&site).await, BasisPoints::new(482).unwrap());
    let last_quarter = json!({
        "quarter": "2026-10-01", "set_on": "2027-01-20", "rate": 482, "ceiling": 1000,
        "reserve_months": 6, "costs": 30000, "late_costs": 0, "borne": 0,
        "commission": 70000, "support": 1000, "volume": 700_000, "reserve_before": 0,
        "founders": 0, "reserve": 41000, "reserve_target": 60000, "top_up": 4750,
        "needed": 33750,
        "ledger_total": 60000,
    });
    assert_eq!(stored(&site, "rates").await[1], last_quarter);

    // A late cost changes no rate. The next one has it.
    let months = ["2026-12", "2027-01", "2027-02", "2027-03"];
    enter(&site, "2027-04-10", &months, "40.00").await;
    let months = settle(&site, &payments, "2027-04-14").await;
    assert_eq!(months, ["month 2027-01", "month 2027-02", "month 2027-03"]);
    let rates = settle(&site, &payments, "2027-04-15").await;
    assert_eq!(rates, ["rate 1000 from 2027-01"]);
    let rates = stored(&site, "rates").await;
    assert_eq!(rates[1], last_quarter);
    assert_eq!(rates[2]["late_costs"], 4000);
    assert_eq!(rates[2]["reserve"], 25000);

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
    assert_eq!(rates.last().unwrap(), "rate 583 from 2027-01");
    let first = &stored(&site, "rates").await[0];
    assert_eq!(
        (&first["reserve_before"], &first["founders"]),
        (&json!(10_000), &json!(0))
    );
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
