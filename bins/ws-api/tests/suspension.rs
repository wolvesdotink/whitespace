//! Suspensions with the real moderation, identity, posts, notifications and
//! staff modules, behind the hub's middleware.

use crate::common;

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::http::StatusCode;
use common::comments::{self, publish};
use common::devices::{Device, Setup, hex, now};
use common::hub::{certificates, settings};
use common::staff::{enrolled_owner, staff_call};
use common::{Reply, lock_waiters, stories, while_under_way};
use serde_json::{Value, json};
use sqlx::PgPool;
use utoipa::openapi::security::SecurityRequirement;
use ws_api::config::Limits;
use ws_core::{AccountSuspension, Dispatcher, DispatcherConfig};
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_identity::{IdentityDirectory, ManualClock};
use ws_protocol::UnixTime;
use ws_protocol::post::TextBlock;
use ws_protocol::story::StoryContent;

const DAY: u64 = 86_400;

/// A hub with a moderator, an author and a reporter.
struct Site {
    setup: Setup,
    clock: Arc<ManualClock>,
    moderator: SigningKey,
    moderator_id: String,
    author: Device,
    reporter: Device,
}

impl Site {
    async fn start(pool: PgPool) -> Self {
        let start = now().as_secs();
        let clock = Arc::new(ManualClock::new(start));
        let keys = settings(certificates(start));
        // Every module's schema, before the start migrates only some.
        let registry = ok(ws_app::registry());
        ok(common::template::migrate(&registry, &pool).await);
        let mut setup = ok(Setup::start_manual(pool.clone(), clock.clone(), keys).await);
        // Every module's routes: only the identity module's own read the
        // real time, which the clock shows until a test sets it.
        setup.app = ok(ws_api::app(
            &registry,
            setup.state.clone(),
            Limits::default(),
        ));
        let moderator = ok(SigningKey::generate(SignatureAlgorithm::MlDsa65));
        Self {
            moderator_id: enrolled_owner(&setup, &moderator).await,
            author: setup.device().await,
            reporter: setup.device().await,
            setup,
            clock,
            moderator,
        }
    }

    async fn send(&self, by: &Device, method: &str, path: &str, body: &Value) -> Reply {
        let request = self.setup.signed(by, method, path, &body.to_string());
        self.setup.send(request).await
    }

    async fn own(&self, path: &str) -> Value {
        self.setup.call(&self.author, "GET", path).await.json()
    }

    async fn staff(&self, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let by = (&self.moderator, self.moderator_id.as_str());
        staff_call(&self.setup, by, method, path, body).await
    }

    /// Publishes `text` as the author. Returns the post and its open case.
    async fn reported(&self, text: &str) -> (String, String) {
        let post = publish(&self.setup, &self.author, text).await;
        let case_id = self.report(json!({"post_id": post})).await;
        (post, case_id)
    }

    /// Reports what `named` names, a post, a comment, a story or the author's
    /// profile.
    /// Returns its open case.
    async fn report(&self, named: Value) -> String {
        let mut body = json!({"category": "hate", "ground": "guideline",
                              "explanation": "It calls for violence."});
        for (name, value) in named.as_object().into_iter().flatten() {
            body[name] = value.clone();
        }
        let path = "/moderation/reports";
        let reply = self.send(&self.reporter, "POST", path, &body).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
        let (_, cases) = self.staff("GET", "/moderation/cases", None).await;
        let mut cases = cases["cases"].as_array().into_iter().flatten();
        let case = cases.rfind(|case| {
            let same = |id| named[id].is_null() || case["content"][id] == named[id];
            same("post_id") && same("comment_id") && same("story_id")
        });
        text_of(&case.unwrap_or(&Value::Null)["case_id"])
    }

    /// What the case says of the author's earlier decisions.
    async fn record(&self, case_id: &str) -> Value {
        let path = format!("/moderation/cases/{case_id}");
        self.staff("GET", &path, None).await.1["author_record"].clone()
    }

    /// Lets `days` pass: puts what was sent, reported and decided so far
    /// that much further back.
    async fn pass(&self, days: i64) {
        for past in [
            "UPDATE moderation.decisions SET decided_at = decided_at - $1",
            "UPDATE moderation.cases SET opened_at = opened_at - $1, sent_at = sent_at - $1",
            "UPDATE stories.stories SET published_at = published_at - $1",
            "UPDATE profiles.profiles SET created_at = created_at - $1, updated_at = updated_at - $1",
        ] {
            ok(sqlx::query(past)
                .bind(days * 86_400)
                .execute(self.setup.state.pool())
                .await);
        }
    }

    /// Removes the content of the case as illegal with its media, and
    /// suspends its author until `until`, if given.
    async fn remove(&self, case_id: &str, until: Option<u64>) -> (StatusCode, Value) {
        self.sanction(
            case_id,
            json!({"delist_media": true, "suspend_until": until}),
        )
        .await
    }

    /// Removes the content of the case as illegal and closes its author's
    /// account, which rests on `closing`.
    async fn close(&self, case_id: &str, closing: &str) -> (StatusCode, Value) {
        self.sanction(case_id, json!({ "close_account": closing }))
            .await
    }

