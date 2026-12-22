//! Tests for changing roles, removing members and leaving.

mod common;

use axum::http::StatusCode;
use common::{Site, TestStanding, account, hex};

/// Who may set which role on whom: a table over caller role, target
/// role and new role.
#[sqlx::test]
async fn set_role_permissions(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = site.create_org(1).await;
    // 1 = owner, 2 = admin, 3 = editor, 4 = member
    site.insert_member(&org_id, 2, 2).await; // admin
    site.insert_member(&org_id, 3, 1).await; // editor
    site.insert_member(&org_id, 4, 0).await; // member
    site.insert_member(&org_id, 5, 3).await; // second owner

    let outsider = account(50);
    TestStanding::add(&site.pool, outsider).await;

    let target = |seed: u8| hex(account(seed).as_bytes());

    type Case = (
        u8,
        u8,
        &'static str,
        StatusCode,
        Option<&'static str>,
        &'static str,
    );
    let cases: &[Case] = &[
        // Owner changes others.
        (
            1,
            4,
            "editor",
            StatusCode::OK,
            None,
            "owner promotes member to editor",
        ),
        (
            1,
            4,
            "admin",
            StatusCode::OK,
            None,
            "owner promotes member to admin",
        ),
        (
            1,
            4,
            "owner",
            StatusCode::OK,
            None,
            "owner promotes member to owner",
        ),
        (
            1,
            4,
            "member",
            StatusCode::OK,
            None,
            "owner demotes back to member",
        ),
        (
            1,
            3,
            "admin",
            StatusCode::OK,
            None,
            "owner promotes editor to admin",
        ),
        (
            1,
            3,
            "member",
            StatusCode::OK,
            None,
            "owner demotes editor to member",
        ),
        (
            1,
            3,
            "editor",
            StatusCode::OK,
            None,
            "owner sets editor back",
        ),
        (
            1,
            2,
            "member",
            StatusCode::OK,
            None,
            "owner demotes admin to member",
        ),
        (1, 2, "admin", StatusCode::OK, None, "owner sets admin back"),
        (
            1,
            5,
            "admin",
            StatusCode::OK,
            None,
            "owner demotes other owner to admin",
        ),
        (
            1,
            5,
            "owner",
            StatusCode::OK,
            None,
            "owner sets other owner back",
        ),
        // Admin changes others within range.
        (
            2,
            4,
            "editor",
            StatusCode::OK,
            None,
            "admin promotes member to editor",
        ),
        (
            2,
            4,
            "admin",
            StatusCode::OK,
            None,
            "admin promotes member to admin",
        ),
        (
            2,
            4,
            "member",
            StatusCode::OK,
            None,
            "admin demotes member back",
        ),
        (
            2,
            3,
            "admin",
            StatusCode::OK,
            None,
            "admin promotes editor to admin",
        ),
        (
            2,
            3,
            "editor",
            StatusCode::OK,
            None,
            "admin sets editor back",
        ),
        // Admin cannot give owner.
        (
            2,
            4,
            "owner",
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_role"),
            "admin cannot set role to owner",
        ),
        // Admin cannot change an owner.
        (
            2,
            1,
            "admin",
            StatusCode::FORBIDDEN,
            Some("forbidden"),
            "admin cannot change an owner",
        ),
        // Member and editor cannot change others.
        (
            3,
            4,
            "editor",
            StatusCode::FORBIDDEN,
            Some("forbidden"),
            "editor cannot change others",
        ),
        (
            4,
            3,
            "admin",
            StatusCode::FORBIDDEN,
            Some("forbidden"),
            "member cannot change others",
        ),
        // Same role returns unchanged (folded from set_same_role_is_noop).
        (1, 2, "admin", StatusCode::OK, None, "same role unchanged"),
        // Self step-down (S1): editor steps down to member.
        (
            3,
            3,
            "member",
            StatusCode::OK,
            None,
            "editor steps down to member",
        ),
        // Non-member and absent target get the same 404.
        (
            50,
            4,
            "editor",
            StatusCode::NOT_FOUND,
            Some("not_found"),
            "non-member cannot set role",
        ),
        (
            1,
            99,
            "editor",
            StatusCode::NOT_FOUND,
            Some("not_found"),
            "absent target gets not_found",
        ),
    ];

    for &(caller_seed, target_seed, new_role, status, code, label) in cases {
        let reply = site
            .set_role(
                account(caller_seed),
                &org_id,
                &target(target_seed),
                new_role,
            )
            .await;
        assert_eq!(reply.status, status, "{label}: got {:#}", reply.body);
        if let Some(code) = code {
            assert_eq!(reply.body["code"], code, "{label}");
        }
    }

    // Missing org answers the same 404.
    let reply = site
        .set_role(account(1), &hex(&[0xaa; 16]), &target(4), "editor")
        .await;
    reply.assert_refused(StatusCode::NOT_FOUND, "not_found");

    // Unknown role in the body.
    let reply = site
        .set_role(account(1), &org_id, &target(4), "superadmin")
        .await;
    reply.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "invalid_role");
}

