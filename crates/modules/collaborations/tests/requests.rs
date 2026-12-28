//! Requests to work together, over HTTP.

use crate::common;

use axum::http::StatusCode;
use common::{Site, TestBlockCheck, TestStanding, account, hex};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_collaborations::RequestRecords;
use ws_core::{CollaborationRequests, RequestPlace, parse_hex};

const NOT_REACHABLE: (StatusCode, &str) = (StatusCode::UNPROCESSABLE_ENTITY, "not_reachable");

fn row(id: &str, state: &str) -> (String, String) {
    (id.to_owned(), state.to_owned())
}

/// What `who` is to each of the requests `ids`.
async fn places(site: &Site, who: u8, ids: &[&String]) -> Vec<Option<RequestPlace>> {
    let ids: Vec<[u8; 16]> = ids
        .iter()
        .map(|id| parse_hex(id.as_bytes()).unwrap())
        .collect();
    let mut conn = site.pool.acquire().await.unwrap();
    let (who, standing, blocks) = (account(who), TestStanding, TestBlockCheck);
    let places = RequestRecords.request_places(&mut conn, &standing, &blocks, &who, &ids);
    let places = places.await.unwrap();
    let place = |id: &[u8; 16]| places.iter().find(|(of, _)| of == id).map(|(_, p)| *p);
    ids.iter().map(place).collect()
}

#[sqlx::test(migrations = false)]
async fn an_account_chooses_who_may_ask_it(pool: PgPool) {
    let site = Site::start(pool, 3).await;
    // Whoever chose nothing takes requests from verified organisations.
    let four = site.person(4).await;
    let setting = site.ask("GET", four, "/requests-from").await;
    let setting = setting.assert_status(StatusCode::OK);
    assert_eq!(setting["requests_from"], "verified_organisations");
    assert!(!site.reaches(1, 4).await);

    // 2 follows 1 and not 3.
    let cases = [
        ("everyone", true, true),
        ("following", true, false),
        ("verified_organisations", false, false),
        ("nobody", false, false),
    ];
    for (key, (from, followed, other)) in (1..).zip(cases) {
        site.take_from(2, from).await;
        let setting = site.ask("GET", account(2), "/requests-from").await;
        assert_eq!(setting.body["requests_from"], from);
        for (sender, may) in [(1, followed), (3, other)] {
            assert_eq!(site.reaches(sender, 2).await, may, "{from}, {sender}");
            let reply = site.request(sender, 2, key).await;
            if may {
                reply.assert_status(StatusCode::CREATED);
                site.run(&["DELETE FROM collaborations.requests"]).await;
            } else {
                reply.assert_refused(NOT_REACHABLE.0, NOT_REACHABLE.1);
            }
        }
    }
    let odd = json!({"requests_from": "friends"});
    let odd = site.tell("PUT", account(2), "/requests-from", odd).await;
    odd.assert_refused(StatusCode::BAD_REQUEST, "malformed");
}

#[sqlx::test(migrations = false)]
async fn every_reason_not_to_reach_an_account_answers_alike(pool: PgPool) {
    let site = Site::start(pool, 5).await;
    site.take_from(2, "nobody").await;
    TestBlockCheck::block(&site.pool, account(1), account(3)).await;
    TestBlockCheck::block(&site.pool, account(4), account(1)).await;
    TestStanding::close(&site.pool, account(5)).await;
    // An id without an account stays out of reach whatever its setting says.
    site.run(&["INSERT INTO collaborations.sides VALUES (decode(repeat('09', 16), 'hex'), 0)"])
        .await;
    let refused = site.request(1, 2, 1).await;
    refused.assert_refused(NOT_REACHABLE.0, NOT_REACHABLE.1);
    // Itself, blocked by it, blocking it, closed, unknown.
    for to in [1, 3, 4, 5, 9] {
        assert_eq!(site.request(1, to, 1).await, refused, "{to}");
        assert!(!site.reaches(1, to).await, "{to}");
    }
}

