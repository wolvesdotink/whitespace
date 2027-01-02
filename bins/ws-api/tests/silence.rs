//! An order of an authority that forbids to tell the person of it
//! (docs/decisions/0009-orders-of-authorities.md, section 4), on a hub with
//! every module: no read, export or answer says that content was removed until
//! the silence is over. Then each of the reads that tell of a removal does.

use crate::common;

use std::collections::{BTreeMap, BTreeSet};

use axum::http::{HeaderValue, StatusCode};
use common::comments::{comment, comment_id, publish, review, send};
use common::devices::{Device, hex, request};
use common::organisations::{b64, key_id, open_voices, path, tell, with_account};
use common::payments::take_payments;
use common::reports::{Site, id, text};
use common::storage::{TempDir, set_picture};
use common::{images, stories};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_api::config::RateLimits;
use ws_api::hosted::Hosted;
use ws_protocol::ContentId;
use ws_protocol::post::{Block, Post, TextBlock};
use ws_protocol::story::StoryContent;

/// What nobody has the id of.
const NONE: &str = "00000000000000000000000000000000";

/// The reads that no longer give what was removed, as if it had never been
/// there. Every other one answers as before the decision.
const GONE: &[&str] = &[
    "/collaborations/reach/{account}",
    "/comments/by-post/{post_id}",
    "/comments/by-post/{post_id}/hidden",
    "/comments/by-post/{post_id}/in-project",
    // With a device, what that published.
    "/comments/mine",
    "/comments/{comment_id}",
    "/media/member-pictures/{page}/{content_id}",
    "/media/pictures/{page}/{content_id}",
    // That somebody wrote the comment.
    "/notifications/mine",
    "/organisations/of/{account}",
    "/organisations/search",
    "/organisations/{id}",
    "/organisations/{id}/page",
    "/organisations/{id}/shown-members",
    // What others see of the goal.
    "/payments/goal",
    "/payments/goals/{recipient}",
    "/payments/projects/{id}/goal",
    "/posts/by-account/{account}",
    "/posts/by-topic/{topic}",
    "/posts/explore",
    "/posts/own",
    "/posts/search",
    "/posts/{post_id}",
    "/posts/{post_id}/in-project",
    "/profiles/by-account",
    "/profiles/by-account/{account}",
    "/profiles/me",
    "/profiles/search",
    "/profiles/{handle}",
    "/projects/search",
    // Its members read that it is not public.
    "/projects/{id}",
    "/projects/{id}/members",
    "/social/post-likes/{post_id}/likers",
    "/social/story-likes/{story_id}/likers",
    "/stories/by-account/{account}",
    "/stories/by-device/{device}",
    "/stories/by-project/{project}",
];

/// The reads that tell the author or a reporter of a removal once its silence
/// is over.
const TELL: &[&str] = &[
    "/comments/withheld/{comment_id}",
    "/moderation/reports",
    "/moderation/statements",
    "/notifications/mine",
    "/organisations/{id}",
    "/payments/goal",
    "/posts/withheld/{post_id}",
    "/profiles/me",
    "/projects/{id}",
    "/stories/{story_id}/publisher",
];

/// What was asked, by its operation and by whom, and the answer.
type Answers = BTreeMap<(String, String), String>;

/// The answers of `now` that differ from those of `then`, by their operation.
fn changed<'a>(then: &Answers, now: &'a Answers) -> BTreeMap<&'a str, Vec<&'a str>> {
    let mut changed = BTreeMap::<_, Vec<_>>::new();
    for (key, answer) in now {
        if then[key] != *answer {
            changed.entry(&*key.0).or_default().push(&**answer);
        }
    }
    changed
}

/// An owner with a post, a comment, a story and a profile, and an organisation
/// and a project of theirs, each reported with and without an account. The post
/// had a report before, which a moderator called unfounded.
struct Hub {
    site: Site,
    _storage: (Hosted, TempDir),
    org: Device,
    project: String,
    /// The posts of the owner, of their organisation and of the reporter.
    posts: [String; 3],
    comment: Vec<u8>,
    story: Vec<u8>,
    /// The ids of the stories of the owner, of their organisation and in their
    /// project, and of the post of the organisation, each with that of another one of the same page
    /// and the same report, which nobody removes.
    twins: [[String; 2]; 4],
    /// What a report and an order name.
    named: Vec<Value>,
    cases: Vec<String>,
}

