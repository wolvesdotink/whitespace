//! What one side wrote in a request to work together, reported by the other,
//! with the real collaborations, moderation, notifications, staff and identity
//! modules.

use crate::common;

use axum::http::StatusCode;
use common::devices::Device;
use common::notifications;
use common::reports::{Site, id, removed, terrorist, text};
use serde_json::{Value, json};
use sqlx::PgPool;

const REPORTS: &str = "/moderation/reports";
const STATEMENTS: &str = "/moderation/statements";

impl Site {
    /// A request of the owner to the reporter.
    async fn requested(&self) -> String {
        let everyone = json!({"requests_from": "everyone"});
        let setting = "/collaborations/requests-from";
        let set = self.send(&self.reporter, "PUT", setting, &everyone).await;
        assert_eq!(set.status, StatusCode::NO_CONTENT, "{:?}", set.body);
        let body = json!({"account": id(&self.reporter), "title": "A walk",
                          "brief": "Come alone.", "creation_key": "0a".repeat(16)});
        let sent = self
            .send(&self.owner, "POST", "/collaborations/requests", &body)
            .await;
        assert_eq!(sent.status, StatusCode::CREATED, "{:?}", sent.body);
        text(&sent.json()["id"])
    }

    /// The reporter reports `request`. Returns the id of the newest open case.
    async fn request_case(&self, request: &str) -> String {
        let named = json!({"collaboration_request_id": request});
        let content = json!({"kind": "request", "author": id(&self.owner),
                             "collaboration_request_id": request});
        self.case_of(named, content).await
    }

    /// What the case serves its moderator.
    async fn read_request_case(&self, case_id: &str) -> Value {
        let path = format!("/moderation/cases/{case_id}/request");
        self.staff("GET", &path, None).await
    }

    /// The ids in the list `list` of `device`.
    async fn listed(&self, device: &Device, list: &str) -> Vec<String> {
        let page = self
            .own(device, &format!("/collaborations/requests/{list}"))
            .await;
        let requests = page["requests"].as_array().unwrap();
        requests.iter().map(|r| text(&r["id"])).collect()
    }

    /// The owner writes the version `number` of the terms of `request`.
    async fn write(&self, request: &str, number: u32) {
        let body = json!({
            "number": number, "owner": "second", "answer_days": 7, "change_rounds": 2,
            "public_days": 90, "shares_figures": false, "title": "Harbour", "agreed": "",
            "parts": [{"kind": "post", "by": "second", "shows": "Your street.",
                "last_day": self.setup.now().as_secs() / 86_400 + 1}],
            "note": format!("Note {number}"),
        });
        let path = format!("/collaborations/requests/{request}/terms");
        let written = self.send(&self.owner, "POST", &path, &body).await;
        assert_eq!(written.status, StatusCode::CREATED, "{:?}", written.body);
    }
}

