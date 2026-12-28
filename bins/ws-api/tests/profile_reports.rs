//! A reported profile with the real profiles, moderation, notifications,
//! staff and identity modules.

use crate::common;

use axum::http::StatusCode;
use common::Reply;
use common::devices::Device;
use common::reports::{Site, id, removal, reversed, terrorist, text};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::{GoalWordRecords as _, GoalWordsRefused};
use ws_profiles::ProfileRecords;

impl Site {
    async fn save(&self, device: &Device, words: &Value) -> Reply {
        self.send(device, "PUT", "/profiles/me", words).await
    }

    /// Saves `words` as the owner's profile.
    async fn owner_says(&self, words: &Value) {
        let reply = self.save(&self.owner, words).await;
        assert!(reply.status.is_success(), "{:?}", reply.body);
    }

    async fn report_profile(&self, by: &Device, account: &str) -> Reply {
        self.report_of(by, json!({"account": account})).await
    }

    /// Reports the owner's profile. Returns the id of the newest open case.
    async fn profile_case(&self) -> String {
        let reported = json!({"account": id(&self.owner)});
        let content = json!({"kind": "profile", "author": id(&self.owner)});
        self.case_of(reported, content).await
    }

    /// Decides the case. Returns the fields that the decision withheld.
    async fn withholds(&self, case_id: &str, decision: Value) -> Value {
        let decided = self.decide(case_id, decision).await;
        assert_eq!(decided["withheld"], !decided["withheld_fields"].is_null());
        decided["withheld_fields"].clone()
    }

    /// What the case serves its moderator: the state, the reported words
    /// and the words now.
    async fn read_profile_case(&self, case_id: &str) -> (Value, Value, Value) {
        let path = format!("/moderation/cases/{case_id}/profile");
        let read = self.staff("GET", &path, None).await;
        (
            read["state"].clone(),
            read["reported"].clone(),
            read["now"].clone(),
        )
    }

    /// The handle of the author that the case names to its moderator.
    async fn author_handle(&self, case_id: &str) -> Value {
        let path = format!("/moderation/cases/{case_id}");
        self.staff("GET", &path, None).await["author_handle"].clone()
    }

    /// The words that the three public reads show of the owner's profile
    /// with the handle of `words`, the search also by a word of the name.
    async fn profile_shown(&self, words: &Value) -> Vec<Value> {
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
            found.extend(all.iter().filter(|p| !p["handle"].is_null()).map(|p| {
                json!({"handle": p["handle"], "display_name": p["display_name"], "bio": p["bio"]})
            }));
        }
        found
    }
}

fn words(handle: &str, bio: Option<&str>) -> Value {
    json!({"handle": handle, "display_name": "Moss Eater", "bio": bio})
}

fn removed(fields: &[&str]) -> Value {
    let mut decision = common::reports::removed();
    decision["fields"] = json!(fields);
    decision
}