    /// Removes the content of the case as illegal, with the members `more`.
    async fn sanction(&self, case_id: &str, more: Value) -> (StatusCode, Value) {
        let mut decision = json!({"outcome": "removed", "ground": "illegal", "law": "Section 130",
                                  "explanation": "It calls for violence."});
        for (name, value) in more.as_object().into_iter().flatten() {
            decision[name] = value.clone();
        }
        let path = format!("/moderation/cases/{case_id}/decision");
        self.staff("POST", &path, Some(decision)).await
    }

    /// Removes the content of the case as a breach of the guidelines, with
    /// the members `more`.
    async fn breach(&self, case_id: &str, mut more: Value) -> (StatusCode, Value) {
        more["ground"] = json!("guideline");
        more["law"] = Value::Null;
        more["rule"] = json!("hate");
        self.sanction(case_id, more).await
    }

    /// Warns the author with a removal, then has a post of theirs of the next
    /// day reported. Returns that post and its case.
    async fn warned(&self) -> (String, String) {
        let (_, warning) = self.reported("The first call for violence.").await;
        assert_eq!(self.remove(&warning, None).await.0, StatusCode::CREATED);
        self.pass(1).await;
        self.reported("The second call for violence.").await
    }

    /// Contests the decision of `case_id` as the author. Returns the complaint.
    async fn contest(&self, case_id: &str) -> String {
        let body = json!({"case_id": case_id, "explanation": "I quoted a poem."});
        let path = "/moderation/complaints";
        let lodged = self.send(&self.author, "POST", path, &body).await;
        assert_eq!(lodged.status, StatusCode::CREATED, "{:?}", lodged.body);
        text_of(&lodged.json()["complaint_id"])
    }

    /// Contests the decision of `case_id` as the author, and reverses it.
    async fn reverse(&self, case_id: &str) {
        self.grant(&self.contest(case_id).await).await;
    }

    /// Reverses the decision that the complaint `id` contests.
    async fn grant(&self, id: &str) {
        let path = format!("/moderation/complaints/{id}/decision");
        let answer = json!({"outcome": "reversed", "reasons": "It is a poem."});
        let (status, answer) = self.staff("POST", &path, Some(answer)).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }

    /// Ends the suspension that the decision of `case_id` made.
    async fn end(&self, case_id: &str, reasons: &str) -> (StatusCode, Value) {
        let path = format!("/moderation/cases/{case_id}/suspension-end");
        self.staff("POST", &path, Some(json!({"reasons": reasons})))
            .await
    }

    /// Suspends the author for `secs`, or closes the account, without a decision.
    async fn suspend(&self, pool: &PgPool, secs: Option<u64>) {
        let identity = IdentityDirectory::with_clock(self.clock.clone());
        let now = self.setup.now().as_secs();
        let until = secs.map(|secs| UnixTime::from_secs(now + secs));
        let mut tx = ok(pool.begin().await);
        let suspended = identity.suspend(&mut tx, &self.author.account, [7; 16], until);
        assert!(matches!(suspended.await, Ok(true)));
        ok(tx.commit().await);
    }

    /// The member `name` of the author's statement about the case.
    async fn stated(&self, case_id: &str, name: &str) -> Value {
        let read = self.own("/moderation/statements").await;
        let mut all = read["statements"].as_array().into_iter().flatten();
        let found = all.find(|s| s["case_id"] == *case_id);
        found.unwrap_or_else(|| panic!("no statement: {read}"))[name].clone()
    }

    /// Whether the hub lets the author follow the reporter.
    async fn follows(&self) -> bool {
        let path = format!("/social/following/{}", id(&self.reporter));
        let reply = self.setup.call(&self.author, "PUT", &path).await;
        assert!(reply.status.is_success() || reply.status == StatusCode::FORBIDDEN);
        reply.status.is_success()
    }
}

fn ok<T, E: std::fmt::Display>(result: Result<T, E>) -> T {
    result.unwrap_or_else(|err| panic!("{err}"))
}

fn id(device: &Device) -> String {
    hex(device.account.as_bytes())
}

