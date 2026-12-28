//! What a caller of the organisations routes sees of its organisations,
//! and what an erased account leaves behind.

use crate::common;

use axum::body::Body;
use axum::http::StatusCode;
use common::{Site, account, hex};
use serde_json::{Value, json};
use sqlx::PgPool;

#[sqlx::test]
async fn a_creator_owns_the_organisation_and_a_repeat_returns_it(pool: PgPool) {
    let site = Site::start(pool).await;
    let alice = account(1);
    let first = site.create(alice, "Acme", "A company", 1).await;
    let body = first.assert_status(StatusCode::CREATED);
    let id = body["id"].as_str().unwrap();
    let created_at = body["created_at"].as_i64().unwrap();
    assert!(created_at > 0);
    assert_eq!(
        body,
        &json!({
            "id": id,
            "name": "Acme",
            "description": "A company",
            "created_at": created_at,
            "verified": false,
            "verified_at": null,
            "website": null,
            "legal_notice": null,
            "role": "owner",
            "hidden": false,
        })
    );
    let path = format!("/organisations/{id}");
    assert_eq!(first.header("location"), Some(path.as_str()));
    assert_eq!(first.header("cache-control"), Some("no-store"));

    let repeat = site.create(alice, "Other name", "Other text", 1).await;
    assert_eq!(repeat.assert_status(StatusCode::OK), body);
    let read = site.ask("GET", alice, &format!("/{id}")).await;
    assert_eq!(read.assert_status(StatusCode::OK), body);
}

/// A replayed creation answers with the caller's role as it is now, and a
/// caller who left gets the 404 of a stranger and no second organisation.
#[sqlx::test]
async fn a_replayed_creation_shows_the_role_of_today(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = site.org_of(1).await;
    site.join(&org, 2, 3).await;
    site.set_role(2, &org, 1, "admin").await;
    let reply = site.create(account(1), "Acme", "", 1).await;
    assert_eq!(reply.assert_status(StatusCode::OK)["role"], "admin");

    site.ask("POST", account(1), &format!("/{org}/leave")).await;
    let reply = site.create(account(1), "Acme", "", 1).await;
    reply.assert_refused(StatusCode::NOT_FOUND, "not_found");
    let all = "SELECT count(*) FROM organisations.organisations";
    assert_eq!(site.count(all).await, 1);
}

#[sqlx::test]
async fn the_list_holds_exactly_the_callers_organisations(pool: PgPool) {
    let site = Site::start(pool).await;
    for (seed, name, key) in [(1, "A", 1), (1, "B", 2), (1, "C", 3), (2, "D", 4)] {
        site.create(account(seed), name, "", key).await;
    }
    // Made in one instant, the rows have the order of their ids.
    site.run(&["UPDATE organisations.members SET joined_at = '2026-06-15 12:00:00.000100+00'"])
        .await;
    let mut names = site.follow(account(1), "", "organisations", "name").await;
    names.sort();
    assert_eq!(names, ["A", "B", "C"]);
}

#[sqlx::test]
async fn creations_at_once_hold_the_limit_and_make_one_per_key(pool: PgPool) {
    let site = Site::start(pool).await;
    let at_once = async |seed: u8, keys: Vec<u8>| {
        let mut requests = tokio::task::JoinSet::new();
        for key in keys {
            let site = site.clone();
            requests.spawn(async move { site.create(account(seed), "Acme", "", key).await });
        }
        let mut replies = requests.join_all().await;
        replies.sort_by_key(|reply| reply.status);
        replies
    };

    let same = at_once(2, vec![99; 8]).await;
    assert_eq!(same[7].status, StatusCode::CREATED);
    for reply in &same[..7] {
        assert_eq!(reply.assert_status(StatusCode::OK), &same[7].body);
    }

    for key in 0..9 {
        let reply = site.create(account(1), "Acme", "", key).await;
        reply.assert_status(StatusCode::CREATED);
    }
    let different = at_once(1, (10..16).collect()).await;
    different[0].assert_status(StatusCode::CREATED);
    for reply in &different[1..] {
        reply.assert_refused(StatusCode::CONFLICT, "organisation_limit_reached");
    }
}

