//! Tests for invitations: inviting, accepting, declining, withdrawing,
//! the lists, the neutral refusal, the limit, deletion and the export.

mod common;

use axum::http::StatusCode;
use common::{Site, TestBlockCheck, TestStanding, account, hex};

/// Creates an organisation owned by `owner` and returns its id.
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

/// Makes `account_seed` an admin by inserting directly (no invite flow
/// for the admin who will invite others).
async fn make_admin(site: &Site, org_id: &str, account_seed: u8) {
    let acct = account(account_seed);
    TestStanding::add(&site.pool, acct).await;
    let org_bytes = common::hex_to_bytes(org_id);
    sqlx::query(
        "INSERT INTO organisations.members (organisation, account, role)
         VALUES ($1, $2, 2)
         ON CONFLICT (organisation, account) DO UPDATE SET role = 2",
    )
    .bind(&org_bytes)
    .bind(&acct.as_bytes()[..])
    .execute(&site.pool)
    .await
    .unwrap();
}

// --- Tests ---

#[sqlx::test]
async fn an_owner_invites_a_member(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    let target = account(2);
    TestStanding::add(&site.pool, target).await;

    let reply = site
        .invite(account(1), &org_id, &hex(target.as_bytes()), "member")
        .await;
    reply.assert_status(StatusCode::CREATED);
    assert_eq!(reply.body["role"], "member");
    assert_eq!(reply.body["organisation"], org_id);
    assert!(reply.body["id"].is_string());
    assert!(reply.body["invited_by"].is_string());
    assert!(reply.body["invited_at"].is_number());
    assert!(reply.header("location").is_some());
}

#[sqlx::test]
async fn an_admin_invites_an_editor(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    make_admin(&site, &org_id, 2).await;
    let target = account(3);
    TestStanding::add(&site.pool, target).await;

    let reply = site
        .invite(account(2), &org_id, &hex(target.as_bytes()), "editor")
        .await;
    reply.assert_status(StatusCode::CREATED);
    assert_eq!(reply.body["role"], "editor");
}

#[sqlx::test]
async fn only_an_owner_invites_an_owner(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    make_admin(&site, &org_id, 2).await;
    let target = account(3);
    TestStanding::add(&site.pool, target).await;

    // Admin tries to invite as owner: refused.
    let reply = site
        .invite(account(2), &org_id, &hex(target.as_bytes()), "owner")
        .await;
    reply.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "invalid_role");

    // Owner invites as owner: accepted.
    let reply = site
        .invite(account(1), &org_id, &hex(target.as_bytes()), "owner")
        .await;
    reply.assert_status(StatusCode::CREATED);
    assert_eq!(reply.body["role"], "owner");
}

#[sqlx::test]
async fn a_member_cannot_invite(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    // Add a plain member.
    let member = account(2);
    TestStanding::add(&site.pool, member).await;
    let org_bytes = common::hex_to_bytes(&org_id);
    sqlx::query(
        "INSERT INTO organisations.members (organisation, account, role)
         VALUES ($1, $2, 0)",
    )
    .bind(&org_bytes)
    .bind(&member.as_bytes()[..])
    .execute(&site.pool)
    .await
    .unwrap();
    let target = account(3);
    TestStanding::add(&site.pool, target).await;

    let reply = site
        .invite(member, &org_id, &hex(target.as_bytes()), "member")
        .await;
    reply.assert_refused(StatusCode::FORBIDDEN, "forbidden");
}

#[sqlx::test]
async fn a_repeat_returns_the_existing_invitation(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    let target = account(2);
    TestStanding::add(&site.pool, target).await;

    let first = site
        .invite(account(1), &org_id, &hex(target.as_bytes()), "member")
        .await;
    first.assert_status(StatusCode::CREATED);
    let first_id = first.body["id"].as_str().unwrap();

    // Repeat with a different role: same invitation.
    let second = site
        .invite(account(1), &org_id, &hex(target.as_bytes()), "admin")
        .await;
    second.assert_status(StatusCode::OK);
    assert_eq!(second.body["id"], first_id);
    assert_eq!(second.body["role"], "member");
}

