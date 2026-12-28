//! The pictures of pages: of people, organisations and projects, with the
//! real modules and hosted storage.

use crate::common;

use axum::http::StatusCode;
use common::devices::{Device, request};
use common::images::{jpeg, png};
use common::reports::{Site, id, removed, text};
use common::staff::staff_reply;
use common::storage::{TempDir, set_picture};
use common::{Reply, while_under_way};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_api::config::Limits;
use ws_api::hosted::Hosted;
use ws_core::{ProjectsOpen, READING_PASS_HEADER, parse_hex};
use ws_protocol::ContentId;

const IN_ORGANISATION: &str = "INSERT INTO organisations.members VALUES ($1, $2, $3)";
const ORGANISATION_IN_PROJECT: &str =
    "INSERT INTO projects.members (project, member_kind, member, role) VALUES ($1, 1, $2, $3)";

type Started = (Site, Hosted, TempDir);

async fn start(pool: &PgPool) -> Started {
    let (mut site, hosted, dir) = Site::start_hosted(pool).await;
    let state = site.setup.state.clone().with_extension(ProjectsOpen);
    let registry = ws_app::registry().unwrap();
    site.setup.app = ws_api::app(&registry, state, Limits::default()).unwrap();
    (site, hosted, dir)
}

fn named(picture: &[u8]) -> String {
    ContentId::of(picture).to_text()
}

impl Site {
    /// Sets `picture` for `page` as `by`, which the hub takes.
    async fn sets(&self, by: &Device, page: &str, picture: &[u8]) {
        let set = set_picture(&self.setup, by, page, picture).await;
        assert_eq!(set.status, StatusCode::OK, "{:?}", set.body);
        assert_eq!(set.json(), json!({ "picture": named(picture) }));
    }

    /// Reads `picture` of `page` as somebody who is signed in, without saying
    /// who, with `If-None-Match` for the content id `held`.
    async fn look(&self, page: &str, picture: &[u8], held: Option<&str>) -> Reply {
        let pass = self.own(&self.reporter, "/identity/reading-pass").await;
        let path = format!("/media/pictures/{page}/{}", named(picture));
        let mut read = request("GET", &path, String::new(), None);
        let headers = read.headers_mut();
        headers.insert(READING_PASS_HEADER, text(&pass["pass"]).parse().unwrap());
        if let Some(held) = held {
            headers.insert("if-none-match", format!("\"{held}\"").parse().unwrap());
        }
        self.setup.send(read).await
    }

    /// Whether the picture of `page` is `picture` for somebody who is signed in.
    async fn shows(&self, page: &str, picture: &[u8]) -> bool {
        let read = self.look(page, picture, None).await;
        if read.status == StatusCode::OK {
            assert_eq!(read.header("content-type"), "application/octet-stream");
            assert_eq!(read.body, picture);
            return true;
        }
        let problem = read.assert_problem(StatusCode::NOT_FOUND);
        assert_eq!(problem["code"], "not_found");
        false
    }

    /// Whether `by` reads `picture` of `page` with their signature.
    async fn member_reads(&self, by: &Device, page: &str, picture: &[u8]) -> bool {
        let path = format!("/media/member-pictures/{page}/{}", named(picture));
        let read = self.setup.call(by, "GET", &path).await;
        assert!(matches!(read.status.as_u16(), 200 | 404), "{:?}", read.body);
        read.status == StatusCode::OK
    }

    async fn has_profile(&self) {
        let words = json!({"handle": "moss", "display_name": "Moss"});
        let saved = self.send(&self.owner, "PUT", "/profiles/me", &words).await;
        assert_eq!(saved.status, StatusCode::CREATED, "{:?}", saved.body);
    }

    /// A new page of the owner at `kind`, `/organisations` or `/projects`.
    async fn page(&self, kind: &str) -> String {
        let body = json!({"name": "Moss Works", "creation_key": "01".repeat(16)});
        let made = self.send(&self.owner, "POST", kind, &body).await;
        assert_eq!(made.status, StatusCode::CREATED, "{:?}", made.body);
        text(&made.json()["id"])
    }

