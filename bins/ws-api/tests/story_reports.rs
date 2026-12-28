//! A reported story with the real stories, moderation, staff and identity
//! modules, on a hub clock the tests set.

use crate::common;

use std::sync::Arc;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::Reply;
use common::devices::{Device, Setup, hex, now};
use common::hub::{certificates, settings};
use common::staff::{enrolled_owner, staff_call};
use common::stories::{DAY, id, ids, live, naming, put, put_with, signed, take_out};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_identity::ManualClock;
use ws_protocol::post::TextBlock;
use ws_protocol::story::{Story, StoryContent};

/// A hub with a moderator, an author of stories and a reporter.
struct Site {
    setup: Setup,
    clock: Arc<ManualClock>,
    start: u64,
    owner: SigningKey,
    owner_id: String,
    author: Device,
    reporter: Device,
}

impl Site {
    async fn start(pool: PgPool) -> Self {
        // check-allow(test-clock): staff sign at the real time, and the tests set the hub's from there.
        let start = now().as_secs();
        let clock = Arc::new(ManualClock::new(start));
        let setup = Setup::start_manual(pool, clock.clone(), settings(certificates(start)))
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let owner =
            SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|e| panic!("{e}"));
        Self {
            owner_id: enrolled_owner(&setup, &owner).await,
            author: setup.device().await,
            reporter: setup.device().await,
            setup,
            clock,
            start,
            owner,
        }
    }

    /// A story of the author with `text`, published now. Returns its
    /// envelope.
    async fn publish(&self, text: &str) -> Vec<u8> {
        let block = TextBlock::new(text).unwrap_or_else(|err| panic!("{err}"));
        let at = self.setup.now().as_secs();
        let story = signed(&self.author, at, StoryContent::Text(block));
        let reply = put(&self.setup, &self.author, &story).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
        story
    }

    async fn post(&self, device: &Device, path: &str, body: &Value) -> Reply {
        let request = self.setup.signed(device, "POST", path, &body.to_string());
        self.setup.send(request).await
    }

    async fn report(&self, ids: Value) -> Reply {
        let mut body = json!({"category": "harassment", "ground": "guideline",
                              "explanation": "It mocks my brother."});
        if let (Some(body), Some(ids)) = (body.as_object_mut(), ids.as_object()) {
            body.extend(ids.clone());
        }
        self.post(&self.reporter, "/moderation/reports", &body)
            .await
    }

    /// Reports the story `envelope`. Returns the id of its case.
    async fn case_of(&self, envelope: &[u8]) -> String {
        let reply = self.report(json!({"story_id": id(envelope)})).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
        let queue = self.staff("GET", "/moderation/cases", None).await;
        let case = queue["cases"].as_array().into_iter().flatten().find(
            |case| case["content"] == json!({"kind": "story", "story_id": id(envelope), "author": hex(self.author.account.as_bytes())}),
        );
        case.unwrap_or_else(|| panic!("{queue}"))["case_id"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }

    async fn staff(&self, method: &str, path: &str, body: Option<Value>) -> Value {
        let by = (&self.owner, self.owner_id.as_str());
        let (status, answer) = staff_call(&self.setup, by, method, path, body).await;
        assert!(status.is_success(), "{path}: {status} {answer}");
        answer
    }

    /// Removes the story of `case_id`. Returns whether that withheld it.
    async fn remove(&self, case_id: &str) -> Value {
        let path = format!("/moderation/cases/{case_id}/decision");
        let decision = json!({"outcome": "removed", "ground": "guideline", "rule": "harassment",
                              "explanation": "The story mocks a person by name."});
        self.staff("POST", &path, Some(decision)).await["withheld"].clone()
    }

    /// What the hub answers a moderator who marks the story of `case_id` as an
    /// advertisement.
    async fn mark(&self, case_id: &str) -> (StatusCode, Value) {
        let by = (&self.owner, self.owner_id.as_str());
        let path = format!("/moderation/cases/{case_id}/decision");
        let decision = json!({"outcome": "marked_as_ad", "ground": "guideline",
                              "rule": "unlabelled_ad", "explanation": "It sells moss."});
        staff_call(&self.setup, by, "POST", &path, Some(decision)).await
    }

    /// Lets the author contest `case_id` and a moderator reverse it.
    async fn reverse(&self, case_id: &str) {
        let complaint = self
            .complain(&self.author, json!({"case_id": case_id}))
            .await;
        self.answer(&complaint, "reversed").await;
    }

    /// Lodges a complaint of `device` against the decision `of` names.
    /// Returns its id.
    async fn complain(&self, device: &Device, mut of: Value) -> String {
        of["explanation"] = json!("He asked me to post it.");
        let lodged = self.post(device, "/moderation/complaints", &of).await;
        assert_eq!(lodged.status, StatusCode::CREATED, "{:?}", lodged.body);
        let id = lodged.json()["complaint_id"].clone();
        id.as_str().unwrap_or_default().to_owned()
    }

    async fn answer(&self, complaint: &str, outcome: &str) {
        let path = format!("/moderation/complaints/{complaint}/decision");
        let answer = json!({"outcome": outcome, "reasons": "Both of them agreed to it."});
        self.staff("POST", &path, Some(answer)).await;
    }

    /// The state and the story envelope the case serves its moderator.
    async fn shown(&self, case_id: &str) -> (Value, Value) {
        let path = format!("/moderation/cases/{case_id}/story");
        let story = self.staff("GET", &path, None).await;
        (story["state"].clone(), story["story"].clone())
    }

    /// The ids of the author's stories the hub serves.
    async fn served(&self) -> Vec<String> {
        ids(&live(&self.setup, &self.author).await)
    }

    async fn delete(&self, envelope: &[u8]) -> Reply {
        let path = format!("/stories/{}", id(envelope));
        self.setup.call(&self.author, "DELETE", &path).await
    }

    async fn remove_ended(&self) -> u64 {
        ws_stories::remove_ended_now(&self.setup.state)
            .await
            .unwrap_or_else(|why| panic!("{why}"))
    }
}

