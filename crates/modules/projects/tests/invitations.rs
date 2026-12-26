//! What the owner, a member, an invited person and a stranger see of a
//! project's invitations and members, and what an erased account leaves.

use crate::common;

use axum::http::StatusCode;
use common::{Site, TestBlockCheck, TestStanding, account, hex, member};
use sqlx::PgPool;

const NOWHERE: &str = "ffffffffffffffffffffffffffffffff";

#[sqlx::test]
async fn who_may_invite_whom_with_which_role(pool: PgPool) {
    let site = Site::start(pool).await;
    let project = site.project_of(1).await;
    site.join(&project, 2, 1).await;
    site.join(&project, 3, 0).await;
    site.person(4).await;
    // Everybody has a block with account 90, and account 99 does not exist.
    site.person(90).await;
    for seed in 1..5 {
        TestBlockCheck::block(&site.pool, account(90), account(seed)).await;
    }
    for seed in 10..14 {
        site.person(seed).await;
    }

    let cases = [
        ("the owner, a contributor", 1, 10, "contributor", 201, ""),
        ("the owner, an admin", 1, 11, "admin", 201, ""),
        ("an admin, a contributor", 2, 12, "contributor", 201, ""),
        ("an admin, an admin", 2, 13, "admin", 201, ""),
        ("the owner, an owner", 1, 90, "owner", 422, "invalid_role"),
        ("an admin, an owner", 2, 99, "owner", 422, "invalid_role"),
        (
            "a role that does not exist",
            1,
            90,
            "editor",
            422,
            "invalid_role",
        ),
        ("a contributor", 3, 90, "contributor", 403, "forbidden"),
        (
            "a contributor, nobody",
            3,
            99,
            "contributor",
            403,
            "forbidden",
        ),
        ("a stranger", 4, 90, "contributor", 404, "not_found"),
        ("a stranger, nobody", 4, 99, "contributor", 404, "not_found"),
        ("a member", 1, 3, "admin", 409, "already_a_member"),
    ];
    for (label, caller, target, role, status, code) in cases {
        let reply = site
            .invite(account(caller), &project, account(target), role)
            .await;
        assert_eq!(reply.status.as_u16(), status, "{label}: {:#}", reply.body);
        if code.is_empty() {
            assert_eq!(reply.body["role"], role, "{label}");
        } else {
            assert_eq!(reply.body["code"], code, "{label}");
        }
    }
}

#[sqlx::test]
async fn one_refusal_stands_for_every_account_that_cannot_be_invited(pool: PgPool) {
    let site = Site::start(pool).await;
    let project = site.project_of(1).await;
    let owner = account(1);
    TestStanding::delete(&site.pool, site.person(98).await).await;
    TestBlockCheck::block(&site.pool, site.person(97).await, owner).await;
    TestBlockCheck::block(&site.pool, owner, site.person(96).await).await;

    let first = site.invite(owner, &project, account(99), "admin").await;
    first.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "cannot_invite_account");
    for (label, target) in [
        ("a deleted account", 98),
        ("an account that blocks the caller", 97),
        ("an account the caller blocks", 96),
        ("the caller", 1),
    ] {
        let reply = site.invite(owner, &project, account(target), "admin").await;
        assert_eq!(reply, first, "{label}");
    }
}

#[sqlx::test]
async fn a_repeat_returns_the_open_invitation(pool: PgPool) {
    let site = Site::start(pool).await;
    let project = site.project_of(1).await;
    let bob = site.person(2).await;
    let first = site.invite(account(1), &project, bob, "contributor").await;
    first.assert_status(StatusCode::CREATED);
    let second = site.invite(account(1), &project, bob, "admin").await;
    assert_eq!(second.assert_status(StatusCode::OK), &first.body);
}

#[sqlx::test]
async fn a_project_holds_a_hundred_open_invitations(pool: PgPool) {
    let site = Site::start(pool).await;
    let project = site.project_of(1).await;
    sqlx::query(
        "INSERT INTO projects.invitations (id, project, account, role)
         SELECT decode(lpad(to_hex(n), 32, '0'), 'hex'), $1,
                decode(lpad(to_hex(n), 32, '0'), 'hex'), 0
         FROM generate_series(1, 99) n",
    )
    .bind(ws_core::parse_hex::<16>(project.as_bytes()).unwrap())
    .execute(&site.pool)
    .await
    .unwrap();
    let (last, over) = (site.person(2).await, site.person(3).await);
    site.invited(account(1), &project, last, "admin").await;
    let refused = site.invite(account(1), &project, over, "admin").await;
    refused.assert_refused(StatusCode::CONFLICT, "invitation_limit_reached");
}