fn profile() -> Value {
    json!({"handle": "fern.a", "display_name": "Fern", "bio": "I sell moss."})
}

fn picture() -> Vec<u8> {
    images::jpeg(64, 64, 0)
}

async fn run(pool: &PgPool, sql: &str) {
    let done = sqlx::query(sqlx::AssertSqlSafe(sql)).execute(pool).await;
    done.unwrap_or_else(|err| panic!("{err}: {sql}"));
}

impl Hub {
    async fn start(pool: &PgPool) -> Self {
        let (mut site, hosted, dir) = Site::start_hosted(pool).await;
        take_payments(&mut site.setup);
        open_voices(&mut site.setup, RateLimits::off());
        let (setup, owner) = (&site.setup, &site.owner);
        let made = tell(setup, owner, "PUT", "/profiles/me", &profile()).await;
        assert_eq!(made.status, StatusCode::CREATED, "{:?}", made.body);
        let receives = format!(
            "INSERT INTO payments.payees (account, stated_at, words, country, state) \
             VALUES ('\\x{}', 1, 1, 'DE', 'enabled')",
            id(owner)
        );
        run(pool, &receives).await;
        let goal = json!({"id": id(owner), "amount": 10_000, "words": "A boat", "public": true});
        let goal = json!({"goal": goal, "total_public": true});
        let set = tell(setup, owner, "PUT", "/payments/goal", &goal).await;
        assert_eq!(set.status, StatusCode::OK, "{:?}", set.body);
        let org = with_account(&site).await;
        let receives = receives.replace(&id(owner), &id(&org));
        let receives = receives.replace("state)", "state, organisation)");
        run(pool, &receives.replace("'enabled')", "'enabled', true)")).await;
        let goal = json!({"id": id(&org), "amount": 10_000, "words": "A bog", "public": true});
        let goal = json!({"goal": goal, "total_public": true});
        let of_org = format!("/payments/goal?organisation={}", id(&org));
        let set = tell(setup, owner, "PUT", &of_org, &goal).await;
        assert_eq!(set.status, StatusCode::OK, "{:?}", set.body);
        let notice = json!({"entity": "Moss UG", "address": "1 Example Street",
                            "contact": "office@example.org"});
        let notice_of = format!("{}/legal-notice", path(&org));
        let set = tell(setup, owner, "PUT", &notice_of, &notice).await;
        assert_eq!(set.status, StatusCode::OK, "{:?}", set.body);
        let body = json!({"name": "Moss Film", "creation_key": "02".repeat(16)});
        let made = tell(setup, owner, "POST", "/projects", &body).await;
        let project = text(&made.json()["id"]);
        run(pool, "UPDATE projects.projects SET public_at = now()").await;
        let goal = json!({"id": project, "amount": 10_000, "words": "A mural", "public": true});
        let goal = json!({"goal": goal, "total_public": true});
        let of_project = format!("/payments/projects/{project}/goal");
        let set = tell(setup, owner, "PUT", &of_project, &goal).await;
        assert_eq!(set.status, StatusCode::OK, "{:?}", set.body);
        // The organisation is in it, and its fund has words of the owner.
        let place = format!(
            "INSERT INTO projects.members (project, member_kind, member, role) \
             VALUES ('\\x{project}', 1, '\\x{}', 1)",
            id(&org)
        );
        run(pool, &place).await;
        let of_fund = format!("/projects/{project}/fund");
        let fund = json!({"purpose": "Paint and brushes.", "replaces": ""});
        let said = tell(setup, owner, "PUT", &of_fund, &fund).await;
        assert_eq!(said.status, StatusCode::OK, "{:?}", said.body);
        let entry = json!({"spent_on": "2026-01-01", "amount": 100, "words": "A brush"});
        let entry_of = format!("{of_fund}/entries/{}", "03".repeat(16));
        let said = tell(setup, owner, "PUT", &entry_of, &entry).await;
        assert_eq!(said.status, StatusCode::OK, "{:?}", said.body);
        for page in [id(owner), id(&org), project.clone()] {
            let set = set_picture(setup, owner, &page, &picture()).await;
            assert_eq!(set.status, StatusCode::OK, "{:?}", set.body);
        }
        let posts = [
            publish(setup, owner, "Moss.").await,
            post_of_org(&site, &org, "Moss to sell.").await,
            publish(setup, &site.reporter, "Fern.").await,
        ];
        let topic = format!("/posts/{}/topic", posts[0]);
        let set = tell(setup, owner, "PUT", &topic, &json!({"topic": "nature"})).await;
        assert_eq!(set.status, StatusCode::NO_CONTENT);
        let comment = comment(owner, &posts[2], "And moss.");
        send(setup, owner, &comment).await;
        assert_eq!(review(setup).await.decided, 1);
        let mut told = Vec::new();
        let in_project = json!({ "project": project });
        for (by, beside, words) in [
            (owner, json!({}), "At the lake."),
            (owner, json!({}), "In the bog."),
            (&org, json!({}), "At the lake."),
            (&org, json!({}), "In the bog."),
            (owner, in_project.clone(), "At the pond."),
            (owner, in_project, "On the moor."),
        ] {
            let words = TextBlock::new(words).unwrap_or_else(|err| panic!("{err}"));
            let story = stories::signed(by, setup.now().as_secs(), StoryContent::Text(words));
            let put = stories::put_with(setup, owner, &story, beside).await;
            assert_eq!(put.status, StatusCode::CREATED, "{:?}", put.body);
            told.push(story);
        }
        let ids = |at: usize| [0, 1].map(|other| stories::id(&told[at + other]));
        let other = post_of_org(&site, &org, "A bog to let.").await;
        let twins = [ids(0), ids(2), ids(4), [posts[1].clone(), other]];
        let story = told.swap_remove(0);
        let named = vec![
            json!({"post_id": posts[0]}),
            json!({"post_id": posts[1]}),
            json!({"post_id": posts[2], "comment_id": comment_id(&comment)}),
            json!({"story_id": twins[0][0]}),
            json!({"story_id": twins[1][0]}),
            json!({"story_id": twins[2][0]}),
            json!({"account": id(owner)}),
            json!({"organisation_id": id(&org)}),
            json!({"project_id": project}),
        ];
        let mut hub = Self {
            site,
            _storage: (hosted, dir),
            org,
            project,
            posts,
            comment,
            story,
            twins,
            named,
            cases: Vec::new(),
        };
        let [(_, report), _] = hub.report(0).await;
        let cases = hub.site.staff("GET", "/moderation/cases", None).await;
        let unfounded = json!({"outcome": "no_action", "explanation": "It is about moss.",
            "unfounded": {text(&report["report_id"]): "counted"}});
        let case_id = text(&cases["cases"][0]["case_id"]);
        hub.site.decide(&case_id, unfounded).await;
        for at in 0..hub.named.len() {
            hub.report(at).await;
        }
        let cases = hub.site.staff("GET", "/moderation/cases", None).await;
        let cases = cases["cases"].as_array().into_iter().flatten();
        hub.cases = cases.map(|case| text(&case["case_id"])).collect();
        assert_eq!(hub.cases.len(), hub.named.len());
        for (at, [_, other]) in hub.twins.iter().enumerate() {
            let named = json!({["story_id", "post_id"][at / 3]: other});
            let report = hub.site.report_of(&hub.site.reporter, named).await;
            assert_eq!(report.status, StatusCode::CREATED, "{:?}", report.body);
        }
        hub
    }