    /// Runs `sql`, which adds the member `$2` with the role `$3` to `$1`.
    async fn joins(&self, sql: &'static str, page: &str, member: &str, role: i16) {
        let joined = sqlx::query(sql)
            .bind(parse_hex::<16>(page.as_bytes()))
            .bind(parse_hex::<16>(member.as_bytes()))
            .bind(role);
        joined.execute(self.setup.state.pool()).await.unwrap();
    }

    /// Verifies the website of the organisation `page`, which opens its page.
    async fn verify(&self, page: &str) {
        let sql = "INSERT INTO organisations.verified_websites VALUES ('https://example.org', $1)";
        let verified = sqlx::query(sql).bind(parse_hex::<16>(page.as_bytes()));
        verified.execute(self.setup.state.pool()).await.unwrap();
    }

    /// A list of known pictures knows `picture` from now on.
    async fn knows(&self, picture: &[u8]) {
        let sql = "INSERT INTO media.known_images (content_id, state, list, category, exact)
                   VALUES ($1, 'match', 'test list', 'test', true)";
        let known = sqlx::query(sql).bind(ContentId::of(picture).to_bytes().to_vec());
        known.execute(self.setup.state.pool()).await.unwrap();
    }

    /// The open cases, after what the worker does every five minutes.
    async fn held_cases(&self) -> Vec<Value> {
        let passed = ws_media::ask_about_waiting_pictures(&self.setup.state).await;
        passed.unwrap_or_else(|err| panic!("{err}"));
        let queue = self.staff("GET", "/moderation/cases", None).await;
        queue["cases"].as_array().unwrap().clone()
    }

    /// The pictures that the owner reads as waiting.
    async fn waiting(&self) -> Vec<Value> {
        let list = self.own(&self.owner, "/moderation/held").await;
        let held = list["held"].as_array().unwrap().iter();
        held.map(|entry| entry["picture"].clone()).collect()
    }

    /// The bytes the case `case_id` shows its moderator for `picture`.
    async fn evidence(&self, case_id: &str, picture: &[u8]) -> Option<Vec<u8>> {
        let path = format!("/moderation/cases/{case_id}/images/{}", named(picture));
        let by = (&self.moderator, self.moderator_id.as_str());
        let read = staff_reply(&self.setup, by, "GET", &path, None).await;
        (read.status == StatusCode::OK).then(|| read.body.to_vec())
    }

