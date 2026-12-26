//! Who changes a role, removes a member, hands a project over, leaves it or
//! archives it.

use crate::common;

use axum::http::StatusCode;
use common::{Site, TestStanding, account, member};
use sqlx::PgPool;
use ws_core::{ProjectMembers, parse_hex};
use ws_projects::MemberRecords;

/// A project with an owner 1, the admins 2 and 5 and the contributors 3 and
/// 4. Account 9 is none of it.
async fn project_with_every_role(site: &Site) -> String {
    let project = site.project_of(1).await;
    for (seed, role) in [(2, 1), (3, 0), (4, 0), (5, 1)] {
        site.join(&project, seed, role).await;
    }
    site.person(9).await;
    project
}

#[sqlx::test]
async fn who_may_give_which_role_to_whom(pool: PgPool) {
    let site = Site::start(pool).await;
    let project = project_with_every_role(&site).await;
    // The cases run one after the other on the same members.
    for (caller, target, role, status, code) in [
        (1, 4, "admin", 200, ""),
        (1, 4, "contributor", 200, ""),
        (1, 4, "contributor", 200, ""),
        // An admin sets the role of everyone but the owner.
        (2, 4, "admin", 200, ""),
        (2, 4, "contributor", 200, ""),
        (2, 4, "owner", 422, "invalid_role"),
        (2, 1, "admin", 403, "forbidden"),
        // A contributor does not, and learns nothing about the target.
        (3, 4, "admin", 403, "forbidden"),
        (3, 9, "admin", 403, "forbidden"),
        // Anyone but the owner lowers their own role, and nobody raises it.
        (5, 5, "owner", 403, "forbidden"),
        (5, 5, "contributor", 200, ""),
        (5, 5, "admin", 403, "forbidden"),
        (1, 9, "admin", 404, "not_found"),
        (1, 4, "editor", 422, "invalid_role"),
        // The owner hands the project over and becomes an admin, and a
        // repeat changes nothing.
        (1, 3, "owner", 200, ""),
        (1, 3, "owner", 200, ""),
        (1, 3, "admin", 403, "forbidden"),
        (3, 1, "contributor", 200, ""),
    ] {
        let label = format!("{caller} makes {target} {role}");
        let reply = site.set_role(caller, &project, target, role).await;
        assert_eq!(reply.status.as_u16(), status, "{label}: {:#}", reply.body);
        if code.is_empty() {
            assert_eq!(reply.body["role"], role, "{label}");
            assert_eq!(site.role(target, &project).await, role, "{label}");
        } else {
            assert_eq!(reply.body["code"], code, "{label}");
        }
        if (caller, role, status) == (1, "owner", 200) {
            assert_eq!(site.role(1, &project).await, "admin", "{label}");
        }
    }
}

#[sqlx::test]
async fn who_may_remove_which_member(pool: PgPool) {
    let site = Site::start(pool).await;
    let project = project_with_every_role(&site).await;
    // A 204 leaves the target no member, whether they were one or not.
    for (caller, target, status) in [
        (3, 4, 403),
        (2, 1, 403),
        (2, 4, 204),
        (2, 4, 204),
        (2, 5, 204),
        (1, 2, 204),
        (1, 9, 204),
    ] {
        let label = format!("{caller} removes {target}");
        let path = member(&project, target);
        let reply = site.ask("DELETE", account(caller), &path).await;
        assert_eq!(reply.status.as_u16(), status, "{label}");
        let page = format!("/{project}");
        let own = site.ask("GET", account(target), &page).await;
        assert_eq!(own.status == StatusCode::OK, status == 403, "{label}");
    }
}

/// The owner neither steps down, is removed nor leaves, until another member
/// whose account stands is the owner.
#[sqlx::test]
async fn the_owner_stays_until_the_project_is_handed_over(pool: PgPool) {
    let site = Site::start(pool).await;
    let project = project_with_every_role(&site).await;
    let leave = format!("/{project}/leave");
    for reply in [
        site.set_role(1, &project, 1, "admin").await,
        site.ask("DELETE", account(1), &member(&project, 1)).await,
        site.ask("POST", account(1), &leave).await,
    ] {
        reply.assert_refused(StatusCode::CONFLICT, "last_owner");
    }
    // The erasure of the first account has not run, so it is still a member,
    // as is the second, which a moderator closed.
    TestStanding::delete(&site.pool, account(5)).await;
    TestStanding::close(&site.pool, account(2)).await;
    for gone in [5, 2] {
        let reply = site.set_role(1, &project, gone, "owner").await;
        reply.assert_refused(StatusCode::NOT_FOUND, "not_found");
    }

    site.set_role(1, &project, 4, "owner")
        .await
        .assert_status(StatusCode::OK);
    for _ in 0..2 {
        let reply = site.ask("POST", account(1), &leave).await;
        assert_eq!(reply.status, StatusCode::NO_CONTENT);
    }
    // The creation key finds the project, which is no longer the caller's.
    let repeat = site.create(account(1), "Alpha", "", 1).await;
    repeat.assert_refused(StatusCode::NOT_FOUND, "not_found");
}

#[sqlx::test]
async fn of_two_hand_overs_at_once_one_holds(pool: PgPool) {
    let site = Site::start(pool).await;
    let project = project_with_every_role(&site).await;
    let mut held = site.pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM projects.projects FOR UPDATE")
        .execute(&mut *held)
        .await
        .unwrap();
    let (first, second, ()) = tokio::join!(
        site.set_role(1, &project, 2, "owner"),
        site.set_role(1, &project, 3, "owner"),
        async {
            site.until_waiting(2).await;
            held.commit().await.unwrap();
        }
    );
    let (done, refused, owner) = if first.status == StatusCode::OK {
        (first, second, 2)
    } else {
        (second, first, 3)
    };
    done.assert_status(StatusCode::OK);
    refused.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "invalid_role");
    assert_eq!(site.role(owner, &project).await, "owner");
}