    fn stories(&self) -> &[[String; 2]] {
        &self.twins[..3]
    }

    /// Reports what is named at `at` with and without an account. Returns the
    /// answers.
    async fn report(&self, at: usize) -> [(StatusCode, Value); 2] {
        let named = self.named[at].clone();
        let signed = self.site.report_of(&self.site.reporter, named).await;
        let mut open = json!({"category": "harassment", "ground": "guideline",
            "explanation": "It mocks me.", "request_id": format!("{at:02}").repeat(32)});
        for (key, value) in self.named[at].as_object().into_iter().flatten() {
            open[key] = value.clone();
        }
        let open = request("POST", "/moderation/open-reports", open.to_string(), None);
        let open = self.site.setup.send(open).await;
        [(signed.status, signed.json()), (open.status, open.json())]
    }

    /// What `parameter` of `path` can name here, and fails for one it does not
    /// know: a new read names what this test removes, or [`NONE`] if it cannot.
    fn names(&self, path: &str, parameter: &str) -> Vec<String> {
        let (owner, org) = (id(&self.site.owner), id(&self.org));
        let one = |name: &str| vec![name.to_owned()];
        match parameter {
            "account" | "recipient" | "page" => vec![owner, org, self.project.clone()],
            "handle" => one("fern.a"),
            "post_id" | "post_ids" => [&self.posts[..], &self.twins[3][1..]].concat(),
            "comment_id" => vec![comment_id(&self.comment)],
            "story_id" => self.stories().concat(),
            "device" => one(&hex(key_id(&self.site.owner).as_bytes())),
            "post_or_story_id" | "ids" => [&self.posts[..1], &self.stories().concat()[..]].concat(),
            "project" => vec![self.project.clone()],
            "content_id" | "object_id" => vec![ContentId::of(&picture()).to_text()],
            "case_id" => self.cases.clone(),
            "id" if path.starts_with("/organisations/") => vec![org],
            "id" if path.contains("/projects/") => vec![self.project.clone()],
            "id" if ["/collaborations/", "/payments/", "/posts/collections/"]
                .iter()
                .any(|other| path.starts_with(other)) =>
            {
                one(NONE)
            }
            "q" => vec!["fern".to_owned(), "moss".to_owned()],
            "topic" => one("nature"),
            "area" => one("de"),
            "month" => one("2026-01"),
            "year" => one("2026"),
            "document" => one("terms"),
            "language" => one("en"),
            "media_type" => one("1"),
            "after" | "number" => one("0"),
            "device_key_id" | "draft" | "key_id" | "manifest_id" | "message_id" | "name"
            | "provider_id" => one(NONE),
            _ => panic!("the read {path} takes the unknown {parameter}"),
        }
    }

