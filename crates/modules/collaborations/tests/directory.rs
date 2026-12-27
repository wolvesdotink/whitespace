//! The directory of people who are open to work together, over HTTP.

use crate::common;

use axum::http::StatusCode;
use common::{Site, TestBlockCheck, TestGraph, TestStanding, account, hex};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::AppState;

fn words() -> Value {
    json!({"topics": ["music", "film"], "languages": ["de", "en"], "work": "both"})
}

/// What `seed` reads of their own part.
async fn own(site: &Site, seed: u8) -> Value {
    let reply = site.ask("GET", account(seed), "/directory/entry").await;
    reply.assert_status(StatusCode::OK).clone()
}

#[sqlx::test(migrations = false)]
async fn only_who_joins_stands_in_it_and_says_what(pool: PgPool) {
    let site = Site::start(pool, 2).await;
    site.set_band(1, 2).await;
    // The band shows before the choice.
    let before = json!({"entry": null, "band": "from_10000"});
    assert_eq!(own(&site, 1).await, before);
    let joined = json!({"entry": words(), "band": "from_10000"});
    let reply = site.join(1, words()).await;
    assert_eq!(*reply.assert_status(StatusCode::OK), joined);
    assert_eq!(own(&site, 1).await, joined);
    assert_eq!(own(&site, 2).await["entry"], Value::Null);

    for (name, value) in [
        ("topics", json!([])),
        ("topics", json!(["film", "film"])),
        ("topics", json!(["film", "music", "art", "food"])),
        ("topics", json!(["friends"])),
        ("languages", json!([])),
        ("languages", json!(["de", "en", "fr", "it", "es", "pl"])),
        ("languages", json!(["de", "de"])),
        ("languages", json!(["DE"])),
        ("languages", json!(["de-AT"])),
        ("work", json!("any")),
    ] {
        let mut odd = words();
        odd[name] = value;
        let reply = site.join(1, odd).await;
        reply.assert_refused(StatusCode::BAD_REQUEST, "malformed");
    }
    // It lists people, so nobody joins for an organisation.
    let path = format!("/directory/entry?organisation={}", "0a".repeat(16));
    let reply = site.tell("PUT", account(1), &path, words()).await;
    reply.assert_refused(StatusCode::BAD_REQUEST, "malformed");
    assert_eq!(own(&site, 1).await, joined);

    for _ in 0..2 {
        let reply = site.ask("DELETE", account(1), "/directory/entry").await;
        reply.assert_status(StatusCode::NO_CONTENT);
        assert_eq!(own(&site, 1).await, before);
    }
}

#[sqlx::test(migrations = false)]
async fn a_band_changes_with_the_month_and_at_no_other_time(pool: PgPool) {
    let site = Site::start(pool, 2).await;
    let state = AppState::new(site.pool.clone()).with_follow_graph(TestGraph);
    let round = async || ws_collaborations::take_bands(&state).await.unwrap();
    for seed in [1, 2] {
        site.join(seed, words()).await.assert_status(StatusCode::OK);
        site.set_band(seed, 3).await;
    }
    let mut changed = words();
    changed["work"] = json!("unpaid");
    let reply = site.join(1, changed.clone()).await;
    let old = json!({"entry": changed, "band": "under_1000"});
    assert_eq!(*reply.assert_status(StatusCode::OK), old);
    round().await;
    assert_eq!(own(&site, 1).await, old);

    // The month of the first one ends.
    site.run(&[
        "UPDATE collaborations.directory SET band_month = band_month - interval '1 month'
         WHERE account = decode(repeat('01', 16), 'hex')",
    ])
    .await;
    assert_eq!(own(&site, 1).await, old);
    round().await;
    assert_eq!(own(&site, 1).await["band"], "from_100000");
    assert_eq!(own(&site, 2).await["band"], "under_1000");
    site.set_band(1, 4).await;
    round().await;
    assert_eq!(own(&site, 1).await["band"], "from_100000");
}

/// The seeds of whom `reader` finds with `query`, in the order of the list.
async fn found(site: &Site, reader: u8, query: &str) -> Vec<u8> {
    let path = format!("/directory?{query}");
    let reply = site.ask("GET", account(reader), &path).await;
    let ids = reply.column("people", "account").into_iter();
    ids.map(|id| u8::from_str_radix(&id[..2], 16).unwrap())
        .collect()
}

fn sorted(mut seeds: Vec<u8>) -> Vec<u8> {
    seeds.sort_unstable();
    seeds
}

/// Ends the day of every cursor so far, and with it the order of `day`.
fn a_day_before(cursor: &str) -> String {
    let (at, place) = cursor.split_once(':').unwrap();
    let micros: i64 = at[1..].parse().unwrap();
    format!("d{}:{place}", micros - 86_400_000_000)
}