/// A caller may step down but not promote themselves. A retry returns
/// 200 unchanged.
#[sqlx::test]
async fn self_role_change(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = site.create_org(1).await;
    site.insert_member(&org_id, 2, 2).await; // admin
    site.insert_member(&org_id, 3, 3).await; // second owner
    let target = |seed: u8| hex(account(seed).as_bytes());

    // Owner steps down to admin (another owner exists).
    let reply = site
        .set_role(account(1), &org_id, &target(1), "admin")
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{:#}", reply.body);
    assert_eq!(reply.body["role"], "admin");

    // Restore owner 1.
    let reply = site
        .set_role(account(3), &org_id, &target(1), "owner")
        .await;
    assert_eq!(reply.status, StatusCode::OK);

    // Admin cannot promote themselves to owner.
    let reply = site
        .set_role(account(2), &org_id, &target(2), "owner")
        .await;
    reply.assert_refused(StatusCode::FORBIDDEN, "forbidden");

    // Admin steps down to member. Retry returns 200 unchanged.
    let reply = site
        .set_role(account(2), &org_id, &target(2), "member")
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body["role"], "member");
    let reply = site
        .set_role(account(2), &org_id, &target(2), "member")
        .await;
    assert_eq!(reply.status, StatusCode::OK, "retry of step-down");
}

/// The last owner cannot step down, be removed or leave. An owner
/// leaves when another owner stays, then the last owner cannot leave.
#[sqlx::test]
async fn last_owner_in_each_route(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = site.create_org(1).await;
    site.insert_member(&org_id, 2, 2).await; // admin
    site.insert_member(&org_id, 3, 3).await; // second owner
    let owner_hex = hex(account(1).as_bytes());

    // An owner leaves while another owner stays.
    let reply = site.leave(account(3), &org_id).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "second owner leaves");

    // An owner whose account the hub deleted is none, also before the
    // erasure has run: it would find no owner and could close the
    // organisation. So account 1 is the last owner.
    site.insert_member(&org_id, 4, 3).await;
    TestStanding::delete_no_outbox(&site.pool, account(4)).await;
    let reply = site
        .set_role(account(1), &org_id, &owner_hex, "admin")
        .await;
    reply.assert_refused(StatusCode::CONFLICT, "last_owner");
    let reply = site.remove_member(account(1), &org_id, &owner_hex).await;
    reply.assert_refused(StatusCode::CONFLICT, "last_owner");
    let reply = site.leave(account(1), &org_id).await;
    reply.assert_refused(StatusCode::CONFLICT, "last_owner");
}

/// Two owners stepping down at the same time: exactly one succeeds.
#[sqlx::test]
async fn two_owners_step_down_at_once(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = site.create_org(1).await;
    site.insert_member(&org_id, 2, 3).await; // second owner

    let owner1_hex = hex(account(1).as_bytes());
    let owner2_hex = hex(account(2).as_bytes());

    let (r1, r2) = tokio::join!(
        site.set_role(account(1), &org_id, &owner1_hex, "admin"),
        site.set_role(account(2), &org_id, &owner2_hex, "admin"),
    );

    let succeeded = [&r1, &r2]
        .iter()
        .filter(|r| r.status == StatusCode::OK)
        .count();
    let refused = [&r1, &r2]
        .iter()
        .filter(|r| r.status == StatusCode::CONFLICT && r.body["code"] == "last_owner")
        .count();
    assert_eq!(succeeded, 1, "exactly one succeeds: {r1:?} {r2:?}");
    assert_eq!(refused, 1, "exactly one refused: {r1:?} {r2:?}");
}