#[sqlx::test(migrations = false)]
async fn a_case_is_about_the_words_of_its_first_report(pool: PgPool) {
    let site = Site::start(pool).await;
    let first = words("moss.eater", Some("Eats moss."));
    let second = words("moss.eater", Some("Eats ferns."));
    site.owner_says(&first).await;
    let case_id = site.profile_case().await;
    assert_eq!(
        site.read_profile_case(&case_id).await,
        (json!("shown"), first.clone(), first.clone())
    );

    // Other words are a case of their own, and the first words join theirs.
    site.owner_says(&second).await;
    let changed = site.profile_case().await;
    assert_ne!(changed, case_id);
    assert_eq!(
        site.read_profile_case(&case_id).await,
        (json!("shown"), first.clone(), second.clone())
    );
    site.owner_says(&first).await;
    let again = site.report_profile(&site.reporter, &id(&site.owner)).await;
    assert_eq!(again.status, StatusCode::OK, "{:?}", again.body);

    // A removal of words the profile no longer has withholds nothing. Its
    // owner reads that, and can complain.
    assert_eq!(
        site.withholds(&changed, removed(&["bio"])).await,
        Value::Null
    );
    assert_eq!(site.profile_shown(&first).await, vec![first.clone(); 4]);
    let statements = site.own(&site.owner, "/moderation/statements").await;
    let statement = &statements["profile_statements"][0];
    assert_eq!(statement["case_id"], json!(changed));
    assert_eq!(statement["withheld_fields"], Value::Null);
    site.reverse(&site.owner, json!({"case_id": changed}), None)
        .await;
    assert_eq!(site.profile_shown(&first).await, vec![first.clone(); 4]);
    // The export holds it too, with nothing in what it withheld.
    let bundle = site.export(&site.owner).await;
    assert!(bundle.contains("removed_profile"), "{bundle}");
    assert!(bundle.contains(r#""removed_fields":[]"#), "{bundle}");

    // It withholds what is still said, and each of two removals of one
    // handle stands on its own.
    site.owner_says(&second).await;
    let again = site.profile_case().await;
    site.owner_says(&first).await;
    let both = removed(&["bio", "handle"]);
    assert_eq!(site.withholds(&again, both).await, json!(["handle"]));
    let handle = removed(&["handle"]);
    assert_eq!(site.withholds(&case_id, handle).await, json!(["handle"]));
    site.reverse(&site.owner, json!({"case_id": again}), None)
        .await;
    assert_eq!(site.profile_shown(&first).await, Vec::<Value>::new());
    site.reverse(&site.owner, json!({"case_id": case_id}), None)
        .await;
    assert_eq!(site.profile_shown(&first).await, vec![first; 4]);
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
    assert_eq!(
        site.profile_shown(&reported).await,
        vec![reported.clone(); 4]
    );
    let case_id = site.profile_case().await;
    let mut delisting = removed(&["handle"]);
    delisting["ground"] = json!("illegal");
    delisting["law"] = json!("Section 185 of the Criminal Code");
    delisting["delist_media"] = json!(true);
    delisting["rule"] = Value::Null;
    let path = format!("/moderation/cases/{case_id}/decision");
    let (status, refused) = site.try_staff("POST", &path, Some(delisting)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    let handle = removed(&["handle"]);
    assert_eq!(site.withholds(&case_id, handle).await, json!(["handle"]));

    assert_eq!(site.profile_shown(&reported).await, Vec::<Value>::new());
    assert_eq!(
        site.read_profile_case(&case_id).await,
        (json!("withheld"), reported.clone(), reported.clone())
    );
    assert_eq!(site.author_handle(&case_id).await, reported["handle"]);
    let own = site.own(&site.owner, "/profiles/me").await;
    assert_eq!(
        (&own["handle"], &own["removed_fields"]),
        (
            &reported["handle"],
            &json!([{"field": "handle", "case_id": case_id}])
        )
    );
    let statements = site.own(&site.owner, "/moderation/statements").await;
    assert_eq!(statements["statements"], json!([]));
    let statement = &statements["profile_statements"][0];
    assert_eq!(
        (
            &statement["case_id"],
            &statement["profile"],
            &statement["withheld_fields"]
        ),
        (&json!(case_id), &reported, &json!(["handle"]))
    );
    site.run_outbox().await;
    let told = site.own(&site.owner, "/notifications/mine").await;
    assert_eq!(
        told["notifications"][0]["about"],
        json!({"kind": "profile_removed", "case_id": case_id})
    );

    // The owner can save another field meanwhile, which tells no subscriber
    // of the handle.
    site.owner_says(&json!({"bio": "Eats ferns."})).await;
    assert_eq!(site.profile_shown(&reported).await, Vec::<Value>::new());
    let told: Value = sqlx::query_scalar(
        "SELECT payload FROM ws_core.events WHERE topic = 'profiles.profile_updated'
         ORDER BY id DESC LIMIT 1",
    )
    .fetch_one(site.setup.state.pool())
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let owner = id(&site.owner);
    assert_eq!(
        told,
        json!({"account": owner, "handle": null, "changed": ["bio"]})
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
    assert_eq!(site.profile_shown(&other).await, vec![other; 4]);
    let own = site.own(&site.owner, "/profiles/me").await;
    assert_eq!(own["removed_fields"], json!([]));

    // The case names the owner until they delete their account, before any
    // handler ran.
    assert_eq!(site.author_handle(&case_id).await, "fern.eater");
    let open = site.profile_case().await;
    site.delete_account(&site.owner).await;
    assert_eq!(site.author_handle(&case_id).await, Value::Null);
    // Nobody could contest the decision, so the hub keeps nothing.
    let mut late = terrorist();
    late["fields"] = json!(["handle"]);
    site.decide(&open, late).await;
    assert!(!site.keeps(&open).await);
}

#[sqlx::test(migrations = false)]
async fn a_reversal_shows_the_removed_words_only_while_the_owner_saved_no_others(pool: PgPool) {
    let site = Site::start(pool).await;
    let first = words("moss.eater", None);
    site.owner_says(&first).await;
    let kept = site.profile_case().await;
    let mut kept_with_fields = removed(&["handle"]);
    kept_with_fields["outcome"] = json!("no_action");
    kept_with_fields["ground"] = Value::Null;
    kept_with_fields["rule"] = Value::Null;
    for refused in [removed(&[]), removed(&["handle", "bio"]), kept_with_fields] {
        let path = format!("/moderation/cases/{kept}/decision");
        let (status, problem) = site.try_staff("POST", &path, Some(refused)).await;
        assert_eq!(
            (status, &problem["code"], &problem["pointer"]),
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                &json!("invalid_decision"),
                &json!("/fields")
            )
        );
    }
    site.decide(
        &kept,
        json!({"outcome": "no_action", "explanation": "A joke."}),
    )
    .await;

    // The reporter's complaint removes the handle, also while a removal of
    // the name stands, and the owner's complaints show both again.
    let reports = site.own(&site.reporter, "/moderation/reports").await;
    let report = &reports["profile_reports"][0];
    assert_eq!(report["account"], json!(id(&site.owner)));
    let of = json!({"report_id": report["report_id"]});
    let name = site.profile_case().await;
    site.decide(&name, removed(&["display_name"])).await;
    let path = site.contest(&site.reporter, of).await;
    let mut with = removal();
    with["fields"] = json!([]);
    let without_field = Some(reversed(Some(with.clone())));
    let (_, refused) = site.try_staff("POST", &path, without_field).await;
    assert_eq!(refused["pointer"], "/removal/fields", "{refused}");
    with["fields"] = json!(["handle"]);
    let reversed = site.staff("POST", &path, Some(reversed(Some(with)))).await;
    assert_eq!(site.profile_shown(&first).await, Vec::<Value>::new());
    let of = json!({"case_id": reversed["removal_case_id"]});
    site.reverse(&site.owner, of, None).await;
    site.reverse(&site.owner, json!({"case_id": name}), None)
        .await;
    assert_eq!(site.profile_shown(&first).await, vec![first.clone(); 4]);

    let case_id = site.profile_case().await;
    let handle = removed(&["handle"]);
    assert_eq!(site.withholds(&case_id, handle).await, json!(["handle"]));
    let other = words("fern.eater", None);
    site.owner_says(&other).await;
    site.reverse(&site.owner, json!({"case_id": case_id}), None)
        .await;
    assert_eq!(site.profile_shown(&other).await, vec![other.clone(); 4]);
    // The handle is the owner's to take back, as after a change.
    let own = site.own(&site.owner, "/profiles/me").await;
    assert_eq!(own["held_handles"][0]["handle"], "moss.eater");
    let taken = site.save(&site.reporter, &first).await;
    assert_eq!(
        taken.assert_problem(StatusCode::CONFLICT)["code"],
        "handle_held"
    );

    // Without its name and bio, the profile stays, with the handle as name,
    // and no search finds it by the removed name.
    let reported = words("fern.eater", Some("Eats moss."));
    site.owner_says(&reported).await;
    let case_id = site.profile_case().await;
    let both = removed(&["bio", "display_name", "bio"]);
    let withheld = json!(["display_name", "bio"]);
    assert_eq!(site.withholds(&case_id, both).await, withheld);
    let bare = json!({"handle": "fern.eater", "display_name": "fern.eater", "bio": null});
    assert_eq!(site.profile_shown(&other).await, vec![bare; 3]);
    let log = site.staff("GET", "/staff/log", None).await;
    let entries = log["entries"].as_array().cloned().unwrap_or_default();
    let mut actions: Vec<String> = entries.iter().map(|e| text(&e["action"])).collect();
    actions.sort();
    for (action, times) in [("bio_remove", 1), ("display_name_remove", 2)] {
        let logged = actions.iter().filter(|a| *a == action).count();
        assert_eq!(logged, times, "{actions:?}");
    }

    // The owner reads both values, cannot save either again, and saves one
    // field at a time.
    let own = site.own(&site.owner, "/profiles/me").await;
    assert_eq!(
        (&own["display_name"], &own["bio"], &own["removed_fields"]),
        (
            &reported["display_name"],
            &reported["bio"],
            &json!([{"field": "display_name", "case_id": case_id},
                    {"field": "bio", "case_id": case_id}])
        )
    );
    for (field, value) in [("display_name", " Moss Eater "), ("bio", "Eats moss.\n")] {
        let refused = site.save(&site.owner, &json!({field: value})).await;
        let problem = refused.assert_problem(StatusCode::CONFLICT);
        assert_eq!(
            (&problem["code"], &problem["pointer"]),
            (&json!("value_removed"), &json!(format!("/{field}")))
        );
    }
    site.owner_says(&json!({"bio": "Eats ferns."})).await;
    let half = json!({"handle": "fern.eater", "display_name": "fern.eater", "bio": "Eats ferns."});
    assert_eq!(site.profile_shown(&other).await, vec![half; 3]);

    // The reversal brings the name back, and keeps the owner's new bio.
    site.reverse(&site.owner, json!({"case_id": case_id}), None)
        .await;
    let back = words("fern.eater", Some("Eats ferns."));
    assert_eq!(site.profile_shown(&other).await, vec![back; 4]);
}

/// The payments module shows what these records say, and takes new words
/// through them.
#[sqlx::test(migrations = false)]
async fn the_words_of_a_goal_are_removed_and_come_back_like_a_bio(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let (owner, records) = (&site.owner, ProfileRecords::new(ws_moderation::Cases));
    let save = async |words, public| {
        let mut conn = pool.acquire().await.unwrap_or_else(|err| panic!("{err}"));
        let goal = Some((words, public));
        let saved = records.save(&mut conn, &owner.account, goal).await;
        saved.unwrap_or_else(|err| panic!("{err}"))
    };
    let read = async || {
        let mut conn = pool.acquire().await.unwrap_or_else(|err| panic!("{err}"));
        let goal = records.read(&mut conn, &owner.account).await;
        let goal = goal.unwrap_or_else(|err| panic!("{err}"));
        goal.map(|goal| (goal.words, goal.shown))
    };
    let bed = |shown| Some(("A moss bed.".to_owned(), shown));
    let without_profile = save(Some("A moss bed."), true).await;
    assert!(matches!(without_profile, Err(GoalWordsRefused::Invalid(_))));

    // The owner saves their profile without a word about the goal. A hidden
    // goal is not in a case.
    site.owner_says(&words("moss.eater", None)).await;
    let none = save(Some(" \n"), true).await;
    assert!(matches!(none, Err(GoalWordsRefused::Invalid(_))));
    assert_eq!(save(Some(" A moss bed."), false).await, Ok(()));
    let bio = words("moss.eater", Some("Eats moss."));
    site.owner_says(&bio).await;
    assert_eq!(read().await, bed(false));
    let hidden = site.profile_case().await;
    let same = (json!("shown"), bio.clone(), bio.clone());
    assert_eq!(site.read_profile_case(&hidden).await, same);
    assert_eq!(save(None, true).await, Ok(()));
    assert_eq!(read().await, bed(true));

    let goal = removed(&["goal"]);
    let case_id = site.profile_case().await;
    assert_ne!(case_id, hidden);
    assert_eq!(
        site.read_profile_case(&case_id).await.1["goal"],
        "A moss bed."
    );
    let withheld = site.withholds(&case_id, goal.clone()).await;
    assert_eq!(withheld, json!(["goal"]));
    assert_eq!(read().await, bed(false));
    let again = save(Some("A moss bed."), true).await;
    assert_eq!(again, Err(GoalWordsRefused::Removed));
    let statements = site.own(owner, "/moderation/statements").await;
    let statement = &statements["profile_statements"][0];
    assert_eq!(statement["profile"]["goal"], "A moss bed.");
    site.reverse(owner, json!({"case_id": case_id}), None).await;
    assert_eq!(read().await, bed(true));

    // Staff read a hidden goal only while it says what was reported, and
    // then a removal catches it too. Other words are shown again.
    let case_id = site.profile_case().await;
    assert_eq!(save(None, false).await, Ok(()));
    assert_eq!(
        site.read_profile_case(&case_id).await.2["goal"],
        "A moss bed."
    );
    assert_eq!(site.withholds(&case_id, goal).await, json!(["goal"]));
    assert_eq!(save(Some("A fern bed."), false).await, Ok(()));
    assert_eq!(
        site.read_profile_case(&case_id).await.2["goal"],
        Value::Null
    );
    assert_eq!(save(None, true).await, Ok(()));
    assert_eq!(read().await, Some(("A fern bed.".to_owned(), true)));
    let log = site.staff("GET", "/staff/log", None).await.to_string();
    assert_eq!(log.matches("\"goal_remove\"").count(), 2, "{log}");

    // The export holds each removed goal, and a deletion takes them all.
    let bundle = site.export(owner).await;
    assert!(bundle.contains(r#""goal":"A moss bed.""#), "{bundle}");
    site.delete_account(owner).await;
    site.run_outbox().await;
    let kept = "SELECT (SELECT count(goal) FROM moderation.cases)
                     + (SELECT count(goal) FROM profiles.profiles)";
    let kept: i64 = sqlx::query_scalar(kept)
        .fetch_one(&pool)
        .await
        .unwrap_or(-1);
    assert_eq!(kept, 0);
}

#[sqlx::test(migrations = false)]
async fn the_links_the_title_and_the_legal_notice_of_a_profile_are_removed_and_come_back(
    pool: PgPool,
) {
    let site = Site::start(pool.clone()).await;
    let owner = &site.owner;
    let shown = async || {
        let path = format!("/profiles/by-account/{}", id(owner));
        let shown = site.setup.send(common::get(&path)).await.json();
        ["links", "title", "legal_notice"].map(|field| shown[field].clone())
    };
    site.owner_says(&words("moss.eater", None)).await;
    let without = site.profile_case().await;
    let both = json!(["https://example.org/moss", "https://example.org/fern"]);
    let links = json!({"links": both});
    site.owner_says(&links).await;
    let titled = json!({"title": " Moss taster "});
    site.owner_says(&titled).await;
    let notice = json!("Moss Eater\n1 Fern Lane");
    let noticed = json!({"legal_notice": notice});
    site.owner_says(&noticed).await;
    site.owner_says(&json!({"bio": "Eats moss."})).await;
    let said = [both.clone(), json!("Moss taster"), notice.clone()];
    assert_eq!(shown().await, said);

    let case_id = site.profile_case().await;
    assert_ne!(case_id, without);
    let lines = "https://example.org/moss\nhttps://example.org/fern";
    let words = site.read_profile_case(&case_id).await.1;
    assert_eq!(
        (&words["links"], &words["title"]),
        (&json!(lines), &said[1])
    );
    assert_eq!(words["legal_notice"], notice);
    let fields = ["links", "title", "legal_notice"];
    let withheld = site.withholds(&case_id, removed(&fields)).await;
    assert_eq!(withheld, json!(fields));
    assert_eq!(shown().await, [const { Value::Null }; 3]);
    let own = site.own(owner, "/profiles/me").await;
    assert_eq!(fields.map(|field| own[field].clone()), said);
    for (removed, pointer) in [
        (&links, "/links"),
        (&titled, "/title"),
        (&noticed, "/legal_notice"),
    ] {
        let refused = site.save(owner, removed).await;
        let problem = refused.assert_problem(StatusCode::CONFLICT);
        assert_eq!(problem["code"], "value_removed");
        assert_eq!(problem["pointer"], pointer);
    }
    let statements = site.own(owner, "/moderation/statements").await;
    let statement = &statements["profile_statements"][0];
    assert_eq!(statement["profile"]["links"], lines);
    assert_eq!(statement["profile"]["title"], said[1]);
    assert_eq!(statement["profile"]["legal_notice"], notice);
    let log = site.staff("GET", "/staff/log", None).await.to_string();
    for action in ["links_remove", "title_remove", "legal_notice_remove"] {
        assert_eq!(log.matches(&format!("\"{action}\"")).count(), 1, "{log}");
    }
    assert!(!log.contains("Fern Lane"), "{log}");
    site.reverse(owner, json!({"case_id": case_id}), None).await;
    assert_eq!(shown().await, said);
    let nothing = json!({"links": [], "title": "", "legal_notice": null});
    site.owner_says(&nothing).await;
    assert_eq!(shown().await, [const { Value::Null }; 3]);

    site.delete_account(owner).await;
    site.run_outbox().await;
    let kept = "SELECT count(links) + count(title) + count(legal_notice) FROM moderation.cases";
    let kept: i64 = sqlx::query_scalar(kept)
        .fetch_one(&pool)
        .await
        .unwrap_or(-1);
    assert_eq!(kept, 0);
}

#[sqlx::test(migrations = false)]
async fn a_report_answers_alike_for_every_account_that_shows_no_profile(pool: PgPool) {
    let site = Site::start(pool).await;
    let expected = site.report_profile(&site.reporter, &"0f".repeat(16)).await;
    let expected = expected.assert_problem(StatusCode::NOT_FOUND);
    assert_eq!(expected["code"], "profile_not_found");
    let refused = |step: &'static str| {
        let expected = expected.clone();
        let site = &site;
        async move {
            let reply = site.report_profile(&site.reporter, &id(&site.owner)).await;
            let problem = reply.assert_problem(StatusCode::NOT_FOUND);
            assert_eq!(problem, expected, "{step}");
        }
    };
    refused("no profile").await;
    let reported = words("moss.eater", Some("Eats moss."));
    site.owner_says(&reported).await;
    let case_id = site.profile_case().await;
    let all = removed(&["handle", "display_name", "bio"]);
    site.decide(&case_id, all).await;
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
    for kind in ["removed_profile", "removed_fields", "removed_value"] {
        assert!(bundle.contains(&format!("\"{kind}\"")), "{kind}: {bundle}");
    }
    site.delete_account(&site.owner).await;
    refused("deleted").await;
    let gone = (json!("gone"), Value::Null, Value::Null);
    assert_eq!(
        site.read_profile_case(&case_id).await,
        gone,
        "before any handler ran"
    );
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
    assert_eq!(handle["account"], Value::Null);
    assert!(handle["held_until"].is_i64(), "{handle}");
    let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM profiles.removed_values")
        .fetch_one(site.setup.state.pool())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(kept, 0);
    let reports = site.own(&site.reporter, "/moderation/reports").await;
    assert_eq!(reports["profile_reports"][0]["account"], Value::Null);
}