    /// Runs the hub's sweep, and waits until the provider holds `files` files.
    async fn left(&self, dir: &TempDir, files: usize) {
        self.run_outbox().await;
        let renewal = ws_media::renew_leases(&self.setup.state).await;
        assert!(renewal.is_ok_and(|report| report.failed == 0));
        let stored = || std::fs::read_dir(dir.0.join("objects")).map_or(0, Iterator::count);
        let swept = async {
            while stored() != files {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        };
        let limit = std::time::Duration::from_secs(30);
        let swept = tokio::time::timeout(limit, swept).await;
        assert!(swept.is_ok(), "{} files, not {files}", stored());
    }
}

#[sqlx::test(migrations = false)]
async fn a_page_shows_the_picture_it_was_given_last_and_no_earlier_one(pool: PgPool) {
    let (site, _hosted, dir) = start(&pool).await;
    site.has_profile().await;
    let (owner, page) = (&site.owner, id(&site.owner));
    let (first, second) = (jpeg(64, 64, 1), jpeg(384, 384, 2));
    let named_by = async |path: &str| {
        let own = site.own(owner, "/profiles/me").await["picture"].clone();
        let shown = site.setup.send(common::get(path)).await.json()["picture"].clone();
        assert_eq!(own, shown);
        own
    };
    assert_eq!(named_by("/profiles/moss").await, Value::Null);
    site.sets(owner, &page, &first).await;
    assert_eq!(named_by("/profiles/moss").await, json!(named(&first)));
    let search = site.setup.send(common::get("/profiles/search?q=moss"));
    let search = search.await.json();
    assert_eq!(search["profiles"][0]["picture"], json!(named(&first)));

    // The browser that has it asks again after five minutes and gets no bytes.
    let read = site.look(&page, &first, None).await;
    let tag = format!("\"{}\"", named(&first));
    assert_eq!(read.header("etag"), tag);
    let held = site.look(&page, &first, Some(&named(&first))).await;
    assert_eq!(held.status, StatusCode::NOT_MODIFIED);
    assert!(held.body.is_empty());
    assert_eq!(held.header("cache-control"), "private, max-age=300");

    site.sets(owner, &page, &first).await;
    site.sets(owner, &page, &second).await;
    assert!(site.shows(&page, &second).await && !site.shows(&page, &first).await);
    let held = site.look(&page, &first, Some(&named(&first))).await;
    assert_eq!(held.status, StatusCode::NOT_FOUND);
    site.left(&dir, 1).await;

    // The export names the one that the page has, also before the sweep.
    site.sets(owner, &page, &first).await;
    let export = site.export(owner).await;
    let mut lines = export.lines();
    let line = lines.find(|line| line.contains(&named(&first)));
    let line: Value = serde_json::from_str(line.unwrap_or("null")).unwrap();
    assert_eq!(line["data"]["ended"], false, "{line}");
    assert_eq!(line["data"]["page"], page, "{line}");
    assert!(!export.contains(&named(&second)));

    let path = format!("/media/pictures/{page}");
    let gone = site.setup.call(owner, "DELETE", &path).await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT);
    assert_eq!(named_by("/profiles/moss").await, Value::Null);
    assert!(!site.shows(&page, &first).await);
    site.sets(owner, &page, &second).await;
    site.left(&dir, 1).await;
    let deleted = site.setup.call(owner, "DELETE", "/profiles/me").await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    site.left(&dir, 0).await;
}

#[sqlx::test(migrations = false)]
async fn a_picture_is_a_small_square_jpeg_of_somebody_who_may_publish(pool: PgPool) {
    let (site, _hosted, dir) = start(&pool).await;
    site.has_profile().await;
    let (owner, page) = (&site.owner, id(&site.owner));
    let refused = async |by: &Device, picture: &[u8], status: u16, code: &str| {
        let answer = set_picture(&site.setup, by, &page, picture).await;
        assert_eq!(answer.status.as_u16(), status, "{:?}", answer.body);
        assert_eq!(answer.json()["code"], code);
    };
    for (width, height) in [(64, 65), (63, 63), (385, 385)] {
        refused(owner, &jpeg(width, height, 1), 422, "picture_dimensions").await;
    }
    refused(owner, &vec![0; 128 * 1024 + 1], 400, "over_limit").await;
    let other = set_picture(&site.setup, owner, &page, &png(83 + 64 * 193 + 5, 1)).await;
    assert_eq!(other.status, StatusCode::UNPROCESSABLE_ENTITY);
    refused(&site.reporter, &jpeg(64, 64, 1), 404, "not_found").await;
    let suspended = "INSERT INTO identity.suspensions VALUES ($1, $1, 9000000000)";
    let suspended = sqlx::query(suspended).bind(&owner.account.as_bytes()[..]);
    suspended.execute(&pool).await.unwrap();
    refused(owner, &jpeg(64, 64, 1), 403, "account_suspended").await;
    // None reached the provider.
    site.left(&dir, 0).await;
}

