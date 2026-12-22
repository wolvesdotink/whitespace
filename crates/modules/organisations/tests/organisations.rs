//! Tests for creating, reading and listing organisations, the ownership
//! limit, idempotent creation, privacy, account deletion and the export.

mod common;

use axum::http::StatusCode;
use common::{Site, TestStanding, account, hex};
use sqlx::PgPool;

/// A creation key: 32 hex digits.
fn key(seed: u8) -> String {
    hex(&[seed; 16])
}

#[sqlx::test]
async fn creating_makes_the_caller_the_owner(pool: PgPool) {
    let site = Site::start(pool).await;
    let alice = account(1);
    let reply = site.create(alice, "Acme", "A company", &key(1)).await;
    let body = reply.assert_status(StatusCode::CREATED);
    assert_eq!(body["name"], "Acme");
    assert_eq!(body["description"], "A company");
    assert_eq!(body["verified"], false);
    assert_eq!(body["role"], "owner");
    assert!(body["id"].as_str().is_some_and(|id| id.len() == 32));
    assert!(reply.header("location").is_some());
    assert_eq!(reply.header("cache-control"), Some("no-store"));
}

#[sqlx::test]
async fn a_repeat_with_the_same_key_returns_the_existing_organisation(pool: PgPool) {
    let site = Site::start(pool).await;
    let alice = account(1);
    let first = site.create(alice, "Acme", "A company", &key(1)).await;
    first.assert_status(StatusCode::CREATED);
    let first_id = first.body["id"].as_str().unwrap().to_owned();

    let second = site
        .create(alice, "Other name", "Other desc", &key(1))
        .await;
    second.assert_status(StatusCode::OK);
    assert_eq!(second.body["id"], first_id);
    assert_eq!(second.body["name"], "Acme");

    assert_eq!(site.org_count().await, 1);
}

#[sqlx::test]
async fn a_non_member_and_a_missing_id_get_the_same_404(pool: PgPool) {
    let site = Site::start(pool).await;
    let alice = account(1);
    let bob = account(2);

    let reply = site.create(alice, "Acme", "A company", &key(1)).await;
    let org_id = reply.body["id"].as_str().unwrap().to_owned();

    let non_member = site.get_one(bob, &org_id).await;
    non_member.assert_refused(StatusCode::NOT_FOUND, "not_found");

    let missing = site.get_one(alice, &hex(&[0xff; 16])).await;
    missing.assert_refused(StatusCode::NOT_FOUND, "not_found");

    assert_eq!(non_member.status, missing.status);
    assert_eq!(non_member.body["code"], missing.body["code"]);
    assert_eq!(
        non_member.header("content-type"),
        missing.header("content-type")
    );
}

#[sqlx::test]
async fn a_member_reads_its_organisation(pool: PgPool) {
    let site = Site::start(pool).await;
    let alice = account(1);
    let reply = site.create(alice, "Acme", "A company", &key(1)).await;
    let org_id = reply.body["id"].as_str().unwrap().to_owned();

    let read = site.get_one(alice, &org_id).await;
    let body = read.assert_status(StatusCode::OK);
    assert_eq!(body["name"], "Acme");
    assert_eq!(body["description"], "A company");
    assert_eq!(body["verified"], false);
    assert_eq!(body["role"], "owner");
    assert!(body["created_at"].as_i64().is_some());
}

#[sqlx::test]
async fn the_list_holds_exactly_the_callers_organisations(pool: PgPool) {
    let site = Site::start(pool).await;
    let alice = account(1);
    let bob = account(2);

    site.create(alice, "Org A", "", &key(1)).await;
    site.create(alice, "Org B", "", &key(2)).await;
    site.create(bob, "Org C", "", &key(3)).await;

    let alice_list = site.list_mine(alice, "").await;
    let page = alice_list.assert_status(StatusCode::OK);
    let orgs = page["organisations"].as_array().unwrap();
    assert_eq!(orgs.len(), 2);
    let names: Vec<&str> = orgs.iter().map(|o| o["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"Org A"));
    assert!(names.contains(&"Org B"));

    let bob_list = site.list_mine(bob, "").await;
    let page = bob_list.assert_status(StatusCode::OK);
    let orgs = page["organisations"].as_array().unwrap();
    assert_eq!(orgs.len(), 1);
    assert_eq!(orgs[0]["name"], "Org C");
}

#[sqlx::test]
async fn the_ownership_limit_is_enforced(pool: PgPool) {
    let site = Site::start(pool).await;
    let alice = account(1);

    for i in 0..10u8 {
        let reply = site.create(alice, &format!("Org {i}"), "", &key(i)).await;
        reply.assert_status(StatusCode::CREATED);
    }
    let over = site.create(alice, "One too many", "", &key(99)).await;
    over.assert_refused(StatusCode::CONFLICT, "organisation_limit_reached");
}

#[sqlx::test]
async fn deleting_the_last_owner_closes_the_organisation(pool: PgPool) {
    let site = Site::start(pool).await;
    let alice = account(1);
    TestStanding::add(&site.pool, alice).await;

    site.create(alice, "Acme", "A company", &key(1)).await;
    assert_eq!(site.org_count().await, 1);

    TestStanding::delete(&site.pool, alice).await;
    site.run_outbox().await;

    assert_eq!(site.org_count().await, 0);
    assert_eq!(site.membership_count(alice).await, 0);
}

#[sqlx::test]
async fn the_export_holds_the_memberships(pool: PgPool) {
    let site = Site::start(pool).await;
    let alice = account(1);
    TestStanding::add(&site.pool, alice).await;

    site.create(alice, "Acme", "", &key(1)).await;
    site.create(alice, "Beta", "", &key(2)).await;

    let records = site.export(alice).await;
    assert_eq!(records.len(), 2);
    for record in &records {
        assert_eq!(record["kind"], "membership");
        assert_eq!(record["data"]["role"], "owner");
        assert!(record["data"]["organisation"].as_str().is_some());
        assert!(record["data"]["name"].as_str().is_some());
    }
}
