//! The drafts that the members of an organisation share: who reads and writes
//! them, two people at once, and when they end. Their photos and a publication are
//! in `bins/ws-api/tests/shared_drafts.rs`.

use crate::common;

use axum::http::StatusCode;
use common::{Reply, Site, account, hex};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::{AppState, VoicesOpen};
use ws_organisations::{Organisations, forget_old_drafts};

async fn start(pool: PgPool) -> Site {
    let open = |state: AppState| state.with_extension(VoicesOpen);
    Site::with_state(pool, Organisations::new(), open).await
}

fn content(text: &str) -> Value {
    let photos: [Value; 0] = [];
    json!({
        "text": text, "language": "en", "paid_partnership": false, "photos": photos,
        "recording": null, "manifest": null,
    })
}

/// The path of the draft that the app gave the id `key`.
fn draft(org: &str, key: u8) -> String {
    format!("/{org}/drafts/{}", hex(&[key; 16]))
}

/// `caller` saves `text` as the draft `key` in place of the version `replaces`.
async fn save(
    site: &Site,
    caller: u8,
    org: &str,
    key: u8,
    replaces: Option<u32>,
    text: &str,
) -> Reply {
    let mut body = json!({"content": content(text)});
    if let Some(version) = replaces {
        body["replaces"] = json!(version);
    }
    let path = draft(org, key);
    site.tell("PUT", account(caller), &path, body).await
}

/// Who saved the draft `key` last, as `caller` reads it in the list and alone.
async fn saved_by(site: &Site, caller: u8, org: &str, key: u8) -> Value {
    let alone = site.ask("GET", account(caller), &draft(org, key)).await;
    let alone = alone.assert_status(StatusCode::OK)["saved_by"].clone();
    let list = site
        .ask("GET", account(caller), &format!("/{org}/drafts"))
        .await;
    let id = hex(&[key; 16]);
    let drafts = list.assert_status(StatusCode::OK)["drafts"]
        .as_array()
        .unwrap();
    let entry = drafts
        .iter()
        .find(|entry| entry["id"] == json!(id))
        .unwrap();
    assert_eq!(entry["saved_by"], alone);
    alone
}

#[sqlx::test]
async fn every_member_reads_a_draft_and_only_editors_and_above_change_it(pool: PgPool) {
    let site = start(pool).await;
    let org = site.org_of(1).await;
    for (seed, role) in [(2, 2), (3, 1), (4, 0)] {
        site.join(&org, seed, role).await;
    }
    site.person(5).await;
    let list = format!("/{org}/drafts");
    let name = |seed| json!(hex(account(seed).as_bytes()));

    let not_found = StatusCode::NOT_FOUND;
    let forbidden = StatusCode::FORBIDDEN;
    save(&site, 4, &org, 9, None, "Mine")
        .await
        .assert_refused(forbidden, "forbidden");
    save(&site, 5, &org, 9, None, "Mine")
        .await
        .assert_refused(not_found, "not_found");
    let new = save(&site, 3, &org, 9, None, "We open on Friday.").await;
    assert_eq!(new.assert_status(StatusCode::CREATED)["version"], 1);
    for seed in 1..5 {
        let read = site.ask("GET", account(seed), &draft(&org, 9)).await;
        let read = read.assert_status(StatusCode::OK);
        assert_eq!(read["content"], content("We open on Friday."), "{seed}");
        assert_eq!(saved_by(&site, seed, &org, 9).await, name(3), "{seed}");
    }
    let version = format!("{}?version=1", draft(&org, 9));
    for (path, method) in [
        (&list, "GET"),
        (&draft(&org, 9), "GET"),
        (&version, "DELETE"),
    ] {
        let refused = site.ask(method, account(5), path).await;
        refused.assert_refused(not_found, "not_found");
    }
    let refused = site.ask("DELETE", account(4), &version).await;
    refused.assert_refused(forbidden, "forbidden");

    // Someone who hides the membership is known to owners and admins alone.
    let hide = json!({"hidden": true});
    let membership = format!("/{org}/membership");
    let hidden = site.tell("PUT", account(3), &membership, hide).await;
    assert!(hidden.status.is_success());
    for (reader, name) in [(1, name(3)), (2, name(3)), (3, name(3)), (4, Value::Null)] {
        assert_eq!(saved_by(&site, reader, &org, 9).await, name, "{reader}");
    }
    // Whoever is no editor any more writes nothing, and whoever leaves takes the
    // name along. The draft stays.
    site.set_role(1, &org, 3, "member")
        .await
        .assert_status(StatusCode::OK);
    let late = save(&site, 3, &org, 9, Some(1), "Late").await;
    late.assert_refused(forbidden, "forbidden");
    let left = site.ask("POST", account(3), &format!("/{org}/leave")).await;
    assert!(left.status.is_success());
    assert_eq!(saved_by(&site, 1, &org, 9).await, Value::Null);
    let gone = site.ask("DELETE", account(2), &version).await;
    gone.assert_status(StatusCode::NO_CONTENT);
    let read = site.ask("GET", account(1), &draft(&org, 9)).await;
    read.assert_refused(not_found, "draft_not_found");
}