#[sqlx::test]
async fn the_neutral_refusal_is_the_same_for_each_cause(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    let owner = account(1);

    // Nonexistent account.
    let no_account = account(99);
    let reply_no = site
        .invite(owner, &org_id, &hex(no_account.as_bytes()), "member")
        .await;
    reply_no.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "cannot_invite_account");
    let body_no = &reply_no.body;

    // Deleted account.
    let deleted = account(98);
    TestStanding::add(&site.pool, deleted).await;
    TestStanding::delete(&site.pool, deleted).await;
    site.run_outbox().await;
    let reply_del = site
        .invite(owner, &org_id, &hex(deleted.as_bytes()), "member")
        .await;
    reply_del.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "cannot_invite_account");
    assert_eq!(reply_del.body["detail"], body_no["detail"]);

    // The caller itself.
    let reply_self = site
        .invite(owner, &org_id, &hex(owner.as_bytes()), "member")
        .await;
    reply_self.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "cannot_invite_account");
    assert_eq!(reply_self.body["detail"], body_no["detail"]);

    // A block: target blocks the inviter.
    let blocker = account(97);
    TestStanding::add(&site.pool, blocker).await;
    TestBlockCheck::block(&site.pool, blocker, owner).await;
    let reply_block = site
        .invite(owner, &org_id, &hex(blocker.as_bytes()), "member")
        .await;
    reply_block.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "cannot_invite_account");
    assert_eq!(reply_block.body["detail"], body_no["detail"]);

    // A block: the inviter blocks the target.
    let blocked = account(96);
    TestStanding::add(&site.pool, blocked).await;
    TestBlockCheck::block(&site.pool, owner, blocked).await;
    let reply_blocked = site
        .invite(owner, &org_id, &hex(blocked.as_bytes()), "member")
        .await;
    reply_blocked.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "cannot_invite_account");
    assert_eq!(reply_blocked.body["detail"], body_no["detail"]);
}

#[sqlx::test]
async fn inviting_an_existing_member_is_refused(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    // Owner is already a member.
    let reply = site
        .invite(account(1), &org_id, &hex(account(1).as_bytes()), "member")
        .await;
    // The caller is the target, so gets the neutral refusal.
    reply.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "cannot_invite_account");

    // Add another member.
    let member = account(2);
    TestStanding::add(&site.pool, member).await;
    let target_hex = hex(member.as_bytes());
    let inv = site
        .invite(account(1), &org_id, &target_hex, "member")
        .await;
    inv.assert_status(StatusCode::CREATED);
    let inv_id = inv.body["id"].as_str().unwrap();
    let reply = site.accept(member, inv_id).await;
    reply.assert_status(StatusCode::OK);
    // Now try to invite the member again.
    let reply = site
        .invite(account(1), &org_id, &target_hex, "editor")
        .await;
    reply.assert_refused(StatusCode::CONFLICT, "already_a_member");
}

#[sqlx::test]
async fn the_invitation_limit(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    let owner = account(1);
    // Insert 100 invitations directly.
    for i in 2u8..102 {
        let target = account(i);
        TestStanding::add(&site.pool, target).await;
    }
    let org_bytes = common::hex_to_bytes(&org_id);
    for i in 2u8..102 {
        let target = account(i);
        let inv_id: [u8; 16] = {
            let mut bytes = [0u8; 16];
            bytes[0] = i;
            bytes
        };
        sqlx::query(
            "INSERT INTO organisations.invitations (id, organisation, account, role, invited_by)
             VALUES ($1, $2, $3, 0, $4)",
        )
        .bind(&inv_id[..])
        .bind(&org_bytes)
        .bind(&target.as_bytes()[..])
        .bind(&owner.as_bytes()[..])
        .execute(&site.pool)
        .await
        .unwrap();
    }

    // The 101st invitation is refused.
    let overflow = account(200);
    TestStanding::add(&site.pool, overflow).await;
    let reply = site
        .invite(owner, &org_id, &hex(overflow.as_bytes()), "member")
        .await;
    reply.assert_refused(StatusCode::CONFLICT, "invitation_limit_reached");
}