fn as_sent(envelope: &[u8]) -> Value {
    URL_SAFE_NO_PAD.encode(envelope).into()
}

#[sqlx::test(migrations = false)]
async fn a_report_takes_a_live_story_and_answers_every_other_alike(pool: PgPool) {
    let site = Site::start(pool).await;
    let ended = site.publish("Good morning.").await;
    site.clock.set(site.start + DAY - 1);
    let (withheld, deleted, reported) = (
        site.publish("My brother again.").await,
        site.publish("Never mind.").await,
        site.publish("Good night.").await,
    );
    // The last second of the first story.
    site.case_of(&ended).await;
    site.clock.set(site.start + DAY);
    let case_id = site.case_of(&withheld).await;
    assert_eq!(site.remove(&case_id).await, json!(true));
    assert_eq!(site.delete(&deleted).await.status, StatusCode::NO_CONTENT);

    let unknown = site.report(json!({"story_id": id(b"nothing")})).await;
    let expected = unknown.assert_problem(StatusCode::NOT_FOUND);
    assert_eq!(expected["code"], "story_not_found");
    for (label, story) in [
        ("ended", ended),
        ("withheld", withheld),
        ("deleted", deleted),
    ] {
        let refused = site.report(json!({"story_id": id(&story)})).await;
        assert_eq!(
            refused.assert_problem(StatusCode::NOT_FOUND),
            expected,
            "{label}"
        );
    }

    // A report names one content.
    let story_id = id(&reported);
    for ids in [
        json!({}),
        json!({"story_id": story_id, "post_id": story_id}),
        json!({"story_id": story_id, "comment_id": story_id}),
        json!({"comment_id": story_id}),
        json!({"story_id": "zz"}),
    ] {
        let refused = site.report(ids.clone()).await;
        assert_eq!(
            refused.assert_problem(StatusCode::BAD_REQUEST)["code"],
            "malformed",
            "{ids}"
        );
    }
    site.case_of(&reported).await;
}