/// Who may remove whom. Includes convergent cases.
#[sqlx::test]
async fn remove_member_permissions(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = site.create_org(1).await;
    site.insert_member(&org_id, 2, 2).await; // admin
    site.insert_member(&org_id, 3, 1).await; // editor
    site.insert_member(&org_id, 4, 0).await; // member
    site.insert_member(&org_id, 5, 3).await; // second owner
    site.insert_member(&org_id, 6, 2).await; // second admin

    let target = |seed: u8| hex(account(seed).as_bytes());

    // Owner removes anyone.
    let reply = site.remove_member(account(1), &org_id, &target(4)).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "owner removes member");
    site.insert_member(&org_id, 4, 0).await;

    let reply = site.remove_member(account(1), &org_id, &target(5)).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "owner removes owner");

    // Admin removes within range.
    let reply = site.remove_member(account(2), &org_id, &target(4)).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "admin removes member");
    let reply = site.remove_member(account(6), &org_id, &target(3)).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "admin removes editor");
    let reply = site.remove_member(account(2), &org_id, &target(6)).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "admin removes admin");

    // Admin cannot remove an owner.
    site.insert_member(&org_id, 7, 2).await;
    let reply = site.remove_member(account(7), &org_id, &target(1)).await;
    reply.assert_refused(StatusCode::FORBIDDEN, "forbidden");

    // Member below admin cannot remove.
    site.insert_member(&org_id, 8, 0).await;
    let reply = site.remove_member(account(8), &org_id, &target(4)).await;
    reply.assert_refused(StatusCode::FORBIDDEN, "forbidden");

    // Removing someone not a member answers 204 and converges.
    let stranger = hex(account(99).as_bytes());
    let reply = site.remove_member(account(1), &org_id, &stranger).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "absent target");
    let reply = site.remove_member(account(1), &org_id, &stranger).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "absent repeat");
}

/// A stranger gets one answer from each writing route for a real
/// organisation and for an id that does not exist, without waiting for a
/// lock that only a real organisation can have, and changes nothing.
#[sqlx::test]
async fn a_stranger_learns_nothing(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = site.create_org(1).await;
    let (bob, stranger) = (account(2), account(50));
    TestStanding::add(&site.pool, bob).await;
    TestStanding::add(&site.pool, stranger).await;
    let (owner, bob) = (hex(account(1).as_bytes()), hex(bob.as_bytes()));
    let invited = site.invite(account(1), &org_id, &bob, "member").await;
    let inv = invited.body["id"].as_str().unwrap().to_owned();
    let nowhere = hex(&[0xaa; 16]);

    let mut held = site.pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM organisations.organisations FOR UPDATE")
        .execute(&mut *held)
        .await
        .unwrap();
    let ask = async |org: &str, inv: &str| {
        let replies = async {
            [
                site.invite(stranger, org, &bob, "member").await,
                site.accept(stranger, org, inv).await,
                site.set_role(stranger, org, &owner, "member").await,
                site.remove_invitation(stranger, org, inv).await,
                site.remove_member(stranger, org, &owner).await,
                site.leave(stranger, org).await,
            ]
        };
        tokio::time::timeout(std::time::Duration::from_secs(20), replies)
            .await
            .expect("a stranger waits for the organisation's lock")
    };
    let real = ask(&org_id, &inv).await;
    let statuses = real.each_ref().map(|reply| reply.status.as_u16());
    assert_eq!(statuses, [404, 404, 404, 204, 204, 204]);
    assert_eq!(ask(&org_id, &nowhere).await, real);
    assert_eq!(ask(&nowhere, &nowhere).await, real);
    held.rollback().await.unwrap();
    assert_eq!(site.membership_count(account(1)).await, 1);
    assert_eq!(site.invitation_count().await, 1);
}