fn text_of(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

#[sqlx::test(migrations = false)]
async fn only_an_author_warned_before_the_case_is_suspended_and_for_1_to_184_days(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let start = site.setup.now().as_secs();
    let until = Some(start + 7 * DAY);
    let unwarned = async |case_id: &str, step: &str| {
        let (_, refused) = site.remove(case_id, until).await;
        assert_eq!(refused["code"], "no_prior_warning", "{step}: {refused}");
    };
    // The hub clock is ahead of the database's.
    site.clock.set(start + 60);
    let old = publish(&site.setup, &site.author, "From before the warning.").await;
    let (_, first) = site.reported("The first call for violence.").await;
    let (_, waiting) = site.reported("One reported with it.").await;
    unwarned(&first, "no removal").await;
    let earlier = sqlx::query("UPDATE moderation.cases SET opened_at = opened_at - 60");
    ok(earlier.execute(&pool).await);
    assert_eq!(site.remove(&first, None).await.0, StatusCode::CREATED);
    unwarned(&waiting, "a removal after the case opened").await;
    let old = site.report(json!({"post_id": old})).await;
    unwarned(&old, "content from before the removal").await;
    site.pass(1).await;
    let (_, later) = site.reported("Another call for violence.").await;
    site.reverse(&first).await;
    unwarned(&later, "a reversed removal").await;

    assert_eq!(site.remove(&waiting, None).await.0, StatusCode::CREATED);
    site.pass(1).await;
    let (_, last) = site.reported("The last call for violence.").await;
    for outside in [start, start + DAY - 1, start + 185 * DAY] {
        let (_, refused) = site.remove(&last, Some(outside)).await;
        assert_eq!(refused["pointer"], "/suspend_until");
    }
    assert!(site.follows().await);

    let (status, _) = site.remove(&last, Some(start + 184 * DAY)).await;
    assert_eq!(status, StatusCode::CREATED);
}

#[sqlx::test(migrations = false)]
async fn breaches_after_two_warnings_suspend_an_author_and_then_close_the_account(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let until = site.setup.now().as_secs() + 7 * DAY;
    let suspend = json!({"suspend_until": until});
    let refused = async |case_id: &str, step: &str| {
        let (_, refused) = site.breach(case_id, suspend.clone()).await;
        assert_eq!(refused["code"], "no_repeated_breaches", "{step}: {refused}");
    };
    let removed = async |case_id: &str| {
        let (status, decided) = site.breach(case_id, json!({})).await;
        assert_eq!(status, StatusCode::CREATED, "{decided}");
        decided
    };
    let post = publish(&site.setup, &site.author, "A harmless post.").await;
    let waits = comments::comment(&site.author, &post, "It waits for its review.");
    comments::send(&site.setup, &site.author, &waits).await;
    for text in ["The first of one day.", "The second."] {
        let (_, case_id) = site.reported(text).await;
        refused(&case_id, text).await;
        removed(&case_id).await;
    }

    site.pass(1).await;
    let (_, poem) = site.reported("A poem of the next day.").await;
    removed(&poem).await;
    site.reverse(&poem).await;
    let now = site.setup.now().as_secs();
    let block = ok(TextBlock::new("A story that ends."));
    let story = stories::signed(&site.author, now, StoryContent::Text(block));
    let published = stories::put(&site.setup, &site.author, &story).await;
    assert_eq!(published.status, StatusCode::CREATED);
    let ended = site.report(json!({"story_id": stories::id(&story)})).await;
    site.pass(1).await;
    assert_eq!(removed(&ended).await["withheld"], json!(false));
    site.pass(1).await;
    let (_, second) = site.reported("A call for violence.").await;
    refused(&second, "a reversed removal, and one of an ended story").await;
    let twin = publish(&site.setup, &site.author, "Sent with the second.").await;
    assert_eq!(site.remove(&second, None).await.0, StatusCode::CREATED);
    let complaint = site.contest(&second).await;
    site.clock.set(site.setup.now().as_secs() + 60);
    comments::review(&site.setup).await;
    for before in [
        json!({"post_id": twin}),
        json!({"post_id": post, "comment_id": comments::comment_id(&waits)}),
    ] {
        let case_id = site.report(before).await;
        let read = site.record(&case_id).await;
        assert_eq!(read["after_illegal"], Value::Null, "{read}");
        refused(&case_id, "sent before the second warning").await;
        let (_, illegal) = site.sanction(&case_id, suspend.clone()).await;
        assert_eq!(illegal["code"], "no_prior_warning", "{illegal}");
    }

    site.pass(1).await;
    let (_, third) = site.reported("Hateful once more.").await;
    site.pass(184).await;
    refused(&third, "removals of 185 days ago").await;
    site.pass(-184).await;
    let read = site.record(&third).await;
    let grounds = [&read["removals"][0], &read["removals"][1]].map(|one| &one["ground"]);
    assert_eq!(grounds, ["guideline", "illegal"], "{read}");
    assert_eq!(read["after_removals"], json!([]));
    assert_eq!(
        (&read["after_illegal"], &read["after_suspension"]),
        (&json!([]), &Value::Null)
    );
    let closing = json!({"close_account": "after_suspension"});
    let (_, early) = site.breach(&third, closing.clone()).await;
    assert_eq!(early["code"], "no_prior_suspension");
    let (_, decided) = site.breach(&third, suspend.clone()).await;
    assert_eq!(decided["counted_removals"], json!(2), "{decided}");
    assert_eq!(site.stated(&third, "counted_removals").await, json!(2));
    assert!(!site.follows().await);

    // Two breaches of the guidelines warn before a first illegal post too.
    site.pass(1).await;
    site.clock.set(until);
    site.grant(&complaint).await;
    let (_, worse) = site.reported("A call for violence, again.").await;
    let read = site.record(&worse).await;
    assert_eq!(read["after_illegal"], Value::Null);
    assert_eq!(read["after_removals"], json!([]));
    let until = until + 7 * DAY;
    let (_, decided) = site.remove(&worse, Some(until)).await;
    assert_eq!(decided["counted_removals"], json!(2), "{decided}");

    site.clock.set(until);
    site.pass(7).await;
    let (_, last) = site.reported("Hateful after the suspension.").await;
    assert_eq!(site.record(&last).await["after_suspension"], json!([]));
    assert_eq!(site.breach(&last, closing).await.0, StatusCode::CREATED);
    assert!(!site.follows().await);
}

/// The profile has one time for all its fields, so a new bio makes the old
/// name look new. The words of the earlier cases tell them apart.
#[sqlx::test(migrations = false)]
async fn words_a_profile_had_before_a_warning_neither_count_nor_suspend(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let until = site.setup.now().as_secs() + 7 * DAY;
    let ahead =
        sqlx::query("UPDATE profiles.clock SET value = floor(extract(epoch FROM now())) + 60");
    ok(ahead.execute(&pool).await);
    let writes = async |name: &str, bio: &str| {
        let words = json!({"handle": "moss.eater", "display_name": name, "bio": bio});
        let saved = site.send(&site.author, "PUT", "/profiles/me", &words).await;
        assert!(saved.status.is_success(), "{:?}", saved.body);
    };
    let says = async |name: &str, bio: &str| {
        writes(name, bio).await;
        site.report(json!({"account": id(&site.author)})).await
    };
    for (name, bio, field, counted) in [
        ("Moss Eater", "Hateful.", "bio", 0),
        ("Moss Eater", "Harmless.", "display_name", 1),
        ("Ann", "Hateful again.", "bio", 1),
    ] {
        let case_id = says(name, bio).await;
        let read = site.record(&case_id).await;
        assert_eq!(
            read["removals"].as_array().map(Vec::len),
            Some(counted),
            "{bio}"
        );
        let (status, _) = site.breach(&case_id, json!({"fields": [field]})).await;
        assert_eq!(status, StatusCode::CREATED);
        site.pass(1).await;
    }
    // The removed bio in another field is new there.
    let case_id = says("Hateful again.", "Hateful once more.").await;
    let read = site.record(&case_id).await;
    assert_eq!(read["after_removals"], json!(["display_name", "bio"]));
    let with = |field: &str| json!({"fields": [field], "suspend_until": until});
    let (_, refused) = site.breach(&case_id, with("handle")).await;
    assert_eq!(refused["code"], "no_repeated_breaches", "{refused}");
    // The words of a suspension are old also when it withheld nothing.
    writes("Hateful again.", "Changed in time.").await;
    let (_, decided) = site.breach(&case_id, with("bio")).await;
    // Written before the suspension and reported after it, by a clock ahead.
    let late = site.report(json!({"account": id(&site.author)})).await;
    assert_eq!(site.record(&late).await["after_suspension"], Value::Null);
    let counted = (&decided["counted_removals"], &decided["withheld"]);
    assert_eq!(counted, (&json!(2), &json!(false)), "{decided}");
    site.clock.set(until);
    site.pass(1).await;
    let case_id = says("Hateful again.", "Hateful after it.").await;
    let read = site.record(&case_id).await;
    assert_eq!(read["after_suspension"], json!(["bio"]));
}

#[sqlx::test(migrations = false)]
async fn a_suspended_account_publishes_nothing_and_keeps_its_reads_and_its_rights(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let until = site.setup.now().as_secs() + 7 * DAY;
    let kept = publish(&site.setup, &site.author, "A harmless post.").await;
    assert!(site.follows().await);
    let (_, case_id) = site.warned().await;
    let (_, decided) = site.remove(&case_id, Some(until)).await;
    assert_eq!(decided["suspended_until"], json!(until));

    let reporter = id(&site.reporter);
    for (method, path) in [
        ("PUT", format!("/posts/{kept}")),
        ("PUT", format!("/stories/{kept}")),
        ("PUT", format!("/comments/{kept}")),
        ("PUT", format!("/social/post-likes/{kept}")),
        ("PUT", format!("/social/following/{reporter}")),
        ("PUT", "/profiles/me".to_owned()),
        ("POST", "/media/grants".to_owned()),
        ("PUT", format!("/media/manifests/{kept}")),
        ("POST", "/organisations".to_owned()),
        ("POST", "/projects".to_owned()),
        ("POST", "/messaging/groups".to_owned()),
    ] {
        let reply = site.setup.call(&site.author, method, &path).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {path}");
        assert_eq!(reply.json()["code"], "account_suspended");
        assert_eq!(reply.json()["until"], json!(until));
    }
    let author = id(&site.author);
    // A request without a body gets past the check: the 400 is its route's.
    for (method, path, status) in [
        ("GET", "/posts/feed".to_owned(), 200),
        ("GET", format!("/posts/{kept}"), 200),
        ("GET", "/identity/reading-pass".to_owned(), 200),
        ("PUT", format!("/social/blocks/{reporter}"), 201),
        ("DELETE", format!("/social/following/{reporter}"), 204),
        ("POST", "/moderation/reports".to_owned(), 400),
        (
            "POST",
            format!("/identity/accounts/{author}/root-key-changes"),
            400,
        ),
        (
            "POST",
            format!("/identity/accounts/{author}/revocations"),
            400,
        ),
        ("POST", format!("/identity/accounts/{author}/deletion"), 400),
        (
            "DELETE",
            format!("/identity/accounts/{author}/recovery"),
            204,
        ),
    ] {
        let reply = site.setup.call(&site.author, method, &path).await;
        assert_eq!(reply.status, status, "{method} {path}: {:?}", reply.body);
    }
    // What takes back, and not what reaches others.
    let out = |kept_out: bool| json!({"kept_out": kept_out});
    let one = format!("/posts/{kept}/collections");
    let area = format!("/posts/{kept}/area");
    for (path, body, status) in [
        (one.as_str(), out(true), 204),
        (one.as_str(), out(false), 403),
        ("/posts/collections/mine", out(true), 204),
        ("/posts/collections/mine", out(false), 403),
        (area.as_str(), json!({"area": null}), 204),
        (area.as_str(), json!({"area": "de-sn"}), 403),
    ] {
        let reply = site.send(&site.author, "PUT", path, &body).await;
        assert_eq!(reply.status, status, "{path} {body}: {:?}", reply.body);
    }
    let closed = json!({"readers": "signed_in"});
    let path = "/identity/readers";
    let set = site.send(&site.author, "PUT", path, &closed).await;
    assert_eq!((set.status, set.json()), (StatusCode::OK, closed));

    // Told why and until when, in the list, the statement and the log.
    let state = ws_app::handler_state(pool.clone());
    let worker = Dispatcher::new(state, &ok(ws_app::registry()), DispatcherConfig::default());
    ok(ok(worker).run_until_idle().await);
    let told = site.own("/notifications/mine").await;
    assert!(told.to_string().contains("\"account_suspended\""), "{told}");
    assert_eq!(site.stated(&case_id, "suspended_until").await, json!(until));
    let (_, log) = site.staff("GET", "/staff/log", None).await;
    assert!(log.to_string().contains("\"account_suspend\""), "{log}");

    let (_, bundle) = site.setup.export(&site.author).await;
    let bundle = String::from_utf8_lossy(&bundle.unwrap_or_default()).into_owned();
    assert!(bundle.contains("\"suspension\""), "{bundle}");
}

/// The hub checks the signatures of a post and a comment before the
/// decision, and both wait for the hub key configuration until after it.
#[sqlx::test(migrations = false)]
async fn a_publication_under_way_fails_after_the_decision(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let post = publish(&site.setup, &site.author, "A harmless post.").await;
    let comment = comments::comment(&site.author, &post, "A harmless comment.");
    let path = format!("/posts/{post}");
    let again = json!({"post": site.own(&path).await["post"]});
    let mut held = ok(pool.begin().await);
    let configuration = sqlx::query("SELECT 1 FROM directory.configuration FOR UPDATE");
    ok(configuration.execute(&mut *held).await);
    let decision = async {
        lock_waiters(&pool, 2).await;
        site.suspend(&pool, Some(DAY)).await;
        ok(held.commit().await);
    };
    let (posted, commented, ()) = tokio::join!(
        site.send(&site.author, "PUT", &path, &again),
        comments::send(&site.setup, &site.author, &comment),
        decision
    );
    posted.assert_problem(StatusCode::SERVICE_UNAVAILABLE);
    commented.assert_problem(StatusCode::SERVICE_UNAVAILABLE);
}

#[sqlx::test(migrations = false)]
async fn a_suspension_ends_at_its_time_or_with_the_decision(pool: PgPool) {
    let site = Site::start(pool).await;
    let until = site.setup.now().as_secs() + 7 * DAY;
    // The author deletes the reported post before the decision. It is kept
    // for its case, so they read why and can contest it.
    let (post, case_id) = site.warned().await;
    let path = format!("/posts/{post}");
    let deleted = site.setup.call(&site.author, "DELETE", &path).await;
    assert!(deleted.status.is_success(), "{:?}", deleted.body);
    let (_, decided) = site.remove(&case_id, Some(until)).await;
    assert_eq!(decided["withheld"], json!(true));
    assert_eq!(site.stated(&case_id, "suspended_until").await, json!(until));

    site.clock.set(until - 1);
    assert!(!site.follows().await);
    site.clock.set(until);
    assert!(site.follows().await);
    let (_, longer) = site.reported("The third call for violence.").await;
    let (status, _) = site.remove(&longer, Some(until + 30 * DAY)).await;
    assert_eq!(status, StatusCode::CREATED);
    assert!(!site.follows().await);
    site.reverse(&case_id).await;
    assert!(!site.follows().await);
    site.reverse(&longer).await;
    assert!(site.follows().await);
}

#[sqlx::test(migrations = false)]
async fn a_decision_taken_back_leaves_the_suspension_of_another(pool: PgPool) {
    let site = Site::start(pool).await;
    let until = site.setup.now().as_secs() + 7 * DAY;
    let (_, first) = site.warned().await;
    let (_, second) = site.reported("The third call for violence.").await;
    for case_id in [&first, &second] {
        site.remove(case_id, Some(until)).await;
    }
    for (case_id, follows) in [(&first, false), (&second, true)] {
        let path = format!("/moderation/cases/{case_id}/take-back");
        let reasons = json!({"reasons": "It is a poem."});
        let (status, answer) = site.staff("POST", &path, Some(reasons)).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
        assert_eq!(site.follows().await, follows);
    }
}

#[sqlx::test(migrations = false)]
async fn a_moderator_ends_one_suspension_early_and_its_author_reads_why(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let until = site.setup.now().as_secs() + 7 * DAY;
    let (_, first) = site.warned().await;
    let (_, second) = site.reported("The third call for violence.").await;
    let open = site.end(&first, "Too early.").await;
    assert_eq!(open.0, StatusCode::NOT_FOUND);
    for case_id in [&first, &second] {
        site.remove(case_id, Some(until)).await;
    }
    let (_, refused) = site.end(&first, " ").await;
    assert_eq!(refused["pointer"], "/reasons", "{refused}");

    let (status, decided) = site.end(&first, "The warning was wrong.").await;
    assert_eq!(status, StatusCode::CREATED, "{decided}");
    assert!(!site.follows().await, "the other suspension runs on");
    let again = site.end(&first, "The warning was wrong.").await;
    assert_eq!(again, (StatusCode::OK, decided.clone()));
    let (_, other) = site.end(&first, "Another reason.").await;
    assert_eq!(other["code"], "suspension_not_running", "{other}");
    assert_eq!(site.end(&second, "Enough.").await.0, StatusCode::CREATED);
    assert!(site.follows().await);

    // The decision stands, and with it the removal as a warning.
    let end = &decided["suspension_end"];
    assert_eq!(end["reasons"], "The warning was wrong.");
    assert_eq!(&site.stated(&first, "suspension_end").await, end);
    assert_eq!(site.stated(&first, "suspended_until").await, json!(until));
    site.pass(1).await;
    let (_, later) = site.reported("The fourth call for violence.").await;
    let record = site.record(&later).await;
    assert_ne!(record["after_illegal"], Value::Null, "{record}");
    assert_eq!(record["after_suspension"], Value::Null, "{record}");

    // Told once for each, in the list and in the log.
    let state = ws_app::handler_state(pool.clone());
    let worker = Dispatcher::new(state, &ok(ws_app::registry()), DispatcherConfig::default());
    ok(ok(worker).run_until_idle().await);
    let told = site.own("/notifications/mine").await;
    let (_, log) = site.staff("GET", "/staff/log", None).await;
    let cases = |list: &Value, name: &str, of: &str, case: &str| -> BTreeSet<String> {
        let found = list.as_array().into_iter().flatten();
        let found = found.filter(|entry| entry.pointer(name) == Some(&json!(of)));
        found.map(|entry| text_of(&entry[case])).collect()
    };
    let both = BTreeSet::from([first.clone(), second.clone()]);
    let entries = cases(&log["entries"], "/action", "suspension_end", "resource");
    assert_eq!(entries, both, "{log}");
    for case_id in &both {
        let about = json!({"kind": "suspension_ended", "case_id": case_id}).to_string();
        assert_eq!(told.to_string().matches(&about).count(), 1, "{told}");
    }
}

#[sqlx::test(migrations = false)]
async fn a_suspension_that_does_not_run_and_a_closed_account_stay_as_they_are(pool: PgPool) {
    let site = Site::start(pool).await;
    let until = site.setup.now().as_secs() + 7 * DAY;
    let refused = async |case_id: &str, why: &str| {
        let (_, refused) = site.end(case_id, "The warning was wrong.").await;
        assert_eq!(
            refused["code"], "suspension_not_running",
            "{why}: {refused}"
        );
        assert_eq!(site.stated(case_id, "suspension_end").await, Value::Null);
    };
    let (_, first) = site.warned().await;
    let (_, second) = site.reported("The third call for violence.").await;
    let (_, third) = site.reported("The fourth call for violence.").await;
    site.remove(&first, Some(until)).await;
    site.reverse(&first).await;
    refused(&first, "reversed").await;
    site.remove(&second, Some(until)).await;
    site.close(&third, "grave").await;
    refused(&second, "of a closed account").await;
    refused(&third, "a closing").await;
    assert!(!site.follows().await);
    site.reverse(&third).await;
    site.clock.set(until);
    refused(&second, "over").await;
}

/// The author is an admin of a group of the reporter and invited to another.
#[sqlx::test(migrations = false)]
async fn a_suspended_admin_takes_back_only_what_is_their_own(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let Site {
        author,
        reporter,
        setup,
        ..
    } = &site;
    let (one, two) = (setup.device().await, setup.device().await);
    let post = async |by: &Device, path: &str, body: Value| {
        let reply = site.send(by, "POST", path, &body).await;
        format!("{path}/{}", text_of(&reply.json()["id"]))
    };
    let new = |key: &str| json!({"name": "A", "creation_key": key.repeat(16)});
    let admin = |whom: &Device| json!({"account": id(whom), "role": "admin"});
    let mut removals = Vec::new();
    for module in ["/organisations", "/projects"] {
        let joined = async |key: &str| {
            let group = post(reporter, module, new(key)).await;
            let invited = post(reporter, &format!("{group}/invitations"), admin(author)).await;
            let reply = setup.call(author, "POST", &(invited + "/accept")).await;
            assert!(reply.status.is_success(), "{:?}", reply.body);
            group
        };
        let group = joined("11").await;
        let open = format!("{group}/invitations");
        let other = post(reporter, module, new("22")).await + "/invitations";
        removals.extend([
            ("DELETE", format!("{group}/members/{}", id(reporter)), 403),
            ("DELETE", post(reporter, &open, admin(&one)).await, 403),
            ("DELETE", post(author, &open, admin(&two)).await, 204),
            ("DELETE", post(reporter, &other, admin(author)).await, 204),
            ("DELETE", format!("{group}/members/{}", id(author)), 204),
            ("POST", joined("33").await + "/leave", 204),
        ]);
    }
    let membership = post(author, "/organisations", new("55")).await + "/membership";
    let own = post(author, "/projects", new("44")).await + "/publication";
    removals.extend([("PUT", own.clone(), 403), ("DELETE", own, 200)]);
    site.suspend(&pool, Some(DAY)).await;
    for (method, path, status) in removals {
        let reply = setup.call(author, method, &path).await;
        assert_eq!(reply.status, status, "{path}: {:?}", reply.body);
        assert!(status != 403 || reply.json()["code"] == "account_suspended");
    }
    for (hidden, status) in [(true, 200), (false, 403)] {
        let body = json!({"hidden": hidden});
        let reply = site.send(author, "PUT", &membership, &body).await;
        assert_eq!(reply.status, status, "{hidden}: {:?}", reply.body);
    }
}

#[sqlx::test(migrations = false)]
async fn an_account_closes_after_a_suspension_or_as_grave_until_its_complaint_is_upheld(
    pool: PgPool,
) {
    let site = Site::start(pool.clone()).await;
    let until = site.setup.now().as_secs() + 7 * DAY;
    let (_, second) = site.warned().await;
    let unsuspended = async |case_id: &str, step: &str| {
        let (_, refused) = site.close(case_id, "after_suspension").await;
        assert_eq!(refused["code"], "no_prior_suspension", "{step}: {refused}");
    };
    unsuspended(&second, "a warning alone").await;
    for wrong in [
        json!({"close_account": "grave", "suspend_until": until}),
        json!({"close_account": "grave", "ground": "guideline", "law": null, "rule": "hate"}),
    ] {
        let (_, refused) = site.sanction(&second, wrong).await;
        assert_eq!(refused["pointer"], "/close_account", "{refused}");
    }
    let old = publish(&site.setup, &site.author, "From before the suspension.").await;
    let suspended = site.remove(&second, Some(until)).await;
    assert_eq!(suspended.0, StatusCode::CREATED);
    site.clock.set(until);
    let (_, third) = site.reported("The third call for violence.").await;
    let (_, fourth) = site.reported("The fourth call for violence.").await;
    let old = site.report(json!({"post_id": old})).await;
    unsuspended(&old, "content from before the suspension").await;

    let (status, decided) = site.close(&third, "after_suspension").await;
    assert_eq!(status, StatusCode::CREATED, "{decided}");
    assert_eq!(decided["account_closed"], "after_suspension");
    site.clock.set(until + 200 * DAY);
    assert!(!site.follows().await);
    site.reverse(&third).await;
    assert!(site.follows().await);

    site.reverse(&second).await;
    unsuspended(&fourth, "a reversed suspension").await;
    assert_eq!(site.close(&fourth, "grave").await.0, StatusCode::CREATED);
    assert!(!site.follows().await);

    // The person reads that it is closed and why, and the log says it too.
    let state = ws_app::handler_state(pool.clone());
    let worker = Dispatcher::new(state, &ok(ws_app::registry()), DispatcherConfig::default());
    ok(ok(worker).run_until_idle().await);
    let told = site.own("/notifications/mine").await;
    let about = json!({"kind": "account_closed", "case_id": fourth});
    assert!(told.to_string().contains(&about.to_string()), "{told}");
    assert_eq!(site.stated(&fourth, "account_closed").await, "grave");
    let (_, log) = site.staff("GET", "/staff/log", None).await;
    let entries = log["entries"].as_array().into_iter().flatten();
    let closings: BTreeSet<_> = entries
        .filter_map(|entry| Some((entry["action"].as_str()?, entry["resource"].as_str()?)))
        .filter(|(action, _)| action.starts_with("account_close"))
        .collect();
    let expected = [
        ("account_close", third.as_str()),
        ("account_close_grave", fourth.as_str()),
    ];
    assert_eq!(closings, BTreeSet::from(expected));
}

/// The reversal took its complaint and waits for the staff log when the
/// closing looks for the earlier suspension.
#[sqlx::test(migrations = false)]
async fn a_closing_does_not_rest_on_a_suspension_whose_reversal_is_under_way(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let until = site.setup.now().as_secs() + 7 * DAY;
    let (_, second) = site.warned().await;
    assert_eq!(
        site.remove(&second, Some(until)).await.0,
        StatusCode::CREATED
    );
    site.clock.set(until);
    let (_, third) = site.reported("The third call for violence.").await;
    let closing = site.close(&third, "after_suspension");
    let ((), (_, refused)) =
        while_under_way(&pool, "staff.log", site.reverse(&second), closing).await;
    assert_eq!(refused["code"], "no_prior_suspension", "{refused}");
}

/// The reversal lifted the suspension and waits for the staff log when the
/// moderator ends it.
#[sqlx::test(migrations = false)]
async fn a_suspension_whose_reversal_is_under_way_is_not_ended_too(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let until = site.setup.now().as_secs() + 7 * DAY;
    let (_, second) = site.warned().await;
    site.remove(&second, Some(until)).await;
    let end = site.end(&second, "The warning was wrong.");
    let ((), (_, refused)) = while_under_way(&pool, "staff.log", site.reverse(&second), end).await;
    assert_eq!(refused["code"], "suspension_not_running", "{refused}");
}

#[sqlx::test(migrations = false)]
async fn an_end_and_a_closing_see_what_the_other_did_while_they_waited(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let until = site.setup.now().as_secs() + 7 * DAY;
    let (_, second) = site.warned().await;
    let (_, third) = site.reported("The third call for violence.").await;
    let (_, fourth) = site.reported("The fourth call for violence.").await;
    site.remove(&second, Some(until)).await;
    // As if the third had been sent while this decision waited for a lock.
    let earlier = "UPDATE moderation.decisions SET decided_at = decided_at - 60";
    ok(sqlx::query(earlier).execute(&pool).await);
    let end = site.end(&second, "The warning was wrong.");
    let closing = site.close(&third, "after_suspension");
    let (ended, (_, refused)) = while_under_way(&pool, "staff.log", end, closing).await;
    assert_eq!(ended.0, StatusCode::CREATED, "{}", ended.1);
    assert_eq!(refused["code"], "no_prior_suspension", "{refused}");

    site.remove(&third, Some(until)).await;
    let closing = site.close(&fourth, "grave");
    let end = site.end(&third, "The warning was wrong.");
    let (closed, (_, refused)) = while_under_way(&pool, "staff.log", closing, end).await;
    assert_eq!(closed.0, StatusCode::CREATED, "{}", closed.1);
    assert_eq!(refused["code"], "suspension_not_running", "{refused}");
}

/// The end waits for the outbox when the deletion begins.
#[sqlx::test(migrations = false)]
async fn an_end_and_the_deletion_of_the_account_do_not_block_each_other(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let until = site.setup.now().as_secs() + 7 * DAY;
    let (_, second) = site.warned().await;
    site.remove(&second, Some(until)).await;
    let end = site.end(&second, "The warning was wrong.");
    let deletion = async {
        // Whoever moves the hub clock on locks it.
        let back = "UPDATE identity.clock SET value = value - 60";
        ok(sqlx::query(back).execute(&pool).await);
        site.setup.send(site.setup.deletion(&site.author)).await
    };
    let (ended, deleted) = while_under_way(&pool, "ws_core.events", end, deletion).await;
    assert_eq!(ended.0, StatusCode::CREATED, "{}", ended.1);
    assert_eq!(deleted.status, StatusCode::ACCEPTED, "{:?}", deleted.body);
}

/// Fails also when a new signed route is open to a closed account.
#[sqlx::test(migrations = false)]
async fn a_closed_account_reaches_only_what_it_reads_contests_and_leaves_with(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let post = publish(&site.setup, &site.author, "A harmless post.").await;
    let account = id(&site.author);
    site.suspend(&pool, None).await;
    let doc = ok(ws_api::openapi(&ok(ws_app::registry())));
    let mut open = BTreeSet::new();
    for (path, item) in &doc.paths.paths {
        for (method, operation) in ws_core::operations(item) {
            let staff = ws_core::operation_class(operation) == Ok(Some(ws_core::LimitClass::Staff));
            let security = operation.security.as_ref();
            let unsigned = SecurityRequirement::default();
            if staff || security.is_none_or(|all| all.contains(&unsigned)) {
                continue;
            }
            let target: String = path
                .split_inclusive('/')
                .map(|part| match part.strip_prefix('{') {
                    Some(name) => {
                        let value = if name.starts_with("account") {
                            &account
                        } else {
                            &post
                        };
                        value.clone() + if name.ends_with('/') { "/" } else { "" }
                    }
                    None => part.to_owned(),
                })
                .collect();
            let reply = site.setup.call(&site.author, method, &target).await;
            let code = serde_json::from_slice::<Value>(&reply.body).unwrap_or_default();
            if code["code"] != "account_closed" {
                open.insert(format!("{method} {path}"));
            }
        }
    }
    let expected = [
        "DELETE /identity/accounts/{account}/recovery",
        "GET /comments/withheld/{comment_id}",
        "GET /identity/accounts/{account}/keys",
        "GET /identity/accounts/{account}/recovery",
        // It hears of a new device and of its deletion by email, as others do.
        "GET /identity/email",
        "GET /identity/openers",
        "GET /moderation/disclosures",
        "GET /moderation/held",
        "GET /moderation/reports",
        "GET /moderation/statements",
        "GET /notifications/mine",
        "GET /posts/withheld/{post_id}",
        "GET /profiles/me",
        // These two check the keys of a new account or device by themselves.
        "POST /identity/accounts",
        "POST /identity/accounts/{account}/certificates",
        "POST /identity/accounts/{account}/deletion",
        "POST /identity/accounts/{account}/export",
        "POST /identity/accounts/{account}/recovery/codes",
        "POST /identity/accounts/{account}/recovery/finish",
        "POST /identity/accounts/{account}/revocations",
        "POST /identity/accounts/{account}/root-key-changes",
        "POST /identity/email/codes",
        "POST /moderation/complaints",
        "POST /projects/{id}/leave",
        // Whoever lost every device comes back, to contest the decision.
        "PUT /identity/accounts/{account}/recovery",
        "PUT /identity/email",
    ];
    assert_eq!(open, BTreeSet::from(expected.map(str::to_owned)));
    let (reply, bundle) = site.setup.export(&site.author).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    let bundle = String::from_utf8_lossy(&bundle.unwrap_or_default()).into_owned();
    assert!(bundle.contains("\"ends_at\":null"), "{bundle}");
    let deleted = site.setup.send(site.setup.deletion(&site.author)).await;
    assert_eq!(deleted.status, StatusCode::ACCEPTED, "{:?}", deleted.body);
}