/// An invite that waited for a demotion or a removal of its caller sees it.
#[sqlx::test]
async fn an_invite_reads_the_role_after_the_wait(pool: PgPool) {
    let site = Site::start(pool).await;
    let project = site.project_of(1).await;
    let admin = site.join(&project, 2, 1).await;
    let target = site.person(9).await;
    for (change, code) in [
        (
            "UPDATE projects.members SET role = 0 WHERE role = 1",
            "forbidden",
        ),
        ("DELETE FROM projects.members WHERE role = 1", "not_found"),
    ] {
        site.run(&["UPDATE projects.members SET role = 1 WHERE role = 0"])
            .await;
        let mut held = site.pool.begin().await.unwrap();
        for sql in ["SELECT 1 FROM projects.projects FOR UPDATE", change] {
            sqlx::query(sql).execute(&mut *held).await.unwrap();
        }
        let (reply, ()) = tokio::join!(site.invite(admin, &project, target, "admin"), async {
            site.until_waiting(1).await;
            held.commit().await.unwrap();
        });
        assert_eq!(reply.body["code"], code, "{:#}", reply.body);
    }
}

/// Every member still reads an archived project and may leave it, the owner
/// too. Nobody joins it, is removed or gets another role, also when the
/// owner's account goes.
#[sqlx::test]
async fn an_archived_project_only_loses_members_who_leave(pool: PgPool) {
    let site = Site::start(pool).await;
    let project = project_with_every_role(&site).await;
    let (archive, leave) = (format!("/{project}/archive"), format!("/{project}/leave"));
    let bob = site.person(6).await;
    let open = site.invited(account(1), &project, bob, "admin").await;
    let reply = site.ask("POST", account(2), &archive).await;
    reply.assert_refused(StatusCode::FORBIDDEN, "forbidden");
    let page = async || {
        let reply = site.ask("GET", account(3), &format!("/{project}")).await;
        let archived = reply.assert_status(StatusCode::OK)["archived_at"].clone();
        let list = site.ask("GET", account(3), "").await;
        assert_eq!(list.body["projects"][0]["archived_at"], archived);
        archived
    };
    assert!(page().await.is_null());
    for _ in 0..2 {
        let reply = site.ask("POST", account(1), &archive).await;
        assert_eq!(reply.status, StatusCode::NO_CONTENT);
    }
    assert!(page().await.is_i64());

    for (label, reply) in [
        (
            "invite",
            site.invite(account(1), &project, account(9), "admin").await,
        ),
        ("hand over", site.set_role(1, &project, 2, "owner").await),
        ("words", site.set_words(1, &project, "Beta", "").await),
        ("lower", site.set_role(2, &project, 2, "contributor").await),
        (
            "remove",
            site.ask("DELETE", account(1), &member(&project, 3)).await,
        ),
    ] {
        assert_eq!(reply.status, StatusCode::CONFLICT, "{label}");
        assert_eq!(reply.body["code"], "project_archived", "{label}");
    }
    let reply = site.ask("POST", bob, &format!("{open}/accept")).await;
    reply.assert_refused(StatusCode::NOT_FOUND, "invitation_not_found");
    let listed = site.ask("GET", bob, "/invitations").await;
    assert!(listed.column("invitations", "id").is_empty());

    site.erase(1).await;
    assert_eq!(site.role(2, &project).await, "admin");
    for (seed, left) in [(2, 1), (3, 1), (4, 1), (5, 0)] {
        let reply = site.ask("POST", account(seed), &leave).await;
        assert_eq!(reply.status, StatusCode::NO_CONTENT);
        let projects = "SELECT count(*) FROM projects.projects";
        assert_eq!(site.count(projects).await, left, "{seed} left");
    }
}

#[sqlx::test]
async fn the_owner_of_an_archived_project_may_leave(pool: PgPool) {
    let site = Site::start(pool).await;
    let project = project_with_every_role(&site).await;
    for route in ["archive", "leave"] {
        let path = format!("/{project}/{route}");
        let reply = site.ask("POST", account(1), &path).await;
        assert_eq!(reply.status, StatusCode::NO_CONTENT, "{route}");
    }
    let own = site.ask("GET", account(1), &format!("/{project}")).await;
    own.assert_refused(StatusCode::NOT_FOUND, "not_found");
    assert_eq!(site.role(2, &project).await, "admin");
}

/// What the payments module divides a project's money by.
#[sqlx::test]
async fn the_payments_module_learns_who_owns_a_project_and_since_when_who_is_in_it(pool: PgPool) {
    let site = Site::start(pool).await;
    let project = project_with_every_role(&site).await;
    let id = parse_hex::<16>(project.as_bytes()).unwrap();
    let joined = "UPDATE projects.members SET joined_at = to_timestamp(1000 - get_byte(member, 0))";
    site.run(&[joined]).await;
    let mut conn = site.pool.acquire().await.unwrap();
    let members = MemberRecords.members(&mut conn, &id).await.unwrap();
    let mut found = members.iter().map(|m| (m.account, m.owner, m.since));
    let last = found.next_back();
    assert_eq!(
        last,
        Some((account(1), true, 999)),
        "the first to join comes first"
    );
    assert!(found.all(|(_, owner, since)| !owner && since < 999));
    let nobody = MemberRecords.members(&mut conn, &[0; 16]).await.unwrap();
    assert_eq!(nobody, []);
}
