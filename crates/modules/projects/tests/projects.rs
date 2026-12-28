//! What a caller of the projects routes sees of its projects, and what an
//! erased account leaves behind.

use crate::common;

use axum::body::Body;
use axum::http::StatusCode;
use common::{Site, TestStanding, account, hex};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::{ProjectFounder, ProjectFounding};
use ws_projects::PlaceRecords;

#[sqlx::test]
async fn a_creator_owns_the_project_and_a_repeat_returns_it(pool: PgPool) {
    let site = Site::start(pool).await;
    let alice = account(1);
    let first = site.create(alice, "Alpha", "A project", 1).await;
    let body = first.assert_status(StatusCode::CREATED);
    let id = body["id"].as_str().unwrap();
    let created_at = body["created_at"].as_i64().unwrap();
    assert!(created_at > 0);
    assert_eq!(
        body,
        &json!({
            "id": id,
            "name": "Alpha",
            "description": "A project",
            "created_at": created_at,
            "is_private": true,
            "public_at": null,
            "public_is_final": false,
            "public_with_part": false,
            "part_from": null,
            "archived_at": null,
            "role": "owner",
            "owner": {"account": hex(alice.as_bytes()), "kind": "person"},
        })
    );
    let path = format!("/projects/{id}");
    assert_eq!(first.header("location"), Some(path.as_str()));
    assert_eq!(first.header("cache-control"), Some("no-store"));

    let repeat = site.create(alice, "Other name", "Other text", 1).await;
    assert_eq!(repeat.assert_status(StatusCode::OK), body);
    let read = site.ask("GET", alice, &format!("/{id}")).await;
    assert_eq!(read.assert_status(StatusCode::OK), body);
}

/// The answer to a creation can arrive late or never, also after the
/// project came and went.
#[sqlx::test]
async fn a_repeat_makes_no_second_project_after_the_first_is_gone(pool: PgPool) {
    let site = Site::start(pool).await;
    let alice = account(1);
    let first = site.create(alice, "Alpha", "", 1).await;
    let body = first.assert_status(StatusCode::CREATED);
    let id = body["id"].as_str().unwrap();
    for route in ["archive", "leave"] {
        let reply = site.ask("POST", alice, &format!("/{id}/{route}")).await;
        assert_eq!(reply.status, StatusCode::NO_CONTENT, "{route}");
    }
    let repeat = site.create(alice, "Alpha", "", 1).await;
    repeat.assert_refused(StatusCode::NOT_FOUND, "not_found");
}

/// Who may, what the rules of a new project refuse, and that nobody replaces
/// words they did not read.
#[sqlx::test]
async fn the_owner_or_an_admin_replaces_the_words_they_read(pool: PgPool) {
    let site = Site::start(pool).await;
    let project = site.project_of(1).await;
    site.join(&project, 2, 1).await;
    site.join(&project, 3, 0).await;
    // The cases run one after the other on the same project.
    for (label, caller, name, about, status, code) in [
        ("a contributor", 3, "Beta", "", 403, "forbidden"),
        ("no name", 1, " ", "", 400, "name_too_short"),
        (
            "too many lines",
            1,
            "Beta",
            "a\n\n\n\n\n\nb",
            400,
            "too_many_line_breaks",
        ),
        ("an admin", 2, "Beta", "Boats", 200, ""),
        ("the same after a lost answer", 2, "Beta", "Boats", 200, ""),
        ("other words since", 1, "Gamma", "", 409, "words_changed"),
        ("the owner", 1, "Beta", "Boats", 200, ""),
    ] {
        let reply = site.set_words(caller, &project, name, about).await;
        assert_eq!(reply.status.as_u16(), status, "{label}: {:#}", reply.body);
        assert!(
            code.is_empty() || reply.body["code"] == code,
            "{label}: {:#}",
            reply.body
        );
    }
    let stored = site.ask("GET", account(3), &format!("/{project}")).await;
    assert_eq!(stored.body["name"], "Beta");
    assert_eq!(stored.body["description"], "Boats");

    // The links are words too, and stay when a body has none.
    let page = format!("/{project}");
    let put = |links: Value, old: Value| {
        let mut body = json!({"name": "Beta", "description": "Boats", "links": links});
        body["replaces"] = json!({"name": "Beta", "description": "Boats", "links": old});
        site.tell("PUT", account(1), &page, body)
    };
    let shop = json!(["https://example.org/shop"]);
    let linked = put(json!(["https://Example.org/shop"]), json!([])).await;
    assert_eq!(linked.assert_status(StatusCode::OK)["links"], shop);
    let unnamed = site.set_words(1, &project, "Beta", "Boats").await;
    assert_eq!(unnamed.assert_status(StatusCode::OK)["links"], shop);
    let late = put(json!([]), json!([])).await;
    late.assert_refused(StatusCode::CONFLICT, "words_changed");
    let refused = put(json!(["http://example.org"]), shop).await;
    refused.assert_refused(StatusCode::BAD_REQUEST, "invalid_links");
}

