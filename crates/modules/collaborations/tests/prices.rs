//! Terms with prices: who agrees on one, what the payments module reads of them,
//! and what a new version does to a part that somebody paid.

use crate::common;

use std::sync::atomic::{AtomicU16, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

use axum::http::StatusCode;
use common::table::{DAY, ORGANISATION, START, TODAY, Table, TestKeys, post, terms_of, version};
use common::{Reply, account};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use ws_collaborations::SignedParts;
use ws_core::{
    AgreedParts, BasisPoints, CommissionRate, LookupFuture, PaidWorkOpen, PartMoney, PartName,
    PartStage, PartToPay, PartsMoney, parse_hex,
};
use ws_protocol::terms::{Payment, Side, Terms};

/// The hub's rate, which a test changes.
struct Rate(Arc<AtomicU16>);

impl CommissionRate for Rate {
    fn rate<'a>(&'a self, _: &'a mut PgConnection) -> LookupFuture<'a, BasisPoints> {
        Box::pin(async { Ok(BasisPoints::new(self.0.load(SeqCst)).unwrap()) })
    }
}

/// A stand-in for the payments module: the parts that are paid, and what became
/// of the money.
#[derive(Clone, Default)]
struct Money {
    paid: Arc<Mutex<Vec<[u8; 32]>>>,
    moved: Arc<Mutex<Vec<Moved>>>,
}

type Moved = ([u8; 32], PartStage);

impl PartMoney for Money {
    fn paid<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [u8; 16],
    ) -> LookupFuture<'a, Vec<[u8; 32]>> {
        Box::pin(async { Ok(self.paid.lock().unwrap().clone()) })
    }

    fn move_to<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [u8; 16],
        key: &'a [u8; 32],
        to: PartStage,
    ) -> LookupFuture<'a, bool> {
        self.moved.lock().unwrap().push((*key, to));
        Box::pin(async { Ok(true) })
    }
}

/// The account of seed 1 works for [`ORGANISATION`], on a hub that is open for
/// paid work.
struct Work {
    table: Table,
    organisation: String,
    rate: Arc<AtomicU16>,
    money: Money,
    terms: SignedParts<TestKeys>,
}

impl Work {
    async fn start(pool: PgPool) -> Self {
        let (rate, money) = (Arc::new(AtomicU16::new(500)), Money::default());
        let open = PaidWorkOpen(Arc::new(Rate(rate.clone())));
        let moves = PartsMoney(Arc::new(money.clone()));
        let add = |state: ws_core::AppState| state.with_extension(open).with_extension(moves);
        let mut table = Table::start_with(pool, add).await;
        Self {
            organisation: table.ask_organisation().await,
            terms: SignedParts(table.keys.clone()),
            table,
            rate,
            money,
        }
    }

    /// The organisation writes `body`.
    async fn write_for(&self, body: Value) -> Reply {
        let path = format!("/requests/{}/terms{}", self.table.id, self.organisation);
        let written = self.table.site.tell("POST", account(3), &path, body);
        written.await
    }

    /// Both sides sign the version `number`, the organisation last.
    async fn sign(&self, number: u32) {
        let first = self.table.sign(1, number).await;
        first.assert_status(StatusCode::OK);
        let second = self.table.sign_for(3, &self.organisation, number).await;
        second.assert_status(StatusCode::OK);
    }

    async fn agree(&self, body: Value) {
        let number = u32::try_from(body["number"].as_u64().unwrap()).unwrap();
        let written = self.table.write(1, body).await;
        written.assert_status(StatusCode::CREATED);
        self.sign(number).await;
    }

    async fn to_pay(&self, payer: u8, version: i32, index: u16) -> Option<PartToPay> {
        let request = parse_hex(self.table.id.as_bytes()).unwrap();
        let part = PartName {
            request,
            version,
            index,
        };
        let mut conn = self.table.site.pool.acquire().await.unwrap();
        let to_pay = self.terms.to_pay(&mut conn, &account(payer), &part).await;
        to_pay.unwrap()
    }
}