#[sqlx::test(migrations = false)]
async fn a_removal_withholds_a_story_and_a_reversal_serves_it_until_its_end(pool: PgPool) {
    let site = Site::start(pool).await;
    let first = site.publish("My brother again.").await;
    let second = site.publish("And his hat.").await;
    let mut cases = Vec::new();
    for story in [&first, &second] {
        let case_id = site.case_of(story).await;
        assert_eq!(
            site.shown(&case_id).await,
            (json!("live"), as_sent(story)),
            "{case_id}"
        );
        assert_eq!(site.remove(&case_id).await, json!(true));
        cases.push(case_id);
    }
    assert_eq!(site.served().await, Vec::<String>::new());
    assert_eq!(
        site.shown(&cases[0]).await,
        (json!("withheld"), as_sent(&first))
    );
    // A retry of the publication does not bring it back.
    let retry = put(&site.setup, &site.author, &first).await;
    assert!(retry.status.is_client_error(), "{:?}", retry.body);

    // The author's statements and the reporter's reports name both, apart
    // from posts. The hub sorts within one second by random ids.
    let own = |device, path: &'static str| site.setup.call(device, "GET", path);
    let statements = own(&site.author, "/moderation/statements").await.json();
    let reports = own(&site.reporter, "/moderation/reports").await.json();
    assert_eq!(
        (&statements["statements"], &reports["reports"]),
        (&json!([]), &json!([]))
    );
    let named = |list: &Value, id: &str, outcome: &str| {
        let mut named: Vec<(Value, Value)> = list
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| Some((e.pointer(id)?.clone(), e.pointer(outcome)?.clone())))
            .collect();
        named.sort_by_key(|(id, _)| id.to_string());
        named
    };
    let mut both = [id(&first), id(&second)].map(|id| (json!(id), json!("removed")));
    both.sort_by_key(|(id, _)| id.to_string());
    assert_eq!(
        named(
            &statements["story_statements"],
            "/content/story_id",
            "/outcome"
        ),
        both
    );
    for statement in statements["story_statements"].as_array().unwrap() {
        assert_eq!(statement["published_at"], json!(site.start));
    }
    assert_eq!(
        named(&reports["story_reports"], "/story_id", "/decision/outcome"),
        both
    );

    // The first reversal comes before the end of the stories, the second
    // after it.
    site.reverse(&cases[0]).await;
    assert_eq!(site.served().await, [id(&first)]);
    site.clock.set(site.start + DAY);
    site.reverse(&cases[1]).await;
    assert_eq!(site.served().await, Vec::<String>::new());
    assert_eq!(
        site.shown(&cases[1]).await,
        (json!("ended"), as_sent(&second))
    );
}