#[sqlx::test(migrations = false)]
async fn both_sides_read_a_request_and_only_the_one_asked_answers(pool: PgPool) {
    let site = Site::start(pool, 3).await;
    let sent = site.request(1, 2, 1).await;
    let sent = sent.assert_status(StatusCode::CREATED);
    let id = sent["id"].as_str().unwrap();
    // A retry finds it, whatever the body says.
    let again = site.request(1, 2, 1).await;
    assert_eq!(again.assert_status(StatusCode::OK), sent);
    let mine = site.ask("GET", account(1), "/requests/sent").await;
    assert_eq!(mine.body["requests"], json!([sent]));
    assert_eq!(mine.header("cache-control"), Some("no-store"));
    let theirs = site.ask("GET", account(2), "/requests/received").await;
    let mut expected = sent.clone();
    expected["account"] = json!(hex(account(1).as_bytes()));
    assert_eq!(theirs.body["requests"], json!([expected]));
    assert_eq!(sent["account"], hex(account(2).as_bytes()));
    assert_eq!(
        (&sent["title"], &sent["brief"]),
        (&json!("From 1"), &json!("Two photos."))
    );
    assert_eq!(
        sent["expires_at"].as_i64().unwrap() - sent["sent_at"].as_i64().unwrap(),
        30 * 86_400
    );

    // Neither its sender nor a third person answers it, and a stranger's
    // withdrawal changes nothing.
    for (who, answer) in [(1, "accept"), (3, "accept"), (3, "decline")] {
        let reply = site.answer(who, id, answer).await;
        reply.assert_refused(StatusCode::NOT_FOUND, "request_not_found");
    }
    for who in [2, 3] {
        let reply = site.withdraw(who, id).await;
        reply.assert_status(StatusCode::NO_CONTENT);
    }
    // The first answer holds, a repeat converges.
    for _ in 0..2 {
        let reply = site.answer(2, id, "accept").await;
        reply.assert_status(StatusCode::NO_CONTENT);
    }
    for reply in [
        site.answer(2, id, "decline").await,
        site.withdraw(1, id).await,
    ] {
        reply.assert_refused(StatusCode::CONFLICT, "request_answered");
    }
    for (who, list) in [(1, "sent"), (2, "received")] {
        assert_eq!(site.list(who, list).await, [row(id, "accepted")]);
    }
}

#[sqlx::test(migrations = false)]
async fn the_other_side_is_told_once_of_a_request_and_of_a_yes(pool: PgPool) {
    let site = Site::start(pool, 3).await;
    let told = |who: u8, change: &str| (account(who), change.to_owned());
    let accepted = site.requested(1, 2, 1).await;
    let again = site.request(1, 2, 1).await;
    again.assert_status(StatusCode::OK);
    assert_eq!(site.told(&accepted).await, [told(2, "requested")]);
    for _ in 0..2 {
        let reply = site.answer(2, &accepted, "accept").await;
        reply.assert_status(StatusCode::NO_CONTENT);
    }
    let both = [told(2, "requested"), told(1, "accepted")];
    assert_eq!(site.told(&accepted).await, both);

    // Nobody is told of a no, nor of a request that was taken back.
    let declined = site.requested(2, 3, 1).await;
    let reply = site.answer(3, &declined, "decline").await;
    reply.assert_status(StatusCode::NO_CONTENT);
    let withdrawn = site.requested(1, 3, 2).await;
    let reply = site.withdraw(1, &withdrawn).await;
    reply.assert_status(StatusCode::NO_CONTENT);
    for id in [&declined, &withdrawn] {
        assert_eq!(site.told(id).await, [told(3, "requested")]);
    }
}