    /// Every `GET` of the API with what its parameters can name, signed by the
    /// owner, by the reporter, and by the owner for their organisation where
    /// it can be read for one: what was asked, by its operation.
    async fn walk(&self) -> Answers {
        let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
        let doc = ws_api::openapi(&registry).unwrap_or_else(|err| panic!("{err}"));
        let doc = serde_json::to_value(doc).unwrap_or_else(|err| panic!("{err}"));
        let of_org = format!("organisation={}", id(&self.org));
        let (owner, reporter) = (&self.site.owner, &self.site.reporter);
        let passes = [self.pass(owner).await, self.pass(reporter).await];
        let mut answers = BTreeMap::new();
        for (path, item) in doc["paths"].as_object().into_iter().flatten() {
            let Some(operation) = item.get("get") else {
                continue;
            };
            let mut targets = vec![(path.clone(), String::new())];
            let mut organised = Some(false);
            let parameters = operation["parameters"].as_array().into_iter().flatten();
            for parameter in parameters {
                let (name, required) = (text(&parameter["name"]), parameter["required"] == true);
                let in_path = parameter["in"] == "path";
                if name == "organisation" {
                    organised = (!required).then_some(true);
                } else if in_path || required || name == "device" {
                    let names = self.names(path, &name);
                    let fill = |(path, query): &(String, String), value: &String| {
                        if in_path {
                            (path.replace(&format!("{{{name}}}"), value), query.clone())
                        } else {
                            (path.clone(), format!("{query}{name}={value}&"))
                        }
                    };
                    let named = targets
                        .iter()
                        .flat_map(|target| names.iter().map(move |value| fill(target, value)));
                    let named: Vec<_> = named.collect();
                    if in_path || required {
                        targets.clear();
                    }
                    targets.extend(named);
                }
            }
            for (path_named, query) in targets {
                let plain = format!("{path_named}?{query}");
                let plain = plain.trim_end_matches(['?', '&']).to_owned();
                let named = format!("{path_named}?{query}{of_org}");
                let mut asked = Vec::new();
                if organised.is_some() {
                    asked.extend([
                        ("owner", owner, plain.clone()),
                        ("reporter", reporter, plain),
                    ]);
                }
                if organised != Some(false) {
                    asked.push(("owner", owner, named));
                }
                for (who, by, target) in asked {
                    let pass = &passes[usize::from(who == "reporter")];
                    let mut answer = self.read(by, &target, pass).await;
                    if path == "/identity/reading-pass" {
                        // Everybody gets the same one, and a new one each full hour.
                        answer.truncate("200".len());
                    }
                    answers.insert((path.clone(), format!("{who} {target}")), answer);
                }
            }
        }
        answers
    }