#[sqlx::test]
async fn nobody_writes_over_or_deletes_a_version_they_did_not_read(pool: PgPool) {
    let site = start(pool).await;
    let org = site.org_of(1).await;
    site.join(&org, 2, 1).await;
    save(&site, 1, &org, 9, None, "One")
        .await
        .assert_status(StatusCode::CREATED);
    let saved = save(&site, 1, &org, 9, Some(1), "Two").await;
    assert_eq!(saved.assert_status(StatusCode::OK)["version"], 2);

    let conflict = StatusCode::CONFLICT;
    for late in [None, Some(1), Some(3)] {
        let refused = save(&site, 2, &org, 9, late, "Three").await;
        refused.assert_refused(conflict, "draft_changed");
    }
    let old = format!("{}?version=1", draft(&org, 9));
    let refused = site.ask("DELETE", account(2), &old).await;
    refused.assert_refused(conflict, "draft_changed");
    // The answer to the save of version 2 was lost.
    let again = save(&site, 1, &org, 9, Some(1), "Two").await;
    assert_eq!(again.assert_status(StatusCode::OK)["version"], 2);
    let read = site.ask("GET", account(2), &draft(&org, 9)).await;
    assert_eq!(read.body["content"], content("Two"));

    let version = format!("{}?version=2", draft(&org, 9));
    for _ in 0..2 {
        let deleted = site.ask("DELETE", account(2), &version).await;
        deleted.assert_status(StatusCode::NO_CONTENT);
    }
    let late = save(&site, 1, &org, 9, Some(2), "Four").await;
    late.assert_refused(StatusCode::NOT_FOUND, "draft_not_found");
}

#[sqlx::test]
async fn an_organisation_has_50_drafts_that_end_184_days_after_their_last_save(pool: PgPool) {
    let site = start(pool).await;
    let org = site.org_of(1).await;
    for key in 0..50 {
        let saved = save(&site, 1, &org, key, None, "Draft").await;
        saved.assert_status(StatusCode::CREATED);
    }
    let full = save(&site, 1, &org, 50, None, "Draft").await;
    full.assert_refused(StatusCode::CONFLICT, "draft_limit_reached");
    let again = save(&site, 1, &org, 0, Some(1), "Draft").await;
    let again = again.assert_status(StatusCode::OK);
    let days = again["ends_at"].as_i64().unwrap() - again["saved_at"].as_i64().unwrap();
    assert_eq!(days, 184 * 86_400);

    site.run(&["UPDATE organisations.drafts SET saved_at = saved_at - interval '183 days'"])
        .await;
    save(&site, 1, &org, 0, Some(2), "Draft")
        .await
        .assert_status(StatusCode::OK);
    let state = AppState::new(site.pool.clone());
    forget_old_drafts(&state).await.unwrap();
    assert_eq!(
        site.count("SELECT count(*) FROM organisations.drafts")
            .await,
        50
    );
    site.run(&["UPDATE organisations.drafts SET saved_at = saved_at - interval '1 day'"])
        .await;
    forget_old_drafts(&state).await.unwrap();
    assert_eq!(
        site.count("SELECT count(*) FROM organisations.drafts")
            .await,
        1
    );
}

#[sqlx::test]
async fn a_draft_holds_what_a_post_could_show(pool: PgPool) {
    let site = start(pool).await;
    let org = site.org_of(1).await;
    let long = "a".repeat(5001);
    for text in ["", " ", "Bell\u{7}", "e\u{301}", &long] {
        let refused = save(&site, 1, &org, 9, None, text).await;
        refused.assert_refused(StatusCode::BAD_REQUEST, "invalid_draft");
    }
    save(&site, 1, &org, 9, None, &long[1..])
        .await
        .assert_status(StatusCode::CREATED);

    let photo = json!({"original": "1e20".to_owned() + &"0".repeat(62), "aspect_ratio": 1,
        "alt_text": ""});
    let mut unlisted = content("A photo that no upload list names");
    unlisted["photos"] = json!([photo]);
    let mut unknown = content("Text");
    unknown["language"] = json!("?");
    for bad in [unlisted, unknown] {
        let body = json!({"content": bad});
        let refused = site.tell("PUT", account(1), &draft(&org, 8), body).await;
        refused.assert_refused(StatusCode::BAD_REQUEST, "invalid_draft");
    }
}

#[sqlx::test]
async fn an_export_holds_the_drafts_of_an_organisation_and_what_a_person_saved(pool: PgPool) {
    let site = start(pool).await;
    let org = site.org_of(1).await;
    site.join(&org, 2, 1).await;
    save(&site, 2, &org, 9, None, "We open on Friday.")
        .await
        .assert_status(StatusCode::CREATED);
    let drafts = |export: Vec<Value>, kind: &str| {
        let of_kind = |record: &Value| record["kind"] == json!(kind);
        let found: Vec<Value> = export.into_iter().filter(of_kind).collect();
        assert_eq!(found.len(), 1, "{kind}: {found:?}");
        found[0].clone()
    };
    let organisation = ws_core::parse_hex(org.as_bytes()).unwrap();
    let organisation = ws_protocol::AccountId::from_bytes(organisation);
    let whole = drafts(site.export(organisation).await, "draft");
    assert_eq!(whole["data"]["content"], content("We open on Friday."));
    let saver = hex(account(2).as_bytes());
    assert_eq!(whole["data"]["saved_by"], json!(saver));
    let own = drafts(site.export(account(2)).await, "saved_draft");
    assert_eq!(own["data"]["draft"], json!(hex(&[9; 16])));
    assert!(!own.to_string().contains("Friday"));

    // Its data goes only once the worker comes to it.
    common::TestStanding::delete(&site.pool, account(2)).await;
    let whole = drafts(site.export(organisation).await, "draft");
    assert_eq!(whole["data"]["saved_by"], Value::Null);
    site.run_outbox().await;
    assert_eq!(saved_by(&site, 1, &org, 9).await, Value::Null);
}