/// An invite that waited for a demotion or a removal of its caller sees it.
#[sqlx::test]
async fn an_invite_counts_the_role_after_the_wait(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = site.create_org(1).await;
    let target = account(9);
    TestStanding::add(&site.pool, target).await;
    let target = hex(target.as_bytes());
    for (change, code) in [
        (
            "UPDATE organisations.members SET role = 0 WHERE role = 2",
            "forbidden",
        ),
        (
            "DELETE FROM organisations.members WHERE role = 2",
            "not_found",
        ),
    ] {
        site.insert_member(&org_id, 2, 2).await;
        let mut held = site.pool.begin().await.unwrap();
        for sql in [
            "SELECT 1 FROM organisations.organisations FOR UPDATE",
            change,
        ] {
            sqlx::query(sql).execute(&mut *held).await.unwrap();
        }
        let (reply, ()) =
            tokio::join!(site.invite(account(2), &org_id, &target, "member"), async {
                site.until_waiting(1).await;
                held.commit().await.unwrap();
            });
        assert_eq!(reply.body["code"], code, "{:#}", reply.body);
    }
}

/// A member leaves and the repeat converges.
#[sqlx::test]
async fn leave_and_repeat(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = site.create_org(1).await;
    site.insert_member(&org_id, 2, 0).await;

    let reply = site.leave(account(2), &org_id).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    assert_eq!(site.membership_count(account(2)).await, 0);

    let reply = site.leave(account(2), &org_id).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
}

/// A replayed creation returns the caller's current role, and a caller
/// who left gets 404 without a second organisation.
#[sqlx::test]
async fn creation_replay_after_role_change(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = site.create_org(1).await;
    site.insert_member(&org_id, 2, 3).await;

    let owner_hex = hex(account(1).as_bytes());
    let reply = site
        .set_role(account(2), &org_id, &owner_hex, "admin")
        .await;
    assert_eq!(reply.status, StatusCode::OK);

    let key = hex(&[1u8; 16]);
    let reply = site
        .create(account(1), "Test Org", "A test organisation", &key)
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body["role"], "admin", "role after step-down");

    let reply = site.leave(account(1), &org_id).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);

    let reply = site
        .create(account(1), "Test Org", "A test organisation", &key)
        .await;
    reply.assert_refused(StatusCode::NOT_FOUND, "not_found");
    assert_eq!(site.org_count().await, 1, "no second organisation");
}

/// A removed admin's next invite is refused.
#[sqlx::test]
async fn removed_admin_cannot_invite(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = site.create_org(1).await;
    site.insert_member(&org_id, 2, 2).await;

    let target = account(10);
    TestStanding::add(&site.pool, target).await;
    let reply = site
        .invite(account(2), &org_id, &hex(target.as_bytes()), "member")
        .await;
    assert_eq!(reply.status, StatusCode::CREATED);

    let admin_hex = hex(account(2).as_bytes());
    let reply = site.remove_member(account(1), &org_id, &admin_hex).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);

    let target2 = account(11);
    TestStanding::add(&site.pool, target2).await;
    let reply = site
        .invite(account(2), &org_id, &hex(target2.as_bytes()), "member")
        .await;
    reply.assert_refused(StatusCode::NOT_FOUND, "not_found");
}

/// An invitation a removed member sent stays open.
#[sqlx::test]
async fn invitation_survives_sender_removal(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = site.create_org(1).await;
    site.insert_member(&org_id, 2, 2).await;

    let target = account(10);
    TestStanding::add(&site.pool, target).await;
    let reply = site
        .invite(account(2), &org_id, &hex(target.as_bytes()), "member")
        .await;
    assert_eq!(reply.status, StatusCode::CREATED);

    let admin_hex = hex(account(2).as_bytes());
    let reply = site.remove_member(account(1), &org_id, &admin_hex).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);

    assert_eq!(site.invitation_count().await, 1);

    let inv_id = site.my_invitations(target, "").await.body["invitations"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let reply = site.accept(target, &org_id, &inv_id).await;
    assert_eq!(reply.status, StatusCode::OK);
}