/// When the last owner's account goes, the admin who joined first becomes
/// the owner, and of two who joined in one instant the one with the smaller
/// id. With no admin the organisation closes. The list told the owner each
/// time.
#[sqlx::test]
async fn the_longest_serving_admin_follows_the_last_owner(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = site.org_of(1).await;
    for (seed, role) in [(6, 3), (5, 0), (4, 2), (3, 2), (2, 2)] {
        site.join(&org, seed, role).await;
    }
    // The member joined first, admins 4 and 3 together, admin 2 last.
    site.run(&[
        "UPDATE organisations.members SET joined_at = CASE get_byte(account, 0)
             WHEN 5 THEN '2026-06-01'::timestamptz
             WHEN 2 THEN '2026-06-03'
             ELSE '2026-06-02' END",
    ])
    .await;
    let owners = "SELECT sum(get_byte(account, 0)) FROM organisations.members WHERE role = 3";
    let told = async |seed: u8| {
        let list = site.ask("GET", account(seed), "").await.body;
        list["organisations"][0]["on_account_deletion"].clone()
    };
    // Member 1 leaves another owner, and 4 is an admin.
    for (erased, owner, said) in [
        (1, 6, json!(null)),
        (6, 3, json!("passes_to_admin")),
        (4, 3, json!(null)),
        (3, 2, json!("passes_to_admin")),
    ] {
        assert_eq!(told(erased).await, said, "to {erased}");
        site.erase(erased).await;
        assert_eq!(site.count(owners).await, owner, "after {erased}");
    }
    assert_eq!(told(2).await, json!("closes"));
    site.erase(2).await;
    let all = "SELECT count(*) FROM organisations.organisations";
    assert_eq!(site.count(all).await, 0);
}

/// More organisations than one batch of the erasure holds.
#[sqlx::test]
async fn an_erased_account_leaves_no_trace_of_its_id(pool: PgPool) {
    let site = Site::start(pool).await;
    let shared = site.org_of(1).await;
    site.join(&shared, 2, 3).await;
    site.run(&[
        "INSERT INTO organisations.organisations (id, name, description)
         SELECT decode(md5(n::text), 'hex'), 'Many', '' FROM generate_series(1, 150) n",
        "INSERT INTO organisations.members (organisation, account, role)
         SELECT id, decode(repeat('01', 16), 'hex'), 3
         FROM organisations.organisations WHERE name = 'Many'",
    ])
    .await;
    site.erase(1).await;
    for (rows, left) in [
        ("SELECT count(*) FROM organisations.organisations", 1),
        ("SELECT count(*) FROM organisations.members", 1),
        ("SELECT count(*) FROM organisations.creation_keys", 0),
    ] {
        assert_eq!(site.count(rows).await, left, "{rows}");
    }
}