/// The version `number`, whose parts are posts of the first side that show and
/// cost what `parts` says. The other side pays.
fn priced(number: u32, parts: &[(&str, Option<u32>)]) -> Value {
    let part = |(shows, price): &(&str, Option<u32>)| {
        json!({ "kind": "post", "by": "first", "last_day": TODAY + 1, "shows": shows,
                "price": price })
    };
    let mut version = version(number);
    version["parts"] = parts.iter().map(part).collect();
    if parts.iter().any(|(_, price)| price.is_some()) {
        version["payer"] = json!("second");
    }
    version
}

#[sqlx::test(migrations = false)]
async fn a_hub_that_is_not_open_for_paid_work_takes_no_price(pool: PgPool) {
    let mut table = Table::start(pool).await;
    table.ask_organisation().await;
    let refused = table.write(1, priced(1, &[("A", Some(5000))])).await;
    refused.assert_refused(StatusCode::FORBIDDEN, "paid_work_closed");

    // One that a side wrote while the hub was open gets no signature either.
    let written = table.write(1, priced(1, &[("A", None)])).await;
    written.assert_status(StatusCode::CREATED);
    let mut terms = terms_of(&table.read(1).await.body, 1).fields().clone();
    terms.parts[0].price = Some(5000);
    terms.payment = Some(Payment {
        payer: Side::Second,
        commission_rate: 500,
    });
    sqlx::query("UPDATE collaborations.terms SET terms = $1")
        .bind(Terms::new(terms).unwrap().as_bytes())
        .execute(&table.site.pool)
        .await
        .unwrap();
    let refused = table.sign(1, 1).await;
    refused.assert_refused(StatusCode::FORBIDDEN, "paid_work_closed");
}

#[sqlx::test(migrations = false)]
async fn an_organisation_with_a_public_page_pays_and_delivers_no_paid_part(pool: PgPool) {
    let work = Work::start(pool).await;
    let good = || priced(1, &[("A", Some(5000)), ("B", None)]);
    let (mut person_pays, mut nobody_pays) = (good(), good());
    person_pays["payer"] = json!("first");
    person_pays["parts"][0]["by"] = json!("second");
    nobody_pays["payer"] = Value::Null;
    let mut pays_itself = good();
    pays_itself["parts"][0]["by"] = json!("second");
    let mut for_nothing = good();
    for_nothing["parts"][0]["price"] = Value::Null;
    let mut too_low = good();
    too_low["parts"][0]["price"] = json!(999);
    for refused in [person_pays, nobody_pays, pays_itself, for_nothing, too_low] {
        let refused = work.table.write(1, refused).await;
        refused.assert_refused(StatusCode::BAD_REQUEST, "invalid_terms");
    }

    let is_public = |is| work.table.page.0.store(is, SeqCst);
    is_public(false);
    let refused = work.table.write(1, good()).await;
    refused.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "not_reachable");
    let refused = work.write_for(good()).await;
    refused.assert_refused(StatusCode::CONFLICT, "page_not_public");
    is_public(true);
    let written = work.write_for(good()).await;
    written.assert_status(StatusCode::CREATED);
    is_public(false);
    let refused = work.table.sign(1, 1).await;
    refused.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "not_reachable");
}

#[sqlx::test(migrations = false)]
async fn the_commission_stays_while_terms_with_prices_hold(pool: PgPool) {
    let work = Work::start(pool).await;
    let commission = async |number: u32| {
        let read = work.table.read(1).await.body;
        terms_of(&read, number).fields().payment
    };
    let at = |commission_rate| {
        Some(Payment {
            payer: Side::Second,
            commission_rate,
        })
    };
    let paid = [("A", Some(5000))];
    work.agree(priced(1, &paid)).await;
    assert_eq!(commission(1).await, at(500));
    work.rate.store(700, SeqCst);
    work.agree(priced(2, &paid)).await;
    assert_eq!(commission(2).await, at(500));
    work.agree(priced(3, &[("B", None)])).await;
    assert_eq!(commission(3).await, None);
    work.agree(priced(4, &paid)).await;
    assert_eq!(commission(4).await, at(700));
}