/// An organisation that is no public page yet and a private project show theirs
/// to their members alone.
#[sqlx::test(migrations = false)]
async fn admins_and_owners_set_the_picture_that_whoever_reads_the_page_sees(pool: PgPool) {
    let (site, _hosted, dir) = start(&pool).await;
    let (admin, editor) = (site.setup.device().await, site.setup.device().await);
    let (organisation, project) = (
        site.page("/organisations").await,
        site.page("/projects").await,
    );
    let picture = jpeg(64, 64, 1);
    // The admin acts for the project through the organisation alone.
    site.joins(IN_ORGANISATION, &organisation, &id(&admin), 2)
        .await;
    site.joins(IN_ORGANISATION, &organisation, &id(&editor), 1)
        .await;
    site.joins(ORGANISATION_IN_PROJECT, &project, &organisation, 1)
        .await;
    for (page, kind) in [(&organisation, "organisations"), (&project, "projects")] {
        for by in [&editor, &site.reporter] {
            let refused = set_picture(&site.setup, by, page, &picture).await;
            let refused = refused.assert_problem(StatusCode::NOT_FOUND);
            assert_eq!(refused["code"], "not_found");
        }
        for by in [&site.owner, &admin] {
            site.sets(by, page, &picture).await;
        }
        assert!(site.member_reads(&admin, page, &picture).await);
        // Whoever is below admin does not read the organisation's projects.
        let belongs = page == &organisation;
        assert_eq!(site.member_reads(&editor, page, &picture).await, belongs);
        assert!(!site.member_reads(&site.reporter, page, &picture).await);
        assert!(!site.shows(page, &picture).await);
        let own = site.own(&site.owner, &format!("/{kind}/{page}")).await;
        assert_eq!(own["picture"], json!(named(&picture)));
    }
    site.verify(&organisation).await;
    let public = "UPDATE projects.projects SET public_at = now()";
    sqlx::query(public).execute(&pool).await.unwrap();
    for (page, kind) in [(&organisation, "organisations"), (&project, "projects")] {
        assert!(site.shows(page, &picture).await);
        assert!(site.member_reads(&site.reporter, page, &picture).await);
        let search = format!("/{kind}/search?q=moss");
        let mut search = request("GET", &search, String::new(), None);
        let pass = site.own(&site.reporter, "/identity/reading-pass").await;
        let pass = text(&pass["pass"]).parse().unwrap();
        search.headers_mut().insert(READING_PASS_HEADER, pass);
        let found = site.setup.send(search).await.json();
        assert_eq!(found[kind][0]["picture"], json!(named(&picture)), "{found}");
    }
    // The organisation passes to its admin, so both pages go with the second.
    for gone in [&admin, &site.owner] {
        site.delete_account(gone).await;
    }
    site.left(&dir, 0).await;
}

