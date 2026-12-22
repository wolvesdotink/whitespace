//! What a caller of the organisations routes sees, and what an erased
//! account leaves behind.

mod common;

use axum::body::Body;
use axum::http::StatusCode;
use common::{Site, TestStanding, account, hex};
use sqlx::PgPool;
use ws_protocol::AccountId;

fn key(seed: u8) -> String {
    hex(&[seed; 16])
}

fn parse_id(h: &str) -> Vec<u8> {
    (0..16)
        .map(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

async fn add_member(pool: &PgPool, org: &[u8], who: AccountId, role: i16) {
    sqlx::query(
        "INSERT INTO organisations.members (organisation, account, role) VALUES ($1, $2, $3)",
    )
    .bind(org)
    .bind(&who.as_bytes()[..])
    .bind(role)
    .execute(pool)
    .await
    .unwrap();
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
    let body = first.assert_status(StatusCode::CREATED);
    let first_id = body["id"].as_str().unwrap().to_owned();
    let first_created_at = body["created_at"].as_i64().unwrap();
    assert!(first_created_at > 0);
    let second = site
        .create(alice, "Other name", "Other desc", &key(1))
        .await;
    let body = second.assert_status(StatusCode::OK);
    assert_eq!(body["id"], first_id);
    assert_eq!(body["name"], "Acme");
    assert_eq!(body["created_at"].as_i64().unwrap(), first_created_at);
    assert_eq!(site.org_count().await, 1);
}

#[sqlx::test]
async fn a_non_member_and_a_missing_id_get_the_same_response(pool: PgPool) {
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
    assert_eq!(non_member.body, missing.body);
    assert_eq!(non_member.headers, missing.headers);
}

#[sqlx::test]
async fn a_member_reads_its_organisation(pool: PgPool) {
    let site = Site::start(pool).await;
    let alice = account(1);
    let reply = site.create(alice, "Acme", "A company", &key(1)).await;
    let create_body = reply.assert_status(StatusCode::CREATED);
    let org_id = create_body["id"].as_str().unwrap().to_owned();
    let create_time = create_body["created_at"].as_i64().unwrap();
    assert!(create_time > 0);
    let read = site.get_one(alice, &org_id).await;
    let body = read.assert_status(StatusCode::OK);
    assert_eq!(body["name"], "Acme");
    assert_eq!(body["description"], "A company");
    assert_eq!(body["verified"], false);
    assert_eq!(body["role"], "owner");
    assert_eq!(body["created_at"].as_i64().unwrap(), create_time);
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

#[sqlx::test]
async fn concurrent_creations_hold_the_limit_and_same_key_gives_one(pool: PgPool) {
    let site = Site::start(pool).await;
    let alice = account(1);
    for i in 0..9u8 {
        site.create(alice, &format!("Org {i}"), "", &key(i)).await;
    }
    // Six with different keys: exactly one 201, five 409.
    let mut handles = Vec::new();
    for i in 10..16u8 {
        let s = site.clone();
        handles.push(tokio::spawn(async move {
            s.create(alice, &format!("C{i}"), "", &key(i)).await
        }));
    }
    let (mut c201, mut c409) = (0u32, 0u32);
    for h in handles {
        let r = h.await.unwrap();
        match r.status {
            StatusCode::CREATED => c201 += 1,
            StatusCode::CONFLICT => {
                assert_eq!(r.body["code"], "organisation_limit_reached");
                c409 += 1;
            }
            s => panic!("unexpected {s}"),
        }
    }
    assert_eq!((c201, c409), (1, 5));
    assert_eq!(site.org_count().await, 10);
    // Eight with the same key: one 201, seven 200 with matching id and created_at.
    let mut handles = Vec::new();
    for _ in 0..8u8 {
        let s = site.clone();
        handles.push(tokio::spawn(async move {
            s.create(account(2), "Same", "", &key(99)).await
        }));
    }
    let mut statuses = Vec::new();
    let mut answers = Vec::new();
    for h in handles {
        let r = h.await.unwrap();
        statuses.push(r.status);
        answers.push((r.body["id"].clone(), r.body["created_at"].clone()));
    }
    statuses.sort();
    let mut expected = vec![StatusCode::OK; 7];
    expected.push(StatusCode::CREATED);
    assert_eq!(statuses, expected);
    assert!(answers[0].0.is_string() && answers[0].1.is_i64());
    assert!(answers.iter().all(|a| *a == answers[0]), "{answers:?}");
}

#[sqlx::test]
async fn the_list_walked_with_limit_1_over_same_instant(pool: PgPool) {
    let site = Site::start(pool).await;
    let alice = account(1);
    let me = &alice.as_bytes()[..];
    let mut tx = site.pool.begin().await.unwrap();
    let ins_o =
        "INSERT INTO organisations.organisations (id, name, description) VALUES ($1, $2, '')";
    let ins_m =
        "INSERT INTO organisations.members (organisation, account, role) VALUES ($1, $2, 3)";
    for i in 0..3u8 {
        let id = [i + 1; 16];
        sqlx::query(ins_o)
            .bind(&id[..])
            .bind(format!("Org {i}"))
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(ins_m)
            .bind(&id[..])
            .bind(me)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let mut names = Vec::new();
    let mut query = "limit=1".to_owned();
    loop {
        let page = site.list_mine(alice, &query).await;
        page.assert_status(StatusCode::OK);
        let orgs = page.body["organisations"].as_array().unwrap();
        for org in orgs {
            names.push(org["name"].as_str().unwrap().to_owned());
        }
        match page.body["next_cursor"].as_str() {
            Some(cursor) => query = format!("limit=1&cursor={cursor}"),
            None => break,
        }
    }
    assert_eq!(names.len(), 3, "all three must be listed: {names:?}");
}

#[sqlx::test]
async fn an_erased_creator_leaves_no_byte_of_its_id(pool: PgPool) {
    let site = Site::start(pool).await;
    let (alice, bob) = (account(1), account(2));
    TestStanding::add(&site.pool, alice).await;
    TestStanding::add(&site.pool, bob).await;
    let reply = site.create(alice, "Acme", "", &key(1)).await;
    let oid = parse_id(reply.body["id"].as_str().unwrap());
    add_member(&site.pool, &oid, bob, 3).await;
    TestStanding::delete(&site.pool, alice).await;
    site.run_outbox().await;
    assert_eq!(site.org_count().await, 1);
    let aid = &alice.as_bytes()[..];
    let in_m: i64 =
        sqlx::query_scalar("SELECT count(*) FROM organisations.members WHERE account = $1")
            .bind(aid)
            .fetch_one(&site.pool)
            .await
            .unwrap();
    let in_ck: i64 =
        sqlx::query_scalar("SELECT count(*) FROM organisations.creation_keys WHERE account = $1")
            .bind(aid)
            .fetch_one(&site.pool)
            .await
            .unwrap();
    assert_eq!((in_m, in_ck), (0, 0));
}

#[sqlx::test]
async fn two_owners_erased_at_once_leave_no_ownerless_organisation(pool: PgPool) {
    let site = Site::start(pool).await;
    let (alice, bob) = (account(1), account(2));
    TestStanding::add(&site.pool, alice).await;
    TestStanding::add(&site.pool, bob).await;
    let reply = site.create(alice, "Acme", "", &key(1)).await;
    add_member(
        &site.pool,
        &parse_id(reply.body["id"].as_str().unwrap()),
        bob,
        3,
    )
    .await;
    // Delete both at the same time.
    let pool1 = site.pool.clone();
    let pool2 = site.pool.clone();
    let (r1, r2) = tokio::join!(
        tokio::spawn(async move { TestStanding::delete(&pool1, alice).await }),
        tokio::spawn(async move { TestStanding::delete(&pool2, bob).await }),
    );
    r1.unwrap();
    r2.unwrap();
    site.run_outbox().await;
    // Both owners gone, so the organisation closes: no org, no members.
    assert_eq!(site.org_count().await, 0);
    let members: i64 = sqlx::query_scalar("SELECT count(*) FROM organisations.members")
        .fetch_one(&site.pool)
        .await
        .unwrap();
    assert_eq!(members, 0);
}

#[sqlx::test]
async fn a_deleted_caller_gets_410(pool: PgPool) {
    let site = Site::start(pool).await;
    let alice = account(1);
    TestStanding::add(&site.pool, alice).await;
    site.create(alice, "Acme", "", &key(1)).await;
    TestStanding::delete(&site.pool, alice).await;
    site.run_outbox().await;
    // POST, GET one, GET list all get 410.
    let post = site.create(alice, "New", "", &key(2)).await;
    post.assert_refused(StatusCode::GONE, "account_deleted");
    let get = site.get_one(alice, &hex(&[0xaa; 16])).await;
    get.assert_refused(StatusCode::GONE, "account_deleted");
    let list = site.list_mine(alice, "").await;
    list.assert_refused(StatusCode::GONE, "account_deleted");
    // The membership routes too, though erasure left alice a member of nothing.
    let org = hex(&[0xaa; 16]);
    let target = hex(account(2).as_bytes());
    for reply in [
        site.set_role(alice, &org, &target, "member").await,
        site.remove_member(alice, &org, &target).await,
        site.leave(alice, &org).await,
    ] {
        reply.assert_refused(StatusCode::GONE, "account_deleted");
    }
}

#[sqlx::test]
async fn a_get_with_a_body_is_refused(pool: PgPool) {
    let site = Site::start(pool).await;
    let alice = account(1);
    let get_one = site
        .call(
            "GET",
            &format!("/organisations/{}", hex(&[0xaa; 16])),
            Some(alice),
            Body::from(b"x".to_vec()),
        )
        .await;
    assert_eq!(get_one.status, StatusCode::PAYLOAD_TOO_LARGE);
    let get_list = site
        .call(
            "GET",
            "/organisations",
            Some(alice),
            Body::from(b"x".to_vec()),
        )
        .await;
    assert_eq!(get_list.status, StatusCode::PAYLOAD_TOO_LARGE);
}

#[sqlx::test]
async fn refused_text_values(pool: PgPool) {
    let site = Site::start(pool).await;
    let alice = account(1);
    // Tab at the end (non-space whitespace, should be refused not trimmed).
    let reply = site.create(alice, "Acme\t", "", &key(1)).await;
    reply.assert_refused(StatusCode::BAD_REQUEST, "name_bad_characters");
    // Zero-width space U+200B.
    let reply = site.create(alice, "Ac\u{200B}me", "", &key(2)).await;
    reply.assert_refused(StatusCode::BAD_REQUEST, "name_bad_characters");
    // BOM U+FEFF.
    let reply = site.create(alice, "Ac\u{FEFF}me", "", &key(3)).await;
    reply.assert_refused(StatusCode::BAD_REQUEST, "name_bad_characters");
    // A letter with 500 combining marks.
    let overlong = format!("a{}", "\u{0300}".repeat(500));
    let reply = site.create(alice, &overlong, "", &key(4)).await;
    reply.assert_refused(StatusCode::BAD_REQUEST, "name_bad_characters");
    // Tag character U+E0041.
    let reply = site.create(alice, "Ac\u{E0041}me", "", &key(5)).await;
    reply.assert_refused(StatusCode::BAD_REQUEST, "name_bad_characters");
}

#[sqlx::test]
async fn refused_cursors(pool: PgPool) {
    let site = Site::start(pool).await;
    let alice = account(1);
    let zeros = "0".repeat(32);
    for cursor in [
        format!("-1:{zeros}"),
        format!("9223372036854775807:{zeros}"),
        format!("253402300800000000:{zeros}"),
        format!("18446744073709551615:{zeros}"),
    ] {
        let reply = site.list_mine(alice, &format!("cursor={cursor}")).await;
        reply.assert_refused(StatusCode::BAD_REQUEST, "invalid_cursor");
    }
}

#[sqlx::test]
async fn promotion_on_erasure_and_close_without_admin(pool: PgPool) {
    let site = Site::start(pool).await;
    let owner = account(1);
    TestStanding::add(&site.pool, owner).await;
    let (oa, ob) = ([0x01u8; 16], [0x02u8; 16]);
    let mut tx = site.pool.begin().await.unwrap();
    let ins_org =
        "INSERT INTO organisations.organisations (id, name, description) VALUES ($1, $2, '')";
    let ins_mem =
        "INSERT INTO organisations.members (organisation, account, role) VALUES ($1, $2, $3)";
    let ins_mem_at = "INSERT INTO organisations.members (organisation, account, role, joined_at) VALUES ($1, $2, $3, $4)";
    for (id, name) in [(&oa[..], "With admins"), (&ob[..], "Members only")] {
        sqlx::query(ins_org)
            .bind(id)
            .bind(name)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(ins_mem)
            .bind(id)
            .bind(&owner.as_bytes()[..])
            .bind(3i16)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    let early = time::OffsetDateTime::from_unix_timestamp(1_000_000).unwrap();
    let later = time::OffsetDateTime::from_unix_timestamp(2_000_000).unwrap();
    // The earliest wins over the smaller id, and of two that joined at
    // the same instant the smaller id wins over the first inserted.
    for (a, t) in [
        (account(4), early),
        (account(3), early),
        (account(2), later),
    ] {
        sqlx::query(ins_mem_at)
            .bind(&oa[..])
            .bind(&a.as_bytes()[..])
            .bind(2i16)
            .bind(t)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    sqlx::query(ins_mem)
        .bind(&ob[..])
        .bind(&account(5).as_bytes()[..])
        .bind(0i16)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO organisations.creation_keys (account, client_key, organisation)
         VALUES ($1, $2, $3)",
    )
    .bind(&account(5).as_bytes()[..])
    .bind(&[9u8; 16][..])
    .bind(&ob[..])
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    TestStanding::delete(&site.pool, owner).await;
    site.run_outbox().await;
    let owners: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT account FROM organisations.members WHERE organisation = $1 AND role = 3",
    )
    .bind(&oa[..])
    .fetch_all(&site.pool)
    .await
    .unwrap();
    assert_eq!(owners, vec![account(3).as_bytes().to_vec()]);
    let left: i64 =
        sqlx::query_scalar("SELECT count(*) FROM organisations.organisations WHERE id = $1")
            .bind(&ob[..])
            .fetch_one(&site.pool)
            .await
            .unwrap();
    assert_eq!(left, 0);
    for (table, count) in [
        (
            "members",
            "SELECT count(*) FROM organisations.members WHERE organisation = $1",
        ),
        (
            "creation_keys",
            "SELECT count(*) FROM organisations.creation_keys WHERE organisation = $1",
        ),
    ] {
        let rows: i64 = sqlx::query_scalar(count)
            .bind(&ob[..])
            .fetch_one(&site.pool)
            .await
            .unwrap();
        assert_eq!(rows, 0, "{table}");
    }
}
