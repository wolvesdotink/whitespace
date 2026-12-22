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

// --- Tests ---

/// Who may invite whom with which role: a table over the roles.
#[sqlx::test]
async fn invite_roles(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    insert_member(&site, &org_id, 2, 2).await; // admin

    let cases: &[(u8, u8, &str, StatusCode, &str)] = &[
        // (caller_seed, target_seed, role, expected_status, label)
        (1, 10, "member", StatusCode::CREATED, "owner invites member"),
        (1, 11, "editor", StatusCode::CREATED, "owner invites editor"),
        (1, 12, "admin", StatusCode::CREATED, "owner invites admin"),
        (1, 13, "owner", StatusCode::CREATED, "owner invites owner"),
        (2, 14, "member", StatusCode::CREATED, "admin invites member"),
        (2, 15, "editor", StatusCode::CREATED, "admin invites editor"),
        (2, 16, "admin", StatusCode::CREATED, "admin invites admin"),
    ];
    for &(caller_seed, target_seed, role, status, label) in cases {
        let target = account(target_seed);
        TestStanding::add(&site.pool, target).await;
        let reply = site
            .invite(account(caller_seed), &org_id, &hex(target.as_bytes()), role)
            .await;
        assert_eq!(reply.status, status, "{label}");
        assert_eq!(reply.body["role"], role, "{label}");
    }

    // Admin cannot invite owner.
    let target = account(17);
    TestStanding::add(&site.pool, target).await;
    let reply = site
        .invite(account(2), &org_id, &hex(target.as_bytes()), "owner")
        .await;
    reply.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "invalid_role");

    // A plain member cannot invite.
    insert_member(&site, &org_id, 3, 0).await;
    let reply = site
        .invite(account(3), &org_id, &hex(target.as_bytes()), "member")
        .await;
    reply.assert_refused(StatusCode::FORBIDDEN, "forbidden");
}

/// The check order of the invite route (finding 1): the neutral refusal
/// is reached only after the caller's right to invite is verified.
#[sqlx::test]
async fn invite_check_order(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    insert_member(&site, &org_id, 2, 2).await; // admin

    // A target that blocks the owner exists but is blocked.
    let blocked = account(90);
    TestStanding::add(&site.pool, blocked).await;
    TestBlockCheck::block(&site.pool, blocked, account(1)).await;

    // A stranger asking gets 404, even for a nonexistent target.
    let stranger = account(50);
    TestStanding::add(&site.pool, stranger).await;
    let no_one = account(99);
    let reply = site
        .invite(stranger, &org_id, &hex(no_one.as_bytes()), "member")
        .await;
    reply.assert_refused(StatusCode::NOT_FOUND, "not_found");

    // A member (not admin) asking gets 403 (not the neutral refusal).
    insert_member(&site, &org_id, 51, 0).await;
    let reply = site
        .invite(account(51), &org_id, &hex(blocked.as_bytes()), "owner")
        .await;
    reply.assert_refused(StatusCode::FORBIDDEN, "forbidden");

    // An admin asking for `owner` gets invalid_role (not neutral).
    let reply = site
        .invite(account(2), &org_id, &hex(blocked.as_bytes()), "owner")
        .await;
    reply.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "invalid_role");

    // The owner, who may invite owner, gets the neutral refusal.
    let reply = site
        .invite(account(1), &org_id, &hex(blocked.as_bytes()), "owner")
        .await;
    reply.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "cannot_invite_account");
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

    let no_account = account(99);
    let reply_no = site
        .invite(owner, &org_id, &hex(no_account.as_bytes()), "member")
        .await;
    reply_no.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "cannot_invite_account");
    let body_no = &reply_no.body;

    // Deleted account.
    let del = account(98);
    TestStanding::add(&site.pool, del).await;
    TestStanding::delete(&site.pool, del).await;
    site.run_outbox().await;
    let reply_del = site
        .invite(owner, &org_id, &hex(del.as_bytes()), "member")
        .await;
    reply_del.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "cannot_invite_account");
    assert_eq!(reply_del.body["detail"], body_no["detail"]);

    // The caller itself.
    let reply_self = site
        .invite(owner, &org_id, &hex(owner.as_bytes()), "member")
        .await;
    reply_self.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "cannot_invite_account");
    assert_eq!(reply_self.body["detail"], body_no["detail"]);

    // Target blocks the inviter.
    let blocker = account(97);
    TestStanding::add(&site.pool, blocker).await;
    TestBlockCheck::block(&site.pool, blocker, owner).await;
    let reply_block = site
        .invite(owner, &org_id, &hex(blocker.as_bytes()), "member")
        .await;
    reply_block.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "cannot_invite_account");
    assert_eq!(reply_block.body["detail"], body_no["detail"]);

    // Inviter blocks the target.
    let blocked = account(96);
    TestStanding::add(&site.pool, blocked).await;
    TestBlockCheck::block(&site.pool, owner, blocked).await;
    let reply_blocked = site
        .invite(owner, &org_id, &hex(blocked.as_bytes()), "member")
        .await;
    reply_blocked.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "cannot_invite_account");
    assert_eq!(reply_blocked.body["detail"], body_no["detail"]);
}