/// Two accepts that both reached the invitation make one member, and both
/// answer with the membership.
#[sqlx::test]
async fn two_accepts_at_once_make_one_member(pool: PgPool) {
    let site = Site::start(pool).await;
    let project = site.project_of(1).await;
    let bob = site.person(2).await;
    let accept = site.invited(account(1), &project, bob, "admin").await + "/accept";

    let mut held = site.pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM projects.invitations FOR UPDATE")
        .execute(&mut *held)
        .await
        .unwrap();
    let (first, second, ()) = tokio::join!(
        site.ask("POST", bob, &accept),
        site.ask("POST", bob, &accept),
        async {
            site.until_waiting(2).await;
            held.commit().await.unwrap();
        }
    );
    let body = first.assert_status(StatusCode::OK);
    assert_eq!(body["project"], project);
    assert_eq!(body["role"], "admin");
    assert_eq!(second, first);
    let admins = "SELECT count(*) FROM projects.members WHERE role = 1";
    assert_eq!(site.count(admins).await, 1);
    let open = site.ask("GET", bob, "/invitations").await;
    assert!(open.column("invitations", "id").is_empty());
    // A repeat finds no invitation, but the membership.
    assert_eq!(site.ask("POST", bob, &accept).await, first);
}

#[sqlx::test]
async fn an_invitation_that_is_gone_cannot_be_accepted(pool: PgPool) {
    let site = Site::start(pool).await;
    let owner = account(1);
    let project = site.project_of(1).await;
    site.join(&project, 2, 1).await;
    let bob = site.person(3).await;
    for (label, remover) in [("declined", 3), ("withdrawn by an admin", 2)] {
        let path = site.invited(owner, &project, bob, "contributor").await;
        for _ in 0..2 {
            let reply = site.ask("DELETE", account(remover), &path).await;
            assert_eq!(reply.status, StatusCode::NO_CONTENT, "{label}");
        }
        let reply = site.ask("POST", bob, &format!("{path}/accept")).await;
        reply.assert_refused(StatusCode::NOT_FOUND, "invitation_not_found");
        let joined = "SELECT count(*) FROM projects.members WHERE role = 0";
        assert_eq!(site.count(joined).await, 0, "{label}");
    }

    let closing = site.project_of(4).await;
    let path = site.invited(account(4), &closing, bob, "admin").await;
    site.erase(4).await;
    let reply = site.ask("POST", bob, &format!("{path}/accept")).await;
    reply.assert_refused(StatusCode::NOT_FOUND, "invitation_not_found");
}

/// A stranger gets one answer from each route for a real project and
/// invitation and for ids that do not exist, without waiting for a lock
/// that only a real project can have. An invited person learns no more of
/// the project than their invitation says.
#[sqlx::test]
async fn a_stranger_learns_nothing(pool: PgPool) {
    let site = Site::start(pool).await;
    let project = site.project_of(1).await;
    let (bob, stranger) = (site.person(2).await, site.person(3).await);
    let path = site.invited(account(1), &project, bob, "admin").await;
    let missing = [
        format!("/{project}/invitations/{NOWHERE}"),
        format!("/{NOWHERE}/invitations/{NOWHERE}"),
    ];

    let mut held = site.pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM projects.projects FOR UPDATE")
        .execute(&mut *held)
        .await
        .unwrap();
    for (method, suffix, status) in [("POST", "/accept", 404), ("DELETE", "", 204)] {
        let ask = async |path: &str| {
            let path = format!("{path}{suffix}");
            tokio::time::timeout(
                std::time::Duration::from_secs(20),
                site.ask(method, stranger, &path),
            )
            .await
            .expect("a stranger waits for the project's lock")
        };
        let real = ask(&path).await;
        assert_eq!(real.status.as_u16(), status, "{method}");
        for path in &missing {
            assert_eq!(ask(path).await, real, "{method} {path}");
        }
    }
    let ask = async |project: &str| {
        let replies = async {
            [
                site.set_role(3, project, 1, "admin").await,
                site.set_words(3, project, "Beta", "").await,
                site.ask("POST", stranger, &format!("/{project}/archive"))
                    .await,
                site.ask("DELETE", stranger, &member(project, 1)).await,
                site.ask("POST", stranger, &format!("/{project}/leave"))
                    .await,
            ]
        };
        tokio::time::timeout(std::time::Duration::from_secs(20), replies)
            .await
            .expect("a stranger waits for the project's lock")
    };
    let real = ask(&project).await;
    let statuses = real.each_ref().map(|reply| reply.status.as_u16());
    assert_eq!(statuses, [404, 404, 404, 204, 204]);
    assert_eq!(ask(NOWHERE).await, real);
    let nowhere = site.ask("GET", stranger, &format!("/{NOWHERE}")).await;
    for who in [stranger, bob] {
        for list in ["", "/members", "/invitations"] {
            let reply = site.ask("GET", who, &format!("/{project}{list}")).await;
            assert_eq!(reply, nowhere, "{list}");
        }
    }
    held.rollback().await.unwrap();

    let own = site.ask("GET", bob, "/invitations").await;
    assert_eq!(own.column("invitations", "name"), ["Alpha"]);
    let others = site.ask("GET", stranger, "/invitations").await;
    assert!(others.column("invitations", "id").is_empty());
}

