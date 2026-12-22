//! What a caller of the projects routes sees, and what an erased
//! account leaves behind.

mod common;

use axum::body::Body;
use axum::http::StatusCode;
use common::{Site, TestStanding, account, hex, parse_hex_id};
use sqlx::PgPool;

fn key(seed: u8) -> String {
    hex(&[seed; 16])
}

#[sqlx::test]
async fn creating_makes_the_caller_the_owner(pool: PgPool) {
    let site = Site::start(pool).await;
    let alice = account(1);
    let reply = site.create(alice, "Alpha", "A project", &key(1)).await;
    let body = reply.assert_status(StatusCode::CREATED);
    assert_eq!(body["name"], "Alpha");
    assert_eq!(body["description"], "A project");
    assert_eq!(body["is_private"], true);
    assert_eq!(body["role"], "owner");
    assert!(body["id"].as_str().is_some_and(|id| id.len() == 32));
    assert!(reply.header("location").is_some());
    assert_eq!(reply.header("cache-control"), Some("no-store"));
}

#[sqlx::test]
async fn a_repeat_with_the_same_key_returns_the_existing_project(pool: PgPool) {
    let site = Site::start(pool).await;
    let alice = account(1);
    let first = site.create(alice, "Alpha", "A project", &key(1)).await;
    let body = first.assert_status(StatusCode::CREATED);
    let first_id = body["id"].as_str().unwrap().to_owned();
    let first_created_at = body["created_at"].as_i64().unwrap();
    assert!(first_created_at > 0);
    let second = site
        .create(alice, "Other name", "Other desc", &key(1))
        .await;
    let body = second.assert_status(StatusCode::OK);
    assert_eq!(body["id"], first_id);
    assert_eq!(body["name"], "Alpha");
    assert_eq!(body["created_at"].as_i64().unwrap(), first_created_at);
    assert_eq!(site.project_count().await, 1);
}

#[sqlx::test]
async fn a_non_member_and_a_missing_id_get_the_same_response(pool: PgPool) {
    let site = Site::start(pool).await;
    let alice = account(1);
    let bob = account(2);
    let reply = site.create(alice, "Alpha", "A project", &key(1)).await;
    let proj_id = reply.body["id"].as_str().unwrap().to_owned();

    // The owner reads the project.
    let owner_read = site.get_one(alice, &proj_id).await;
    let body = owner_read.assert_status(StatusCode::OK);
    assert_eq!(body["id"], proj_id);
    assert_eq!(body["name"], "Alpha");
    assert_eq!(body["description"], "A project");
    assert!(body["created_at"].as_i64().is_some());
    assert_eq!(body["is_private"], true);
    assert_eq!(body["role"], "owner");
    assert_eq!(owner_read.header("cache-control"), Some("no-store"));

    // A non-member and a missing id get the same 404.
    let non_member = site.get_one(bob, &proj_id).await;
    non_member.assert_refused(StatusCode::NOT_FOUND, "not_found");
    let missing = site.get_one(alice, &hex(&[0xff; 16])).await;
    missing.assert_refused(StatusCode::NOT_FOUND, "not_found");
    assert_eq!(non_member.status, missing.status);
    assert_eq!(non_member.body, missing.body);
    assert_eq!(non_member.headers, missing.headers);
}