#[sqlx::test]
async fn accept_makes_a_member_with_the_offered_role(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    let target = account(2);
    TestStanding::add(&site.pool, target).await;

    let inv = site
        .invite(account(1), &org_id, &hex(target.as_bytes()), "editor")
        .await;
    inv.assert_status(StatusCode::CREATED);
    let inv_id = inv.body["id"].as_str().unwrap();

    let reply = site.accept(target, inv_id).await;
    reply.assert_status(StatusCode::OK);
    assert_eq!(reply.body["role"], "editor");
    assert_eq!(reply.body["organisation"], org_id);

    // The invitation is gone.
    assert_eq!(site.invitation_count().await, 0);
    // The member exists.
    assert_eq!(site.membership_count(target).await, 1);
}

#[sqlx::test]
async fn a_repeat_accept_answers_404(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    let target = account(2);
    TestStanding::add(&site.pool, target).await;

    let inv = site
        .invite(account(1), &org_id, &hex(target.as_bytes()), "member")
        .await;
    let inv_id = inv.body["id"].as_str().unwrap();

    site.accept(target, inv_id)
        .await
        .assert_status(StatusCode::OK);
    // Second accept: the invitation is gone.
    let reply = site.accept(target, inv_id).await;
    reply.assert_refused(StatusCode::NOT_FOUND, "invitation_not_found");
}

#[sqlx::test]
async fn decline_removes_the_invitation(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    let target = account(2);
    TestStanding::add(&site.pool, target).await;

    let inv = site
        .invite(account(1), &org_id, &hex(target.as_bytes()), "member")
        .await;
    let inv_id = inv.body["id"].as_str().unwrap();

    let reply = site.decline(target, inv_id).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    assert_eq!(site.invitation_count().await, 0);
}

#[sqlx::test]
async fn withdraw_removes_the_invitation(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    let target = account(2);
    TestStanding::add(&site.pool, target).await;

    let inv = site
        .invite(account(1), &org_id, &hex(target.as_bytes()), "member")
        .await;
    let inv_id = inv.body["id"].as_str().unwrap();

    let reply = site.withdraw(account(1), &org_id, inv_id).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    assert_eq!(site.invitation_count().await, 0);
}

#[sqlx::test]
async fn accept_after_withdraw_is_404(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    let target = account(2);
    TestStanding::add(&site.pool, target).await;

    let inv = site
        .invite(account(1), &org_id, &hex(target.as_bytes()), "member")
        .await;
    let inv_id = inv.body["id"].as_str().unwrap();

    site.withdraw(account(1), &org_id, inv_id).await;
    let reply = site.accept(target, inv_id).await;
    reply.assert_refused(StatusCode::NOT_FOUND, "invitation_not_found");
}

#[sqlx::test]
async fn accept_after_org_closed_is_404(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    let target = account(2);
    TestStanding::add(&site.pool, target).await;

    let inv = site
        .invite(account(1), &org_id, &hex(target.as_bytes()), "member")
        .await;
    let inv_id = inv.body["id"].as_str().unwrap();

    // Delete the owner, closing the org.
    TestStanding::delete(&site.pool, account(1)).await;
    site.run_outbox().await;

    let reply = site.accept(target, inv_id).await;
    reply.assert_refused(StatusCode::NOT_FOUND, "invitation_not_found");
}

#[sqlx::test]
async fn my_invitations_lists_the_callers_open_invitations(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    let target = account(2);
    TestStanding::add(&site.pool, target).await;

    site.invite(account(1), &org_id, &hex(target.as_bytes()), "member")
        .await
        .assert_status(StatusCode::CREATED);

    let reply = site.my_invitations(target, "").await;
    reply.assert_status(StatusCode::OK);
    let invitations = reply.body["invitations"].as_array().unwrap();
    assert_eq!(invitations.len(), 1);
    assert_eq!(invitations[0]["organisation"], org_id);
    assert_eq!(invitations[0]["role"], "member");
}