/// An invitation counts only for its account and only in its project: its
/// id gives nobody else its role, and an admin of another project cannot
/// withdraw or read it.
#[sqlx::test]
async fn an_invitation_counts_for_one_account_in_one_project(pool: PgPool) {
    let site = Site::start(pool).await;
    let (alpha, beta) = (site.project_of(1).await, site.project_of(2).await);
    let (bob, carol) = (site.person(3).await, site.person(4).await);
    let path = site.invited(account(1), &alpha, bob, "admin").await;
    let through_beta = path.replace(&alpha, &beta);
    site.invited(account(1), &alpha, carol, "contributor").await;
    site.invited(account(2), &beta, bob, "contributor").await;

    for (label, who, path) in [
        ("another invited person", carol, &path),
        ("through the other project", bob, &through_beta),
    ] {
        let reply = site.ask("POST", who, &format!("{path}/accept")).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{label}");
    }
    site.ask("DELETE", account(2), &through_beta).await;
    for (seed, project, invited) in [(1, &alpha, 2), (2, &beta, 1)] {
        let open = format!("/{project}/invitations");
        let reply = site.ask("GET", account(seed), &open).await;
        assert_eq!(reply.column("invitations", "id").len(), invited);
        let members = format!("/{project}/members");
        let reply = site.ask("GET", account(seed), &members).await;
        let accounts = reply.column("members", "account");
        assert_eq!(accounts, [hex(account(seed).as_bytes())]);
    }
}

#[sqlx::test]
async fn members_read_the_members_and_admins_the_invitations(pool: PgPool) {
    let site = Site::start(pool).await;
    let project = site.project_of(1).await;
    site.join(&project, 2, 1).await;
    site.join(&project, 3, 0).await;
    let bob = site.person(4).await;
    let path = site.invited(account(1), &project, bob, "admin").await;

    let (members, open) = (
        format!("/{project}/members"),
        format!("/{project}/invitations"),
    );
    for seed in [1, 2, 3] {
        let reply = site.ask("GET", account(seed), &members).await;
        assert_eq!(reply.column("members", "account").len(), 3, "{seed}");
        assert_eq!(reply.body.as_object().unwrap().len(), 2, "no count");
    }
    for seed in [1, 2] {
        let reply = site.ask("GET", account(seed), &open).await;
        let accounts = reply.column("invitations", "account");
        assert_eq!(accounts, [hex(bob.as_bytes())], "{seed}");
    }
    for (method, path) in [("GET", &open), ("DELETE", &path)] {
        let reply = site.ask(method, account(3), path).await;
        reply.assert_refused(StatusCode::FORBIDDEN, "forbidden");
    }
}