#[sqlx::test]
async fn the_list_holds_exactly_the_callers_projects(pool: PgPool) {
    let site = Site::start(pool).await;
    let alice = account(1);
    let bob = account(2);
    site.create(alice, "Proj A", "", &key(1)).await;
    site.create(alice, "Proj B", "", &key(2)).await;
    site.create(bob, "Proj C", "", &key(3)).await;
    let alice_list = site.list_mine(alice, "").await;
    let page = alice_list.assert_status(StatusCode::OK);
    let projs = page["projects"].as_array().unwrap();
    assert_eq!(projs.len(), 2);
    let names: Vec<&str> = projs.iter().map(|p| p["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"Proj A"));
    assert!(names.contains(&"Proj B"));
    let bob_list = site.list_mine(bob, "").await;
    let page = bob_list.assert_status(StatusCode::OK);
    let projs = page["projects"].as_array().unwrap();
    assert_eq!(projs.len(), 1);
    assert_eq!(projs[0]["name"], "Proj C");
}

#[sqlx::test]
async fn the_ownership_limit_is_enforced(pool: PgPool) {
    let site = Site::start(pool).await;
    let alice = account(1);
    for i in 0..25u8 {
        let reply = site.create(alice, &format!("Proj {i}"), "", &key(i)).await;
        reply.assert_status(StatusCode::CREATED);
    }
    let over = site.create(alice, "One too many", "", &key(99)).await;
    over.assert_refused(StatusCode::CONFLICT, "project_limit_reached");

    // A repeat with a used key returns the stored project, not the limit error.
    let repeat = site.create(alice, "Other name", "", &key(0)).await;
    let body = repeat.assert_status(StatusCode::OK);
    assert_eq!(body["name"], "Proj 0");
}

#[sqlx::test]
async fn deleting_the_owner_removes_the_project(pool: PgPool) {
    let site = Site::start(pool).await;
    let alice = account(1);
    let bob = account(2);
    TestStanding::add(&site.pool, alice).await;
    let reply = site.create(alice, "Alpha", "A project", &key(1)).await;
    let proj_id_str = reply.body["id"].as_str().unwrap();
    let proj_id = parse_hex_id(proj_id_str);

    // A second project where another member keeps it alive.
    let reply2 = site.create(alice, "Beta", "Shared", &key(2)).await;
    let proj2_str = reply2.body["id"].as_str().unwrap();
    let proj2_id = parse_hex_id(proj2_str);
    site.insert_member(&proj2_id, bob, 0).await;

    assert_eq!(site.project_count().await, 2);
    assert_eq!(site.creation_key_count(alice).await, 2);

    TestStanding::delete(&site.pool, alice).await;
    site.run_outbox().await;

    // Alpha (sole member) is gone; Beta (bob remains) survives.
    assert_eq!(site.project_count().await, 1);
    assert_eq!(site.membership_count(alice).await, 0);
    assert_eq!(site.creation_key_count(alice).await, 0);

    // The deleted account gets 410 on each route.
    let get_one = site.get_one(alice, &hex(&proj_id)).await;
    get_one.assert_refused(StatusCode::GONE, "account_deleted");
    let list = site.list_mine(alice, "").await;
    list.assert_refused(StatusCode::GONE, "account_deleted");
    let create = site.create(alice, "New", "", &key(99)).await;
    create.assert_refused(StatusCode::GONE, "account_deleted");
}

#[sqlx::test]
async fn the_export_holds_the_memberships(pool: PgPool) {
    let site = Site::start(pool).await;
    let alice = account(1);
    TestStanding::add(&site.pool, alice).await;
    site.create(alice, "Alpha", "", &key(1)).await;
    site.create(alice, "Beta", "", &key(2)).await;
    let records = site.export(alice).await;
    assert_eq!(records.len(), 2);
    for record in &records {
        assert_eq!(record["kind"], "membership");
        assert_eq!(record["data"]["role"], "owner");
        assert!(record["data"]["project"].as_str().is_some());
        assert!(record["data"]["name"].as_str().is_some());
    }
}

#[sqlx::test]
async fn a_get_with_a_body_is_refused(pool: PgPool) {
    let site = Site::start(pool).await;
    let alice = account(1);
    let get_one = site
        .call(
            "GET",
            &format!("/projects/{}", hex(&[0xaa; 16])),
            Some(alice),
            Body::from(b"x".to_vec()),
        )
        .await;
    assert_eq!(get_one.status, StatusCode::PAYLOAD_TOO_LARGE);
    let get_list = site
        .call("GET", "/projects", Some(alice), Body::from(b"x".to_vec()))
        .await;
    assert_eq!(get_list.status, StatusCode::PAYLOAD_TOO_LARGE);
}
