//! How a project goes public, who then reads it, and who may post in one.

use crate::common;

use axum::http::StatusCode;
use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::{ProjectFounding, ProjectPlace, ProjectPlaces, ProjectsOpen, parse_hex};
use ws_projects::{PlaceRecords, Projects};
use ws_protocol::AccountId;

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

#[sqlx::test]
async fn a_paid_part_takes_a_project_public_now_unless_it_ended_or_a_moderator_removed_it(
    pool: PgPool,
) {
    let (site, project) = open(pool).await;
    let id = parse_hex(project.as_bytes()).unwrap();
    let mut told = 0;
    for (before, is_shown, tells) in [
        ("SELECT 1", true, 3),
        (
            "UPDATE projects.projects
             SET public_at = now() + interval '7 days', is_final = FALSE",
            true,
            3,
        ),
        (
            "UPDATE projects.projects
             SET public_at = NULL, is_final = FALSE, archived_at = now()",
            false,
            0,
        ),
        (
            "UPDATE projects.projects
             SET public_at = NULL, is_final = FALSE, archived_at = NULL, removed_by = '{a}'",
            false,
            3,
        ),
    ] {
        site.run(&[before]).await;
        // A second part changes nothing.
        for _ in 0..2 {
            let mut tx = site.pool.begin().await.unwrap();
            PlaceRecords.lock_to_go_public(&mut tx, &id).await.unwrap();
            PlaceRecords.go_public(&mut tx, &id).await.unwrap();
            tx.commit().await.unwrap();
        }
        if is_shown {
            let page = site.ask("GET", account(9), &format!("/{project}")).await;
            assert_eq!(page.assert_status(StatusCode::OK)["is_private"], false);
        } else {
            hidden(&site, &project).await;
        }
        told += tells;
        let all: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM ws_core.events WHERE topic = 'projects.announced'",
        )
        .fetch_one(&site.pool)
        .await
        .unwrap();
        assert_eq!(all, told, "{before}");
    }
}

/// The projects module as the collaborations module uses it, in transactions of
/// its own.
struct Parts<'a>(&'a Site, [u8; 16]);

impl Parts<'_> {
    /// A price came, or with `None` went.
    async fn price(&self, sides: Option<&[AccountId; 2]>) {
        let mut tx = self.0.pool.begin().await.unwrap();
        let changed = PlaceRecords.price_changed(&mut tx, &self.1, sides);
        changed.await.unwrap();
        tx.commit().await.unwrap();
    }

    /// A paid part goes live. Returns until when the project cannot show it.
    async fn live(&self) -> Option<i64> {
        let mut tx = self.0.pool.begin().await.unwrap();
        let locked = PlaceRecords.lock_to_go_public(&mut tx, &self.1);
        let from = locked.await.unwrap();
        PlaceRecords.go_public(&mut tx, &self.1).await.unwrap();
        tx.commit().await.unwrap();
        from
    }
}

#[sqlx::test]
async fn members_from_before_the_price_have_seven_days_that_nobody_calls_off(pool: PgPool) {
    let (site, project) = open(pool).await;
    let parts = Parts(&site, parse_hex(project.as_bytes()).unwrap());
    let sides = [account(1), account(2)];
    parts.price(Some(&sides)).await;
    let told: Vec<String> = sqlx::query_scalar(
        "SELECT payload ->> 'account' FROM ws_core.events WHERE topic = 'projects.part_expected'",
    )
    .fetch_all(&site.pool)
    .await
    .unwrap();
    assert_eq!(told, [hex(account(3).as_bytes())]);

    let from = parts.live().await.unwrap();
    hidden(&site, &project).await;
    let publication = format!("/{project}/publication");
    let called_off = site.ask("DELETE", account(1), &publication).await;
    called_off.assert_refused(StatusCode::CONFLICT, "project_public");
    let archive = format!("/{project}/archive");
    let archived = site.ask("POST", account(1), &archive).await;
    assert_eq!(archived.status, StatusCode::NO_CONTENT);
    let page = site.ask("GET", account(3), &format!("/{project}")).await;
    let page = page.assert_status(StatusCode::OK);
    let days = (from - page["created_at"].as_i64().unwrap()) / 86_400;
    assert_eq!(
        (days, &page["public_at"], &page["public_is_final"]),
        (7, &json!(from), &json!(true))
    );
    // Twice, since the day begins with a whole second, up to one after now.
    site.run(&[LATER, LATER]).await;
    let page = site.ask("GET", account(9), &format!("/{project}")).await;
    assert_eq!(page.assert_status(StatusCode::OK)["is_private"], false);
}

#[sqlx::test]
async fn a_part_waits_no_longer_than_the_owner_said_and_for_nobody_without_a_promise(pool: PgPool) {
    let (site, project) = open(pool).await;
    let parts = Parts(&site, parse_hex(project.as_bytes()).unwrap());
    let sides = [account(1), account(2)];
    let earlier = "UPDATE projects.projects SET public_at = to_timestamp(
                       floor(extract(epoch FROM now())) + 86400)";
    let afresh = "UPDATE projects.projects SET public_at = NULL, is_final = FALSE";
    parts.price(Some(&sides)).await;
    site.run(&[earlier]).await;
    let announced: i64 =
        sqlx::query_scalar("SELECT extract(epoch FROM public_at)::bigint FROM projects.projects")
            .fetch_one(&site.pool)
            .await
            .unwrap();
    // The notification of a member names the day that counts.
    let mut conn = site.pool.acquire().await.unwrap();
    let member = account(3);
    let places = PlaceRecords
        .project_places(&mut conn, &member, &[parts.1])
        .await;
    let expected = (parts.1, ProjectPlace::PartExpected(announced));
    assert!(places.unwrap().contains(&expected));
    drop(conn);
    assert_eq!(parts.live().await, Some(announced));
    let page = site.ask("GET", account(3), &format!("/{project}")).await;
    let page = page.assert_status(StatusCode::OK);
    assert_eq!(page["public_at"], json!(announced));

    // The price goes, and with it the days.
    site.run(&[afresh]).await;
    parts.price(None).await;
    assert_eq!(parts.live().await, None);
    // It comes back while the two sides are alone.
    let alone = "DELETE FROM projects.members WHERE role = 0";
    site.run(&[afresh, alone]).await;
    parts.price(Some(&sides)).await;
    assert_eq!(parts.live().await, None);
    let page = site.ask("GET", account(9), &format!("/{project}")).await;
    assert_eq!(page.assert_status(StatusCode::OK)["is_private"], false);
}
