//! Tests for changing roles, removing members and leaving.

use crate::common;

use axum::http::StatusCode;
use common::{Site, TestStanding, account, hex, member};
use serde_json::json;
use sqlx::PgPool;

/// An organisation with an owner 1, an admin 2, an editor 3, a member 4 and
/// a second owner 5. Account 6 is a second admin, and 9 is none of it.
async fn org_with_every_role(site: &Site) -> String {
    let org = site.org_of(1).await;
    for (seed, role) in [(2, 2), (3, 1), (4, 0), (5, 3), (6, 2)] {
        site.join(&org, seed, role).await;
    }
    site.person(9).await;
    org
}

#[sqlx::test]
async fn who_may_set_which_role_on_whom(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = org_with_every_role(&site).await;
    // The cases run one after the other on the same members.
    for (caller, target, role, status, code) in [
        // An owner sets every role, also of another owner.
        (1, 4, "editor", 200, ""),
        (1, 4, "admin", 200, ""),
        (1, 4, "owner", 200, ""),
        (1, 4, "member", 200, ""),
        (1, 4, "member", 200, ""),
        // An admin sets roles up to their own, on members up to their own.
        (2, 4, "admin", 200, ""),
        (2, 4, "member", 200, ""),
        (2, 4, "owner", 422, "invalid_role"),
        (2, 1, "admin", 403, "forbidden"),
        // Below admin nobody does, and learns nothing about the target.
        (3, 4, "editor", 403, "forbidden"),
        (4, 3, "admin", 403, "forbidden"),
        (4, 9, "admin", 403, "forbidden"),
        // Anyone lowers their own role, and nobody raises it.
        (5, 5, "admin", 200, ""),
        (5, 5, "owner", 403, "forbidden"),
        (3, 3, "member", 200, ""),
        (3, 3, "editor", 403, "forbidden"),
        (1, 9, "editor", 404, "not_found"),
        (1, 4, "superadmin", 422, "invalid_role"),
    ] {
        let label = format!("{caller} makes {target} {role}");
        let reply = site.set_role(caller, &org, target, role).await;
        assert_eq!(reply.status.as_u16(), status, "{label}: {:#}", reply.body);
        if code.is_empty() {
            assert_eq!(reply.body["role"], role, "{label}");
            let page = site
                .ask("GET", account(1), &format!("/{org}/members"))
                .await;
            let roles = page.column("members", "role");
            let accounts = page.column("members", "account");
            let target = hex(account(target).as_bytes());
            let at = accounts.iter().position(|a| *a == target).unwrap();
            assert_eq!(roles[at], role, "{label}");
        } else {
            assert_eq!(reply.body["code"], code, "{label}");
        }
    }
}

#[sqlx::test]
async fn who_may_remove_whom(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = org_with_every_role(&site).await;
    // A 204 leaves the target no member, whether it was one or not.
    for (caller, target, status) in [
        (3, 4, 403),
        (2, 1, 403),
        (2, 4, 204),
        (2, 4, 204),
        (2, 6, 204),
        (1, 5, 204),
        (1, 9, 204),
    ] {
        let label = format!("{caller} removes {target}");
        let reply = site
            .ask("DELETE", account(caller), &member(&org, target))
            .await;
        assert_eq!(reply.status.as_u16(), status, "{label}");
        let own = site.ask("GET", account(target), &format!("/{org}")).await;
        let is_member = own.status == StatusCode::OK;
        assert_eq!(is_member, status == 403, "{label}");
    }
}

/// The last owner cannot step down, be removed or leave.
#[sqlx::test]
async fn the_last_owner_stays_on_every_route(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = org_with_every_role(&site).await;
    let leave = format!("/{org}/leave");
    // An owner leaves while another stays, and a repeat converges.
    for _ in 0..2 {
        let reply = site.ask("POST", account(5), &leave).await;
        assert_eq!(reply.status, StatusCode::NO_CONTENT);
    }

    // An owner whose account the hub deleted is none, also before the
    // erasure has run: it would find no owner and could close the
    // organisation. So account 1 is the last owner.
    let deleted = site.join(&org, 7, 3).await;
    TestStanding::delete(&site.pool, deleted).await;
    for reply in [
        site.set_role(1, &org, 1, "admin").await,
        site.ask("DELETE", account(1), &member(&org, 1)).await,
        site.ask("POST", account(1), &leave).await,
    ] {
        reply.assert_refused(StatusCode::CONFLICT, "last_owner");
    }
}