#[sqlx::test(migrations = false)]
async fn the_list_finds_people_by_what_they_say(pool: PgPool) {
    let site = Site::start(pool, 5).await;
    site.set_band(3, 1).await;
    for (seed, topic, language, work) in [
        (1, "music", "de", "paid"),
        (2, "film", "de", "unpaid"),
        (3, "film", "en", "both"),
    ] {
        let words = json!({"topics": ["art", topic], "languages": ["fr", language], "work": work});
        site.join(seed, words).await.assert_status(StatusCode::OK);
    }
    for (query, seeds) in [
        ("", &[1, 2, 3][..]),
        ("topic=film", &[2, 3]),
        ("language=de", &[1, 2]),
        ("work=paid", &[1, 3]),
        ("work=unpaid", &[2, 3]),
        ("band=from_1000", &[3]),
        ("band=under_1000&language=de&topic=film&work=unpaid", &[2]),
        ("topic=sport", &[]),
    ] {
        assert_eq!(sorted(found(&site, 4, query).await), seeds, "{query}");
    }
    let one = site
        .ask("GET", account(4), "/directory?band=from_1000")
        .await;
    let person = json!({"account": hex(account(3).as_bytes()), "topics": ["art", "film"],
                        "languages": ["fr", "en"], "work": "both", "band": "from_1000",
                        "reachable": true});
    assert_eq!(one.body, json!({"people": [person], "next_cursor": null}));
    for odd in [
        "topic=friends",
        "language=DE",
        "work=both",
        "band=2000",
        "topic=film&topic=film",
        "order=band",
    ] {
        let reply = site
            .ask("GET", account(4), &format!("/directory?{odd}"))
            .await;
        reply.assert_refused(StatusCode::BAD_REQUEST, "malformed");
    }
}

#[sqlx::test(migrations = false)]
async fn the_order_is_the_same_for_everybody_and_another_each_day(pool: PgPool) {
    let site = Site::start(pool, 9).await;
    for seed in 1..=8 {
        site.join(seed, words()).await.assert_status(StatusCode::OK);
    }
    let today = found(&site, 1, "").await;
    assert_eq!(found(&site, 9, "").await, today);
    let pages = site
        .follow(account(9), "/directory", "people", "account")
        .await;
    let seed = |id: &String| u8::from_str_radix(&id[..2], 16).unwrap();
    assert_eq!(pages.iter().map(seed).collect::<Vec<_>>(), today);

    // Whoever began yesterday reads on in the order of yesterday, and no
    // later.
    let first = site.ask("GET", account(9), "/directory?limit=1").await;
    let start = format!("d{}:{}", "0", "0".repeat(32));
    let day = first.body["next_cursor"].as_str().unwrap();
    let day = day.split_once(':').unwrap().0;
    let start = start.replace("d0", day);
    let yesterday = a_day_before(&start);
    let before = found(&site, 9, &format!("cursor={yesterday}")).await;
    assert_ne!(before, today);
    assert_eq!(sorted(before), sorted(today));
    let older = format!("/directory?cursor={}", a_day_before(&yesterday));
    let reply = site.ask("GET", account(9), &older).await;
    reply.assert_refused(StatusCode::BAD_REQUEST, "invalid_cursor");
}

#[sqlx::test(migrations = false)]
async fn the_list_leaves_out_who_is_not_to_be_found(pool: PgPool) {
    let site = Site::start(pool, 9).await;
    for seed in 1..=9 {
        site.join(seed, words()).await.assert_status(StatusCode::OK);
    }
    TestBlockCheck::block(&site.pool, account(1), account(2)).await;
    TestBlockCheck::block(&site.pool, account(3), account(1)).await;
    TestStanding::close(&site.pool, account(4)).await;
    // At once, before the handler ran.
    TestStanding::delete(&site.pool, account(5)).await;
    site.take_from(8, "nobody").await;
    // The page of seed 9 is withheld. No page is short for who is missing.
    let mut one = site
        .follow(account(1), "/directory", "people", "account")
        .await;
    one.sort_unstable();
    let left = [1, 6, 7].map(|seed| hex(account(seed).as_bytes()));
    assert_eq!(one, left);
    assert_eq!(sorted(found(&site, 6, "").await), [1, 2, 3, 6, 7]);
}

#[sqlx::test(migrations = false)]
async fn the_list_says_whom_the_reader_may_ask(pool: PgPool) {
    let site = Site::start(pool, 5).await;
    for (seed, from) in [
        (2, "following"),
        (3, "verified_organisations"),
        (4, "everyone"),
    ] {
        site.join(seed, words()).await.assert_status(StatusCode::OK);
        site.take_from(seed, from).await;
    }
    site.join(1, words()).await.assert_status(StatusCode::OK);
    // The person of seed 2 follows that of seed 1, and not that of seed 5.
    for (reader, may_ask) in [(1, &[2, 4][..]), (5, &[1, 4])] {
        let list = site.ask("GET", account(reader), "/directory").await;
        let people = list.body["people"].as_array().unwrap();
        let mut said = Vec::new();
        for seed in 1..=4 {
            let id = json!(hex(account(seed).as_bytes()));
            let person = people.iter().find(|person| person["account"] == id);
            if person.unwrap()["reachable"].as_bool().unwrap() {
                said.push(seed);
            }
            assert_eq!(said.contains(&seed), site.reaches(reader, seed).await);
        }
        assert_eq!(said, may_ask, "{reader}");
    }
}