#[sqlx::test(migrations = false)]
async fn a_picture_is_removed_alone_and_comes_back(pool: PgPool) {
    let (site, _hosted, dir) = start(&pool).await;
    site.has_profile().await;
    let (owner, person) = (&site.owner, id(&site.owner));
    let organisation = site.page("/organisations").await;
    site.verify(&organisation).await;
    let account = json!({ "account": person });
    let organised = json!({ "organisation_id": organisation });
    let of_profile = json!({"kind": "profile", "author": person});
    let of_page = json!({"kind": "organisation", "author": null, "organisation_id": organisation});
    let pages = [
        (&person, account, of_profile, "profile"),
        (&organisation, organised, of_page, "organisation"),
    ];
    for (at, (page, reported, content, kind)) in pages.into_iter().enumerate() {
        let seed = u8::try_from(at).unwrap() * 10;
        let (first, second) = (jpeg(64, 64, seed + 1), jpeg(64, 64, seed + 2));
        let mut decision = removed();
        decision["fields"] = json!(["picture"]);

        // Without a picture there is none to remove.
        let without = site.case_of(reported.clone(), content.clone()).await;
        let path = format!("/moderation/cases/{without}/decision");
        let (status, problem) = site.try_staff("POST", &path, Some(decision.clone())).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
        let no_action = json!({"outcome": "no_action", "explanation": "A joke."});
        site.decide(&without, no_action).await;

        // The case shows what was reported, also once the page has another.
        site.sets(owner, page, &first).await;
        let earlier = site.case_of(reported.clone(), content.clone()).await;
        site.sets(owner, page, &second).await;
        let case = site.case_of(reported.clone(), content.clone()).await;
        assert_ne!(case, earlier);
        site.left(&dir, 2 * (at + 1)).await;
        let path = format!("/moderation/cases/{earlier}/{kind}");
        let read = site.staff("GET", &path, None).await;
        let pictures = json!({"reported": named(&first), "now": named(&second), "removed": false});
        assert_eq!(read["pictures"], pictures);
        assert_eq!(site.evidence(&earlier, &first).await, Some(first.clone()));
        assert_eq!(site.evidence(&earlier, &jpeg(64, 64, 99)).await, None);
        let nothing = site.decide(&earlier, decision.clone()).await;
        assert_eq!(nothing["withheld"], false);

        let decided = site.decide(&case, decision).await;
        assert_eq!(decided["withheld_fields"], json!(["picture"]));
        assert!(!site.shows(page, &second).await);
        assert_eq!(site.evidence(&case, &second).await, Some(second.clone()));
        let again = set_picture(&site.setup, owner, page, &second).await;
        let again = again.assert_problem(StatusCode::CONFLICT);
        assert_eq!(again["code"], "picture_removed");
        // The page itself stands, and its owner reads why.
        let shown = if at == 0 {
            site.setup.send(common::get("/profiles/moss")).await
        } else {
            let path = format!("/organisations/{organisation}");
            site.setup.call(&site.reporter, "GET", &path).await
        };
        assert_eq!(shown.status, StatusCode::OK, "{:?}", shown.body);
        assert_eq!(shown.json()["picture"], Value::Null);
        let statements = site.own(owner, "/moderation/statements").await;
        let of_kind = &statements[format!("{kind}_statements")];
        let about = |case: &str| {
            let mut statements = of_kind.as_array().unwrap().iter();
            statements.find(|one| one["case_id"] == case).unwrap()
        };
        assert_eq!(about(&case)["withheld_fields"], json!(["picture"]));
        let nothing = about(&earlier);
        assert_eq!(nothing["withheld_nothing"], true);
        // That the page itself was not at stake shows also then.
        assert_eq!(
            nothing["withheld_fields"].is_array(),
            kind == "organisation"
        );

        site.reverse(owner, json!({ "case_id": case }), None).await;
        assert!(site.shows(page, &second).await);
    }
    site.run_outbox().await;
    let told = site.own(owner, "/notifications/mine").await.to_string();
    for (kind, times) in [
        ("picture_removed", 1),
        ("profile_removed", 1),
        ("organisation_removed", 0),
    ] {
        assert_eq!(
            told.matches(&format!("\"{kind}\"")).count(),
            times,
            "{told}"
        );
    }
    let log = site.staff("GET", "/staff/log", None).await.to_string();
    assert_eq!(log.matches("\"picture_remove\"").count(), 2, "{log}");
}

#[sqlx::test(migrations = false)]
async fn a_picture_that_was_replaced_stays_as_long_as_its_case_needs_it(pool: PgPool) {
    let (site, _hosted, dir) = start(&pool).await;
    site.has_profile().await;
    let page = id(&site.owner);
    let (first, second) = (jpeg(64, 64, 1), jpeg(64, 64, 2));
    site.sets(&site.owner, &page, &first).await;
    let content = json!({"kind": "profile", "author": page});
    let case = site.case_of(json!({ "account": page }), content).await;
    let mut decision = removed();
    decision["fields"] = json!(["picture"]);
    site.decide(&case, decision).await;
    site.sets(&site.owner, &page, &second).await;
    site.left(&dir, 2).await;
    // The time in which its owner may complain ends.
    let later = "UPDATE moderation.decisions SET decided_at = decided_at - 400 * 86400";
    sqlx::query(later).execute(&pool).await.unwrap();
    site.left(&dir, 1).await;
    assert_eq!(site.evidence(&case, &first).await, None);
    let again = set_picture(&site.setup, &site.owner, &page, &first).await;
    again.assert_problem(StatusCode::CONFLICT);
}