#[sqlx::test]
async fn of_two_owners_who_step_down_at_once_one_stays(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = site.org_of(1).await;
    site.join(&org, 2, 3).await;
    let mut held = site.pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM organisations.organisations FOR UPDATE")
        .execute(&mut *held)
        .await
        .unwrap();
    let (first, second, ()) = tokio::join!(
        site.set_role(1, &org, 1, "admin"),
        site.set_role(2, &org, 2, "admin"),
        async {
            site.until_waiting(2).await;
            held.commit().await.unwrap();
        }
    );
    let (done, refused) = if first.status == StatusCode::OK {
        (first, second)
    } else {
        (second, first)
    };
    done.assert_status(StatusCode::OK);
    refused.assert_refused(StatusCode::CONFLICT, "last_owner");
}

/// An invite that waited for a demotion or a removal of its caller sees it.
#[sqlx::test]
async fn an_invite_counts_the_role_after_the_wait(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = site.org_of(1).await;
    let admin = site.join(&org, 2, 2).await;
    let target = site.person(9).await;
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
        site.run(&["UPDATE organisations.members SET role = 2 WHERE role = 0"])
            .await;
        let mut held = site.pool.begin().await.unwrap();
        for sql in [
            "SELECT 1 FROM organisations.organisations FOR UPDATE",
            change,
        ] {
            sqlx::query(sql).execute(&mut *held).await.unwrap();
        }
        let (reply, ()) = tokio::join!(site.invite(admin, &org, target, "member"), async {
            site.until_waiting(1).await;
            held.commit().await.unwrap();
        });
        assert_eq!(reply.body["code"], code, "{:#}", reply.body);
    }
}

/// Verifies the website of every organisation.
const VERIFY: &str = "INSERT INTO organisations.verified_websites
     SELECT 'https://' || encode(id, 'hex') || '.example', id, now()
     FROM organisations.organisations";

#[sqlx::test]
async fn a_hidden_membership_is_shown_to_the_member_the_owners_and_the_admins(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = org_with_every_role(&site).await;
    site.run(&[VERIFY]).await;
    let editor = hex(account(3).as_bytes());
    // Whether `who` finds the editor among the members, on the page, and the
    // organisation on the editor's profile.
    let finds = async |who: u8| {
        let names = async |path: &str, list: &str| {
            let reply = site.ask("GET", account(who), path).await;
            let entries = reply.body[list].as_array().cloned().unwrap_or_default();
            entries
                .iter()
                .any(|entry| entry["account"] == *editor || entry["id"] == *org)
        };
        [
            names(&format!("/{org}/members"), "members").await,
            names(&format!("/{org}/shown-members"), "members").await,
            names(&format!("/of/{editor}"), "organisations").await,
        ]
    };
    let hide = async |who: u8, hidden: bool| {
        let path = format!("/{org}/membership");
        site.tell("PUT", account(who), &path, json!({"hidden": hidden}))
            .await
    };
    for who in [1, 2, 3, 4] {
        assert_eq!(finds(who).await, [true; 3], "{who}");
    }
    assert_eq!(finds(9).await, [false, true, true]);

    let hidden = hide(3, true).await;
    assert_eq!(hidden.assert_status(StatusCode::OK)["hidden"], true);
    for who in [1, 2, 3] {
        assert_eq!(finds(who).await, [true, false, false], "{who}");
    }
    for who in [4, 9] {
        assert_eq!(finds(who).await, [false; 3], "{who}");
    }
    // The member alone decides, and a change of the role changes nothing.
    let lowered = site.set_role(1, &org, 3, "member").await;
    assert_eq!(lowered.body["hidden"], true);
    let own = site.ask("GET", account(3), &format!("/{org}")).await;
    assert_eq!(own.body["hidden"], true);

    hide(3, false).await.assert_status(StatusCode::OK);
    assert_eq!(finds(4).await, [true; 3]);
    hide(9, true)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "not_found");
}