#[sqlx::test]
async fn list_members_shows_every_member(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    let target = account(2);
    TestStanding::add(&site.pool, target).await;

    let inv = site
        .invite(account(1), &org_id, &hex(target.as_bytes()), "editor")
        .await;
    let inv_id = inv.body["id"].as_str().unwrap();
    site.accept(target, inv_id).await;

    let reply = site.list_members(account(1), &org_id, "").await;
    reply.assert_status(StatusCode::OK);
    let members = reply.body["members"].as_array().unwrap();
    assert_eq!(members.len(), 2);
}

#[sqlx::test]
async fn a_member_below_admin_cannot_read_org_invitations(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    let member = account(2);
    TestStanding::add(&site.pool, member).await;
    let org_bytes = common::hex_to_bytes(&org_id);
    sqlx::query(
        "INSERT INTO organisations.members (organisation, account, role) VALUES ($1, $2, 0)",
    )
    .bind(&org_bytes)
    .bind(&member.as_bytes()[..])
    .execute(&site.pool)
    .await
    .unwrap();

    let reply = site.list_org_invitations(member, &org_id, "").await;
    reply.assert_refused(StatusCode::FORBIDDEN, "forbidden");
}

#[sqlx::test]
async fn admins_read_org_invitations(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    make_admin(&site, &org_id, 2).await;
    let target = account(3);
    TestStanding::add(&site.pool, target).await;

    site.invite(account(1), &org_id, &hex(target.as_bytes()), "member")
        .await
        .assert_status(StatusCode::CREATED);

    let reply = site.list_org_invitations(account(2), &org_id, "").await;
    reply.assert_status(StatusCode::OK);
    let invitations = reply.body["invitations"].as_array().unwrap();
    assert_eq!(invitations.len(), 1);
    assert_eq!(invitations[0]["account"], hex(target.as_bytes()));
}

#[sqlx::test]
async fn erasing_the_invited_account_removes_its_invitations(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    let target = account(2);
    TestStanding::add(&site.pool, target).await;

    site.invite(account(1), &org_id, &hex(target.as_bytes()), "member")
        .await
        .assert_status(StatusCode::CREATED);
    assert_eq!(site.invitation_count().await, 1);

    TestStanding::delete(&site.pool, target).await;
    site.run_outbox().await;
    assert_eq!(site.invitation_count().await, 0);
}

#[sqlx::test]
async fn erasing_the_inviter_keeps_the_invitation(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;

    // Add a second owner so the org does not close when we erase the first.
    make_admin(&site, &org_id, 3).await;
    let org_bytes = common::hex_to_bytes(&org_id);
    sqlx::query(
        "UPDATE organisations.members SET role = 3 WHERE organisation = $1 AND account = $2",
    )
    .bind(&org_bytes)
    .bind(&account(3).as_bytes()[..])
    .execute(&site.pool)
    .await
    .unwrap();

    let target = account(2);
    TestStanding::add(&site.pool, target).await;
    site.invite(account(1), &org_id, &hex(target.as_bytes()), "member")
        .await
        .assert_status(StatusCode::CREATED);

    // Erase the inviter.
    TestStanding::delete(&site.pool, account(1)).await;
    site.run_outbox().await;

    // The invitation is still there.
    assert_eq!(site.invitation_count().await, 1);
    // The invited person can still accept.
    let invitations = site.my_invitations(target, "").await;
    let inv_id = invitations.body["invitations"][0]["id"].as_str().unwrap();
    let reply = site.accept(target, inv_id).await;
    reply.assert_status(StatusCode::OK);
}

#[sqlx::test]
async fn the_export_includes_open_invitations(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    let target = account(2);
    TestStanding::add(&site.pool, target).await;

    site.invite(account(1), &org_id, &hex(target.as_bytes()), "editor")
        .await
        .assert_status(StatusCode::CREATED);

    let records = site.export(target).await;
    let invitations: Vec<_> = records
        .iter()
        .filter(|r| r["kind"] == "invitation")
        .collect();
    assert_eq!(invitations.len(), 1);
    assert_eq!(invitations[0]["data"]["role"], "editor");
}
