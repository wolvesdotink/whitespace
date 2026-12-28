//! Terms with prices: who agrees on one, what the payments module reads of them,
//! and what a new version does to a part that somebody paid.

use crate::common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering::SeqCst};

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::table::{
    DAY, ORGANISATION, START, STUDIO, TODAY, Table, device, labelled_post, post, terms_of, version,
};
use common::work::{Rate, UNTIL, Work, priced};
use common::{Reply, TestBlockCheck, TestStanding, account, hex};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_collaborations::{DraftRecords, RequestRecords};
use ws_core::{
    AgreedParts, BasisPoints, CollaborationDrafts, CollaborationRequests, DraftStanding, NextMonth,
    PaidMonth, PaidMonths, PaidWorkOpen, PartStage, PartToPay, PartsMoney, parse_hex,
};
use ws_protocol::post::TextBlock;
use ws_protocol::story::{Story, StoryContent};
use ws_protocol::terms::{Monthly, Payment, Side, Terms};
use ws_protocol::{ContentId, UnixTime};

/// The project that the table stands in for.
const PROJECT: [u8; 16] = [0x11; 16];

#[sqlx::test(migrations = false)]
async fn a_hub_whose_projects_do_not_go_public_takes_no_price(pool: PgPool) {
    let open = PaidWorkOpen(Arc::new(Rate(Arc::new(AtomicU16::new(500)))));
    let mut table = Table::start_with(pool, |state| state.with_extension(open)).await;
    table.ask_organisation().await;
    let refused = table.write(1, priced(1, &[("A", Some(5000))])).await;
    refused.assert_refused(StatusCode::FORBIDDEN, "paid_work_closed");
    let refused = table.write(1, partnership(1)).await;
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

/// The version `number` of a partnership: the other side pays 300 euros a month,
/// for a post and a story of the first in each.
fn partnership(number: u32) -> Value {
    let mut version = version(number);
    version["answer_days"] = json!(0);
    version["change_rounds"] = json!(0);
    version["payer"] = json!("second");
    version["monthly"] = json!({ "fee": 30_000 });
    version["parts"] = json!([
        { "kind": "post", "by": "first", "last_day": 0, "shows": "The studio." },
        { "kind": "story", "by": "first", "last_day": 0, "shows": "A day in it." },
    ]);
    version
}

#[sqlx::test(migrations = false)]
async fn both_sides_sign_a_partnership_that_founds_no_project(pool: PgPool) {
    let work = Work::start(pool).await;
    work.agree(partnership(1)).await;
    let read = work.table.read(1).await.body;
    assert_eq!(
        (&read["holds"], &read["project"]),
        (&json!(1), &Value::Null)
    );
    assert!(work.table.projects.made().is_empty());
    let monthly = |body: &Value, number| terms_of(body, number).fields().monthly;
    let agreed = Monthly {
        payer: Side::Second,
        commission_rate: 500,
        fee: 30_000,
        last_start: None,
    };
    assert_eq!(monthly(&read, 1), Some(agreed));
    // What a month owes is no part that somebody pays or submits a draft for.
    assert_eq!(work.table.parts(1).await.body["parts"], json!([]));
    let draft = labelled_post(1, "A", true);
    let refused = work.table.submit(1, (1, 0), &draft).await;
    refused.assert_refused(StatusCode::NOT_FOUND, "part_not_found");
    assert_eq!(work.to_pay(ORGANISATION, 1, 0).await, None);

    // It stays a partnership, and keeps the commission that both signed.
    let parts = work.table.write(1, priced(2, &[("A", Some(5000))])).await;
    parts.assert_refused(StatusCode::BAD_REQUEST, "invalid_terms");
    work.rate.store(700, SeqCst);
    let mut ends = partnership(2);
    ends["monthly"] = json!({ "fee": 40_000, "last_start": TODAY });
    work.agree(ends).await;
    let changed = Monthly {
        fee: 40_000,
        last_start: Some(TODAY),
        ..agreed
    };
    assert_eq!(monthly(&work.table.read(1).await.body, 2), Some(changed));

    // The export says it to somebody who cannot read the signed bytes.
    let said = &exported(&work, ORGANISATION).await[0];
    assert_eq!(
        json!([said["payer"], said["commission_rate"], said["monthly"]]),
        json!(["second", 500, { "fee": 40_000, "last_start": TODAY }])
    );
}

/// What the export of `who` says of each version of the terms.
async fn exported(work: &Work, who: u8) -> Vec<Value> {
    let records = work.table.site.export(account(who)).await.into_iter();
    let terms = records.filter(|record| record["kind"] == "terms");
    terms
        .map(|record| record["data"]["contents"].clone())
        .collect()
}

#[sqlx::test(migrations = false)]
async fn the_export_says_what_the_signed_terms_say(pool: PgPool) {
    let work = Work::start(pool).await;
    work.agree(priced(1, &[("The door.", Some(5000)), ("The room.", None)]))
        .await;
    let part = |shows, price| json!({ "kind": "post", "by": "first", "last_day": TODAY + 1, "shows": shows, "price": price });
    let said = json!({
        "owner": "second", "answer_days": 7, "change_rounds": 2, "public_days": 90,
        "shares_figures": true, "title": "Spring 1", "agreed": "Name the studio.",
        "parts": [part("The door.", json!(5000)), part("The room.", Value::Null)],
        "payer": "second", "commission_rate": 500, "monthly": null,
    });
    for who in [1, ORGANISATION] {
        assert_eq!(exported(&work, who).await, std::slice::from_ref(&said));
    }
}

#[sqlx::test(migrations = false)]
async fn a_month_costs_the_fee_that_holds_until_the_last_day_on_which_one_begins(pool: PgPool) {
    let work = Work::start(pool).await;
    let mut ends = partnership(1);
    ends["monthly"]["last_start"] = json!(TODAY + 1);
    work.agree(ends).await;
    let begins = async |days: u32, payer: u8| {
        let at = UnixTime::from_secs(u64::from(TODAY + days) * 86_400 + 86_399);
        let request = parse_hex(work.table.id.as_bytes()).unwrap();
        let mut conn = work.table.site.pool.acquire().await.unwrap();
        let payer = account(payer);
        let month = work.terms.month(&mut conn, &payer, &request, at);
        month.await.unwrap()
    };
    let month = PartToPay {
        key: None,
        price: 30_000,
        commission: BasisPoints::new(500).unwrap(),
    };
    assert_eq!(work.asks(ORGANISATION, 1, None).await, Some(month));
    for (payer, version) in [(1, 1), (ORGANISATION, 2)] {
        assert_eq!(work.asks(payer, version, None).await, None);
    }
    assert_eq!(begins(1, ORGANISATION).await, Some((account(1), month)));
    assert_eq!(begins(2, ORGANISATION).await, None, "none begins after it");
    assert_eq!(begins(1, 1).await, None);

    let mut dearer = partnership(2);
    dearer["monthly"]["fee"] = json!(40_000);
    work.agree(dearer).await;
    let (_, now) = begins(2, ORGANISATION).await.unwrap();
    assert_eq!(now.price, 40_000);
    let remove = "UPDATE collaborations.requests SET removed_by = '{\\x00}'";
    work.table.site.run(&[remove]).await;
    assert_eq!(begins(2, ORGANISATION).await, None);
}

/// The month `key`, which began at the start of the clock.
fn a_month(key: u8, ends_at: Option<u64>, stage: PartStage) -> PaidMonth {
    PaidMonth {
        key: [key; 32],
        begins_at: START.cast_signed(),
        ends_at: ends_at.map(u64::cast_signed),
        confirm_by: None,
        stage,
        asks_since: None,
    }
}

#[sqlx::test(migrations = false)]
async fn either_side_ends_a_partnership_and_a_new_version_begins_another(pool: PgPool) {
    let work = Work::start(pool.clone()).await;
    let read = async |who| work.partnership("GET", who, "", Value::Null).await;
    let end = async |who| work.partnership("POST", who, "/end", Value::Null).await;
    // The state, whether the first month can be paid, and who ended it.
    let stands = async || {
        let body = read(1).await.body;
        assert_eq!(read(3).await.body, body, "both sides read the same");
        [&body["state"], &body["payable"], &body["ended_by"]].map(Value::clone)
    };
    let none = read(1).await;
    none.assert_refused(StatusCode::NOT_FOUND, "partnership_not_found");
    work.agree(partnership(1)).await;
    assert_eq!(
        stands().await,
        [json!("not_paid"), json!(true), Value::Null]
    );
    let over = START + 30 * DAY;
    let set = |stage, next| {
        *work.money.months.lock().unwrap() = PaidMonths {
            months: vec![a_month(7, Some(over), stage)],
            next: Some(next),
        };
    };
    for (stage, next, state) in [
        (PartStage::Back, NextMonth::Asked, "over"),
        (PartStage::Waits, NextMonth::Failed, "waiting"),
        (PartStage::Waits, NextMonth::Asked, "running"),
    ] {
        set(stage, next);
        assert_eq!(stands().await, [json!(state), json!(false), Value::Null]);
    }
    for refused in [read(2).await, end(2).await] {
        refused.assert_refused(StatusCode::NOT_FOUND, "request_not_found");
    }

    // A block holds nobody in it, and the other side hears of it once.
    TestBlockCheck::block(&pool, account(ORGANISATION), account(1)).await;
    let ended = [json!("ending"), json!(false), json!("first")];
    for who in [1, 1, 3] {
        end(who).await.assert_status(StatusCode::OK);
        assert_eq!(stands().await, ended);
    }
    let mut told = work.table.site.told(&work.table.id).await;
    told.retain(|(_, change)| change == "partnership_ended");
    assert_eq!(
        told,
        [(account(ORGANISATION), "partnership_ended".to_owned())]
    );
    assert_eq!(work.asks(ORGANISATION, 1, None).await, None);
    work.table.keys.clock.store(over, SeqCst);
    assert_eq!(
        stands().await,
        [json!("over"), json!(false), json!("first")]
    );
    TestBlockCheck::unblock(&pool).await;
    work.agree(partnership(2)).await;
    assert_eq!(stands().await, [json!("over"), json!(true), Value::Null]);
    assert!(work.asks(ORGANISATION, 2, None).await.is_some());
    set(PartStage::Done, NextMonth::Failed);
    assert_eq!(
        stands().await,
        [json!("waiting"), json!(false), Value::Null]
    );
    // Nobody is left to pay.
    set(PartStage::Done, NextMonth::Ended(START.cast_signed()));
    assert_eq!(stands().await[1], json!(true));
    TestStanding::delete(&pool, account(1)).await;
    let payer = read(3).await;
    assert_eq!(payer.assert_status(StatusCode::OK)["payable"], json!(false));
}

#[sqlx::test(migrations = false)]
async fn the_payer_confirms_a_month_that_is_over(pool: PgPool) {
    let work = Work::start(pool).await;
    work.agree(partnership(1)).await;
    let over = START + 30 * DAY;
    let set = |month: PaidMonth| {
        work.money.months.lock().unwrap().months = vec![month];
    };
    let confirm = async |who, key: u8| {
        let body = json!({ "month": format!("{key:02x}").repeat(32) });
        work.partnership("POST", who, "/confirm", body).await
    };
    set(a_month(7, Some(over), PartStage::Waits));
    let malformed = json!({ "month": "07" });
    let malformed = work.partnership("POST", 3, "/confirm", malformed).await;
    malformed.assert_refused(StatusCode::BAD_REQUEST, "malformed");
    // Whoever delivers does not confirm their own month.
    for refused in [confirm(1, 7).await, confirm(3, 8).await] {
        refused.assert_refused(StatusCode::NOT_FOUND, "month_not_found");
    }
    confirm(3, 7)
        .await
        .assert_refused(StatusCode::CONFLICT, "month_open");
    work.table.keys.clock.store(over, SeqCst);
    set(a_month(7, None, PartStage::Waits));
    confirm(3, 7)
        .await
        .assert_refused(StatusCode::CONFLICT, "month_open");
    set(a_month(7, Some(over), PartStage::Back));
    confirm(3, 7)
        .await
        .assert_refused(StatusCode::CONFLICT, "part_not_paid");
    set(a_month(7, Some(over), PartStage::Objected));
    confirm(3, 7)
        .await
        .assert_refused(StatusCode::CONFLICT, "part_objected");
    set(PaidMonth {
        asks_since: Some(START.cast_signed()),
        ..a_month(7, Some(over), PartStage::Live)
    });
    confirm(3, 7)
        .await
        .assert_refused(StatusCode::CONFLICT, "part_disputed");
    assert_eq!(*work.money.moved.lock().unwrap(), []);

    set(a_month(7, Some(over), PartStage::Waits));
    confirm(3, 7).await.assert_status(StatusCode::OK);
    let moved = [PartStage::Live, PartStage::Done].map(|to| ([7; 32], to));
    assert_eq!(*work.money.moved.lock().unwrap(), moved);
    set(a_month(7, Some(over), PartStage::Done));
    let again = confirm(3, 7).await;
    again.assert_status(StatusCode::OK);
    assert_eq!(again.body["months"][0]["money"], "released");
    assert_eq!(work.money.moved.lock().unwrap().len(), 2);
}

#[sqlx::test(migrations = false)]
async fn both_sides_read_what_they_said_about_a_month(pool: PgPool) {
    let work = Work::start(pool.clone()).await;
    work.agree(partnership(1)).await;
    let month = a_month(7, Some(START), PartStage::Live);
    work.money.months.lock().unwrap().months = vec![month];
    work.money.at(month.key, PartStage::Live);
    let read = async |who| {
        let read = work.partnership("GET", who, "", Value::Null).await;
        read.body["months"][0]["objection"].clone()
    };
    assert_eq!(read(3).await, Value::Null);
    for (who, path, text) in [
        (3, "", "Nothing came."),
        (1, "/answer", "The page has two posts."),
    ] {
        let query = if who == 3 { &*work.organisation } else { "" };
        let path = format!("/requests/{}/objections{path}{query}", work.table.id);
        let body = json!({ "part": "07".repeat(32), "text": text });
        let said = work.table.site.tell("POST", account(who), &path, body);
        said.await.assert_status(StatusCode::OK);
    }
    let both = json!({
        "text": "Nothing came.", "objected_at": START, "answer_by": START + 7 * DAY,
        "statement": "The page has two posts.", "stated_at": START,
        "decide_by": UNTIL, "decision": null,
    });
    assert_eq!([read(3).await, read(1).await], [both.clone(), both]);

    let request = parse_hex(work.table.id.as_bytes()).unwrap();
    let mut conn = pool.acquire().await.unwrap();
    let withheld = RequestRecords.withhold_request(&mut conn, &request, [7; 16]);
    assert!(withheld.await.unwrap());
    let own = [read(3).await, read(1).await];
    let own = own.map(|said| [&said["text"], &said["statement"]].map(Value::is_null));
    assert_eq!(own, [[false, true], [true, false]]);

    // The words go with the account of whoever wrote them, before its erasure too.
    let lifted = RequestRecords.lift_request(&mut conn, &request, [7; 16]);
    lifted.await.unwrap();
    TestStanding::delete(&pool, account(1)).await;
    let left = read(3).await;
    assert_eq!(left["text"], "Nothing came.");
    assert_eq!(left["statement"], Value::Null);
}

#[sqlx::test(migrations = false)]
async fn what_the_person_publishes_counts_for_the_paid_month_that_ends_next(pool: PgPool) {
    let work = Work::start(pool).await;
    work.agree(partnership(1)).await;
    let ended = NextMonth::Ended(START.cast_signed());
    let set = |months: Vec<PaidMonth>, next| {
        let next = Some(next);
        *work.money.months.lock().unwrap() = PaidMonths { months, next };
    };
    let over = START + 30 * DAY;
    assert_eq!(work.counts(1, b"unpaid", START).await.1, None);
    set(
        vec![a_month(1, Some(over), PartStage::Back)],
        NextMonth::Asked,
    );
    assert_eq!(work.counts(1, b"returned", START).await.1, None);
    let first = a_month(1, Some(over), PartStage::Waits);
    set(vec![first], ended);
    assert_eq!(work.counts(ORGANISATION, b"payer", START).await.1, None);
    assert_eq!(work.counts(1, b"late", over).await.1, None);
    let payer = Some(account(ORGANISATION));
    let (early, paid_by) = work.counts(1, b"early", over - 1).await;
    assert_eq!(paid_by, payer);

    // The hub asks for the next month, and its charge comes an hour later. One
    // that failed pays for nothing.
    set(vec![first], NextMonth::Failed);
    assert_eq!(work.counts(1, b"unpaid", over).await.1, None);
    set(vec![first], NextMonth::Asked);
    let (between, paid_by) = work.counts(1, b"between", over).await;
    assert_eq!(paid_by, payer);
    let second = PaidMonth {
        begins_at: (over + 3600).cast_signed(),
        ..a_month(2, Some(over + 30 * DAY), PartStage::Waits)
    };
    set(vec![second, first], NextMonth::Asked);
    for who in [1, 3] {
        let read = work.partnership("GET", who, "", Value::Null).await.body;
        let posts = [0, 1].map(|month| read["months"][month]["posts"].clone());
        let story =
            |id: &str, at: u64| json!([{ "post_id": null, "story_id": id, "published_at": at }]);
        assert_eq!(posts, [story(&between, over), story(&early, over - 1)]);
    }
    let site = &work.table.site;
    let export = json!(site.export(account(1)).await).to_string();
    for id in [&early, &between] {
        assert!(export.contains(id), "{export}");
    }
    site.erase(1).await;
    let left = "SELECT count(*) FROM collaborations.partnership_posts";
    assert_eq!(site.count(left).await, 0);
}

#[sqlx::test(migrations = false)]
async fn a_page_names_the_other_side_of_a_partnership_while_it_runs(pool: PgPool) {
    let work = Work::start(pool.clone()).await;
    work.agree(partnership(1)).await;
    let site = &work.table.site;
    let follows = |next| {
        *work.money.months.lock().unwrap() = PaidMonths {
            months: vec![a_month(1, Some(START), PartStage::Done)],
            next: Some(next),
        };
    };
    follows(NextMonth::Asked);
    let show = async |who, shown: bool| {
        let body = json!({ "shown": shown });
        let set = work.partnership("PUT", who, "/page", body).await;
        set.assert_status(StatusCode::OK);
        assert_eq!(set.body["shown"], shown);
    };
    // What the account of seed 2 reads on the page of the person and on that of
    // the organisation.
    let read = async || {
        let mut named = Vec::new();
        for page in [1, ORGANISATION] {
            let path = format!("/partnerships/{}", hex(account(page).as_bytes()));
            let read = site.ask("GET", account(2), &path).await;
            read.assert_status(StatusCode::OK);
            named.push(read.body["accounts"].clone());
        }
        named
    };
    let [person, organisation] = [1, ORGANISATION].map(|who| json!([hex(account(who).as_bytes())]));
    let none = json!([]);
    assert_eq!(read().await, [none.clone(), none.clone()]);
    show(1, true).await;
    assert_eq!(read().await, [organisation.clone(), none.clone()]);
    show(3, true).await;
    show(1, false).await;
    assert_eq!(read().await, [none.clone(), person.clone()]);
    show(1, true).await;

    let hidden = [none.clone(), none.clone()];
    for next in [NextMonth::Failed, NextMonth::Ended(START.cast_signed())] {
        follows(next);
        assert_eq!(read().await, hidden);
    }
    follows(NextMonth::Asked);
    TestBlockCheck::block(&pool, account(2), account(ORGANISATION)).await;
    assert_eq!(read().await, hidden);
    TestBlockCheck::unblock(&pool).await;
    work.table.page.0.store(false, SeqCst);
    assert_eq!(read().await, hidden);
    work.table.page.0.store(true, SeqCst);
    assert_eq!(read().await, [organisation, person]);

    // Twenty more with the same person, and then one with somebody else.
    site.person(4).await;
    let copies = r"INSERT INTO collaborations.requests
        SELECT (jsonb_populate_record(r, jsonb_build_object('id', key, 'client_key', key,
            'sender', CASE WHEN n = 21 THEN '\x' || repeat('04', 16) ELSE '\x' || repeat('01', 16) END))).*
        FROM collaborations.requests r, generate_series(1, 21) n,
            LATERAL (SELECT '\x' || CASE WHEN n = 21 THEN repeat('ff', 16) ELSE lpad(to_hex(n + 256), 32, '0') END AS key) k
        WHERE r.id IN (SELECT request FROM collaborations.partnership_pages)";
    let pages = "INSERT INTO collaborations.partnership_pages
        SELECT recipient, id FROM collaborations.requests ON CONFLICT DO NOTHING";
    site.run(&[copies, pages]).await;
    let both = [1, 4].map(|who| hex(account(who).as_bytes()));
    assert_eq!(read().await[1], json!(both));
    let remove = "UPDATE collaborations.requests SET removed_by = '{\\x00}'";
    site.run(&[remove]).await;
    assert_eq!(read().await, hidden);
}

#[sqlx::test(migrations = false)]
async fn agreed_parts_do_not_become_a_partnership(pool: PgPool) {
    let work = Work::start(pool).await;
    work.agree(priced(1, &[("A", None)])).await;
    let refused = work.table.write(1, partnership(2)).await;
    refused.assert_refused(StatusCode::BAD_REQUEST, "invalid_terms");
}

#[sqlx::test(migrations = false)]
async fn an_organisation_pays_for_a_partnership_and_a_person_delivers_it(pool: PgPool) {
    let work = Work::start(pool).await;
    let mut person_pays = partnership(1);
    (person_pays["payer"], person_pays["owner"]) = (json!("first"), json!("first"));
    person_pays["parts"][0]["by"] = json!("second");
    person_pays["parts"][1]["by"] = json!("second");
    let with = |field: &str, value: Value| {
        let mut changed = partnership(1);
        changed[field] = value;
        changed
    };
    let mut priced_part = partnership(1);
    priced_part["parts"][0]["price"] = json!(5000);
    for refused in [
        person_pays,
        priced_part,
        with("payer", Value::Null),
        with("owner", json!("first")),
        with("answer_days", json!(7)),
        with("monthly", json!({ "fee": 999 })),
        with(
            "monthly",
            json!({ "fee": 30_000, "last_start": TODAY + 367 }),
        ),
    ] {
        let refused = work.table.write(1, refused).await;
        refused.assert_refused(StatusCode::BAD_REQUEST, "invalid_terms");
    }
    let passed = with("monthly", json!({ "fee": 30_000, "last_start": TODAY - 1 }));
    let refused = work.table.write(1, passed).await;
    refused.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "last_day_passed");
    work.table.page.0.store(false, SeqCst);
    let refused = work.write_for(partnership(1)).await;
    refused.assert_refused(StatusCode::CONFLICT, "page_not_public");

    work.table.page.0.store(true, SeqCst);
    work.table.site.person(STUDIO).await;
    let of_two = "UPDATE collaborations.requests
                  SET sender = decode(repeat('09', 16), 'hex'), sender_is_organisation = true";
    work.table.site.run(&[of_two]).await;
    let refused = work.write_for(partnership(1)).await;
    refused.assert_refused(StatusCode::BAD_REQUEST, "invalid_terms");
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
        let key = part.key.unwrap();
        let to_pay = (work.terms).still_to_pay(&mut conn, &payer, &request, &key);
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
    let key = async |index| {
        work.to_pay(ORGANISATION, 1, index)
            .await
            .unwrap()
            .key
            .unwrap()
    };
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
    let keys = [0, 1].map(async |index| {
        work.to_pay(ORGANISATION, 1, index)
            .await
            .unwrap()
            .key
            .unwrap()
    });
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
    assert_eq!(all(PartStage::Objected).await, "objected");
    for reply in submit(true).await {
        reply.assert_refused(StatusCode::CONFLICT, "part_objected");
    }
    for stage in [PartStage::Waits, PartStage::Live] {
        for key in keys {
            work.money.put(key, stage, Some(START), 0);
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
        let key = work
            .to_pay(ORGANISATION, 1, index)
            .await
            .unwrap()
            .key
            .unwrap();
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
    work.money.at(keys[0], PartStage::Objected);
    let objected = payer(0).await;
    objected.assert_refused(StatusCode::CONFLICT, "part_objected");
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
async fn the_last_day_of_a_part_waits_while_the_bank_asks(pool: PgPool) {
    let work = Work::start(pool.clone()).await;
    let parts = ["A", "B"].map(|shows| (shows, Some(5000)));
    work.agree(priced(1, &parts)).await;
    let mut keys = Vec::new();
    for index in 0..2 {
        let part = work.to_pay(ORGANISATION, 1, index).await.unwrap();
        keys.push(part.key.unwrap());
    }
    let day = |day: u64| work.table.keys.clock.store(START + day * DAY, SeqCst);
    let asked = |asks_since, days| {
        for key in &keys {
            work.money.put(*key, PartStage::Waits, asks_since, days);
        }
    };
    let moved = async || work.table.parts(1).await.body["parts"][1]["last_day"].clone();
    let take = async || {
        let query = &work.organisation;
        let path = format!("/requests/{}/parts/return{query}", work.table.id);
        let body = json!({ "number": 1, "part": 1 });
        work.table.site.tell("POST", account(3), &path, body).await
    };
    let submit = async |part| {
        let draft = labelled_post(1, &format!("Room {part}."), true);
        work.table.submit(1, (1, part), &draft).await
    };

    // The bank asks from the last day on, and decides three days later.
    asked(None, 0);
    assert_eq!(moved().await, Value::Null);
    day(4);
    asked(Some(START + DAY), 0);
    assert_eq!(moved().await, TODAY + 4);
    take()
        .await
        .assert_refused(StatusCode::CONFLICT, "part_open");
    let moves = PartsMoney(Arc::new(work.money.clone()));
    let state = work.table.state().with_extension(moves);
    let mut conn = pool.acquire().await.unwrap();
    let open = DraftRecords.has_open_part(&state, &mut conn, &PROJECT, None);
    assert!(open.await.unwrap());
    asked(None, 3);
    submit(0).await.assert_status(StatusCode::CREATED);
    day(5);
    assert_eq!(moved().await, Value::Null);
    let status = StatusCode::UNPROCESSABLE_ENTITY;
    submit(1).await.assert_refused(status, "last_day_passed");
    take().await.assert_status(StatusCode::OK);

    // A bank that asks after the last day does not bring it back.
    asked(Some(START + 2 * DAY), 0);
    take().await.assert_status(StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn a_part_whose_money_waits_for_nothing_more_holds_nobody_in_the_project(pool: PgPool) {
    let work = Work::start(pool.clone()).await;
    work.agree(priced(1, &[("A", Some(5000))])).await;
    let key = work.to_pay(ORGANISATION, 1, 0).await.unwrap().key.unwrap();
    let moves = PartsMoney(Arc::new(work.money.clone()));
    let state = work.table.state().with_extension(moves);
    for (stage, held) in [
        (None, true),
        (Some(PartStage::Waits), true),
        (Some(PartStage::Objected), false),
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
    let key = work.to_pay(ORGANISATION, 1, 2).await.unwrap().key.unwrap();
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
    let other = work.to_pay(ORGANISATION, 4, 1).await.unwrap().key.unwrap();
    work.money.at(other, PartStage::Back);
    let moves = PartsMoney(Arc::new(work.money.clone()));
    let state = work.table.state().with_extension(moves);
    let open = DraftRecords.has_open_part(&state, &mut conn, &PROJECT, None);
    assert!(open.await.unwrap());
}