#[sqlx::test]
async fn only_a_page_that_everyone_reads_shows_its_members(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = site.org_of(1).await;
    for member in [3, 2] {
        site.join(&org, member, 0).await;
    }
    let reader = site.person(9).await;
    let nowhere = hex(&[0xaa; 16]);
    let none = site
        .ask("GET", reader, &format!("/{nowhere}/shown-members"))
        .await;
    none.assert_refused(StatusCode::NOT_FOUND, "not_found");
    let list = async |who, path: &str, key: &str, field: &str| {
        let reply = site.ask("GET", who, path).await;
        let found = reply.column(key, field).into_iter();
        found.map(str::to_owned).collect::<Vec<_>>()
    };
    let path = format!("/{org}/shown-members");
    let profile = async |seed: u8| {
        let path = format!("/of/{}", hex(account(seed).as_bytes()));
        list(reader, &path, "organisations", "name").await
    };
    let shows = async |state: &str, members: &[u8]| {
        for who in [reader, account(1)] {
            if members.is_empty() {
                assert_eq!(site.ask("GET", who, &path).await, none, "{state}");
            } else {
                let accounts: Vec<_> = members
                    .iter()
                    .map(|m| hex(account(*m).as_bytes()))
                    .collect();
                assert_eq!(
                    list(who, &path, "members", "account").await,
                    accounts,
                    "{state}"
                );
            }
        }
        for seed in [1, 2] {
            let organisations = usize::from(members.contains(&seed));
            assert_eq!(profile(seed).await, vec!["Acme"; organisations], "{state}");
        }
    };
    shows("not verified", &[]).await;
    site.run(&[VERIFY]).await;
    shows("verified", &[1, 2, 3]).await;
    site.run(&["UPDATE organisations.organisations SET removed_by = ARRAY['\\x01'::bytea]"])
        .await;
    shows("removed by a moderator", &[]).await;
    site.run(&["UPDATE organisations.organisations SET removed_by = '{}'"])
        .await;
    TestStanding::close(&site.pool, account(2)).await;
    shows("a member's account is closed", &[1, 3]).await;
    // Neither the closed account nor when anybody joined.
    let first = site.ask("GET", reader, &format!("{path}?limit=1")).await;
    let last = hex(account(1).as_bytes());
    assert_eq!(first.body["next_cursor"], format!("p0:{last}"));
    let pages = site.follow(reader, &path, "members", "account").await;
    assert_eq!(pages.len(), 2);
    TestStanding::reopen(&site.pool).await;
    TestStanding::close(&site.pool, account(1)).await;
    assert_eq!(site.ask("GET", reader, &path).await, none);
    assert!(profile(2).await.is_empty());
}

/// A stranger gets one answer from each route for a real organisation and
/// invitation and for ids that do not exist, without waiting for a lock
/// that only a real organisation can have, and changes nothing. An invited
/// person reads no more than a stranger.
#[sqlx::test]
async fn a_stranger_learns_nothing(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = site.org_of(1).await;
    let (bob, stranger) = (site.person(2).await, site.person(3).await);
    let invitation = site.invited(account(1), &org, bob, "member").await;
    let nowhere = hex(&[0xaa; 16]);
    let missing = |org: &str| format!("/{org}/invitations/{nowhere}");

    let mut held = site.pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM organisations.organisations FOR UPDATE")
        .execute(&mut *held)
        .await
        .unwrap();
    let ask = async |org: &str, invitation: &str| {
        let replies = async {
            [
                site.invite(stranger, org, bob, "member").await,
                site.set_role(3, org, 1, "member").await,
                site.ask("POST", stranger, &format!("{invitation}/accept"))
                    .await,
                site.ask("DELETE", stranger, invitation).await,
                site.ask("DELETE", stranger, &member(org, 1)).await,
                site.ask("POST", stranger, &format!("/{org}/leave")).await,
                site.set_notice(3, org).await,
                site.set_website(3, org, "https://example.org").await,
                site.ask("POST", stranger, &format!("/{org}/website/check"))
                    .await,
            ]
        };
        tokio::time::timeout(std::time::Duration::from_secs(20), replies)
            .await
            .expect("a stranger waits for the organisation's lock")
    };
    let real = ask(&org, &invitation).await;
    let statuses = real.each_ref().map(|reply| reply.status.as_u16());
    assert_eq!(statuses, [404, 404, 404, 204, 204, 204, 404, 404, 404]);
    assert_eq!(ask(&org, &missing(&org)).await, real);
    assert_eq!(ask(&nowhere, &missing(&nowhere)).await, real);
    held.rollback().await.unwrap();

    let none = site.ask("GET", stranger, &format!("/{nowhere}")).await;
    none.assert_refused(StatusCode::NOT_FOUND, "not_found");
    for who in [stranger, bob] {
        for list in ["", "/members", "/invitations"] {
            let reply = site.ask("GET", who, &format!("/{org}{list}")).await;
            assert_eq!(reply, none, "{list}");
        }
    }
    let rows = "SELECT (SELECT count(*) FROM organisations.members)
                     + (SELECT count(*) FROM organisations.invitations)";
    assert_eq!(site.count(rows).await, 2);
}