    async fn pass(&self, by: &Device) -> HeaderValue {
        let pass = self.site.own(by, "/identity/reading-pass").await;
        let pass = text(&pass["pass"]).parse();
        pass.unwrap_or_else(|err| panic!("{err}"))
    }

    /// What `by` reads at `target`, with a reading pass.
    async fn read(&self, by: &Device, target: &str, pass: &HeaderValue) -> String {
        let setup = &self.site.setup;
        let mut request = setup.signed(by, "GET", target, "");
        let headers = request.headers_mut();
        headers.insert(ws_core::READING_PASS_HEADER, pass.clone());
        let answer = setup.send(request).await;
        let body = String::from_utf8_lossy(&answer.body);
        format!("{} {body}", answer.status)
    }

    /// A day later: every story ended, and the hub's rounds ran.
    async fn next_day(&self) {
        let pool = self.site.setup.state.pool();
        let day = "UPDATE stories.stories SET published_at = published_at - 86400";
        run(pool, day).await;
        let state = &self.site.setup.state;
        let ended = ws_stories::remove_ended_now(state).await;
        ended.unwrap_or_else(|err| panic!("{err}"));
        let round = ws_moderation::clear_contacts_now(state).await;
        round.unwrap_or_else(|err| panic!("{err}"));
        self.site.run_outbox().await;
    }

    /// Whether `text` names a case.
    fn tells(&self, text: &str) -> bool {
        self.cases.iter().any(|case_id| text.contains(case_id))
    }

    /// What the owner, their organisation and the reporter do again, and what
    /// the hub answers.
    async fn again(&self) -> Vec<(String, String)> {
        let (setup, owner) = (&self.site.setup, &self.site.owner);
        let mut answers = Vec::new();
        for at in 0..self.named.len() {
            let [signed, open] = self.report(at).await;
            let code = json!({"code": open.1["code"]}).to_string();
            let state = request("POST", "/moderation/open-reports/state", code, None);
            let state = setup.send(state).await;
            answers.push(("report".to_owned(), signed.0, signed.1));
            answers.push(("open report".to_owned(), open.0, open.1));
            answers.push(("state".to_owned(), state.status, state.json()));
        }
        let comment = send(setup, owner, &self.comment).await;
        let story = stories::put(setup, owner, &self.story).await;
        let words = tell(setup, owner, "PUT", "/profiles/me", &profile()).await;
        // Whoever was told that only members read it hears that the project is
        // public, also while its page is down.
        let [_, other] = &self.twins[3];
        let pages = format!("/posts/{other}/pages?organisation={}", id(&self.org));
        let project = json!({"project": self.project, "members_only": true, "on_timeline": true, "organisation": null});
        let moved = tell(setup, owner, "PUT", &pages, &project).await;
        assert_eq!(moved.json()["code"], "project_public", "{:?}", moved.body);
        for (what, reply) in [
            ("comment", comment),
            ("story", story),
            ("profile", words),
            ("move", moved),
        ] {
            answers.push((what.to_owned(), reply.status, reply.json()));
        }
        for page in [id(owner), id(&self.org), self.project.clone()] {
            let set = set_picture(setup, owner, &page, &picture()).await;
            answers.push((format!("picture {page}"), set.status, set.json()));
        }
        let answers = answers.into_iter();
        answers
            .map(|(what, status, answer)| (what, format!("{status} {answer}")))
            .collect()
    }

