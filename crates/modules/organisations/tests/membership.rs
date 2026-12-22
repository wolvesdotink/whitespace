//! Tests for changing roles, removing members and leaving.

mod common;

use axum::http::StatusCode;
use common::{Site, TestStanding, account, hex};

/// Creates an organisation owned by `owner_seed` and returns its id.
async fn create_org(site: &Site, owner_seed: u8) -> String {
    let owner = account(owner_seed);
    TestStanding::add(&site.pool, owner).await;
    let key = hex(&[owner_seed; 16]);
    let reply = site
        .create(owner, "Test Org", "A test organisation", &key)
        .await;
    reply.assert_status(StatusCode::CREATED);
    reply.body["id"].as_str().unwrap().to_owned()
}

/// Inserts `account_seed` as a member with `role` directly.
async fn insert_member(site: &Site, org_id: &str, account_seed: u8, role: i16) {
    let acct = account(account_seed);
    TestStanding::add(&site.pool, acct).await;
    let org_bytes = common::hex_to_bytes(org_id);
    sqlx::query(
        "INSERT INTO organisations.members (organisation, account, role)
         VALUES ($1, $2, $3)
         ON CONFLICT (organisation, account) DO UPDATE SET role = $3",
    )
    .bind(&org_bytes)
    .bind(&acct.as_bytes()[..])
    .bind(role)
    .execute(&site.pool)
    .await
    .unwrap();
}

// --- Role changes ---

/// Who may set which role on whom: a table over caller role, target
/// role and new role.
#[sqlx::test]
async fn set_role_permissions(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    // 1 = owner, 2 = admin, 3 = editor, 4 = member
    insert_member(&site, &org_id, 2, 2).await; // admin
    insert_member(&site, &org_id, 3, 1).await; // editor
    insert_member(&site, &org_id, 4, 0).await; // member
    insert_member(&site, &org_id, 5, 3).await; // second owner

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
        // Member and editor cannot change roles.
        (
            3,
            4,
            "editor",
            StatusCode::FORBIDDEN,
            Some("forbidden"),
            "editor cannot change roles",
        ),
        (
            4,
            3,
            "admin",
            StatusCode::FORBIDDEN,
            Some("forbidden"),
            "member cannot change roles",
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
}

/// A caller may step down (lower their own role) but not promote
/// themselves.
#[sqlx::test]
async fn self_role_change(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    insert_member(&site, &org_id, 2, 2).await; // admin
    insert_member(&site, &org_id, 3, 3).await; // second owner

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

    // Admin cannot promote themselves to owner (invalid_role, not forbidden,
    // because admin may not give owner at all).
    let reply = site
        .set_role(account(2), &org_id, &target(2), "owner")
        .await;
    reply.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "invalid_role");

    // Admin steps down to member.
    let reply = site
        .set_role(account(2), &org_id, &target(2), "member")
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body["role"], "member");
}

/// Setting the role a member already has returns the membership
/// unchanged.
#[sqlx::test]
async fn set_same_role_is_noop(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    insert_member(&site, &org_id, 2, 2).await; // admin

    let target = hex(account(2).as_bytes());
    let reply = site.set_role(account(1), &org_id, &target, "admin").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body["role"], "admin");
}

// --- Last owner ---

/// The last owner cannot step down, be removed or leave.
#[sqlx::test]
async fn last_owner_in_each_route(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    insert_member(&site, &org_id, 2, 2).await; // admin

    let owner_hex = hex(account(1).as_bytes());

    // Cannot step down.
    let reply = site
        .set_role(account(1), &org_id, &owner_hex, "admin")
        .await;
    reply.assert_refused(StatusCode::CONFLICT, "last_owner");

    // Cannot be removed.
    let reply = site.remove_member(account(1), &org_id, &owner_hex).await;
    reply.assert_refused(StatusCode::CONFLICT, "last_owner");

    // Cannot leave.
    let reply = site.leave(account(1), &org_id).await;
    reply.assert_refused(StatusCode::CONFLICT, "last_owner");
}