/// Rows made in one instant have the order of their ids, so a cursor
/// skips and repeats none. A list refuses the cursor of another.
#[sqlx::test]
async fn pages_hold_every_row_once(pool: PgPool) {
    let site = Site::start(pool).await;
    let project = site.project_of(1).await;
    for seed in 2..5 {
        site.join(&project, seed, 0).await;
        site.invited(account(1), &project, site.person(seed + 10).await, "admin")
            .await;
    }
    site.run(&[
        "UPDATE projects.members SET joined_at = '2026-06-15 12:00:00.000100+00'",
        "UPDATE projects.invitations SET created_at = '2026-06-15 12:00:00.000100+00'",
    ])
    .await;
    for (list, key, seeds) in [
        ("members", "members", vec![1, 2, 3, 4]),
        ("invitations", "invitations", vec![12, 13, 14]),
    ] {
        let path = format!("/{project}/{list}");
        let mut found = site.follow(account(1), &path, key, "account").await;
        found.sort();
        let all: Vec<String> = seeds.iter().map(|&s| hex(account(s).as_bytes())).collect();
        assert_eq!(found, all, "{list}");
    }

    let members = format!("/{project}/members?limit=1");
    let page = site.ask("GET", account(1), &members).await;
    let cursor = page.body["next_cursor"].as_str().unwrap();
    let other = format!("/{project}/invitations?cursor={cursor}");
    let reply = site.ask("GET", account(1), &other).await;
    reply.assert_refused(StatusCode::BAD_REQUEST, "invalid_cursor");
}

/// An invitation with a block between the reader and its inviter is not on
/// the reader's list and cannot be accepted. Neither the length of a page
/// nor its cursor nor the export tells of it. The project still sees it.
#[sqlx::test]
async fn a_page_of_project_invitations_does_not_tell_of_a_block(pool: PgPool) {
    let site = Site::start(pool).await;
    let reader = site.person(40).await;
    let mut paths = Vec::new();
    // The oldest and the third newest inviter have no block with the reader.
    for seed in 30..38 {
        let project = site.project_of(seed).await;
        paths.push(site.invited(account(seed), &project, reader, "admin").await);
        match seed {
            30 | 35 => {}
            31..=34 => TestBlockCheck::block(&site.pool, reader, account(seed)).await,
            _ => TestBlockCheck::block(&site.pool, account(seed), reader).await,
        }
    }
    let shown = site
        .follow(reader, "/invitations", "invitations", "invited_by")
        .await;
    assert_eq!(shown, [35, 30].map(|s| hex(account(s).as_bytes())));
    let mut exported: Vec<String> = site
        .export(reader)
        .await
        .iter()
        .map(|record| record["data"]["invited_by"].as_str().unwrap().to_owned())
        .collect();
    exported.sort();
    assert_eq!(exported, [30, 35].map(|s| hex(account(s).as_bytes())));

    let hidden = &paths[1];
    let reply = site.ask("POST", reader, &format!("{hidden}/accept")).await;
    reply.assert_refused(StatusCode::NOT_FOUND, "invitation_not_found");
    let list = hidden.rsplit_once('/').unwrap().0;
    let open = site.ask("GET", account(31), list).await;
    assert_eq!(open.column("invitations", "id").len(), 1);
}

#[sqlx::test]
async fn a_deleted_caller_gets_410_on_every_route(pool: PgPool) {
    let site = Site::start(pool).await;
    let project = site.project_of(1).await;
    let bob = site.person(2).await;
    let path = site.invited(account(1), &project, bob, "admin").await;
    for gone in [account(1), bob] {
        TestStanding::delete(&site.pool, gone).await;
        for (method, path) in [
            ("GET", "/invitations".to_owned()),
            ("GET", format!("/{project}/invitations")),
            ("GET", format!("/{project}/members")),
            ("POST", format!("{path}/accept")),
            ("DELETE", path.clone()),
            ("DELETE", member(&project, 1)),
            ("POST", format!("/{project}/leave")),
            ("POST", format!("/{project}/archive")),
        ] {
            let reply = site.ask(method, gone, &path).await;
            assert_eq!(reply.status, StatusCode::GONE, "{method} {path}");
        }
        let reply = site.invite(gone, &project, account(3), "admin").await;
        reply.assert_refused(StatusCode::GONE, "account_deleted");
        let path = member(&project, 1);
        let role = serde_json::json!({"role": "admin"});
        let reply = site.tell("PUT", gone, &path, role).await;
        reply.assert_refused(StatusCode::GONE, "account_deleted");
        let words = serde_json::json!({
            "name": "Beta", "description": "", "replaces": {"name": "Alpha", "description": ""},
        });
        let reply = site.tell("PUT", gone, &format!("/{project}"), words).await;
        reply.assert_refused(StatusCode::GONE, "account_deleted");
    }
}

