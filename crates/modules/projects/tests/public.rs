//! How a project goes public, who then reads it, and who may post in one.

use crate::common;

use axum::http::StatusCode;
use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::{ProjectPlaces, ProjectsOpen, parse_hex};
use ws_projects::{PlaceRecords, Projects};

const TOLD: &str = "SELECT count(DISTINCT payload) FROM ws_core.events
                    WHERE topic = 'projects.announced'";

/// The days of notice pass.
const LATER: &str = "UPDATE projects.projects SET public_at = public_at - interval '7 days'";

/// A site whose projects can go public, with one of account 1, of which 2 is
/// an admin and 3 a contributor. Returns its path too.
async fn open(pool: PgPool) -> (Site, String) {
    let site = Site::with_state(pool, Projects::new(), |state| {
        state.with_extension(ProjectsOpen)
    });
    let site = site.await;
    let project = site.project_of(1).await;
    site.join(&project, 2, 1).await;
    site.join(&project, 3, 0).await;
    (site, project)
}

/// Announces the project as its owner, or calls that off. Returns the page.
async fn publication(site: &Site, method: &str, project: &str) -> Value {
    let path = format!("/{project}/publication");
    let reply = site.ask(method, account(1), &path).await;
    reply.assert_status(StatusCode::OK).clone()
}

/// Asserts that a stranger gets the answers for a project that is none.
async fn hidden(site: &Site, project: &str) {
    for rest in ["", "/members"] {
        let ask = async |id: &str| {
            let reply = site.ask("GET", account(9), &format!("/{id}{rest}")).await;
            reply.assert_refused(StatusCode::NOT_FOUND, "not_found");
            reply
        };
        assert_eq!(ask(project).await, ask(&hex(&[0xaa; 16])).await);
    }
}

#[sqlx::test]
async fn a_project_goes_public_for_good_a_week_after_its_members_were_told(pool: PgPool) {
    let (site, project) = open(pool).await;
    let (page, publish) = (format!("/{project}"), format!("/{project}/publication"));
    let early = site.person(4).await;
    let invitation = site.invited(account(1), &project, early, "admin").await;
    let by_admin = site.ask("PUT", account(2), &publish).await;
    by_admin.assert_refused(StatusCode::FORBIDDEN, "forbidden");

    let announced = publication(&site, "PUT", &project).await;
    let times = ["created_at", "public_at"].map(|at| announced[at].as_i64().unwrap());
    assert!(times[1] - times[0] >= 7 * 24 * 60 * 60, "{announced:#}");
    assert_eq!(announced["is_private"], true);
    assert_eq!(site.count(TOLD).await, 3, "the owner too");
    // Whoever is invited sees it, and is told when they join.
    let listed = site.ask("GET", early, "/invitations").await;
    assert_eq!(
        listed.body["invitations"][0]["public_at"],
        announced["public_at"]
    );
    let accept = format!("{invitation}/accept");
    let joined = site.ask("POST", early, &accept).await;
    joined.assert_status(StatusCode::OK);
    assert_eq!(site.count(TOLD).await, 4);
    hidden(&site, &project).await;
    let late = site.person(5).await;
    let invitation = site.invited(account(1), &project, late, "admin").await;

    site.run(&[LATER]).await;
    let joined = site
        .ask("POST", late, &format!("{invitation}/accept"))
        .await;
    joined.assert_status(StatusCode::OK);
    assert_eq!(site.count(TOLD).await, 5);
    let repeat = publication(&site, "PUT", &project).await;
    assert_eq!(repeat["public_at"], times[1] - 7 * 24 * 60 * 60);
    let seen = site.ask("GET", account(9), &page).await;
    let seen = seen.assert_status(StatusCode::OK);
    assert_eq!(
        [&seen["name"], &seen["is_private"], &seen["role"]],
        ["Alpha".into(), false.into(), Value::Null].each_ref()
    );
    let owner = json!({"account": hex(account(1).as_bytes()), "kind": "person"});
    assert_eq!([&seen["owner"], &announced["owner"]], [&owner; 2]);
    TestStanding::close(&site.pool, account(1)).await;
    let seen = site.ask("GET", account(9), &page).await;
    assert_eq!(seen.assert_status(StatusCode::OK)["owner"], Value::Null);
    TestStanding::reopen(&site.pool).await;
    TestStanding::close(&site.pool, account(3)).await;
    let members = format!("{page}/members");
    let mut roles = site.ask("GET", account(9), &members).await;
    assert_eq!(
        roles.column("members", "role"),
        ["admin", "admin", "admin", "owner"],
        "without the closed one"
    );
    roles = site.ask("GET", account(1), &members).await;
    assert_eq!(roles.column("members", "role").len(), 5);

    let back = site.ask("DELETE", account(1), &publish).await;
    back.assert_refused(StatusCode::CONFLICT, "project_public");
    let archive = format!("{page}/archive");
    let archived = site.ask("POST", account(1), &archive).await;
    assert_eq!(archived.status, StatusCode::NO_CONTENT);
    let seen = site.ask("GET", account(9), &page).await;
    assert_eq!(seen.assert_status(StatusCode::OK)["is_private"], false);

    // Its creator left. A late repeat of the creation is refused as before.
    let left = site.ask("POST", account(1), &format!("{page}/leave")).await;
    assert_eq!(left.status, StatusCode::NO_CONTENT);
    let repeat = site.create(account(1), "Alpha", "", 1).await;
    repeat.assert_refused(StatusCode::NOT_FOUND, "not_found");
}

#[sqlx::test]
async fn a_project_called_off_or_archived_before_stays_private(pool: PgPool) {
    let (site, project) = open(pool).await;
    publication(&site, "PUT", &project).await;
    for _ in 0..2 {
        let page = publication(&site, "DELETE", &project).await;
        assert_eq!(page["public_at"], Value::Null);
    }
    publication(&site, "PUT", &project).await;
    let archive = format!("/{project}/archive");
    let archived = site.ask("POST", account(1), &archive).await;
    assert_eq!(archived.status, StatusCode::NO_CONTENT);
    site.run(&[LATER]).await;
    hidden(&site, &project).await;
    let publish = format!("/{project}/publication");
    let again = site.ask("PUT", account(1), &publish).await;
    again.assert_refused(StatusCode::CONFLICT, "project_archived");
}

#[sqlx::test]
async fn members_of_a_project_that_is_not_archived_may_post_in_it(pool: PgPool) {
    let (site, project) = open(pool).await;
    let id = parse_hex(project.as_bytes()).unwrap();
    let may_post = async |seed| {
        let mut tx = site.pool.begin().await.unwrap();
        let author = account(seed);
        PlaceRecords.may_post(&mut tx, &author, &id).await.unwrap()
    };
    for (seed, may) in [(1, true), (2, true), (3, true), (9, false)] {
        assert_eq!(may_post(seed).await, may, "{seed}");
    }
    // A removal in progress decides.
    let mut held = site.pool.begin().await.unwrap();
    for sql in [
        "SELECT 1 FROM projects.projects FOR UPDATE",
        "DELETE FROM projects.members WHERE role = 0",
    ] {
        sqlx::query(sql).execute(&mut *held).await.unwrap();
    }
    let (may, ()) = tokio::join!(may_post(3), async {
        site.until_waiting(1).await;
        held.commit().await.unwrap();
    });
    assert!(!may);
    site.run(&["UPDATE projects.projects SET archived_at = now()"])
        .await;
    assert!(!may_post(1).await);
}
