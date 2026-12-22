//! Suspensions with the real moderation, identity, posts, notifications and
//! staff modules, behind the hub's middleware.

mod common;

use std::sync::Arc;

use axum::http::StatusCode;
use common::Reply;
use common::comments::{self, publish};
use common::devices::{Device, Setup, hex, now};
use common::hub::{certificates, settings};
use common::staff::{enrolled_owner, staff_call};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_api::config::Limits;
use ws_core::{AccountSuspension, Dispatcher, DispatcherConfig};
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_identity::{IdentityDirectory, ManualClock};
use ws_protocol::UnixTime;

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
        let mut setup = ok(Setup::start_manual(pool.clone(), clock.clone(), keys).await);
        // Every module's routes: only the identity module's own read the
        // real time, which the clock shows until a test sets it.
        let registry = ok(ws_app::registry());
        ok(registry.migrate(&pool).await);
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
        let body = json!({"post_id": post, "category": "hate", "ground": "guideline",
                          "explanation": "It calls for violence."});
        let path = "/moderation/reports";
        let reply = self.send(&self.reporter, "POST", path, &body).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
        let (_, cases) = self.staff("GET", "/moderation/cases", None).await;
        let mut cases = cases["cases"].as_array().into_iter().flatten();
        let case = cases.find(|case| case["content"]["post_id"] == *post);
        let case_id = text_of(&case.unwrap_or(&Value::Null)["case_id"]);
        (post, case_id)
    }

    /// Removes the content of the case as illegal with its media, and
    /// suspends its author until `until`, if given.
    async fn remove(&self, case_id: &str, until: Option<u64>) -> (StatusCode, Value) {
        let decision = json!({"outcome": "removed", "ground": "illegal", "law": "Section 130",
                              "explanation": "It calls for violence.", "delist_media": true,
                              "suspend_until": until});
        let path = format!("/moderation/cases/{case_id}/decision");
        self.staff("POST", &path, Some(decision)).await
    }

    /// Warns the author with a removal, then has a second post of theirs
    /// reported. Returns that post and its case.
    async fn warned(&self) -> (String, String) {
        let (_, warning) = self.reported("The first call for violence.").await;
        assert_eq!(self.remove(&warning, None).await.0, StatusCode::CREATED);
        self.reported("The second call for violence.").await
    }

    /// Contests the decision of `case_id` as the author, and reverses it.
    async fn reverse(&self, case_id: &str) {
        let body = json!({"case_id": case_id, "explanation": "I quoted a poem."});
        let path = "/moderation/complaints";
        let lodged = self.send(&self.author, "POST", path, &body).await;
        assert_eq!(lodged.status, StatusCode::CREATED, "{:?}", lodged.body);
        let id = text_of(&lodged.json()["complaint_id"]);
        let path = format!("/moderation/complaints/{id}/decision");
        let answer = json!({"outcome": "reversed", "reasons": "It is a poem."});
        let (status, answer) = self.staff("POST", &path, Some(answer)).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }

    /// Suspends the author without a decision.
    async fn suspend(&self, pool: &PgPool) {
        let identity = IdentityDirectory::with_clock(self.clock.clone());
        let until = UnixTime::from_secs(self.setup.now().as_secs() + DAY);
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
    let (_, first) = site.reported("The first call for violence.").await;
    let (_, waiting) = site.reported("One reported with it.").await;
    unwarned(&first, "no removal").await;
    let earlier = sqlx::query("UPDATE moderation.cases SET opened_at = opened_at - 60");
    ok(earlier.execute(&pool).await);
    assert_eq!(site.remove(&first, None).await.0, StatusCode::CREATED);
    unwarned(&waiting, "a removal after the case opened").await;
    let (_, later) = site.reported("Another call for violence.").await;
    site.reverse(&first).await;
    unwarned(&later, "a reversed removal").await;

    assert_eq!(site.remove(&waiting, None).await.0, StatusCode::CREATED);
    let (_, last) = site.reported("The last call for violence.").await;
    for outside in [start, start + DAY - 1, start + 185 * DAY] {
        let (_, refused) = site.remove(&last, Some(outside)).await;
        assert_eq!(refused["pointer"], "/suspend_until");
    }
    let guideline = json!({"outcome": "removed", "ground": "guideline", "rule": "hate",
                           "explanation": "Hateful.", "suspend_until": until});
    let path = format!("/moderation/cases/{last}/decision");
    let (_, refused) = site.staff("POST", &path, Some(guideline)).await;
    assert_eq!(refused["pointer"], "/suspend_until");
    assert!(site.follows().await);

    let (status, _) = site.remove(&last, Some(start + 184 * DAY)).await;
    assert_eq!(status, StatusCode::CREATED);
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
    ] {
        let reply = site.setup.call(&site.author, method, &path).await;
        assert_eq!(reply.status, status, "{method} {path}: {:?}", reply.body);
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
        let waiting = "SELECT count(*) FROM pg_stat_activity
                       WHERE datname = current_database() AND wait_event_type = 'Lock'";
        while ok(sqlx::query_scalar::<_, i64>(waiting).fetch_one(&pool).await) < 2 {
            tokio::task::yield_now().await;
        }
        site.suspend(&pool).await;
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
    // The author deletes the reported post before the decision. It still
    // suspends them, so they read why and can contest it.
    let (post, case_id) = site.warned().await;
    let path = format!("/posts/{post}");
    let deleted = site.setup.call(&site.author, "DELETE", &path).await;
    assert!(deleted.status.is_success(), "{:?}", deleted.body);
    let (_, decided) = site.remove(&case_id, Some(until)).await;
    assert_eq!(decided["withheld"], json!(false));
    assert_eq!(site.stated(&case_id, "suspended_until").await, json!(until));
    assert_eq!(site.stated(&case_id, "media_delisted").await, json!(false));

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
        let group = post(reporter, module, new("11")).await;
        let open = format!("{group}/invitations");
        let accept = post(reporter, &open, admin(author)).await + "/accept";
        setup.call(author, "POST", &accept).await;
        let other = post(reporter, module, new("22")).await + "/invitations";
        removals.extend([
            (format!("{group}/members/{}", id(reporter)), 403),
            (post(reporter, &open, admin(&one)).await, 403),
            (post(author, &open, admin(&two)).await, 204),
            (post(reporter, &other, admin(author)).await, 204),
            (format!("{group}/members/{}", id(author)), 204),
        ]);
    }
    site.suspend(&pool).await;
    for (path, status) in removals {
        let reply = setup.call(author, "DELETE", &path).await;
        assert_eq!(reply.status, status, "{path}: {:?}", reply.body);
        assert!(status == 204 || reply.json()["code"] == "account_suspended");
    }
}