/// Any owner closes it, whoever else belongs to it, and a repeat succeeds.
#[sqlx::test]
async fn an_owner_deletes_every_record_of_one_organisation(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = site.org_of(1).await;
    site.join(&org, 2, 3).await;
    site.join(&org, 3, 2).await;
    let kept = site.org_of(4).await;
    for (caller, org) in [(1, &org), (4, &kept)] {
        let guest = site.person(5).await;
        site.invited(account(caller), org, guest, "member").await;
    }
    site.run(&["INSERT INTO organisations.verified_websites
                SELECT encode(id, 'hex'), id FROM organisations.organisations"])
        .await;
    let delete = async |caller| {
        site.ask("DELETE", account(caller), &format!("/{org}"))
            .await
    };
    let rows = [
        ("SELECT count(*) FROM organisations.organisations", 1),
        ("SELECT count(*) FROM organisations.members", 3),
        ("SELECT count(*) FROM organisations.invitations", 1),
        ("SELECT count(*) FROM organisations.creation_keys", 1),
        ("SELECT count(*) FROM organisations.verified_websites", 1),
    ];

    let refused = delete(3).await;
    refused.assert_refused(StatusCode::FORBIDDEN, "forbidden");
    delete(4).await.assert_status(StatusCode::NO_CONTENT);
    for (table, of_this) in rows {
        assert_eq!(site.count(table).await, of_this + 1, "{table}");
    }
    delete(2).await.assert_status(StatusCode::NO_CONTENT);
    delete(2).await.assert_status(StatusCode::NO_CONTENT);
    for (table, _) in rows {
        assert_eq!(site.count(table).await, 1, "{table}");
    }
    // The others hear of it once, and neither its name nor who did it.
    let told: Vec<Value> = sqlx::query_scalar(
        "SELECT payload FROM ws_core.events WHERE topic = 'organisations.deleted' ORDER BY payload",
    )
    .fetch_all(&site.pool)
    .await
    .unwrap();
    let gone = |member: u8| json!({"organisation": org, "account": hex(&[member; 16])});
    assert_eq!(told, [1, 3].map(gone));
}

#[sqlx::test]
async fn a_deleted_caller_gets_410_on_every_route(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = site.org_of(1).await;
    let bob = site.person(2).await;
    let invitation = site.invited(account(1), &org, bob, "member").await;
    site.erase(1).await;
    let own = common::member(&org, 1);
    for (method, path) in [
        ("GET", String::new()),
        ("GET", "/invitations".to_owned()),
        ("GET", format!("/{org}")),
        ("GET", format!("/{org}/invitations")),
        ("GET", format!("/{org}/members")),
        ("GET", format!("/{org}/shown-members")),
        ("GET", format!("/of/{org}")),
        ("POST", format!("/{org}/leave")),
        ("POST", format!("/{org}/website/check")),
        ("POST", format!("{invitation}/accept")),
        ("DELETE", invitation),
        ("DELETE", own),
        ("DELETE", format!("/{org}")),
    ] {
        let reply = site.ask(method, account(1), &path).await;
        assert_eq!(reply.status, StatusCode::GONE, "{method} {path}");
    }
    for reply in [
        site.set_words(1, &org, "New", "").await,
        site.set_notice(1, &org).await,
        site.tell(
            "PUT",
            account(1),
            &format!("/{org}/membership"),
            json!({"hidden": true}),
        )
        .await,
        site.set_website(1, &org, "https://example.org").await,
        site.create(account(1), "New", "", 2).await,
        site.invite(account(1), &org, bob, "member").await,
        site.set_role(1, &org, 1, "member").await,
    ] {
        reply.assert_refused(StatusCode::GONE, "account_deleted");
    }
}

#[sqlx::test]
async fn the_export_holds_the_memberships(pool: PgPool) {
    let site = Site::start(pool).await;
    let id = site.org_of(1).await;
    let hide = json!({"hidden": true});
    site.tell("PUT", account(1), &format!("/{id}/membership"), hide)
        .await
        .assert_status(StatusCode::OK);
    let records = site.export(account(1)).await;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0]["kind"], "membership");
    let data = json!({
        "organisation": id,
        "name": "Acme",
        "role": "owner",
        "hidden": true,
        "website": null,
        "legal_notice": null,
        "goal": null,
    });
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

#[sqlx::test]
async fn an_admin_or_owner_replaces_only_the_words_they_read(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = site.org_of(1).await;
    site.join(&org, 2, 2).await;
    site.join(&org, 3, 1).await;
    let editor = site.set_words(3, &org, "Acme", "Boats").await;
    editor.assert_refused(StatusCode::FORBIDDEN, "forbidden");
    let first = site.set_words(2, &org, "Acme", "Boats").await;
    first.assert_status(StatusCode::OK);
    let late = site.set_words(1, &org, "Acme South", "").await;
    late.assert_refused(StatusCode::CONFLICT, "words_changed");
    // The same again, as after a lost answer.
    let again = site.set_words(2, &org, "Acme", "Boats").await;
    assert_eq!(again.assert_status(StatusCode::OK), &first.body);

    // The links are words too, and stay when a body has none.
    let page = format!("/{org}");
    let put = |links: Value, old: Value| {
        let mut body = json!({"name": "Acme", "description": "Boats", "links": links});
        body["replaces"] = json!({"name": "Acme", "description": "Boats", "links": old});
        site.tell("PUT", account(1), &page, body)
    };
    let shop = json!(["https://example.org/shop"]);
    let linked = put(json!(["https://Example.org/shop"]), json!([])).await;
    assert_eq!(linked.assert_status(StatusCode::OK)["links"], shop);
    let unnamed = site.set_words(1, &org, "Acme", "Boats").await;
    assert_eq!(unnamed.assert_status(StatusCode::OK)["links"], shop);
    let late = put(json!([]), json!([])).await;
    late.assert_refused(StatusCode::CONFLICT, "words_changed");
    let refused = put(json!(["http://example.org"]), shop).await;
    refused.assert_refused(StatusCode::BAD_REQUEST, "invalid_links");
}

/// The rules are those of `ws_core::text`: here each gets its code.
#[sqlx::test]
async fn a_refused_text_names_its_rule(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = site.org_of(1).await;
    let (long_name, long_text) = ("a".repeat(61), "a".repeat(301));
    for (name, description, code) in [
        (" ", "", "name_too_short"),
        (&long_name, "", "name_too_long"),
        ("Acme\t", "", "name_bad_characters"),
        ("Acme \u{2705}", "", "name_check_mark"),
        ("Acme", &long_text, "description_too_long"),
        ("Acme", "\u{200B}", "description_bad_characters"),
        ("Acme", "a\n\n\n\n\n\nb", "too_many_line_breaks"),
    ] {
        for reply in [
            site.create(account(1), name, description, 2).await,
            site.set_words(1, &org, name, description).await,
        ] {
            reply.assert_refused(StatusCode::BAD_REQUEST, code);
        }
    }
}