#[sqlx::test(migrations = false)]
async fn a_request_waits_for_the_one_asked_and_has_two_sides_after_a_yes(pool: PgPool) {
    let (asked, side) = (Some(RequestPlace::Asked), Some(RequestPlace::Side));
    let site = Site::start(pool, 6).await;
    let mut ids = Vec::new();
    for from in 1..=4 {
        ids.push(site.requested(from, 5, 1).await);
    }
    for (id, answer) in [(&ids[1], "accept"), (&ids[2], "decline")] {
        let reply = site.answer(5, id, answer).await;
        reply.assert_status(StatusCode::NO_CONTENT);
    }
    site.withdraw(4, &ids[3]).await;
    let all: Vec<_> = ids.iter().collect();
    assert_eq!(places(&site, 5, &all).await, [asked, side, None, None]);
    assert_eq!(places(&site, 1, &all).await, [None; 4]);
    assert_eq!(places(&site, 2, &all).await, [None, side, None, None]);
    assert_eq!(places(&site, 6, &all).await, [None; 4]);

    // A block hides what it hides in the lists.
    for from in [1, 2] {
        TestBlockCheck::block(&site.pool, account(from), account(5)).await;
    }
    assert_eq!(places(&site, 5, &all).await, [None, side, None, None]);
    TestBlockCheck::unblock(&site.pool).await;
    site.run(&["UPDATE collaborations.requests SET expires_at = now() WHERE state = 0"])
        .await;
    // The other side is gone at once, before the handler ran.
    TestStanding::delete(&site.pool, account(2)).await;
    assert_eq!(places(&site, 5, &all).await, [None; 4]);
}

#[sqlx::test(migrations = false)]
async fn a_request_that_was_withdrawn_or_expired_leaves_both_lists(pool: PgPool) {
    let site = Site::start(pool, 3).await;
    let withdrawn = site.requested(1, 2, 1).await;
    for _ in 0..2 {
        let reply = site.withdraw(1, &withdrawn).await;
        reply.assert_status(StatusCode::NO_CONTENT);
    }
    let expired = site.requested(1, 3, 2).await;
    site.run(&["UPDATE collaborations.requests SET expires_at = now() WHERE state = 0"])
        .await;
    for (who, id) in [(2, &withdrawn), (3, &expired)] {
        assert_eq!(site.list(who, "received").await, []);
        let reply = site.answer(who, id, "accept").await;
        reply.assert_refused(StatusCode::NOT_FOUND, "request_not_found");
    }
    // Nobody withdraws one that expired, and it stands in no new one's way.
    let reply = site.withdraw(1, &expired).await;
    reply.assert_status(StatusCode::NO_CONTENT);
    let records = site.export(account(1)).await;
    let states: Vec<_> = records[1..].iter().map(|r| &r["data"]["state"]).collect();
    assert_eq!(states, ["expired", "withdrawn"]);
    let new = site.requested(1, 3, 3).await;
    assert_eq!(site.list(1, "sent").await, [row(&new, "open")]);
}

#[sqlx::test(migrations = false)]
async fn a_new_request_waits_for_the_open_one_and_for_days_after_a_no_or_a_withdrawal(
    pool: PgPool,
) {
    let site = Site::start(pool, 2).await;
    let first = site.requested(1, 2, 1).await;
    for (from, to) in [(1, 2), (2, 1)] {
        let reply = site.request(from, to, 2).await;
        reply.assert_refused(StatusCode::CONFLICT, "request_open");
    }
    let declined = site.answer(2, &first, "decline").await;
    declined.assert_status(StatusCode::NO_CONTENT);
    assert_eq!(site.list(1, "sent").await, [row(&first, "declined")]);
    let reply = site.request(1, 2, 2).await;
    reply.assert_refused(StatusCode::CONFLICT, "asked_recently");
    // Who said no may still ask.
    let other = site.requested(2, 1, 1).await;
    let reply = site.withdraw(2, &other).await;
    reply.assert_status(StatusCode::NO_CONTENT);
    let reply = site.request(2, 1, 2).await;
    reply.assert_refused(StatusCode::CONFLICT, "asked_recently");
    site.run(&["UPDATE collaborations.requests SET ended_at = ended_at - interval '7 days'"])
        .await;
    let reply = site.request(1, 2, 2).await;
    reply.assert_refused(StatusCode::CONFLICT, "asked_recently");
    let again = site.requested(2, 1, 2).await;
    let reply = site.withdraw(2, &again).await;
    reply.assert_status(StatusCode::NO_CONTENT);
    site.run(&["UPDATE collaborations.requests SET ended_at = ended_at - interval '23 days'"])
        .await;
    site.requested(1, 2, 2).await;
}