/// Guards: another account cannot accept or decline, an admin of another
/// org cannot withdraw, a non-member cannot list members.
#[sqlx::test]
async fn guards_keep_outsiders_out(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    let target = account(2);
    TestStanding::add(&site.pool, target).await;
    let inv = site
        .invite(account(1), &org_id, &hex(target.as_bytes()), "member")
        .await;
    let inv_id = inv.body["id"].as_str().unwrap();

    // Another account cannot accept.
    let other = account(3);
    TestStanding::add(&site.pool, other).await;
    let reply = site.accept(other, &org_id, inv_id).await;
    reply.assert_refused(StatusCode::NOT_FOUND, "invitation_not_found");

    // Another account cannot decline (the DELETE tries decline first).
    let reply = site.remove_invitation(other, &org_id, inv_id).await;
    reply.assert_refused(StatusCode::NOT_FOUND, "not_found");

    // An admin of another org cannot withdraw.
    let org2 = create_org(&site, 10).await;
    insert_member(&site, &org2, 11, 2).await;
    let reply = site.remove_invitation(account(11), &org_id, inv_id).await;
    reply.assert_refused(StatusCode::NOT_FOUND, "not_found");

    // A non-member cannot list members.
    let reply = site.list_members(other, &org_id, "").await;
    reply.assert_refused(StatusCode::NOT_FOUND, "not_found");
}