/// Before and after the match, for each kind of page.
#[sqlx::test(migrations = false)]
async fn a_known_picture_of_a_page_shows_to_nobody_until_a_person_says_that_it_is_none(
    pool: PgPool,
) {
    let (site, _hosted, _dir) = start(&pool).await;
    site.has_profile().await;
    let (owner, person) = (&site.owner, id(&site.owner));
    let organisation = site.page("/organisations").await;
    let project = site.page("/projects").await;
    let pages = [
        (&person, json!({"kind": "profile", "author": person})),
        (
            &organisation,
            json!({"kind": "organisation", "author": null, "organisation_id": organisation}),
        ),
        (
            &project,
            json!({"kind": "project", "author": null, "project_id": project}),
        ),
    ];
    for (at, (page, content)) in pages.iter().enumerate() {
        let seed = u8::try_from(at).unwrap() * 10;
        let (first, second) = (jpeg(64, 64, seed + 1), jpeg(64, 64, seed + 2));
        site.sets(owner, page, &first).await;
        assert!(site.member_reads(owner, page, &first).await);
        site.knows(&first).await;
        assert!(!site.member_reads(owner, page, &first).await);
        for picture in [&first, &second] {
            if picture == &second {
                site.knows(picture).await;
                site.sets(owner, page, picture).await;
            }
            let cases = site.held_cases().await;
            assert_eq!(cases.len(), 1, "{cases:?}");
            assert_eq!(cases[0]["started_by"], "scan");
            assert_eq!(&cases[0]["content"], content);
            if picture == &second {
                // The page takes it again as any other, and it stays with its case.
                site.sets(owner, page, picture).await;
                assert_eq!(site.held_cases().await, cases);
            }
            assert!(!site.member_reads(owner, page, picture).await);
            let case = text(&cases[0]["case_id"]);
            let path = format!(
                "/moderation/cases/{case}/images/{}?known=true",
                named(picture)
            );
            let by = (&site.moderator, site.moderator_id.as_str());
            let bytes = staff_reply(&site.setup, by, "GET", &path, None).await;
            assert_eq!(&bytes.body[..], &picture[..]);

            let no_action = json!({"outcome": "no_action", "explanation": "It shows a lake.",
                                   "known_images": [named(picture)]});
            site.decide(&case, no_action).await;
            assert!(site.member_reads(owner, page, picture).await);
            assert!(site.held_cases().await.is_empty());
        }
    }
}