#[sqlx::test(migrations = false)]
async fn an_account_sends_10_a_day_and_has_20_open(pool: PgPool) {
    let site = Site::start(pool, 23).await;
    let yesterday = "UPDATE collaborations.requests SET sent_at = sent_at - interval '24 hours'";
    for to in 2..=21 {
        let id = site.requested(1, to, to).await;
        // One that was taken back counts for the day.
        if to == 2 {
            site.withdraw(1, &id)
                .await
                .assert_status(StatusCode::NO_CONTENT);
        }
        if to == 11 {
            let reply = site.request(1, 22, 22).await;
            reply.assert_refused(StatusCode::CONFLICT, "daily_request_limit_reached");
            site.run(&[yesterday]).await;
        }
    }
    site.run(&[yesterday]).await;
    let last = site.requested(1, 22, 22).await;
    let reply = site.request(1, 23, 23).await;
    reply.assert_refused(StatusCode::CONFLICT, "open_request_limit_reached");
    // One that ends makes room.
    site.withdraw(1, &last)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.requested(1, 23, 23).await;
}

#[sqlx::test(migrations = false)]
async fn two_requests_at_once_between_two_accounts_leave_one(pool: PgPool) {
    let site = Site::start(pool, 2).await;
    let mut held = site.pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM collaborations.sides FOR UPDATE")
        .execute(&mut *held)
        .await
        .unwrap();
    let at_once = async { tokio::join!(site.request(1, 2, 1), site.request(2, 1, 1)) };
    let release = async {
        site.until_waiting(2).await;
        held.commit().await.unwrap();
    };
    let ((one, other), ()) = tokio::join!(at_once, release);
    let mut statuses = [one.status, other.status];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::CREATED, StatusCode::CONFLICT]);
}

#[sqlx::test(migrations = false)]
async fn a_block_or_a_closing_hides_a_request_from_the_one_asked_alone(pool: PgPool) {
    let site = Site::start(pool, 6).await;
    let mut ids = Vec::new();
    for from in 1..=4 {
        ids.push(site.requested(from, 5, 1).await);
    }
    // One that was answered stays: that it went would tell of the block.
    let accepted = site.requested(6, 5, 1).await;
    let reply = site.answer(5, &accepted, "accept").await;
    reply.assert_status(StatusCode::NO_CONTENT);
    TestBlockCheck::block(&site.pool, account(5), account(2)).await;
    TestBlockCheck::block(&site.pool, account(6), account(5)).await;
    TestStanding::close(&site.pool, account(3)).await;
    // No page is short, so its length tells of nothing.
    let seen = site.follow(account(5), "/requests/received", "requests", "id");
    assert_eq!(
        seen.await,
        [accepted.clone(), ids[3].clone(), ids[0].clone()]
    );
    let reply = site.answer(5, &accepted, "accept").await;
    reply.assert_status(StatusCode::NO_CONTENT);
    for id in &ids[1..3] {
        let reply = site.answer(5, id, "accept").await;
        reply.assert_refused(StatusCode::NOT_FOUND, "request_not_found");
    }
    assert_eq!(site.list(2, "sent").await, [row(&ids[1], "open")]);
    let exported = site.export(account(5)).await;
    let kinds: Vec<_> = exported.iter().map(|record| &record["kind"]).collect();
    let received = json!("request_received");
    let ended = json!("request_ended");
    assert_eq!(
        kinds[1..],
        [&received, &received, &received, &ended, &ended],
        "{exported:?}"
    );
    TestBlockCheck::unblock(&site.pool).await;
    let reply = site.answer(5, &ids[1], "accept").await;
    reply.assert_status(StatusCode::NO_CONTENT);
}