#[sqlx::test]
async fn inviting_an_existing_member_is_refused(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    let member = account(2);
    TestStanding::add(&site.pool, member).await;
    let target_hex = hex(member.as_bytes());
    let inv = site
        .invite(account(1), &org_id, &target_hex, "member")
        .await;
    inv.assert_status(StatusCode::CREATED);
    let inv_id = inv.body["id"].as_str().unwrap();
    site.accept(member, &org_id, inv_id)
        .await
        .assert_status(StatusCode::OK);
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
    for i in 2u8..102 {
        TestStanding::add(&site.pool, account(i)).await;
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

    let reply = site.accept(target, &org_id, inv_id).await;
    reply.assert_status(StatusCode::OK);
    assert_eq!(reply.body["role"], "editor");
    assert_eq!(reply.body["organisation"], org_id);

    assert_eq!(site.invitation_count().await, 0);
    assert_eq!(site.membership_count(target).await, 1);
}

/// A repeated accept answers 200 with the membership (finding 4).
#[sqlx::test]
async fn a_repeated_accept_returns_the_membership(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    let target = account(2);
    TestStanding::add(&site.pool, target).await;

    let inv = site
        .invite(account(1), &org_id, &hex(target.as_bytes()), "member")
        .await;
    let inv_id = inv.body["id"].as_str().unwrap();

    site.accept(target, &org_id, inv_id)
        .await
        .assert_status(StatusCode::OK);

    // Second accept: the invitation is gone, but the caller is a member.
    let reply = site.accept(target, &org_id, inv_id).await;
    reply.assert_status(StatusCode::OK);
    assert_eq!(reply.body["role"], "member");
    assert_eq!(reply.body["organisation"], org_id);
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

    let reply = site.remove_invitation(target, &org_id, inv_id).await;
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

    let reply = site.remove_invitation(account(1), &org_id, inv_id).await;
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

    site.remove_invitation(account(1), &org_id, inv_id).await;
    let reply = site.accept(target, &org_id, inv_id).await;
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

    TestStanding::delete(&site.pool, account(1)).await;
    site.run_outbox().await;

    let reply = site.accept(target, &org_id, inv_id).await;
    reply.assert_refused(StatusCode::NOT_FOUND, "invitation_not_found");
}

/// A blocked inviter's invitation is hidden from the caller's list and
/// cannot be accepted (finding 6).
#[sqlx::test]
async fn a_blocked_invitation_is_hidden_and_cannot_be_accepted(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    let target = account(2);
    TestStanding::add(&site.pool, target).await;

    let inv = site
        .invite(account(1), &org_id, &hex(target.as_bytes()), "member")
        .await;
    inv.assert_status(StatusCode::CREATED);
    let inv_id = inv.body["id"].as_str().unwrap();

    // The invitation shows before the block.
    let list = site.my_invitations(target, "").await;
    assert_eq!(list.body["invitations"].as_array().unwrap().len(), 1);

    // Block the inviter.
    TestBlockCheck::block(&site.pool, target, account(1)).await;

    // The invitation is hidden from the list.
    let list = site.my_invitations(target, "").await;
    assert_eq!(list.body["invitations"].as_array().unwrap().len(), 0);

    // Accept is refused.
    let reply = site.accept(target, &org_id, inv_id).await;
    reply.assert_refused(StatusCode::NOT_FOUND, "invitation_not_found");

    // The org's list still shows it.
    let org_list = site.list_org_invitations(account(1), &org_id, "").await;
    assert_eq!(org_list.body["invitations"].as_array().unwrap().len(), 1);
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
    site.accept(target, &org_id, inv_id).await;

    let reply = site.list_members(account(1), &org_id, "").await;
    reply.assert_status(StatusCode::OK);
    let members = reply.body["members"].as_array().unwrap();
    assert_eq!(members.len(), 2);
}

#[sqlx::test]
async fn a_member_below_admin_cannot_read_org_invitations(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    insert_member(&site, &org_id, 2, 0).await;

    let reply = site.list_org_invitations(account(2), &org_id, "").await;
    reply.assert_refused(StatusCode::FORBIDDEN, "forbidden");
}

#[sqlx::test]
async fn admins_read_org_invitations(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;
    insert_member(&site, &org_id, 2, 2).await;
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

/// Erasing the inviter sets invited_by to null (finding 8).
#[sqlx::test]
async fn erasing_the_inviter_sets_invited_by_to_null(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let org_id = create_org(&site, 1).await;

    // Add a second owner so the org stays open.
    insert_member(&site, &org_id, 3, 3).await;

    let target = account(2);
    TestStanding::add(&site.pool, target).await;
    site.invite(account(1), &org_id, &hex(target.as_bytes()), "member")
        .await
        .assert_status(StatusCode::CREATED);

    // Erase the inviter.
    TestStanding::delete(&site.pool, account(1)).await;
    site.run_outbox().await;

    // The invitation stays but invited_by is null.
    assert_eq!(site.invitation_count().await, 1);
    let invitations = site.my_invitations(target, "").await;
    let inv = &invitations.body["invitations"][0];
    assert!(inv["invited_by"].is_null());

    // The invited person can still accept.
    let inv_id = inv["id"].as_str().unwrap();
    let reply = site.accept(target, &org_id, inv_id).await;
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