#[sqlx::test(migrations = false)]
async fn a_part_is_paid_by_the_terms_that_hold_and_near_its_day(pool: PgPool) {
    let work = Work::start(pool).await;
    let days = |from: u64| work.table.keys.clock.store(START + from * DAY, SeqCst);
    let mut first = priced(1, &[("A", Some(5000)), ("B", Some(6000)), ("C", None)]);
    first["parts"][0]["last_day"] = json!(TODAY + 46);
    first["parts"][1]["last_day"] = json!(TODAY + 45);
    work.table.write(1, first.clone()).await;
    work.table.sign(1, 1).await.assert_status(StatusCode::OK);
    assert_eq!(work.to_pay(ORGANISATION, 1, 1).await, None, "one signed");
    work.sign(1).await;
    let part = work.to_pay(ORGANISATION, 1, 1).await.unwrap();
    assert_eq!((part.price, part.commission.value()), (6000, 500));
    for (payer, version, index) in [
        (ORGANISATION, 1, 0),
        (ORGANISATION, 1, 2),
        (ORGANISATION, 1, 3),
        (ORGANISATION, 2, 1),
        (1, 1, 1),
    ] {
        let none = work.to_pay(payer, version, index).await;
        assert_eq!(none, None, "{payer} {version} {index}");
    }
    days(1);
    let early = work.to_pay(ORGANISATION, 1, 0).await.unwrap();
    assert_ne!(early.key, part.key);
    days(46);
    assert_eq!(
        work.to_pay(ORGANISATION, 1, 1).await,
        None,
        "its day is over"
    );
    days(0);

    // The part stays the same one with another price, and in another place.
    let mut second = first.clone();
    second["number"] = json!(2);
    second["parts"][1]["price"] = json!(7000);
    second["parts"].as_array_mut().unwrap().swap(0, 1);
    work.agree(second).await;
    assert_eq!(work.to_pay(ORGANISATION, 1, 1).await, None);
    let now = work.to_pay(ORGANISATION, 2, 0).await.unwrap();
    assert_eq!((now.price, now.key), (7000, part.key));
    let request = parse_hex(work.table.id.as_bytes()).unwrap();
    let pool = &work.table.site.pool;
    let still = async || {
        let mut conn = pool.acquire().await.unwrap();
        let payer = account(ORGANISATION);
        let to_pay = (work.terms).still_to_pay(&mut conn, &payer, &request, &part.key);
        to_pay.await.unwrap()
    };
    assert_eq!(still().await, Some((account(1), now)));
    let remove = "UPDATE collaborations.requests SET removed_by = '{\\x00}'";
    work.table.site.run(&[remove]).await;
    assert_eq!(still().await, None);
}

#[sqlx::test(migrations = false)]
async fn what_is_paid_or_has_a_draft_keeps_its_price_or_goes(pool: PgPool) {
    let work = Work::start(pool).await;
    let (a, b, c) = (("A", Some(5000)), ("B", Some(5000)), ("C", None));
    work.agree(priced(1, &[a, b, c, ("D", Some(5000))])).await;
    let key = async |index| work.to_pay(ORGANISATION, 1, index).await.unwrap().key;
    let (key_a, key_b, key_d) = (key(0).await, key(1).await, key(3).await);
    work.money.paid.lock().unwrap().push(key_a);
    let draft = work.table.submit(1, (1, 2), &post(1, "C")).await;
    draft.assert_status(StatusCode::CREATED);
    for parts in [
        [("A", Some(6000)), b, c],
        [("A", None), b, c],
        [a, b, ("C", Some(5000))],
    ] {
        let refused = work.table.write(1, priced(2, &parts)).await;
        refused.assert_refused(StatusCode::CONFLICT, "price_fixed");
    }

    // One that nobody paid goes, and one gets another price.
    let moved = || work.money.moved.lock().unwrap().clone();
    let b = ("B", Some(6000));
    work.table.write(1, priced(2, &[a, b, c])).await;
    work.table.sign(1, 2).await.assert_status(StatusCode::OK);
    assert_eq!(moved(), [], "one side alone ends nothing");
    work.sign(2).await;
    let mut back = vec![(key_d, PartStage::Back)];
    assert_eq!(moved(), back);
    // Somebody pays before the second signature.
    let dearer = priced(3, &[a, ("B", Some(7000)), c]);
    work.table.write(1, dearer).await;
    work.money.paid.lock().unwrap().push(key_b);
    let refused = work.table.sign(1, 3).await;
    refused.assert_refused(StatusCode::CONFLICT, "price_fixed");
    work.agree(priced(4, &[b, c])).await;
    back.push((key_a, PartStage::Back));
    assert_eq!(moved(), back);
}