#[sqlx::test(migrations = false)]
async fn what_ended_stays_to_be_read_for_60_days_and_never_says_why(pool: PgPool) {
    let site = Site::start(pool, 7).await;
    let mut ids = Vec::new();
    for from in 1..=6 {
        ids.push(site.requested(from, 7, 1).await);
    }
    let taken_back = site.withdraw(1, &ids[0]).await;
    taken_back.assert_status(StatusCode::NO_CONTENT);
    site.run(&["UPDATE collaborations.requests SET expires_at = now()
                WHERE sender = decode(repeat('02', 16), 'hex')"])
        .await;
    TestBlockCheck::block(&site.pool, account(3), account(7)).await;
    TestStanding::close(&site.pool, account(4)).await;
    let declined = site.answer(7, &ids[4], "decline").await;
    declined.assert_status(StatusCode::NO_CONTENT);
    // The fifth was answered and the sixth waits, so they stand in the list.
    let received = [row(&ids[5], "open"), row(&ids[4], "declined")];
    assert_eq!(site.list(7, "received").await, received);
    let ended = async || {
        let list = site.ask("GET", account(7), "/requests/ended").await;
        list.assert_status(StatusCode::OK)["requests"].clone()
    };
    let requests = ended().await;
    let shown: Vec<_> = requests.as_array().unwrap().iter().collect();
    assert_eq!(shown.len(), 4);
    for (request, from) in shown.into_iter().zip([4_u8, 3, 2, 1]) {
        let expected = json!({
            "id": ids[usize::from(from) - 1],
            "account": hex(account(from).as_bytes()),
            "title": format!("From {from}"),
            "brief": "Two photos.",
            "sent_at": request["sent_at"],
        });
        assert_eq!(*request, expected);
    }
    // The export says as much, and no word more.
    let exported = async || {
        let records = site.export(account(7)).await.into_iter();
        let ended = records.filter(|record| record["kind"] == "request_ended");
        Value::from_iter(ended.map(|record| record["data"].clone()))
    };
    assert_eq!(exported().await, requests);
    let pages = site.follow(account(7), "/requests/ended", "requests", "id");
    let newest_first: Vec<_> = ids[..4].iter().rev().cloned().collect();
    assert_eq!(pages.await, newest_first);

    // Its age counts and not when it ended, which would tell a block.
    let age = "UPDATE collaborations.requests SET sent_at = sent_at - interval '59 days'";
    site.run(&[age]).await;
    assert_eq!(ended().await.as_array().unwrap().len(), 4);
    site.run(&["UPDATE collaborations.requests SET sent_at = sent_at - interval '1 day'"])
        .await;
    assert_eq!((ended().await, exported().await), (json!([]), json!([])));
}

#[sqlx::test(migrations = false)]
async fn nobody_reads_accepts_or_repeats_a_removed_request(pool: PgPool) {
    let site = Site::start(pool, 2).await;
    let id = site.requested(1, 2, 1).await;
    site.attach_figures().await;
    let key = parse_hex(id.as_bytes()).unwrap();
    let mut conn = site.pool.acquire().await.unwrap();
    // Two cases withhold it, one of them twice.
    for case in [[1; 16], [2; 16], [2; 16]] {
        let withheld = RequestRecords.withhold_request(&mut conn, &key, case).await;
        assert!(withheld.unwrap());
    }
    for (who, list) in [(1, "sent"), (2, "received"), (2, "ended")] {
        let path = format!("/requests/{list}");
        let reply = site.ask("GET", account(who), &path).await;
        assert_eq!(reply.body["requests"], json!([]), "{list}");
    }
    assert_eq!(places(&site, 2, &[&id]).await, [None]);
    let reply = site.answer(2, &id, "accept").await;
    reply.assert_refused(StatusCode::NOT_FOUND, "request_not_found");
    // Its sender keeps their own words in the export.
    let records = site.export(account(1)).await;
    let data = &records[1]["data"];
    assert_eq!(
        (&data["title"], &data["removed"]),
        (&json!("From 1"), &json!(true))
    );
    assert_eq!(data.get("figures"), None);

    // It is in nobody's way but its sender's, for 30 days.
    let reply = site.request(1, 2, 2).await;
    reply.assert_refused(StatusCode::CONFLICT, "asked_recently");
    let other = site.requested(2, 1, 1).await;
    let taken_back = site.withdraw(2, &other).await;
    taken_back.assert_status(StatusCode::NO_CONTENT);

    RequestRecords
        .lift_request(&mut conn, &key, [2; 16])
        .await
        .unwrap();
    assert_eq!(site.list(2, "received").await, []);
    RequestRecords
        .lift_request(&mut conn, &key, [1; 16])
        .await
        .unwrap();
    assert_eq!(site.list(2, "received").await, [row(&id, "open")]);
    let reply = site.answer(2, &id, "accept").await;
    reply.assert_status(StatusCode::NO_CONTENT);

    // Once it was answered, it stays without its words.
    let withheld = RequestRecords
        .withhold_request(&mut conn, &key, [3; 16])
        .await;
    assert!(withheld.unwrap());
    for (who, list) in [(1, "/requests/sent"), (2, "/requests/received")] {
        let request = &site.ask("GET", account(who), list).await.body["requests"][0];
        let words = (&request["title"], &request["brief"], &request["removed"]);
        assert_eq!(words, (&json!(""), &json!(""), &json!(true)));
        assert_eq!(request.get("figures"), None);
    }
    let unknown = RequestRecords
        .withhold_request(&mut conn, &[9; 16], [3; 16])
        .await;
    assert!(!unknown.unwrap());
}

#[sqlx::test(migrations = false)]
async fn a_title_and_a_brief_say_something_and_have_an_end(pool: PgPool) {
    let site = Site::start(pool, 2).await;
    let send = async |title: &str, brief: &str| {
        let body = json!({"account": hex(account(2).as_bytes()), "title": title, "brief": brief,
            "creation_key": hex(&[1; 16])});
        site.tell("POST", account(1), "/requests", body).await
    };
    for title in ["", "  ", "a\nb", &"a".repeat(101)] {
        let reply = send(title, "Two photos.").await;
        reply.assert_refused(StatusCode::BAD_REQUEST, "invalid_title");
    }
    for brief in [
        "",
        " \n",
        "a\u{0}b",
        &"a".repeat(2001),
        &format!("a{}b", "\n".repeat(61)),
    ] {
        let reply = send("Photos", brief).await;
        reply.assert_refused(StatusCode::BAD_REQUEST, "invalid_brief");
    }
    let brief = format!("{}{}", "\u{e9}".repeat(1939), "\na".repeat(30));
    let reply = send(&"a".repeat(100), &brief).await;
    assert_eq!(reply.assert_status(StatusCode::CREATED)["brief"], brief);
}

#[sqlx::test(migrations = false)]
async fn the_export_says_what_the_account_chose_sent_and_received(pool: PgPool) {
    let site = Site::start(pool, 3).await;
    let sent = site.requested(1, 2, 1).await;
    site.withdraw(1, &sent)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    let received = site.requested(3, 1, 1).await;
    let words = json!({"topics": ["film"], "languages": ["de"], "work": "unpaid"});
    site.join(1, words).await.assert_status(StatusCode::OK);
    let records = site.export(account(1)).await;
    let short: Vec<_> = records
        .iter()
        .map(|r| {
            json!([
                r["kind"],
                r["data"]["id"],
                r["data"]["state"],
                r["data"]["requests_from"]
            ])
        })
        .collect();
    assert_eq!(
        short,
        [
            json!(["setting", null, null, "everyone"]),
            json!(["directory_entry", null, null, null]),
            json!(["request_sent", sent, "withdrawn", null]),
            json!(["request_received", received, "open", null]),
        ]
    );
    let entry =
        json!({"topics": ["film"], "languages": ["de"], "work": "unpaid", "band": "under_1000"});
    assert_eq!(records[1]["data"], entry);
    assert_eq!(records[2]["data"]["brief"], "Two photos.");
    site.person(4).await;
    assert!(site.export(account(4)).await.is_empty());
}

#[sqlx::test(migrations = false)]
async fn a_deleted_account_takes_its_requests_with_it(pool: PgPool) {
    let site = Site::start(pool, 3).await;
    site.requested(1, 2, 1).await;
    site.requested(3, 1, 1).await;
    let kept = site.requested(2, 3, 1).await;
    for seed in [1, 2] {
        let words = json!({"topics": ["film"], "languages": ["de"], "work": "both"});
        site.join(seed, words).await.assert_status(StatusCode::OK);
    }
    TestStanding::delete(&site.pool, account(1)).await;
    // At once, before the handler ran.
    assert_eq!(site.list(2, "received").await, []);
    assert_eq!(site.list(3, "sent").await, []);
    let reply = site.request(3, 1, 2).await;
    reply.assert_refused(NOT_REACHABLE.0, NOT_REACHABLE.1);
    let gone = site.ask("GET", account(1), "/requests/sent").await;
    gone.assert_refused(StatusCode::GONE, "account_deleted");
    site.run_outbox().await;
    let left = "SELECT count(*) FROM collaborations.requests";
    assert_eq!(site.count(left).await, 1);
    assert_eq!(
        site.count("SELECT count(*) FROM collaborations.sides")
            .await,
        2
    );
    let entries = "SELECT count(*) FROM collaborations.directory";
    assert_eq!(site.count(entries).await, 1);
    assert_eq!(site.list(2, "sent").await, [row(&kept, "open")]);
}

#[sqlx::test(migrations = false)]
async fn what_led_to_nothing_goes_184_days_after_its_end(pool: PgPool) {
    let site = Site::start(pool, 6).await;
    let accepted = site.requested(1, 2, 1).await;
    let reply = site.answer(2, &accepted, "accept").await;
    reply.assert_status(StatusCode::NO_CONTENT);
    let declined = site.requested(3, 4, 1).await;
    let reply = site.answer(4, &declined, "decline").await;
    reply.assert_status(StatusCode::NO_CONTENT);
    site.requested(5, 6, 1).await;
    let state = ws_core::AppState::new(site.pool.clone());
    let left = async |days: i32| {
        sqlx::query(
            "UPDATE collaborations.requests SET ended_at = now() - make_interval(days => $1)
             WHERE ended_at IS NOT NULL",
        )
        .bind(days)
        .execute(&site.pool)
        .await
        .unwrap();
        ws_collaborations::remove_old_requests(&state)
            .await
            .unwrap();
        site.count("SELECT count(*) FROM collaborations.requests")
            .await
    };
    assert_eq!(left(183).await, 3);
    // The accepted one stays, and the open one.
    assert_eq!(left(185).await, 2);
    // One that nobody answered ended when it expired. More of them than one
    // batch removes.
    site.run(&[
        "UPDATE collaborations.requests SET expires_at = now() - interval '185 days' WHERE state = 0",
        "INSERT INTO collaborations.requests (id, sender, recipient, client_key, title, brief, expires_at)
         SELECT key, sender, recipient, key, title, brief, expires_at FROM collaborations.requests,
             (SELECT decode(lpad(to_hex(n), 32, '0'), 'hex') AS key FROM generate_series(1, 500) n) k
         WHERE state = 0",
    ])
    .await;
    assert_eq!(left(185).await, 1);
}
