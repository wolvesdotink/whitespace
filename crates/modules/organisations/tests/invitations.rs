//! What an admin, a member and an invited person see of an organisation's
//! invitations and members, and what an erased account leaves.

use crate::common;

use axum::http::StatusCode;
use common::{Site, TestBlockCheck, TestStanding, account, hex};
use sqlx::PgPool;

/// The caller's right to send this invitation comes before everything the
/// answer could tell about the target.
#[sqlx::test]
async fn a_role_invites_up_to_itself(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = site.org_of(1).await;
    for (seed, role) in [(2, 2), (3, 1), (4, 0)] {
        site.join(&org, seed, role).await;
    }
    // Everybody has a block with account 90, and account 99 does not exist.
    site.person(90).await;
    for seed in 1..5 {
        TestBlockCheck::block(&site.pool, account(90), account(seed)).await;
    }
    for seed in 10..14 {
        site.person(seed).await;
    }
    for (caller, target, role, status, code) in [
        (1, 10, "member", 201, ""),
        (1, 11, "owner", 201, ""),
        (2, 12, "editor", 201, ""),
        (2, 13, "admin", 201, ""),
        (2, 90, "owner", 422, "invalid_role"),
        (2, 99, "owner", 422, "invalid_role"),
        (1, 90, "contributor", 422, "invalid_role"),
        (1, 90, "owner", 422, "cannot_invite_account"),
        (3, 90, "member", 403, "forbidden"),
        (4, 99, "member", 403, "forbidden"),
        (1, 4, "admin", 409, "already_a_member"),
    ] {
        let label = format!("{caller} invites {target} as {role}");
        let reply = site
            .invite(account(caller), &org, account(target), role)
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
async fn every_account_that_cannot_be_invited_gets_one_refusal(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = site.org_of(1).await;
    let owner = account(1);
    TestStanding::delete(&site.pool, site.person(98).await).await;
    TestBlockCheck::block(&site.pool, site.person(97).await, owner).await;
    TestBlockCheck::block(&site.pool, owner, site.person(96).await).await;

    let first = site.invite(owner, &org, account(99), "admin").await;
    first.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "cannot_invite_account");
    for (label, target) in [
        ("a deleted account", 98),
        ("an account that blocks the caller", 97),
        ("an account the caller blocks", 96),
        ("the caller", 1),
    ] {
        let reply = site.invite(owner, &org, account(target), "admin").await;
        assert_eq!(reply, first, "{label}");
    }
}

#[sqlx::test]
async fn a_repeated_invite_returns_the_open_one(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = site.org_of(1).await;
    let bob = site.person(2).await;
    let first = site.invite(account(1), &org, bob, "member").await;
    let id = first.assert_status(StatusCode::CREATED)["id"]
        .as_str()
        .unwrap();
    let path = format!("/organisations/{org}/invitations/{id}");
    assert_eq!(first.header("location"), Some(path.as_str()));
    let second = site.invite(account(1), &org, bob, "admin").await;
    assert_eq!(second.assert_status(StatusCode::OK), &first.body);
}

#[sqlx::test]
async fn an_organisation_holds_a_hundred_open_invitations(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = site.org_of(1).await;
    sqlx::query(
        "INSERT INTO organisations.invitations (id, organisation, account, role)
         SELECT decode(lpad(to_hex(n), 32, '0'), 'hex'), $1,
                decode(lpad(to_hex(n), 32, '0'), 'hex'), 0
         FROM generate_series(1, 99) n",
    )
    .bind(ws_core::parse_hex::<16>(org.as_bytes()).unwrap())
    .execute(&site.pool)
    .await
    .unwrap();
    let (last, over) = (site.person(2).await, site.person(3).await);
    site.invited(account(1), &org, last, "admin").await;
    let refused = site.invite(account(1), &org, over, "admin").await;
    refused.assert_refused(StatusCode::CONFLICT, "invitation_limit_reached");
}

#[sqlx::test]
async fn a_gone_invitation_cannot_be_accepted(pool: PgPool) {
    let site = Site::start(pool).await;
    let owner = account(1);
    let org = site.org_of(1).await;
    site.join(&org, 2, 2).await;
    let bob = site.person(3).await;
    for (label, remover) in [("declined", 3), ("withdrawn by an admin", 2)] {
        let path = site.invited(owner, &org, bob, "member").await;
        for _ in 0..2 {
            let reply = site.ask("DELETE", account(remover), &path).await;
            assert_eq!(reply.status, StatusCode::NO_CONTENT, "{label}");
        }
        let reply = site.ask("POST", bob, &format!("{path}/accept")).await;
        reply.assert_refused(StatusCode::NOT_FOUND, "invitation_not_found");
        let joined = "SELECT count(*) FROM organisations.members WHERE role = 0";
        assert_eq!(site.count(joined).await, 0, "{label}");
    }

    let closing = site.org_of(4).await;
    let path = site.invited(account(4), &closing, bob, "admin").await;
    site.erase(4).await;
    let reply = site.ask("POST", bob, &format!("{path}/accept")).await;
    reply.assert_refused(StatusCode::NOT_FOUND, "invitation_not_found");
}

/// The id of an invitation gives nobody but its account a role, and an
/// admin of another organisation cannot withdraw or read it.
#[sqlx::test]
async fn an_invitation_counts_for_one_account_in_one_organisation(pool: PgPool) {
    let site = Site::start(pool).await;
    let (alpha, beta) = (site.org_of(1).await, site.org_of(2).await);
    let (bob, carol) = (site.person(3).await, site.person(4).await);
    let path = site.invited(account(1), &alpha, bob, "admin").await;
    let through_beta = path.replace(&alpha, &beta);
    site.invited(account(1), &alpha, carol, "member").await;
    site.invited(account(2), &beta, bob, "member").await;

    for (label, who, path) in [
        ("another invited person", carol, &path),
        ("through the other organisation", bob, &through_beta),
    ] {
        let reply = site.ask("POST", who, &format!("{path}/accept")).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{label}");
    }
    site.ask("DELETE", account(2), &through_beta).await;
    for (seed, org, invited) in [(1, &alpha, 2), (2, &beta, 1)] {
        let open = format!("/{org}/invitations");
        let reply = site.ask("GET", account(seed), &open).await;
        assert_eq!(reply.column("invitations", "id").len(), invited);
        let members = format!("/{org}/members");
        let reply = site.ask("GET", account(seed), &members).await;
        let accounts = reply.column("members", "account");
        assert_eq!(accounts, [hex(account(seed).as_bytes())]);
    }
}

#[sqlx::test]
async fn a_member_reads_the_members_and_an_admin_the_invitations(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = site.org_of(1).await;
    site.join(&org, 2, 2).await;
    site.join(&org, 3, 1).await;
    let bob = site.person(4).await;
    let path = site.invited(account(1), &org, bob, "admin").await;

    let (members, open) = (format!("/{org}/members"), format!("/{org}/invitations"));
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
    // Whether the invitation exists or not.
    let missing = format!("{open}/{}", hex(&[0xaa; 16]));
    for (method, path) in [("GET", &open), ("DELETE", &path), ("DELETE", &missing)] {
        let reply = site.ask(method, account(3), path).await;
        reply.assert_refused(StatusCode::FORBIDDEN, "forbidden");
    }
}

/// Rows made in one instant have the order of their ids, so a cursor
/// skips and repeats none. A list refuses the cursor of another.
#[sqlx::test]
async fn each_list_pages_over_every_row_once(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = site.org_of(1).await;
    for seed in 2..5 {
        site.join(&org, seed, 0).await;
        site.invited(account(1), &org, site.person(seed + 10).await, "admin")
            .await;
    }
    site.run(&[
        "UPDATE organisations.members SET joined_at = '2026-06-15 12:00:00.000100+00'",
        "UPDATE organisations.invitations SET created_at = '2026-06-15 12:00:00.000100+00'",
    ])
    .await;
    for (list, key, seeds) in [
        ("members", "members", vec![1, 2, 3, 4]),
        ("invitations", "invitations", vec![12, 13, 14]),
    ] {
        let path = format!("/{org}/{list}");
        let mut found = site.follow(account(1), &path, key, "account").await;
        found.sort();
        let all: Vec<String> = seeds.iter().map(|&s| hex(account(s).as_bytes())).collect();
        assert_eq!(found, all, "{list}");
    }

    let members = format!("/{org}/members?limit=1");
    let page = site.ask("GET", account(1), &members).await;
    let cursor = page.body["next_cursor"].as_str().unwrap();
    let other = format!("/{org}/invitations?cursor={cursor}");
    let reply = site.ask("GET", account(1), &other).await;
    reply.assert_refused(StatusCode::BAD_REQUEST, "invalid_cursor");
}

/// An invitation with a block between the reader and its inviter is not on
/// the reader's list and cannot be accepted. Neither the length of a page
/// nor its cursor nor the export tells of it. The organisation still sees it.
#[sqlx::test]
async fn a_page_of_own_invitations_does_not_tell_of_a_block(pool: PgPool) {
    let site = Site::start(pool).await;
    let reader = site.person(40).await;
    let mut paths = Vec::new();
    // The oldest and the third newest inviter have no block with the reader.
    for seed in 30..38 {
        let org = site.org_of(seed).await;
        paths.push(site.invited(account(seed), &org, reader, "admin").await);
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

/// Two accepts that both reached the invitation make one member, and both
/// answer with the membership.
#[sqlx::test]
async fn two_accepts_at_once_make_one_membership(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = site.org_of(1).await;
    let bob = site.person(2).await;
    let accept = site.invited(account(1), &org, bob, "admin").await + "/accept";

    let mut held = site.pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM organisations.invitations FOR UPDATE")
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
    assert_eq!(body["organisation"], org);
    assert_eq!(body["role"], "admin");
    assert_eq!(second, first);
    let admins = "SELECT count(*) FROM organisations.members WHERE role = 2";
    assert_eq!(site.count(admins).await, 1);
    let open = site.ask("GET", bob, "/invitations").await;
    assert!(open.column("invitations", "id").is_empty());
    // A repeat finds no invitation, but the membership.
    assert_eq!(site.ask("POST", bob, &accept).await, first);
}

/// The inviter is hidden from the moment the hub deletes the account, and
/// the erasure removes the id. The invitation stands.
#[sqlx::test]
async fn an_invitation_goes_with_the_invited_and_not_with_the_inviter(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = site.org_of(1).await;
    let admin = site.join(&org, 2, 2).await;
    let (bob, carol) = (site.person(3).await, site.person(4).await);
    let path = site.invited(admin, &org, bob, "member").await;
    site.invited(admin, &org, carol, "member").await;
    let export = site.export(bob).await;
    assert_eq!(export.len(), 1);
    assert_eq!(export[0]["kind"], "invitation");
    assert_eq!(export[0]["data"]["organisation"], org);
    assert_eq!(export[0]["data"]["invited_by"], hex(admin.as_bytes()));

    TestStanding::delete(&site.pool, admin).await;
    let own = site.ask("GET", bob, "/invitations").await;
    let list = format!("/{org}/invitations");
    let open = site.ask("GET", account(1), &list).await;
    let repeat = site.invite(account(1), &org, bob, "admin").await;
    let export = site.export(bob).await;
    for (label, invited_by) in [
        ("own list", &own.body["invitations"][0]["invited_by"]),
        (
            "organisation list",
            &open.body["invitations"][0]["invited_by"],
        ),
        ("repeat", &repeat.body["invited_by"]),
        ("export", &export[0]["data"]["invited_by"]),
    ] {
        assert!(invited_by.is_null(), "{label}");
    }

    TestStanding::delete(&site.pool, carol).await;
    site.run_outbox().await;
    let rows: Vec<(Vec<u8>, Option<Vec<u8>>)> =
        sqlx::query_as("SELECT account, invited_by FROM organisations.invitations")
            .fetch_all(&site.pool)
            .await
            .unwrap();
    assert_eq!(rows, [(bob.as_bytes().to_vec(), None)]);
    let reply = site.ask("POST", bob, &format!("{path}/accept")).await;
    reply.assert_status(StatusCode::OK);
}