    async fn exports(&self) -> [String; 3] {
        let site = &self.site;
        let (_, of_org) = site
            .setup
            .export_for(&site.owner, Some(self.org.account))
            .await;
        let exports = [
            site.export(&site.owner).await,
            String::from_utf8_lossy(&of_org.unwrap_or_default()).into_owned(),
            site.export(&site.reporter).await,
        ];
        // The time, and the requests that this test signed.
        let moves = ["\"type\":\"header\"", "\"type\":\"end\"", "replay_record"];
        exports.map(|export| {
            let lines = export.lines();
            let stays = |line: &&str| !moves.iter().any(|moving| line.contains(moving));
            lines.filter(stays).collect::<Vec<_>>().join("\n")
        })
    }
}

/// The kind of the record in a line of an export.
fn kind(line: &str) -> String {
    let line: Value = serde_json::from_str(line).unwrap_or_else(|err| panic!("{err}"));
    text(&line["kind"])
}

/// A post of the organisation `org` with `words`, which the owner publishes.
async fn post_of_org(site: &Site, org: &Device, words: &str) -> String {
    let words = TextBlock::new(words).unwrap_or_else(|err| panic!("{err}"));
    let post = Post::new(
        org.account,
        site.setup.now(),
        None,
        vec![Block::Text(words)],
    )
    .and_then(|post| post.sign(&org.key))
    .unwrap_or_else(|err| panic!("{err}"));
    let post_id = ContentId::of(post.as_bytes()).to_text();
    let body = json!({"post": b64(post.as_bytes())});
    let path = format!("/posts/{post_id}");
    let put = tell(&site.setup, &site.owner, "PUT", &path, &body).await;
    assert_eq!(put.status, StatusCode::CREATED, "{:?}", put.body);
    post_id
}