/// The inviter is hidden from the moment the hub deletes the account, and
/// the erasure removes the id. The invitation stands.
#[sqlx::test]
async fn an_invitation_outlives_its_inviter_and_not_the_invited(pool: PgPool) {
    let site = Site::start(pool).await;
    let project = site.project_of(1).await;
    let admin = site.join(&project, 2, 1).await;
    let (bob, carol) = (site.person(3).await, site.person(4).await);
    let path = site.invited(admin, &project, bob, "contributor").await;
    site.invited(admin, &project, carol, "contributor").await;
    let export = site.export(bob).await;
    assert_eq!(export.len(), 1);
    assert_eq!(export[0]["kind"], "invitation");
    assert_eq!(export[0]["data"]["project"], project);
    assert_eq!(export[0]["data"]["invited_by"], hex(admin.as_bytes()));

    TestStanding::delete(&site.pool, admin).await;
    let own = site.ask("GET", bob, "/invitations").await;
    let list = format!("/{project}/invitations");
    let open = site.ask("GET", account(1), &list).await;
    let repeat = site.invite(account(1), &project, bob, "admin").await;
    let export = site.export(bob).await;
    for (label, invited_by) in [
        ("own list", &own.body["invitations"][0]["invited_by"]),
        ("project list", &open.body["invitations"][0]["invited_by"]),
        ("repeat", &repeat.body["invited_by"]),
        ("export", &export[0]["data"]["invited_by"]),
    ] {
        assert!(invited_by.is_null(), "{label}");
    }

    TestStanding::delete(&site.pool, carol).await;
    site.run_outbox().await;
    let rows: Vec<(Vec<u8>, Option<Vec<u8>>)> =
        sqlx::query_as("SELECT account, invited_by FROM projects.invitations")
            .fetch_all(&site.pool)
            .await
            .unwrap();
    assert_eq!(rows, [(bob.as_bytes().to_vec(), None)]);
    let reply = site.ask("POST", bob, &format!("{path}/accept")).await;
    reply.assert_status(StatusCode::OK);
}

/// When the owner's account goes, the admin who joined first becomes the
/// owner, one whose account a moderator closed only when no other is left.
/// When an admin's goes, the owner stays the owner. With no admin left the
/// project is archived, and who could read it still can.
#[sqlx::test]
async fn the_longest_serving_admin_follows_the_owner(pool: PgPool) {
    let site = Site::start(pool).await;
    let project = site.project_of(1).await;
    // The contributor joined before the admins, and account 3 before 2.
    for (seed, role, day) in [(4, 0, 1), (3, 1, 2), (2, 1, 3), (5, 1, 4)] {
        let member = site.join(&project, seed, role).await;
        sqlx::query("UPDATE projects.members SET joined_at = make_timestamptz(2026, 6, $1, 0, 0, 0) WHERE member = $2")
            .bind(day)
            .bind(&member.as_bytes()[..])
            .execute(&site.pool)
            .await
            .unwrap();
    }
    TestStanding::close(&site.pool, account(3)).await;
    site.erase(1).await;
    assert_eq!(site.role(2, &project).await, "owner");
    assert_eq!(site.role(3, &project).await, "admin");
    site.erase(5).await;
    assert_eq!(site.role(3, &project).await, "admin");
    site.erase(2).await;
    assert_eq!(site.role(3, &project).await, "owner");
    TestStanding::reopen(&site.pool).await;
    let bob = site.person(6).await;
    let path = site.invited(account(3), &project, bob, "admin").await;
    site.erase(3).await;
    let page = site.ask("GET", account(4), &format!("/{project}")).await;
    assert_eq!(page.body["role"], "contributor");
    assert!(page.body["archived_at"].is_i64(), "{:#}", page.body);
    // Nobody becomes a member of an archived project.
    let reply = site.ask("POST", bob, &format!("{path}/accept")).await;
    reply.assert_refused(StatusCode::NOT_FOUND, "invitation_not_found");
    site.erase(4).await;
    assert_eq!(
        site.count("SELECT count(*) FROM projects.projects").await,
        0
    );
}