/// Two owners stepping down at the same time: exactly one succeeds.
#[sqlx::test]
async fn two_owners_step_down_at_once(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    insert_member(&site, &org_id, 2, 3).await; // second owner

    let owner1_hex = hex(account(1).as_bytes());
    let owner2_hex = hex(account(2).as_bytes());

    // Both step down concurrently.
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

// --- Removing a member ---

/// Who may remove whom.
#[sqlx::test]
async fn remove_member_permissions(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    insert_member(&site, &org_id, 2, 2).await; // admin
    insert_member(&site, &org_id, 3, 1).await; // editor
    insert_member(&site, &org_id, 4, 0).await; // member
    insert_member(&site, &org_id, 5, 3).await; // second owner
    insert_member(&site, &org_id, 6, 2).await; // second admin

    let target = |seed: u8| hex(account(seed).as_bytes());

    // Owner removes anyone.
    let reply = site.remove_member(account(1), &org_id, &target(4)).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "owner removes member");

    // Restore for the next test.
    insert_member(&site, &org_id, 4, 0).await;

    // Owner removes an owner.
    let reply = site.remove_member(account(1), &org_id, &target(5)).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "owner removes owner");

    // Admin removes member.
    let reply = site.remove_member(account(2), &org_id, &target(4)).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "admin removes member");

    // Admin removes editor.
    let reply = site.remove_member(account(6), &org_id, &target(3)).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "admin removes editor");

    // Admin removes another admin.
    let reply = site.remove_member(account(2), &org_id, &target(6)).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "admin removes admin");

    // Admin cannot remove an owner.
    insert_member(&site, &org_id, 7, 2).await; // new admin
    let reply = site.remove_member(account(7), &org_id, &target(1)).await;
    reply.assert_refused(StatusCode::FORBIDDEN, "forbidden");

    // Member below admin cannot remove.
    insert_member(&site, &org_id, 8, 0).await;
    let reply = site.remove_member(account(8), &org_id, &target(4)).await;
    reply.assert_refused(StatusCode::FORBIDDEN, "forbidden");
}

/// Removing someone not a member answers 204 (convergent).
#[sqlx::test]
async fn remove_absent_member_converges(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;

    let stranger = hex(account(99).as_bytes());
    let reply = site.remove_member(account(1), &org_id, &stranger).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);

    // Repeat.
    let reply = site.remove_member(account(1), &org_id, &stranger).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
}

/// A non-member caller gets 204, telling nobody whether the org exists.
#[sqlx::test]
async fn remove_by_non_member_tells_nothing(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;

    let outsider = account(50);
    TestStanding::add(&site.pool, outsider).await;
    let target = hex(account(1).as_bytes());
    let reply = site.remove_member(outsider, &org_id, &target).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);

    // Also for a non-existent org.
    let reply = site
        .remove_member(outsider, &hex(&[0xaa; 16]), &target)
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
}

// --- Leaving ---

/// A member leaves and the repeat converges.
#[sqlx::test]
async fn leave_and_repeat(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    insert_member(&site, &org_id, 2, 0).await; // member

    let reply = site.leave(account(2), &org_id).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);

    // The member is gone.
    assert_eq!(site.membership_count(account(2)).await, 0);

    // A repeat converges.
    let reply = site.leave(account(2), &org_id).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
}

/// A removed admin's next invite is refused.
#[sqlx::test]
async fn removed_admin_cannot_invite(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    insert_member(&site, &org_id, 2, 2).await; // admin

    // The admin can invite.
    let target = account(10);
    TestStanding::add(&site.pool, target).await;
    let reply = site
        .invite(account(2), &org_id, &hex(target.as_bytes()), "member")
        .await;
    assert_eq!(reply.status, StatusCode::CREATED);

    // Remove the admin.
    let admin_hex = hex(account(2).as_bytes());
    let reply = site.remove_member(account(1), &org_id, &admin_hex).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);

    // The removed admin's next invite is refused.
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
    let org_id = create_org(&site, 1).await;
    insert_member(&site, &org_id, 2, 2).await; // admin

    let target = account(10);
    TestStanding::add(&site.pool, target).await;
    let reply = site
        .invite(account(2), &org_id, &hex(target.as_bytes()), "member")
        .await;
    assert_eq!(reply.status, StatusCode::CREATED);

    // Remove the admin who sent the invitation.
    let admin_hex = hex(account(2).as_bytes());
    let reply = site.remove_member(account(1), &org_id, &admin_hex).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);

    // The invitation is still open.
    assert_eq!(site.invitation_count().await, 1);

    // The target can still accept it.
    let inv_id = site.my_invitations(target, "").await.body["invitations"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let reply = site.accept(target, &org_id, &inv_id).await;
    assert_eq!(reply.status, StatusCode::OK);
}
