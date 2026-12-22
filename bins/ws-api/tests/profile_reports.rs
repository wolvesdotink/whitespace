//! A reported profile with the real profiles, moderation, notifications,
//! staff and identity modules.

mod common;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::Reply;
use common::devices::{Device, Setup, hex, request};
use common::staff::{enrolled_owner, staff_call};
use serde_json::{Value, json};
use sqlx::PgPool;

use ws_api::config::{Limits, RateLimits};
use ws_core::{Dispatcher, DispatcherConfig};
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::identity::AccountDeletion;

/// A hub with a moderator, the owner of a profile and a reporter.
struct Site {
    setup: Setup,
    moderator: SigningKey,
    moderator_id: String,
    owner: Device,
    reporter: Device,
}

impl Site {
    async fn start(pool: PgPool) -> Self {
        let limits = Limits {
            rate: RateLimits::off(),
            ..Limits::default()
        };
        let setup = Setup::start_with(pool, limits).await;
        let moderator =
            SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|e| panic!("{e}"));
        Self {
            moderator_id: enrolled_owner(&setup, &moderator).await,
            owner: setup.device().await,
            reporter: setup.device().await,
            setup,
            moderator,
        }
    }

    async fn send(&self, device: &Device, method: &str, path: &str, body: &Value) -> Reply {
        let request = self.setup.signed(device, method, path, &body.to_string());
        self.setup.send(request).await
    }

    async fn save(&self, device: &Device, words: &Value) -> Reply {
        self.send(device, "PUT", "/profiles/me", words).await
    }

    /// Saves `words` as the owner's profile.
    async fn owner_says(&self, words: &Value) {
        let reply = self.save(&self.owner, words).await;
        assert!(reply.status.is_success(), "{:?}", reply.body);
    }

    async fn report(&self, by: &Device, account: &str) -> Reply {
        let body = json!({"account": account, "category": "harassment", "ground": "guideline",
                          "explanation": "The name mocks my brother."});
        self.send(by, "POST", "/moderation/reports", &body).await
    }

    /// Reports the owner's profile. Returns the id of the newest open case.
    async fn case(&self) -> String {
        let reply = self.report(&self.reporter, &id(&self.owner)).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
        let cases = self.staff("GET", "/moderation/cases", None).await["cases"].clone();
        let last = cases.as_array().and_then(|cases| cases.last());
        let case = last.unwrap_or_else(|| panic!("no open case"));
        assert_eq!(
            case["content"],
            json!({"kind": "profile", "author": id(&self.owner)})
        );
        text(&case["case_id"])
    }

    async fn try_staff(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let by = (&self.moderator, self.moderator_id.as_str());
        staff_call(&self.setup, by, method, path, body).await
    }

    async fn staff(&self, method: &str, path: &str, body: Option<Value>) -> Value {
        let (status, answer) = self.try_staff(method, path, body).await;
        assert!(status.is_success(), "{path}: {status} {answer}");
        answer
    }

    async fn decide(&self, case_id: &str, decision: Value) -> Value {
        let path = format!("/moderation/cases/{case_id}/decision");
        self.staff("POST", &path, Some(decision)).await["withheld"].clone()
    }

    /// Contests the decision `of` names as `device`, and lets the moderator
    /// reverse it with `removal`.
    async fn reverse(&self, device: &Device, mut of: Value, removal: Option<Value>) -> Value {
        of["explanation"] = json!("It is my brother's name.");
        let lodged = self
            .send(device, "POST", "/moderation/complaints", &of)
            .await;
        assert_eq!(lodged.status, StatusCode::CREATED, "{:?}", lodged.body);
        let complaint = text(&lodged.json()["complaint_id"]);
        let path = format!("/moderation/complaints/{complaint}/decision");
        let mut answer = json!({"outcome": "reversed", "reasons": "The complaint is right."});
        if let Some(removal) = removal {
            answer["removal"] = removal;
        }
        self.staff("POST", &path, Some(answer)).await
    }

    /// What the case serves its moderator: the state, the reported words
    /// and the words now.
    async fn read(&self, case_id: &str) -> (Value, Value, Value) {
        let path = format!("/moderation/cases/{case_id}/profile");
        let read = self.staff("GET", &path, None).await;
        (
            read["state"].clone(),
            read["reported"].clone(),
            read["now"].clone(),
        )
    }

    /// The handles that the three public reads show of `words`, whose
    /// handle and name start with the same word.
    async fn shown(&self, words: &Value) -> Vec<Value> {
        let handle = text(&words["handle"]);
        let get = |path: String| self.setup.send(common::get(&path));
        let mut found = Vec::new();
        for path in [
            format!("/profiles/{handle}"),
            format!("/profiles/by-account/{}", id(&self.owner)),
            format!("/profiles/search?q={handle}"),
            "/profiles/search?q=moss&sort=handle".to_owned(),
        ] {
            let body = get(path).await.json();
            let search = body["profiles"].as_array().cloned();
            let all = search.unwrap_or_else(|| vec![body.clone()]);
            found.extend(all.iter().map(|p| p["handle"].clone()));
        }
        found.retain(|handle| !handle.is_null());
        found
    }

    async fn own(&self, device: &Device, path: &str) -> Value {
        self.setup.call(device, "GET", path).await.json()
    }

    async fn export(&self, device: &Device) -> String {
        let (_, bundle) = self.setup.export(device).await;
        String::from_utf8_lossy(&bundle.unwrap_or_default()).into_owned()
    }

    async fn run_outbox(&self) {
        let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
        let state = ws_app::handler_state(self.setup.state.pool().clone());
        Dispatcher::new(state, &registry, DispatcherConfig::default())
            .unwrap_or_else(|err| panic!("{err}"))
            .run_until_idle()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    async fn delete_account(&self, device: &Device) {
        let deletion = AccountDeletion::new(device.account, self.setup.audience, self.setup.now())
            .sign(&device.root)
            .unwrap_or_else(|err| panic!("{err}"));
        let body = json!({ "deletion": URL_SAFE_NO_PAD.encode(deletion.as_bytes()) }).to_string();
        let path = format!("/identity/accounts/{}/deletion", id(device));
        let reply = self.setup.send(request("POST", &path, body, None)).await;
        assert!(reply.status.is_success(), "{:?}", reply.body);
    }
}