#[sqlx::test(migrations = false)]
async fn a_reported_request_is_taken_down_and_put_back(pool: PgPool) {
    let site = Site::start(pool).await;
    let request = site.requested().await;
    let named = json!({"collaboration_request_id": request});
    // Its sender has nothing to report yet, and nobody else knows of it, also
    // without an account.
    let stranger = site.setup.device().await;
    for by in [&site.owner, &stranger] {
        let refused = site.report_of(by, named.clone()).await;
        let problem = refused.assert_problem(StatusCode::NOT_FOUND);
        assert_eq!(problem["code"], "request_not_found");
    }
    let mut open = json!({"category": "harassment", "ground": "guideline",
        "explanation": "It mocks my brother.", "request_id": "0b".repeat(32)});
    open["collaboration_request_id"] = json!(request);
    let open = common::devices::request("POST", "/moderation/open-reports", open.to_string(), None);
    let refused = site.setup.send(open).await;
    assert_eq!(refused.status, StatusCode::NOT_FOUND, "{:?}", refused.body);
    let mut two = named.clone();
    two["account"] = json!(id(&site.owner));
    let refused = site.report_of(&site.reporter, two).await;
    refused.assert_problem(StatusCode::BAD_REQUEST);

    // Whoever blocked the sender finds it among those that ended, and reports it.
    let block = format!("/social/blocks/{}", id(&site.owner));
    let blocked = site.setup.call(&site.reporter, "PUT", &block).await;
    assert!(blocked.status.is_success(), "{:?}", blocked.body);
    assert_eq!(
        site.listed(&site.reporter, "ended").await,
        std::slice::from_ref(&request)
    );
    let case_id = site.request_case(&request).await;
    let words = json!({"title": "A walk", "brief": "Come alone.", "terms": null});
    let mut read = json!({"collaboration_request_id": request, "state": "shown",
                          "reported": words, "has_newer_terms": false});
    assert_eq!(site.read_request_case(&case_id).await, read);
    let profile = format!("/moderation/cases/{case_id}/profile");
    let (status, _) = site.try_staff("GET", &profile, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // The report answers nothing.
    assert_eq!(
        site.listed(&site.owner, "sent").await,
        std::slice::from_ref(&request)
    );

    assert_eq!(site.decide(&case_id, removed()).await["withheld"], true);
    read["state"] = json!("withheld");
    assert_eq!(site.read_request_case(&case_id).await, read);
    assert_eq!(site.listed(&site.owner, "sent").await, [""; 0]);
    assert_eq!(site.listed(&site.reporter, "ended").await, [""; 0]);
    let again = site.report_of(&site.reporter, named).await;
    again.assert_problem(StatusCode::NOT_FOUND);

    let told = notifications::told(&site.setup, &site.owner, 0).await;
    let about = json!({"kind": "request_removed", "case_id": case_id});
    assert!(told.iter().any(|(_, told)| *told == about), "{told:?}");
    let statements = site.own(&site.owner, STATEMENTS).await;
    let statement = &statements["request_statements"][0];
    assert_eq!(
        (&statement["case_id"], &statement["request"]),
        (&json!(case_id), &words)
    );
    assert!(!statements.to_string().contains(&id(&site.reporter)));
    let sent = site.own(&site.reporter, REPORTS).await;
    let sent = &sent["request_reports"][0];
    assert_eq!(sent["collaboration_request_id"], json!(request));
    assert_eq!(sent["decision"]["outcome"], "removed");
    let exported = format!("\"collaboration_request_id\":\"{request}\"");
    assert!(site.export(&site.reporter).await.contains(&exported));

    site.reverse(&site.owner, json!({"case_id": case_id}), None)
        .await;
    assert_eq!(
        site.listed(&site.owner, "sent").await,
        std::slice::from_ref(&request)
    );
    assert_eq!(site.listed(&site.reporter, "ended").await, [request]);
}

#[sqlx::test(migrations = false)]
async fn a_case_keeps_the_terms_it_is_about_until_their_account_goes(pool: PgPool) {
    let site = Site::start(pool).await;
    let request = site.requested().await;
    let accept = format!("/collaborations/requests/{request}/accept");
    let accepted = site.setup.call(&site.reporter, "POST", &accept).await;
    assert_eq!(accepted.status, StatusCode::NO_CONTENT);
    site.write(&request, 1).await;
    let first = site.request_case(&request).await;
    let words = |number: u32| {
        json!({"title": "A walk", "brief": "Come alone.",
               "terms": {"number": number, "title": "Harbour", "agreed": "",
                         "parts": ["Your street."], "note": format!("Note {number}")}})
    };
    assert_eq!(site.read_request_case(&first).await["reported"], words(1));
    assert_eq!(
        site.read_request_case(&first).await["has_newer_terms"],
        false
    );

    // Other words a moment later leave the case as it is, and open their own.
    site.write(&request, 2).await;
    let read = site.read_request_case(&first).await;
    assert_eq!(
        (&read["reported"], &read["has_newer_terms"]),
        (&words(1), &json!(true))
    );
    let second = site.request_case(&request).await;
    assert_ne!(first, second);
    assert_eq!(site.read_request_case(&second).await["reported"], words(2));
    // The same words again join their case.
    let named = json!({"collaboration_request_id": request});
    let again = site.report_of(&site.reporter, named).await;
    assert_eq!(again.status, StatusCode::OK, "{:?}", again.body);

    site.decide(&second, terrorist()).await;
    assert!(site.keeps(&second).await);
    let deleted = json!({"collaboration_request_id": request, "state": "gone",
                         "reported": null, "has_newer_terms": false});
    site.delete_account(&site.owner).await;
    // At once, and after the words are gone from the case.
    for _ in 0..2 {
        assert_eq!(site.read_request_case(&first).await, deleted);
        site.run_outbox().await;
    }
    let left: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM moderation.cases
         WHERE request_words IS NOT NULL OR content_id IS NOT NULL OR author IS NOT NULL",
    )
    .fetch_one(site.setup.state.pool())
    .await
    .unwrap();
    assert_eq!(left, 0);
    // A moderator can still close the other case, which withholds nothing.
    assert_eq!(site.decide(&first, removed()).await["withheld"], false);
}
