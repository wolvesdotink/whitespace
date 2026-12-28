//! Terms with prices: who agrees on one, what the payments module reads of them,
//! and what a new version does to a part that somebody paid.

use crate::common;

use std::sync::atomic::{AtomicU16, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::table::{
    DAY, ORGANISATION, START, TODAY, Table, TestKeys, device, labelled_post, post, terms_of,
    version,
};
use common::{Reply, TestBlockCheck, account};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use ws_collaborations::{DraftRecords, SignedParts};
use ws_core::{
    AgreedParts, BasisPoints, CollaborationDrafts, CommissionRate, DraftStanding, LookupFuture,
    PaidPart, PaidWorkOpen, PartMoney, PartName, PartStage, PartToPay, PartsMoney, ProjectsOpen,
    parse_hex,
};
use ws_protocol::post::TextBlock;
use ws_protocol::story::{Story, StoryContent};
use ws_protocol::terms::{Payment, Side, Terms};
use ws_protocol::{ContentId, UnixTime};

/// The project that the table stands in for.
const PROJECT: [u8; 16] = [0x11; 16];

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
    paid: Arc<Mutex<Vec<PaidPart>>>,
    moved: Arc<Mutex<Vec<Moved>>>,
}

type Moved = ([u8; 32], PartStage);

impl Money {
    /// The money of the part `key` is at `stage`.
    fn at(&self, key: [u8; 32], stage: PartStage) {
        self.put(key, stage, false);
    }

    fn put(&self, key: [u8; 32], stage: PartStage, is_disputed: bool) {
        let mut paid = self.paid.lock().unwrap();
        paid.retain(|part| part.key != key);
        paid.push(PaidPart {
            key,
            stage,
            is_disputed,
        });
    }
}