fn id(device: &Device) -> String {
    hex(device.account.as_bytes())
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn words(handle: &str, bio: Option<&str>) -> Value {
    json!({"handle": handle, "display_name": "Moss Eater", "bio": bio})
}

fn removal() -> Value {
    json!({"ground": "guideline", "rule": "harassment", "explanation": "The name mocks a person."})
}

fn removed() -> Value {
    let mut decision = removal();
    decision["outcome"] = json!("removed");
    decision
}

#[sqlx::test(migrations = false)]
async fn a_case_is_about_the_words_of_its_first_report(pool: PgPool) {
    let site = Site::start(pool).await;
    let first = words("moss.eater", Some("Eats moss."));
    let second = words("moss.eater", None);
    site.owner_says(&first).await;
    let case_id = site.case().await;
    assert_eq!(
        site.read(&case_id).await,
        (json!("shown"), first.clone(), first.clone())
    );

    // Other words are a case of their own, and the first words join theirs.
    site.owner_says(&second).await;
    let changed = site.case().await;
    assert_ne!(changed, case_id);
    assert_eq!(
        site.read(&case_id).await,
        (json!("shown"), first.clone(), second.clone())
    );
    site.owner_says(&first).await;
    let again = site.report(&site.reporter, &id(&site.owner)).await;
    assert_eq!(again.status, StatusCode::OK, "{:?}", again.body);

    // A removal of words the profile no longer has withholds nothing.
    assert_eq!(site.decide(&changed, removed()).await, json!(false));
    assert_eq!(site.shown(&first).await.len(), 4);
    let statements = site.own(&site.owner, "/moderation/statements").await;
    assert_eq!(statements["profile_statements"], json!([]));
    // Nor does the export tell the owner of the report.
    assert!(!site.export(&site.owner).await.contains("removed_profile"));
}

#[sqlx::test(migrations = false)]
async fn a_removed_profile_is_shown_to_its_owner_alone_until_they_take_another_handle(
    pool: PgPool,
) {
    let site = Site::start(pool).await;
    // The owner renamed today, which does not keep them from a new handle.
    site.owner_says(&words("before", None)).await;
    let reported = words("moss.eater", Some("Eats moss."));
    site.owner_says(&reported).await;
    assert_eq!(site.shown(&reported).await.len(), 4);
    let case_id = site.case().await;
    let mut delisting = removed();
    delisting["ground"] = json!("illegal");
    delisting["law"] = json!("Section 185 of the Criminal Code");
    delisting["delist_media"] = json!(true);
    delisting["rule"] = Value::Null;
    let path = format!("/moderation/cases/{case_id}/decision");
    let (status, refused) = site.try_staff("POST", &path, Some(delisting)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(site.decide(&case_id, removed()).await, json!(true));

    assert_eq!(site.shown(&reported).await, Vec::<Value>::new());
    assert_eq!(
        site.read(&case_id).await,
        (json!("withheld"), reported.clone(), reported.clone())
    );
    let own = site.own(&site.owner, "/profiles/me").await;
    assert_eq!(
        (&own["handle"], &own["removed_by_case"]),
        (&reported["handle"], &json!(case_id))
    );
    let statements = site.own(&site.owner, "/moderation/statements").await;
    assert_eq!(statements["statements"], json!([]));
    let statement = &statements["profile_statements"][0];
    assert_eq!(
        (&statement["case_id"], &statement["profile"]),
        (&json!(case_id), &reported)
    );
    site.run_outbox().await;
    let told = site.own(&site.owner, "/notifications/mine").await;
    assert_eq!(
        told["notifications"][0]["about"],
        json!({"kind": "profile_removed", "case_id": case_id})
    );

    // Before and after the owner shows other words, nobody takes the handle.
    let other = words("fern.eater", None);
    for step in ["withheld", "replaced"] {
        for (who, code) in [
            (&site.owner, "handle_removed"),
            (&site.reporter, "handle_held"),
        ] {
            let refused = site.save(who, &words("moss.eater", None)).await;
            let problem = refused.assert_problem(StatusCode::CONFLICT);
            assert_eq!(problem["code"], code, "{step}");
        }
        site.owner_says(&other).await;
    }
    assert_eq!(site.shown(&other).await, vec![json!("fern.eater"); 4]);
    let own = site.own(&site.owner, "/profiles/me").await;
    assert_eq!(own["removed_by_case"], Value::Null);
}

#[sqlx::test(migrations = false)]
async fn a_reversal_shows_the_removed_words_only_while_the_owner_saved_no_others(pool: PgPool) {
    let site = Site::start(pool).await;
    let first = words("moss.eater", None);
    site.owner_says(&first).await;
    let kept = site.case().await;
    site.decide(
        &kept,
        json!({"outcome": "no_action", "explanation": "A joke."}),
    )
    .await;

    // The reporter's complaint removes the words, the owner's shows them.
    let reports = site.own(&site.reporter, "/moderation/reports").await;
    let report = &reports["profile_reports"][0];
    assert_eq!(report["account"], json!(id(&site.owner)));
    let of = json!({"report_id": report["report_id"]});
    let reversed = site.reverse(&site.reporter, of, Some(removal())).await;
    assert_eq!(site.shown(&first).await, Vec::<Value>::new());
    let of = json!({"case_id": reversed["removal_case_id"]});
    site.reverse(&site.owner, of, None).await;
    assert_eq!(site.shown(&first).await.len(), 4);

    let case_id = site.case().await;
    assert_eq!(site.decide(&case_id, removed()).await, json!(true));
    let other = words("fern.eater", None);
    site.owner_says(&other).await;
    site.reverse(&site.owner, json!({"case_id": case_id}), None)
        .await;
    assert_eq!(site.shown(&other).await, vec![json!("fern.eater"); 4]);
    // The handle is the owner's to take back, as after a change.
    let own = site.own(&site.owner, "/profiles/me").await;
    assert_eq!(own["held_handles"][0]["handle"], "moss.eater");
    let taken = site.save(&site.reporter, &first).await;
    assert_eq!(
        taken.assert_problem(StatusCode::CONFLICT)["code"],
        "handle_held"
    );
}

#[sqlx::test(migrations = false)]
async fn a_report_answers_alike_for_every_account_that_shows_no_profile(pool: PgPool) {
    let site = Site::start(pool).await;
    let expected = site.report(&site.reporter, &"0f".repeat(16)).await;
    let expected = expected.assert_problem(StatusCode::NOT_FOUND);
    assert_eq!(expected["code"], "profile_not_found");
    let refused = |step: &'static str| {
        let expected = expected.clone();
        let site = &site;
        async move {
            let reply = site.report(&site.reporter, &id(&site.owner)).await;
            let problem = reply.assert_problem(StatusCode::NOT_FOUND);
            assert_eq!(problem, expected, "{step}");
        }
    };
    refused("no profile").await;
    let reported = words("moss.eater", Some("Eats moss."));
    site.owner_says(&reported).await;
    let case_id = site.case().await;
    site.decide(&case_id, removed()).await;
    refused("withheld").await;

    // Deleting the profile does not free its handle for the owner.
    let deleted = site
        .send(&site.owner, "DELETE", "/profiles/me", &Value::Null)
        .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{:?}", deleted.body);
    refused("profile deleted").await;
    let again = site.save(&site.owner, &reported).await;
    let problem = again.assert_problem(StatusCode::CONFLICT);
    assert_eq!(problem["code"], "handle_removed");

    // The words are in the owner's export, and go with their account.
    let bundle = site.export(&site.owner).await;
    for kind in ["removed_profile", "removed_handle"] {
        assert!(bundle.contains(&format!("\"{kind}\"")), "{kind}: {bundle}");
    }
    site.delete_account(&site.owner).await;
    refused("deleted").await;
    let gone = (json!("gone"), Value::Null, Value::Null);
    assert_eq!(site.read(&case_id).await, gone, "before any handler ran");
    site.run_outbox().await;
    let case: Value = sqlx::query_scalar("SELECT to_jsonb(c) FROM moderation.cases c")
        .fetch_one(site.setup.state.pool())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    for column in ["author", "content_id", "handle", "display_name", "bio"] {
        assert_eq!(case[column], Value::Null, "{column}");
    }
    let handle: Value = sqlx::query_scalar("SELECT to_jsonb(h) FROM profiles.handles h")
        .fetch_one(site.setup.state.pool())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(
        (&handle["account"], &handle["removed_by"]),
        (&Value::Null, &Value::Null)
    );
    assert!(handle["held_until"].is_i64(), "{handle}");
    let reports = site.own(&site.reporter, "/moderation/reports").await;
    assert_eq!(reports["profile_reports"][0]["account"], Value::Null);
}