#[sqlx::test]
async fn the_list_holds_exactly_the_callers_projects(pool: PgPool) {
    let site = Site::start(pool).await;
    for (seed, name, key) in [(1, "A", 1), (1, "B", 2), (1, "C", 3), (2, "D", 4)] {
        site.create(account(seed), name, "", key).await;
    }
    // Made in one instant, the rows have the order of their ids.
    site.run(&["UPDATE projects.members SET joined_at = '2026-06-15 12:00:00.000100+00'"])
        .await;
    let mut names = site.follow(account(1), "", "projects", "name").await;
    names.sort();
    assert_eq!(names, ["A", "B", "C"]);
}

#[sqlx::test]
async fn an_owner_of_25_projects_creates_no_other(pool: PgPool) {
    let site = Site::start(pool).await;
    let alice = account(1);
    for key in 0..25 {
        let reply = site.create(alice, "Alpha", "", key).await;
        reply.assert_status(StatusCode::CREATED);
    }
    let over = site.create(alice, "One too many", "", 99).await;
    over.assert_refused(StatusCode::CONFLICT, "project_limit_reached");
    let repeat = site.create(alice, "Alpha", "", 0).await;
    repeat.assert_status(StatusCode::OK);
}

/// Terms that two accounts signed make a project, whatever either owns.
#[sqlx::test]
async fn two_founders_share_a_private_project_beyond_the_limit(pool: PgPool) {
    let site = Site::start(pool).await;
    for seed in [1, 2] {
        site.person(seed).await;
    }
    for key in 0..25 {
        site.create(account(1), "Alpha", "", key).await;
    }
    let found = async |is_organisation: bool| {
        let founder = |seed, is_organisation| ProjectFounder {
            account: account(seed),
            is_organisation,
        };
        let (owner, other) = (founder(1, false), founder(2, is_organisation));
        let mut tx = site.pool.begin().await.unwrap();
        let project = PlaceRecords.found(&mut tx, "Harbour", owner, other).await;
        tx.commit().await.unwrap();
        hex(&project.unwrap())
    };
    let project = found(false).await;
    assert_eq!(site.role(1, &project).await, "owner");
    assert_eq!(site.role(2, &project).await, "admin");
    let path = format!("/{project}");
    let page = site.ask("GET", account(2), &path).await;
    assert_eq!(page.body["name"], "Harbour");
    let stranger = site.ask("GET", account(3), &path).await;
    stranger.assert_refused(StatusCode::NOT_FOUND, "not_found");
    found(true).await;
    let organisations = "SELECT count(*) FROM projects.members WHERE member_kind = 1 AND role = 1";
    assert_eq!(site.count(organisations).await, 1);
}

/// More projects than one batch of the erasure holds.
#[sqlx::test]
async fn an_erased_account_leaves_only_what_others_belong_to(pool: PgPool) {
    let site = Site::start(pool).await;
    let alone = site.project_of(1).await;
    site.create(account(1), "Shared", "", 2).await;
    site.run(&[
        "INSERT INTO projects.members (project, member, role)
         SELECT id, decode(repeat('02', 16), 'hex'), 0
         FROM projects.projects WHERE name = 'Shared'",
        "INSERT INTO projects.projects (id, name, description)
         SELECT decode(md5(n::text), 'hex'), 'Many', '' FROM generate_series(1, 150) n",
        "INSERT INTO projects.members (project, member, role)
         SELECT id, decode(repeat('01', 16), 'hex'), 2
         FROM projects.projects WHERE name = 'Many'",
    ])
    .await;
    site.erase(1).await;
    for (rows, left) in [
        ("SELECT count(*) FROM projects.projects", 1),
        ("SELECT count(*) FROM projects.members", 1),
        ("SELECT count(*) FROM projects.creation_keys", 0),
        // Each that went is told, for those who followed it.
        (
            "SELECT count(DISTINCT payload) FROM ws_core.events WHERE topic = 'projects.deleted'",
            151,
        ),
    ] {
        assert_eq!(site.count(rows).await, left, "{rows}");
    }
    for path in ["", &format!("/{alone}")] {
        let reply = site.ask("GET", account(1), path).await;
        reply.assert_refused(StatusCode::GONE, "account_deleted");
    }
    let reply = site.create(account(1), "New", "", 3).await;
    reply.assert_refused(StatusCode::GONE, "account_deleted");
}

#[sqlx::test]
async fn the_export_holds_the_memberships(pool: PgPool) {
    let site = Site::start(pool).await;
    let id = site.project_of(1).await;
    TestStanding::add(&site.pool, account(1)).await;
    let records = site.export(account(1)).await;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0]["kind"], "membership");
    let data = json!({"project": id, "name": "Alpha", "role": "owner", "goal": null});
    assert_eq!(records[0]["data"], data);
}

#[sqlx::test]
async fn a_get_with_a_body_is_refused(pool: PgPool) {
    let site = Site::start(pool).await;
    for path in ["", &format!("/{}", hex(&[0xaa; 16]))] {
        let reply = site.call("GET", path, account(1), Body::from("x")).await;
        assert_eq!(reply.status, StatusCode::PAYLOAD_TOO_LARGE, "{path}");
    }
}
