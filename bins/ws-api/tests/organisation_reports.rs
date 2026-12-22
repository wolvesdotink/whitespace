//! A reported organisation with the real organisations, moderation, staff and
//! identity modules.

mod common;

use axum::http::StatusCode;
use common::Reply;
use common::devices::request;
use common::reports::{Site, text};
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
        self.set(&org, "website", json!({"website": "https://example.org"}))
            .await;
        org
    }

    async fn set(&self, org: &str, what: &str, body: Value) {
        let path = format!("/organisations/{org}/{what}");
        let reply = self.send(&self.owner, "PUT", &path, &body).await;
        assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    }

    async fn set_contact(&self, org: &str, contact: &str) {
        let notice = page(contact)["legal_notice"].clone();
        self.set(org, "legal-notice", notice).await;
    }

    /// Verifies `org` as a check of its website does.
    async fn verify(&self, org: &str) {
        sqlx::query("INSERT INTO organisations.verified_websites VALUES ($1, $2)")
            .bind("https://example.org")
            .bind(parse_hex::<16>(org.as_bytes()))
            .execute(self.setup.state.pool())
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    async fn report(&self, org: &str) -> Reply {
        self.report_of(&self.reporter, json!({"organisation_id": org}))
            .await
    }

    async fn case(&self, org: &str) -> String {
        let content = json!({"kind": "organisation", "author": null, "organisation_id": org});
        self.case_of(json!({"organisation_id": org}), content).await
    }

    /// The organisation as the case serves it to its moderator.
    async fn read(&self, case_id: &str) -> Value {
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
    site.verify(&org).await;
    let (first, second) = ("office@example.org", "moss@example.org");
    let case_id = site.case(&org).await;
    let read = |state: &str, now: Value| json!({"organisation_id": org, "state": state, "reported": page(first), "now": now});
    assert_eq!(site.read(&case_id).await, read("shown", page(first)));

    // Another page is a case of its own, and the first page joins its case.
    site.set_contact(&org, second).await;
    assert_ne!(site.case(&org).await, case_id);
    assert_eq!(site.read(&case_id).await, read("shown", page(second)));
    site.set_contact(&org, first).await;
    let again = site.report(&org).await;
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
    site.set(&org, "website", other).await;
    let mut now = page(first);
    now["website"] = json!("https://moss.example");
    assert_eq!(site.read(&case_id).await, read("unverified", now));
    site.delete_account(&site.owner).await;
    site.run_outbox().await;
    assert_eq!(site.read(&case_id).await, read("gone", Value::Null));
}

#[sqlx::test(migrations = false)]
async fn a_report_answers_alike_for_every_organisation_without_a_public_page(pool: PgPool) {
    let site = Site::start(pool).await;
    let unknown = site.report(&"0f".repeat(16)).await;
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
    let reply = tokio::time::timeout(limit, site.report(&org)).await;
    let reply = reply.unwrap_or_else(|_| panic!("the report waited"));
    assert_eq!(reply.assert_problem(StatusCode::NOT_FOUND), unknown);
    changing.rollback().await.unwrap();

    let open = json!({"organisation_id": org, "category": "fraud", "ground": "guideline",
                      "explanation": "It sells no moss.", "request_id": "02".repeat(32)});
    let send = || request("POST", "/moderation/open-reports", open.to_string(), None);
    let refused = site.setup.send(send()).await;
    assert_eq!(refused.assert_problem(StatusCode::NOT_FOUND), unknown);
    site.verify(&org).await;
    let taken = site.setup.send(send()).await;
    assert_eq!(taken.status, StatusCode::CREATED, "{:?}", taken.body);
}