impl PartMoney for Money {
    fn paid<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [u8; 16],
    ) -> LookupFuture<'a, Vec<PaidPart>> {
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
        let is_paid = self
            .paid
            .lock()
            .unwrap()
            .iter()
            .any(|paid| paid.key == *key);
        if is_paid {
            self.at(*key, to);
        }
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
        let add = |state: ws_core::AppState| {
            let state = state.with_extension(open).with_extension(ProjectsOpen);
            state.with_extension(moves)
        };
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
async fn a_hub_whose_projects_do_not_go_public_takes_no_price(pool: PgPool) {
    let open = PaidWorkOpen(Arc::new(Rate(Arc::new(AtomicU16::new(500)))));
    let mut table = Table::start_with(pool, |state| state.with_extension(open)).await;
    table.ask_organisation().await;
    let refused = table.write(1, priced(1, &[("A", Some(5000))])).await;
    refused.assert_refused(StatusCode::FORBIDDEN, "paid_work_closed");
    let read = table.parts(1).await.body;
    assert_eq!(
        read,
        json!({ "paid_work_open": false, "commission": null, "holds": null, "parts": [] })
    );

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
    // What the parts say that a new version would state.
    let next = async || {
        let read = work.table.parts(1).await.body;
        assert_eq!(read["paid_work_open"], true);
        read["commission"].clone()
    };
    let paid = [("A", Some(5000))];
    assert_eq!(next().await, 500);
    work.agree(priced(1, &paid)).await;
    assert_eq!(commission(1).await, at(500));
    work.rate.store(700, SeqCst);
    assert_eq!(next().await, 500);
    work.agree(priced(2, &paid)).await;
    assert_eq!(commission(2).await, at(500));
    work.agree(priced(3, &[("B", None)])).await;
    assert_eq!(commission(3).await, None);
    assert_eq!(next().await, 700);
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
async fn a_part_can_take_the_project_public_once_a_price_is_signed(pool: PgPool) {
    let work = Work::start(pool).await;
    let can = async || {
        let mut conn = work.table.site.pool.acquire().await.unwrap();
        let found = DraftRecords.public_with_part(&mut conn, &[PROJECT]).await;
        found.unwrap() == [PROJECT]
    };
    work.agree(priced(1, &[("A", None)])).await;
    assert!(!can().await);
    let written = work.table.write(1, priced(2, &[("A", Some(5000))])).await;
    written.assert_status(StatusCode::CREATED);
    assert!(!can().await);
    work.sign(2).await;
    assert!(can().await);
    let remove = "UPDATE collaborations.requests SET removed_by = '{\\x00}'";
    work.table.site.run(&[remove]).await;
    assert!(can().await, "a reversal gives the part back");
}

#[sqlx::test(migrations = false)]
async fn the_project_hears_of_the_first_price_and_of_the_last(pool: PgPool) {
    let work = Work::start(pool).await;
    work.agree(priced(1, &[("A", None)])).await;
    let written = work.table.write(1, priced(2, &[("A", Some(5000))])).await;
    written.assert_status(StatusCode::CREATED);
    let told = || work.table.projects.prices.lock().unwrap().clone();
    assert_eq!(told(), []);
    work.sign(2).await;
    let sides = Some([account(1), account(ORGANISATION)]);
    assert_eq!(told(), [sides]);
    work.agree(priced(3, &[("A", Some(6000))])).await;
    assert_eq!(told(), [sides]);
    work.agree(priced(4, &[("A", None)])).await;
    assert_eq!(told(), [sides, None]);
}

#[sqlx::test(migrations = false)]
async fn what_is_paid_or_has_a_draft_keeps_its_price_or_goes(pool: PgPool) {
    let work = Work::start(pool).await;
    let (a, b, c) = (("A", Some(5000)), ("B", Some(5000)), ("C", None));
    work.agree(priced(1, &[a, b, c, ("D", Some(5000))])).await;
    let key = async |index| work.to_pay(ORGANISATION, 1, index).await.unwrap().key;
    let (key_a, key_b, key_d) = (key(0).await, key(1).await, key(3).await);
    work.money.at(key_a, PartStage::Waits);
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
    work.money.at(key_b, PartStage::Waits);
    let refused = work.table.sign(1, 3).await;
    refused.assert_refused(StatusCode::CONFLICT, "price_fixed");
    work.agree(priced(4, &[b, c])).await;
    back.push((key_a, PartStage::Back));
    assert_eq!(moved(), back);
}

#[sqlx::test(migrations = false)]
async fn a_part_with_a_price_takes_a_labelled_draft_once_it_is_paid(pool: PgPool) {
    let work = Work::start(pool).await;
    let mut terms = priced(1, &[("A", Some(5000)), ("B", Some(5000)), ("C", None)]);
    terms["parts"][0]["kind"] = json!("story");
    work.agree(terms).await;
    let money = async || {
        let parts = work.table.parts(1).await.body["parts"].clone();
        [0, 1, 2].map(|part| parts[part]["money"].clone())
    };
    let submit = async |label| {
        let text = StoryContent::Text(TextBlock::new("At the door.").unwrap());
        let story = Story::new(account(1), UnixTime::from_secs(START), text).unwrap();
        let story = story.with_paid_partnership(label).sign(&device(1)).unwrap();
        let story = json!({ "story": URL_SAFE_NO_PAD.encode(story.as_bytes()) });
        let post = labelled_post(1, "A room.", label);
        [
            work.table.submit_content(1, story).await,
            work.table.submit(1, (1, 1), &post).await,
        ]
    };
    for reply in submit(false).await {
        let status = StatusCode::UNPROCESSABLE_ENTITY;
        reply.assert_refused(status, "missing_partnership_label");
    }
    for reply in submit(true).await {
        reply.assert_refused(StatusCode::CONFLICT, "part_not_paid");
    }
    assert_eq!(
        money().await,
        [json!("not_paid"), json!("not_paid"), Value::Null]
    );
    let keys = [0, 1].map(async |index| work.to_pay(ORGANISATION, 1, index).await.unwrap().key);
    let [first, second] = keys;
    let keys = [first.await, second.await];
    let all = async |stage| {
        for key in keys {
            work.money.at(key, stage);
        }
        money().await[0].clone()
    };
    assert_eq!(all(PartStage::Back).await, "returned");
    for reply in submit(true).await {
        reply.assert_refused(StatusCode::CONFLICT, "part_not_paid");
    }
    for stage in [PartStage::Waits, PartStage::Live] {
        for key in keys {
            work.money.put(key, stage, true);
        }
        assert_eq!(money().await[0], "disputed");
        if stage == PartStage::Waits {
            for reply in submit(true).await {
                reply.assert_refused(StatusCode::CONFLICT, "part_disputed");
            }
        }
    }
    assert_eq!(all(PartStage::Waits).await, "paid");
    for reply in submit(true).await {
        reply.assert_status(StatusCode::CREATED);
    }
    // A stranger who knows its id does not learn that it is one of a paid part.
    let parts = work.table.parts(1).await.body["parts"].clone();
    let draft = parts[1]["drafts"][0]["id"].as_str().unwrap();
    let draft = ContentId::from_text(draft).unwrap();
    let moves = PartsMoney(Arc::new(work.money.clone()));
    let state = work.table.state().with_extension(moves);
    let project = async |author| {
        let mut conn = work.table.site.pool.acquire().await.unwrap();
        let author = account(author);
        let project = DraftRecords.draft_project(&state, &mut conn, &draft, &author);
        project.await.unwrap()
    };
    assert_eq!([project(1).await, project(9).await], [Some(PROJECT), None]);
    assert_eq!(all(PartStage::Live).await, "paid");
    assert_eq!(all(PartStage::Done).await, "released");
}

#[sqlx::test(migrations = false)]
async fn the_payer_takes_the_money_back_for_what_did_not_come(pool: PgPool) {
    let work = Work::start(pool.clone()).await;
    let parts = ["A", "B", "C", "D"].map(|shows| (shows, Some(5000)));
    let mut terms = priced(1, &parts);
    terms["parts"][3]["price"] = Value::Null;
    work.agree(terms).await;
    let mut keys = Vec::new();
    for index in 0..3 {
        let key = work.to_pay(ORGANISATION, 1, index).await.unwrap().key;
        work.money.at(key, PartStage::Waits);
        keys.push(key);
    }
    let day = |day: u64| work.table.keys.clock.store(START + day * DAY, SeqCst);
    let take = async |by: u8, query: &str, number: u32, part: u32| {
        let path = format!("/requests/{}/parts/return{query}", work.table.id);
        let body = json!({ "number": number, "part": part });
        work.table.site.tell("POST", account(by), &path, body).await
    };
    let payer = async |part| take(3, &work.organisation, 1, part).await;
    let still_open = |reply: Reply| reply.assert_refused(StatusCode::CONFLICT, "part_open");
    let submit = async |part, text| {
        let draft = labelled_post(1, text, true);
        let submitted = work.table.submit(1, (1, part), &draft).await;
        submitted.assert_status(StatusCode::CREATED);
        ContentId::of(&draft).to_text()
    };
    let approved = submit(0, "A door.").await;
    submit(2, "A room.").await;

    // Its last day.
    day(1);
    still_open(payer(1).await);
    day(2);
    for (reply, status, code) in [
        (
            take(1, "", 1, 1).await,
            StatusCode::NOT_FOUND,
            "part_not_found",
        ),
        (payer(3).await, StatusCode::NOT_FOUND, "part_not_found"),
        (payer(4).await, StatusCode::NOT_FOUND, "part_not_found"),
        (
            take(2, "", 1, 1).await,
            StatusCode::NOT_FOUND,
            "request_not_found",
        ),
        (
            take(3, &work.organisation, 2, 1).await,
            StatusCode::CONFLICT,
            "terms_changed",
        ),
    ] {
        reply.assert_refused(status, code);
    }
    let back = || work.money.moved.lock().unwrap().clone();
    assert_eq!(back(), []);
    let mut gone = Vec::new();
    for _ in 0..2 {
        let taken = payer(1).await;
        taken.assert_status(StatusCode::OK);
        assert_eq!(taken.body["parts"][1]["money"], "returned");
        gone.push((keys[1], PartStage::Back));
        assert_eq!(back(), gone);
    }

    // A draft that waits for the payer, and one that they approved.
    still_open(payer(0).await);
    let path = format!("/requests/{}/drafts/{approved}/approval", work.table.id);
    let path = format!("{path}{}", work.organisation);
    let yes = work.table.site.ask("POST", account(3), &path).await;
    yes.assert_status(StatusCode::OK);
    day(4);
    still_open(payer(0).await);
    day(5);
    for stage in [PartStage::Live, PartStage::Done] {
        work.money.at(keys[0], stage);
        let live = payer(0).await;
        live.assert_refused(StatusCode::CONFLICT, "part_live");
    }
    work.money.at(keys[0], PartStage::Waits);
    TestBlockCheck::block(&pool, account(ORGANISATION), account(1)).await;
    payer(0).await.assert_status(StatusCode::OK);

    // Nobody can answer the draft of a request that a moderator removed.
    still_open(payer(2).await);
    let remove = "UPDATE collaborations.requests SET removed_by = '{\\x00}'";
    work.table.site.run(&[remove]).await;
    payer(2).await.assert_status(StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn a_part_whose_money_went_back_holds_nobody_in_the_project(pool: PgPool) {
    let work = Work::start(pool.clone()).await;
    work.agree(priced(1, &[("A", Some(5000))])).await;
    let key = work.to_pay(ORGANISATION, 1, 0).await.unwrap().key;
    let moves = PartsMoney(Arc::new(work.money.clone()));
    let state = work.table.state().with_extension(moves);
    for (stage, held) in [
        (None, true),
        (Some(PartStage::Waits), true),
        (Some(PartStage::Back), false),
    ] {
        if let Some(stage) = stage {
            work.money.at(key, stage);
        }
        let mut conn = pool.acquire().await.unwrap();
        let open = DraftRecords.has_open_part(&state, &mut conn, &PROJECT, None);
        assert_eq!(open.await.unwrap(), held, "{stage:?}");
    }
}

/// The old draft would count again for the same words, and nobody labelled it.
#[sqlx::test(migrations = false)]
async fn a_part_that_left_comes_back_with_a_price_only_if_nothing_began(pool: PgPool) {
    let work = Work::start(pool.clone()).await;
    let stays = ("B", None);
    let (paid, unpaid) = (("C", Some(5000)), ("D", Some(5000)));
    work.agree(priced(1, &[("A", None), stays, paid, unpaid]))
        .await;
    let draft = post(1, "A");
    let submitted = work.table.submit(1, (1, 0), &draft).await;
    submitted.assert_status(StatusCode::CREATED);
    let id = ContentId::of(&draft);
    let (request, query) = (&work.table.id, &work.organisation);
    let approval = format!(
        "/requests/{request}/drafts/{}/approval{query}",
        id.to_text()
    );
    let approved = work.table.site.ask("POST", account(3), &approval).await;
    approved.assert_status(StatusCode::OK);
    let key = work.to_pay(ORGANISATION, 1, 2).await.unwrap().key;
    work.money.at(key, PartStage::Waits);
    work.agree(priced(2, &[stays])).await;

    for began in [("A", Some(5000)), paid, ("C", Some(6000))] {
        let refused = work.table.write(1, priced(3, &[stays, began])).await;
        refused.assert_refused(StatusCode::CONFLICT, "price_fixed");
    }
    // Without a price the approval counts again, and it needs no label.
    work.agree(priced(3, &[stays, ("A", None), ("D", Some(6000))]))
        .await;
    let mut conn = pool.acquire().await.unwrap();
    let standing = DraftRecords.lock_draft(&mut conn, &id).await.unwrap();
    assert!(matches!(standing, DraftStanding::Approved(_)));
    // So does a part whose money went back: it is open like any other.
    work.agree(priced(4, &[("C", None), ("D", Some(6000))]))
        .await;
    let other = work.to_pay(ORGANISATION, 4, 1).await.unwrap().key;
    work.money.at(other, PartStage::Back);
    let moves = PartsMoney(Arc::new(work.money.clone()));
    let state = work.table.state().with_extension(moves);
    let open = DraftRecords.has_open_part(&state, &mut conn, &PROJECT, None);
    assert!(open.await.unwrap());
}