#[sqlx::test(migrations = false)]
async fn whose_picture_is_known_reads_nothing_of_its_removal_until_an_owner_says_so(pool: PgPool) {
    let (site, _hosted, _dir) = start(&pool).await;
    site.has_profile().await;
    let (owner, person) = (&site.owner, id(&site.owner));
    let organisation = site.page("/organisations").await;
    let told = async || {
        site.run_outbox().await;
        let list = site.own(owner, "/notifications/mine").await;
        let list = list["notifications"].as_array().unwrap().iter();
        let mut kinds: Vec<_> = list.map(|entry| text(&entry["about"]["kind"])).collect();
        kinds.sort();
        kinds
    };
    let mut decided = Vec::new();
    for (page, kind, seed) in [(&person, "profile", 1), (&organisation, "organisation", 2)] {
        let picture = jpeg(64, 64, seed);
        site.knows(&picture).await;
        site.sets(owner, page, &picture).await;
        let case = text(&site.held_cases().await[0]["case_id"]);
        let mut removal = json!({"outcome": "removed", "ground": "illegal", "law": "Section 184b",
                                 "explanation": "It shows abuse.", "matched": true,
                                 "known_images": [named(&picture)]});
        let path = format!("/moderation/cases/{case}/decision");
        if kind == "profile" {
            removal["fields"] = json!(["display_name"]);
        }
        let (_, refused) = site.try_staff("POST", &path, Some(removal.clone())).await;
        assert_eq!(refused["pointer"], "/fields", "{refused}");
        removal["fields"] = json!(["picture"]);
        assert!(site.decide(&case, removal).await["untold_until"].is_i64());
        decided.push((page, kind, picture, case));
    }
    let statements = async |kind: &str| {
        let list = site.own(owner, "/moderation/statements").await;
        list[format!("{kind}_statements")].as_array().unwrap().len()
    };
    assert!(told().await.is_empty());
    let profile = site.own(owner, "/profiles/me").await;
    assert_eq!(profile["picture"], Value::Null);
    let export = site.export(owner).await;
    for (_, kind, picture, case) in &decided {
        assert!(!profile.to_string().contains(case), "{profile}");
        assert!(!export.contains(case), "{export}");
        let mut lines = export.lines();
        let line = lines.find(|line| line.contains(&named(picture))).unwrap();
        let line: Value = serde_json::from_str(line).unwrap();
        assert_eq!(line["data"]["removed"], false, "{line}");
        assert_eq!(statements(kind).await, 0);
    }
    assert_eq!(site.waiting().await, [named(&decided[0].2)]);
    // Another picture takes its place, and it comes back as any other could.
    for (page, _, picture, _) in &decided {
        site.sets(owner, page, &jpeg(64, 64, 9)).await;
        assert!(!site.waiting().await.contains(&json!(named(picture))));
        site.sets(owner, page, picture).await;
        assert!(site.held_cases().await.is_empty());
        assert!(!site.member_reads(owner, page, picture).await);
        let profile = site.own(owner, "/profiles/me").await;
        assert_eq!(profile["picture"], Value::Null);
    }
    assert_eq!(site.waiting().await, [named(&decided[0].2)]);

    for (page, kind, picture, case) in &decided {
        let notice = format!("/moderation/cases/{case}/notice");
        let (status, _) = site.try_staff("POST", &notice, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert_eq!(statements(kind).await, 1);
        let again = set_picture(&site.setup, owner, page, picture).await;
        assert_eq!(again.json()["code"], "picture_removed");
    }
    assert_eq!(told().await, ["picture_removed", "profile_removed"]);
    assert!(site.waiting().await.is_empty());
}

#[sqlx::test(migrations = false)]
async fn a_picture_that_is_none_the_list_knows_stays_when_other_parts_go(pool: PgPool) {
    let (site, _hosted, _dir) = start(&pool).await;
    site.has_profile().await;
    let (page, picture) = (id(&site.owner), jpeg(64, 64, 1));
    site.knows(&picture).await;
    site.sets(&site.owner, &page, &picture).await;
    let case = text(&site.held_cases().await[0]["case_id"]);
    let mut removal = removed();
    removal["fields"] = json!(["display_name"]);
    removal["matched"] = json!(false);
    removal["known_images"] = json!([named(&picture)]);
    let decided = site.decide(&case, removal).await;
    assert_eq!(decided["withheld_fields"], json!(["display_name"]));
    assert!(site.shows(&page, &picture).await);
}

/// The deletion waits for the picture, so it finds it and takes the account off it.
#[sqlx::test(migrations = false)]
async fn a_page_forgets_an_admin_deleted_while_they_set_its_picture(pool: PgPool) {
    let (site, _hosted, _dir) = start(&pool).await;
    let page = site.page("/organisations").await;
    let admin = &site.reporter;
    site.joins(IN_ORGANISATION, &page, &id(admin), 2).await;
    let picture = jpeg(64, 64, 1);
    let set = set_picture(&site.setup, admin, &page, &picture);
    let deletion = site.setup.send(site.setup.deletion(admin));
    let (set, deleted) = while_under_way(&pool, "media.pictures", set, deletion).await;
    assert_eq!(set.status, StatusCode::OK, "{:?}", set.body);
    assert_eq!(deleted.status, StatusCode::ACCEPTED, "{:?}", deleted.body);
    site.run_outbox().await;
    let left: Vec<Option<Vec<u8>>> = sqlx::query_scalar("SELECT set_by FROM media.pictures")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(left, [None]);
}