#[sqlx::test(migrations = false)]
async fn a_live_story_gets_the_mark_and_an_ended_or_a_labelled_one_does_not(pool: PgPool) {
    let site = Site::start(pool).await;
    let text = |words| StoryContent::Text(TextBlock::new(words).unwrap());
    let labelled = Story::new(
        site.author.account,
        site.setup.now(),
        text("Buy this fern."),
    )
    .and_then(|story| story.with_paid_partnership(true).sign(&site.author.key))
    .unwrap();
    let sent = put(&site.setup, &site.author, labelled.as_bytes()).await;
    assert_eq!(sent.status, StatusCode::CREATED, "{:?}", sent.body);
    let labelled = site.case_of(labelled.as_bytes()).await;
    let ended = site.publish("Buy this lichen.").await;
    let ended = site.case_of(&ended).await;
    site.clock.set(site.start + 1);
    let story = site.publish("Buy this moss.").await;
    let case_id = site.case_of(&story).await;

    let refused = |(status, answer): (StatusCode, Value)| {
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        assert_eq!(answer["pointer"], "/outcome");
    };
    refused(site.mark(&labelled).await);
    let (status, decided) = site.mark(&case_id).await;
    assert_eq!(status, StatusCode::CREATED, "{decided}");
    assert_eq!(decided["withheld"], json!(false));
    let read = live(&site.setup, &site.author).await;
    assert_eq!(ids(&read).first(), Some(&id(&story)));
    assert_eq!(read["stories"][0]["marked_as_ad"], json!(true));
    assert_eq!(read["stories"][1]["marked_as_ad"], Value::Null);
    let (_, bundle) = site.setup.export(&site.author).await;
    let bundle = String::from_utf8_lossy(&bundle.unwrap_or_default()).into_owned();
    assert!(bundle.contains(r#""marked_as_ad":true"#), "{bundle}");
    let own = site
        .setup
        .call(&site.author, "GET", "/moderation/statements")
        .await
        .json();
    assert_eq!(own["story_statements"][0]["outcome"], "marked_as_ad");

    site.reverse(&case_id).await;
    let read = live(&site.setup, &site.author).await;
    assert_eq!(read["stories"][0]["marked_as_ad"], Value::Null);
    site.clock.set(site.start + DAY);
    refused(site.mark(&ended).await);
}

#[sqlx::test(migrations = false)]
async fn an_ended_story_stays_for_its_case_alone_while_someone_can_complain(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let reported = site.publish("My brother again.").await;
    let unreported = site.publish("Good night.").await;
    let case_id = site.case_of(&reported).await;
    site.clock.set(site.start + DAY);
    assert_eq!(site.remove_ended().await, 1, "the story of no case");
    assert_eq!(
        site.shown(&case_id).await,
        (json!("ended"), as_sent(&reported))
    );
    // Its author learns nothing of it, or they would learn of the report.
    assert_eq!(
        site.delete(&reported)
            .await
            .assert_problem(StatusCode::NOT_FOUND)["code"],
        "story_not_found"
    );
    let kept = put(&site.setup, &site.author, &reported).await;
    let gone = put(&site.setup, &site.author, &unreported).await;
    assert_eq!((kept.status, kept.json()), (gone.status, gone.json()));
    let (_, bundle) = site.setup.export(&site.author).await;
    let bundle = String::from_utf8_lossy(&bundle.unwrap_or_default()).into_owned();
    assert!(!bundle.contains(&id(&reported)), "{bundle}");

    // The removal of an ended story stands and withholds nothing.
    assert_eq!(site.remove(&case_id).await, json!(false));
    let decided_days_ago = |days: i64| {
        sqlx::query(
            "UPDATE moderation.decisions
             SET decided_at = floor(extract(epoch FROM now()))::bigint - $1 * 86400",
        )
        .bind(days)
        .execute(&pool)
    };
    let mut complaint = String::new();
    for (days, step, state) in [
        (183, "", "ended"),
        (184, "complain", "ended"),
        (184, "answer", "gone"),
    ] {
        if step == "complain" {
            let reports = site
                .setup
                .call(&site.reporter, "GET", "/moderation/reports")
                .await;
            let report = reports.json()["story_reports"][0]["report_id"].clone();
            let of = json!({ "report_id": report });
            complaint = site.complain(&site.reporter, of).await;
        } else if step == "answer" {
            site.answer(&complaint, "upheld").await;
        }
        decided_days_ago(days)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let removed = u64::from(state == "gone");
        assert_eq!(site.remove_ended().await, removed, "{days} days, {step}");
        assert_eq!(site.shown(&case_id).await.0, state, "{days} days, {step}");
    }
}

#[sqlx::test(migrations = false)]
async fn a_story_removed_in_silence_ends_for_its_author_as_any_other(pool: PgPool) {
    let site = Site::start(pool).await;
    let stories = [
        site.publish("Good night.").await,
        site.publish("A poem.").await,
    ];
    let case_id = site.case_of(&stories[1]).await;
    let order = json!({"kind": "content", "authority": "Office of the Interior", "country": "DE",
        "cross_border": false, "reference": "AO-1", "legal_basis": "Section 95a",
        "received_at": site.start, "category": "hate", "territory": "Germany",
        "redress": "An action within a month"});
    let entered = json!({"order": order, "content": [{"story_id": id(&stories[1])}],
        "silent_until": site.start + 9 * DAY});
    site.staff("POST", "/moderation/orders", Some(entered))
        .await;
    let path = format!("/moderation/cases/{case_id}/decision");
    let removal = json!({"outcome": "removed", "ground": "illegal", "law": "Section 95a",
        "explanation": "It calls for violence."});
    let decided = site.staff("POST", &path, Some(removal)).await;
    assert_eq!(decided["silent"], true, "{decided}");

    site.clock.set(site.start + DAY);
    site.remove_ended().await;
    for story in &stories {
        let again = put(&site.setup, &site.author, story).await;
        assert!(again.status.is_client_error(), "{:?}", again.body);
        assert_eq!(site.delete(story).await.status, StatusCode::NOT_FOUND);
    }
}

/// To everybody but moderators, its author too, a reported story its author
/// deletes is the same as one that nobody reported, before and after its end.
#[sqlx::test(migrations = false)]
async fn a_story_its_author_deletes_stays_for_its_case_alone_until_the_account_goes(pool: PgPool) {
    let site = Site::start(pool).await;
    let mut stories = Vec::new();
    for text in ["Good night.", "A poem.", "My brother.", "Him again."] {
        stories.push(site.publish(text).await);
    }
    let mut cases = Vec::new();
    for story in &stories[1..] {
        cases.push(site.case_of(story).await);
    }
    assert_eq!(site.remove(&cases[1]).await, json!(true));
    for story in &stories {
        assert_eq!(site.delete(story).await.status, StatusCode::NO_CONTENT);
    }
    // A reversal serves none that its author deleted.
    site.reverse(&cases[1]).await;
    let alike = async || {
        assert_eq!(site.served().await, Vec::<String>::new());
        let (_, bundle) = site.setup.export(&site.author).await;
        let bundle = String::from_utf8_lossy(&bundle.unwrap_or_default()).into_owned();
        // The statement of a decision, which its author read already, tells
        // of no report that waits.
        let lines = bundle.lines();
        let own: Vec<_> = lines
            .filter(|l| !l.contains(r#""kind":"statement""#))
            .collect();
        let mut seen = Vec::new();
        for story in &stories {
            let retry = put(&site.setup, &site.author, story).await;
            let line = own.iter().find(|line| line.contains(&id(story)));
            let line = line.map(|line| line.replace(&id(story), ""));
            let deletion = site.delete(story).await;
            seen.push((retry.json(), line, deletion.status));
        }
        assert!(seen.iter().all(|one| *one == seen[0]), "{seen:?}");
    };
    alike().await;
    let kept = (json!("deleted"), as_sent(&stories[1]));
    assert_eq!(site.shown(&cases[0]).await, kept);

    // Without a removal that stands a round of the worker drops it, and with
    // one it stays past its end.
    let path = format!("/moderation/cases/{}/decision", cases[0]);
    let cleared = json!({"outcome": "no_action", "explanation": "It names nobody."});
    site.staff("POST", &path, Some(cleared)).await;
    assert_eq!(site.remove(&cases[2]).await, json!(true));
    site.remove_ended().await;
    let gone = (json!("gone"), Value::Null);
    assert_eq!(site.shown(&cases[0]).await, gone);
    assert_eq!(site.shown(&cases[1]).await, gone);
    site.clock.set(site.start + DAY);
    assert_eq!(site.remove_ended().await, 3);
    alike().await;
    let kept = (json!("deleted"), as_sent(&stories[3]));
    assert_eq!(site.shown(&cases[2]).await, kept);

    let reply = site.setup.send(site.setup.deletion(&site.author)).await;
    assert!(reply.status.is_success(), "{:?}", reply.body);
    // Before any handler ran.
    assert_eq!(site.shown(&cases[2]).await, gone);
}

#[sqlx::test(migrations = false)]
async fn a_mentioned_person_reports_a_story_and_then_takes_their_name_out(pool: PgPool) {
    let site = Site::start(pool).await;
    let (story, opening) = naming(&site.author, site.start, site.reporter.account);
    let sent = json!({ "mention": opening });
    let published = put_with(&site.setup, &site.author, &story, sent).await;
    assert_eq!(
        published.status,
        StatusCode::CREATED,
        "{:?}",
        published.body
    );
    let case_id = site.case_of(&story).await;
    let path = format!("/moderation/cases/{case_id}");
    let mention = async || {
        let story = site.staff("GET", &format!("{path}/story"), None).await;
        story["mention"].clone()
    };
    assert_eq!(mention().await, json!(opening));
    take_out(&site.setup, &site.reporter, &story).await;
    assert_eq!(mention().await, Value::Null);
    // The case still has the signed story and the words of the report.
    assert_eq!(site.shown(&case_id).await, (json!("live"), as_sent(&story)));
    let case = site.staff("GET", &path, None).await;
    assert!(case.to_string().contains("It mocks my brother."), "{case}");
}