/// Fails also for a new read with a parameter that nobody told this test of.
#[sqlx::test(migrations = false)]
async fn no_read_tells_of_a_removal_that_an_authority_keeps_silent(pool: PgPool) {
    let hub = Hub::start(&pool).await;
    let site = &hub.site;
    let acts = hub.again().await;
    site.run_outbox().await;
    let (before, exports) = (hub.walk().await, hub.exports().await);

    let now = i64::try_from(site.setup.now().as_secs()).unwrap_or_default();
    let order = json!({"kind": "content", "authority": "Office of the Interior", "country": "DE",
        "cross_border": false, "reference": "AO-1", "legal_basis": "Section 95a",
        "received_at": now, "category": "hate", "territory": "Germany",
        "redress": "An action within a month"});
    let entered = json!({"order": order, "content": hub.named, "silent_until": now + 86_400 * 9});
    site.staff("POST", "/moderation/orders", Some(entered))
        .await;
    for case_id in &hub.cases {
        let mut removal = json!({"outcome": "removed", "ground": "illegal",
            "law": "Section 95a", "explanation": "It calls for violence."});
        let path = format!("/moderation/cases/{case_id}");
        if site.staff("GET", &path, None).await["content"]["kind"] == "profile" {
            removal["fields"] = json!(["handle", "display_name", "bio", "goal", "picture"]);
        }
        let decided = site.decide(case_id, removal).await;
        let view = (&decided["withheld"], &decided["silent"]);
        assert_eq!(view, (&json!(true), &json!(true)));
    }
    site.run_outbox().await;

    let silent = hub.walk().await;
    let gone = changed(&before, &silent);
    assert_eq!(gone.keys().copied().collect::<Vec<_>>(), GONE);
    for (operation, answer) in gone
        .into_iter()
        .flat_map(|(o, all)| all.into_iter().map(move |a| (o, a)))
    {
        let missing = ["not_found\"", "nothing_shown\""];
        let missing = missing.iter().any(|code| answer.contains(code));
        let missing = answer.starts_with("404") && missing;
        assert!(
            missing || answer.starts_with("200"),
            "{operation}: {answer}"
        );
        assert!(!hub.tells(answer), "{operation}: {answer}");
        // Its members do not read that everyone sees the page.
        if ["/organisations/{id}", "/projects/{id}"].contains(&operation) {
            let down = answer.starts_with("404") || answer.contains("\"page_down\":true");
            assert!(down, "{operation}: {answer}");
        }
    }
    for (then, now) in exports.iter().zip(hub.exports().await) {
        assert_eq!(*then, now);
    }

    // Who does the same again finds nothing unusual, and shows nothing again.
    let mut others = BTreeSet::new();
    for ((what, then), (_, now)) in acts.iter().zip(hub.again().await) {
        if *then != now {
            assert!(
                !hub.tells(&now) && !now.contains("_removed"),
                "{what}: {now}"
            );
            others.insert(what.as_str());
        }
    }
    // The picture is not in the profile, and nobody finds what they reported.
    assert_eq!(others, BTreeSet::from(["profile", "report"]));
    let links = json!({"links": ["https://example.org/"]});
    let saved = tell(&site.setup, &site.owner, "PUT", "/profiles/me", &links).await;
    assert_eq!(saved.status, StatusCode::OK, "{:?}", saved.body);
    let said = saved.json();
    let shown = (&said["bio"], &said["display_name"]);
    assert_eq!(shown, (&Value::Null, &json!("fern.a")));
    site.run_outbox().await;
    let later = hub.walk().await;
    for ((operation, asked), answer) in &later {
        assert!(!hub.tells(answer), "{asked}: {answer}");
        let key = (operation.clone(), asked.clone());
        assert!(
            asked.starts_with("owner") || silent[&key] == *answer,
            "{asked}: {answer}"
        );
    }

    // The stories ended and the owner deleted the posts of their organisation:
    // to who published them the removed ones are as the others.
    let [removed_post, other_post] = &hub.twins[3];
    for post in [removed_post, other_post] {
        let path = format!("/posts/{post}?organisation={}", id(&hub.org));
        let deleted = site.setup.call(&site.owner, "DELETE", &path).await;
        assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    }
    hub.next_day().await;
    let ended = hub.walk().await;
    for ((operation, asked), answer) in &ended {
        assert!(!hub.tells(answer), "{asked}: {answer}");
        let as_other = |text: &str| {
            let twins = hub.twins.iter();
            twins.fold(text.to_owned(), |text, [removed, other]| {
                text.replace(removed, other)
            })
        };
        let other = (operation.clone(), as_other(asked));
        assert_eq!(as_other(answer), as_other(&ended[&other]), "{asked}");
        if asked.starts_with("reporter") && !asked.contains("stories") {
            let then = &later[&(operation.clone(), asked.clone())];
            assert!(answer == then || then.contains(other_post), "{asked}");
        }
    }
    // The owner sets another picture and takes it away: the export has neither.
    let (setup, owner) = (&site.setup, &site.owner);
    let other = images::jpeg(64, 64, 1);
    let set = set_picture(setup, owner, &id(owner), &other).await;
    assert_eq!(set.status, StatusCode::OK, "{:?}", set.body);
    let path = format!("/media/pictures/{}", id(owner));
    let gone = setup.call(owner, "DELETE", &path).await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT);
    for export in &hub.exports().await[..2] {
        for twins in &hub.twins {
            let [removed, other] = twins.each_ref().map(|id| {
                let lines = export.lines().filter(|line| line.contains(id.as_str()));
                lines.map(kind).collect::<Vec<_>>()
            });
            assert_eq!(removed, other);
        }
        assert!(!export.contains("\"ended\":true"));
    }

    run(&pool, "UPDATE moderation.orders SET silent_until = 1").await;
    let round = ws_moderation::clear_contacts_now(&site.setup.state).await;
    round.unwrap_or_else(|err| panic!("{err}"));
    site.run_outbox().await;
    let now = hub.walk().await;
    let told = changed(&ended, &now);
    assert_eq!(told.keys().copied().collect::<Vec<_>>(), TELL);
    let reports = told["/moderation/reports"].iter();
    let mut lifted = reports.filter(|reports| reports.contains("\"lifted_at\":1"));
    assert!(lifted.next().is_some(), "{told:?}");
}
