//! A reported organisation with the real organisations, moderation,
//! notifications, staff and identity modules.

use crate::common;

use axum::http::StatusCode;
use common::Reply;
use common::devices::{Device, hex, request};
use common::reports::{Site, removal, removed, terrorist, text};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::parse_hex;

impl Site {
    /// A new organisation of the owner with a legal notice and a website that
    /// proves nothing yet. Returns its id.
    async fn organisation(&self) -> String {
        let body = json!({"name": "Moss Works", "description": "Sells moss.",
                          "creation_key": "01".repeat(16)});
        let reply = self
            .send(&self.owner, "POST", "/organisations", &body)
            .await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
        let org = text(&reply.json()["id"]);
        self.set_contact(&org, "office@example.org").await;
        self.set(&org, "/website", json!({"website": "https://example.org"}))
            .await;
        org
    }

    async fn set(&self, org: &str, what: &str, body: Value) {
        let path = format!("/organisations/{org}{what}");
        let reply = self.send(&self.owner, "PUT", &path, &body).await;
        assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    }

    async fn set_contact(&self, org: &str, contact: &str) {
        let notice = page(contact)["legal_notice"].clone();
        self.set(org, "/legal-notice", notice).await;
    }

    /// Verifies `org` as a check of its website does.
    async fn verify_organisation(&self, org: &str) {
        sqlx::query("INSERT INTO organisations.verified_websites VALUES ($1, $2)")
            .bind("https://example.org")
            .bind(parse_hex::<16>(org.as_bytes()))
            .execute(self.setup.state.pool())
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    async fn report_organisation(&self, org: &str) -> Reply {
        self.report_of(&self.reporter, json!({"organisation_id": org}))
            .await
    }

    async fn organisation_case(&self, org: &str) -> String {
        let content = json!({"kind": "organisation", "author": null, "organisation_id": org});
        self.case_of(json!({"organisation_id": org}), content).await
    }

    /// Gives a new account `role` in `org`.
    async fn member(&self, org: &str, role: i16) -> Device {
        let device = self.setup.device().await;
        sqlx::query("INSERT INTO organisations.members VALUES ($1, $2, $3)")
            .bind(parse_hex::<16>(org.as_bytes()))
            .bind(&device.account.as_bytes()[..])
            .bind(role)
            .execute(self.setup.state.pool())
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        device
    }

    /// Whether somebody who is not a member reads the page. Without a page
    /// the answer is that for an unknown id.
    async fn organisation_shown(&self, org: &str) -> bool {
        let page = |org: &str| format!("/organisations/{org}");
        let (path, unknown) = (page(org), page(&"0f".repeat(16)));
        let reply = self.setup.call(&self.reporter, "GET", &path).await;
        if reply.status == StatusCode::OK {
            assert_eq!(reply.json()["removed_by_cases"], Value::Null);
            return true;
        }
        let unknown = self.setup.call(&self.reporter, "GET", &unknown).await;
        assert_eq!(
            (reply.status, reply.json()),
            (unknown.status, unknown.json())
        );
        false
    }

    /// The case ids of the statements about organisations `device` reads.
    async fn statements(&self, device: &Device) -> Vec<Value> {
        let read = self.own(device, "/moderation/statements").await;
        let list = read["organisation_statements"].as_array().cloned();
        let list = list.unwrap_or_else(|| panic!("{read}"));
        list.iter().map(|s| s["case_id"].clone()).collect()
    }

    /// What the notifications of `device` point to.
    async fn told(&self, device: &Device) -> Vec<Value> {
        let read = self.own(device, "/notifications/mine").await;
        let list = read["notifications"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        list.iter().map(|n| n["about"].clone()).collect()
    }

    /// The organisation as the case serves it to its moderator.
    async fn read_organisation_case(&self, case_id: &str) -> Value {
        let path = format!("/moderation/cases/{case_id}/organisation");
        self.staff("GET", &path, None).await
    }
}

/// The words of the organisation's page with `contact` in its legal notice.
fn page(contact: &str) -> Value {
    json!({"name": "Moss Works", "description": "Sells moss.", "website": "https://example.org",
           "legal_notice": {"entity": "Moss UG", "address": "1 Example Street",
                            "contact": contact}})
}

#[sqlx::test(migrations = false)]
async fn a_case_is_about_the_page_of_its_first_report(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = site.organisation().await;
    site.verify_organisation(&org).await;
    let (first, second) = ("office@example.org", "moss@example.org");
    let case_id = site.organisation_case(&org).await;
    let read = |state: &str, now: Value| json!({"organisation_id": org, "state": state, "reported": page(first), "now": now, "pictures": {"reported": null, "now": null, "removed": false}});
    assert_eq!(
        site.read_organisation_case(&case_id).await,
        read("shown", page(first))
    );

    // Another page is a case of its own, and the first page joins its case.
    site.set_contact(&org, second).await;
    assert_ne!(site.organisation_case(&org).await, case_id);
    assert_eq!(
        site.read_organisation_case(&case_id).await,
        read("shown", page(second))
    );
    site.set_contact(&org, first).await;
    let again = site.report_organisation(&org).await;
    assert_eq!(again.status, StatusCode::OK, "{:?}", again.body);

    let path = format!("/moderation/cases/{case_id}/decision");
    let decision = json!({"outcome": "no_action", "explanation": "A joke."});
    site.staff("POST", &path, Some(decision)).await;
    let reports = site.own(&site.reporter, "/moderation/reports").await;
    let reports = reports["organisation_reports"].as_array().cloned();
    let (first_case, others): (Vec<_>, Vec<_>) = reports
        .unwrap_or_default()
        .into_iter()
        .partition(|report| report["report_id"] == again.json()["report_id"]);
    assert_eq!((first_case.len(), others.len()), (1, 1));
    assert_eq!(
        (
            &first_case[0]["organisation_id"],
            &first_case[0]["decision"]["outcome"]
        ),
        (&json!(org), &json!("no_action"))
    );
    assert_eq!(others[0]["decision"], Value::Null);

    // The case keeps the page when a new website takes it off the public,
    // and when the organisation closes with its only owner's account.
    let other = json!({"website": "https://moss.example"});
    site.set(&org, "/website", other).await;
    let mut now = page(first);
    now["website"] = json!("https://moss.example");
    assert_eq!(
        site.read_organisation_case(&case_id).await,
        read("unverified", now)
    );
    site.delete_account(&site.owner).await;
    site.run_outbox().await;
    assert_eq!(
        site.read_organisation_case(&case_id).await,
        read("gone", Value::Null)
    );
}

#[sqlx::test(migrations = false)]
async fn a_report_answers_alike_for_every_organisation_without_a_public_page(pool: PgPool) {
    let site = Site::start(pool).await;
    let unknown = site.report_organisation(&"0f".repeat(16)).await;
    let unknown = unknown.assert_problem(StatusCode::NOT_FOUND);
    assert_eq!(unknown["code"], "organisation_not_found");
    let org = site.organisation().await;

    // The answer does not wait for a change of the organisation either, which
    // would tell that it exists.
    let mut changing = site.setup.state.pool().begin().await.unwrap();
    sqlx::query("SELECT 1 FROM organisations.organisations FOR UPDATE")
        .execute(&mut *changing)
        .await
        .unwrap();
    let limit = std::time::Duration::from_secs(10);
    let reply = tokio::time::timeout(limit, site.report_organisation(&org)).await;
    let reply = reply.unwrap_or_else(|_| panic!("the report waited"));
    assert_eq!(reply.assert_problem(StatusCode::NOT_FOUND), unknown);
    changing.rollback().await.unwrap();

    let open = json!({"organisation_id": org, "category": "fraud", "ground": "guideline",
                      "explanation": "It sells no moss.", "request_id": "02".repeat(32)});
    let send = || request("POST", "/moderation/open-reports", open.to_string(), None);
    let refused = site.setup.send(send()).await;
    assert_eq!(refused.assert_problem(StatusCode::NOT_FOUND), unknown);
    site.verify_organisation(&org).await;
    // While the only owner's account is closed nobody reads the page, until
    // the closing is reversed.
    let close = "INSERT INTO identity.suspensions SELECT account, account, NULL
                 FROM organisations.members";
    for (sql, shown) in [(close, false), ("DELETE FROM identity.suspensions", true)] {
        let done = sqlx::query(sql).execute(site.setup.state.pool()).await;
        done.unwrap();
        assert_eq!(site.organisation_shown(&org).await, shown);
        if !shown {
            let mut changing = site.setup.state.pool().begin().await.unwrap();
            let lock = sqlx::query("SELECT 1 FROM organisations.organisations FOR UPDATE");
            lock.execute(&mut *changing).await.unwrap();
            let refused = site.setup.send(send()).await;
            assert_eq!(refused.assert_problem(StatusCode::NOT_FOUND), unknown);
        }
    }
    let taken = site.setup.send(send()).await;
    assert_eq!(taken.status, StatusCode::CREATED, "{:?}", taken.body);
}

#[sqlx::test(migrations = false)]
async fn a_removed_page_is_its_members_alone_until_every_removal_is_reversed(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = site.organisation().await;
    site.verify_organisation(&org).await;
    let (second, admin) = (site.member(&org, 3).await, site.member(&org, 2).await);
    let first_case = site.organisation_case(&org).await;
    // Other links make another page, too.
    let old = json!({"name": "Moss Works", "description": "Sells moss."});
    let mut linked = old.clone();
    linked["links"] = json!(["https://example.org/shop"]);
    linked["replaces"] = old;
    site.set(&org, "", linked).await;
    let second_case = site.organisation_case(&org).await;

    // A page suspends nobody, closes no account and has no media.
    for (member, value) in [
        (
            "suspend_until",
            json!(site.setup.now().as_secs() + 10 * 86_400),
        ),
        ("close_account", json!("grave")),
        ("delist_media", json!(true)),
    ] {
        let mut decision = json!({"outcome": "removed", "ground": "illegal", "law": "Section 5",
                                  "explanation": "The name of another."});
        decision[member] = value;
        let path = format!("/moderation/cases/{first_case}/decision");
        let (status, refused) = site.try_staff("POST", &path, Some(decision)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
        assert_eq!(refused["pointer"], format!("/{member}"));
    }
    assert!(site.organisation_shown(&org).await);

    // The first case is about words the page no longer has.
    assert_eq!(
        site.decide(&first_case, removed()).await["withheld"],
        json!(true)
    );
    assert!(!site.organisation_shown(&org).await);
    let read = site.read_organisation_case(&first_case).await;
    assert_eq!(read["state"], "withheld");
    let refused = site.report_organisation(&org).await;
    let refused = refused.assert_problem(StatusCode::NOT_FOUND);
    assert_eq!(refused["code"], "organisation_not_found");
    assert_eq!(
        site.decide(&second_case, removed()).await["withheld"],
        json!(true)
    );

    // It is a breach of the page's, and no warning to an owner.
    let words = json!({"handle": "moss.eater", "display_name": "Moss", "bio": ""});
    let owner = &site.owner;
    site.send(owner, "PUT", "/profiles/me", &words).await;
    let named = json!({"account": hex(owner.account.as_bytes())});
    assert_eq!(
        site.report_of(&site.reporter, named).await.status,
        StatusCode::CREATED
    );
    let cases = site.staff("GET", "/moderation/cases", None).await;
    let path = format!("/moderation/cases/{}", text(&cases["cases"][0]["case_id"]));
    let read = site.staff("GET", &path, None).await;
    assert_eq!(read["author_record"]["removals"], json!([]), "{read}");

    // Neither other words nor a new proof show it again.
    let old = site.own(&admin, &format!("/organisations/{org}")).await;
    let words = json!({"name": "Moss North", "description": "", "replaces": old});
    site.set(&org, "", words).await;
    let other = json!({"website": "https://moss.example"});
    site.set(&org, "/website", other).await;
    site.verify_organisation(&org).await;
    assert!(!site.organisation_shown(&org).await);
    let own = site.own(&admin, &format!("/organisations/{org}")).await;
    assert_eq!(own["removed_by_cases"], json!([first_case, second_case]));

    // Every owner is told, one who came later reads why too, and nobody else.
    site.run_outbox().await;
    let later = site.member(&org, 3).await;
    let cases = vec![json!(second_case), json!(first_case)];
    let about = |case: &Value| json!({"kind": "organisation_removed", "case_id": case});
    for owner in [&site.owner, &second] {
        let mut told = site.told(owner).await;
        told.sort_by_key(|told| *told == about(&cases[1]));
        assert_eq!(told, [about(&cases[0]), about(&cases[1])]);
    }
    for owner in [&site.owner, &second, &later] {
        let mut read = site.statements(owner).await;
        read.sort_by_key(|case| *case == cases[1]);
        assert_eq!(read, cases);
    }
    for other in [&admin, &site.reporter] {
        assert_eq!(site.statements(other).await, Vec::<Value>::new());
    }
    assert_eq!(site.told(&admin).await, Vec::<Value>::new());
    let statements = site.own(&later, "/moderation/statements").await;
    // Both can be of one second, and then either comes first.
    let statements = statements["organisation_statements"].as_array().unwrap();
    let of_second = statements.iter().find(|s| s["case_id"] == second_case);
    assert_eq!(
        of_second.unwrap()["organisation"],
        json!({"name": "Moss Works", "description": "Sells moss.",
               "links": ["https://example.org/shop"], "website": "https://example.org"})
    );
    assert_eq!(site.exported_statements(&later, None).await, statements[..]);
    let exported = site.exported_statements(&admin, None).await;
    assert_eq!(exported, Vec::<Value>::new());

    // Any owner contests a removal, and the page waits for both.
    let complaint = json!({"case_id": first_case, "explanation": "It is our name."});
    let refused = site
        .send(&admin, "POST", "/moderation/complaints", &complaint)
        .await;
    let refused = refused.assert_problem(StatusCode::NOT_FOUND);
    assert_eq!(refused["code"], "decision_not_found");
    site.reverse(&later, json!({"case_id": first_case}), None)
        .await;
    assert!(!site.organisation_shown(&org).await);
    site.reverse(&second, json!({"case_id": second_case}), None)
        .await;
    assert!(site.organisation_shown(&org).await);
}

#[sqlx::test(migrations = false)]
async fn a_page_whose_removal_staff_take_back_is_public_again_and_every_owner_hears_why(
    pool: PgPool,
) {
    let site = Site::start(pool).await;
    let org = site.organisation().await;
    site.verify_organisation(&org).await;
    let (second, admin) = (site.member(&org, 3).await, site.member(&org, 2).await);
    let case = site.organisation_case(&org).await;
    site.decide(&case, removed()).await;
    assert!(!site.organisation_shown(&org).await);
    let path = format!("/moderation/cases/{case}/take-back");
    let body = json!({"reasons": "The name is theirs."});
    site.staff("POST", &path, Some(body)).await;
    assert!(site.organisation_shown(&org).await);
    site.run_outbox().await;
    let about = json!({"kind": "decision_taken_back", "case_id": case});
    for owner in [&site.owner, &second] {
        assert!(site.told(owner).await.contains(&about));
        let read = site.own(owner, "/moderation/statements").await;
        let taken_back = &read["organisation_statements"][0]["taken_back"];
        assert_eq!(taken_back["reasons"], "The name is theirs.");
    }
    assert_eq!(site.told(&admin).await, Vec::<Value>::new());
}

#[sqlx::test(migrations = false)]
async fn a_reporters_complaint_removes_the_page_and_tells_its_owner(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = site.organisation().await;
    site.verify_organisation(&org).await;
    let kept = site.organisation_case(&org).await;
    let no_action = json!({"outcome": "no_action", "explanation": "A joke."});
    assert_eq!(
        site.decide(&kept, no_action).await["withheld"],
        json!(false)
    );
    let reports = site.own(&site.reporter, "/moderation/reports").await;
    let of = json!({"report_id": reports["organisation_reports"][0]["report_id"]});
    let reversed = site.reverse(&site.reporter, of, Some(removal())).await;
    assert!(!site.organisation_shown(&org).await);
    site.run_outbox().await;
    let about = json!({"kind": "organisation_removed", "case_id": reversed["removal_case_id"]});
    assert_eq!(site.told(&site.owner).await, [about]);

    // A removal of an organisation that closed withholds and keeps nothing,
    // and holds the website of the reported page.
    site.reverse(
        &site.owner,
        json!({"case_id": reversed["removal_case_id"]}),
        None,
    )
    .await;
    let case_id = site.organisation_case(&org).await;
    let path = format!("/organisations/{org}");
    let closed = site.setup.call(&site.owner, "DELETE", &path).await;
    assert_eq!(closed.status, StatusCode::NO_CONTENT, "{:?}", closed.body);
    assert_eq!(
        site.decide(&case_id, terrorist()).await["withheld"],
        json!(false)
    );
    assert!(!site.keeps(&case_id).await);
    let held: Vec<String> = sqlx::query_scalar("SELECT website FROM organisations.held_websites")
        .fetch_all(site.setup.state.pool())
        .await
        .unwrap();
    assert_eq!(held, ["https://example.org"]);
}
