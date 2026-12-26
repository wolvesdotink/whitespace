//! Nobody learns about another account's comments beyond what the plan
//! allows: everyone sees the published comments of a post, in the same
//! answer, and only the writer sees a comment that is not published.
//!
//! The test builds two worlds that are the same from moss's side and
//! differ elsewhere. In both, moss, quill and fern have the same
//! published comments, and moss has the same comments waiting and sent
//! back. In the second world only, quill also has a comment waiting, one
//! sent back and one held, and has deleted one it never published; wren
//! has a comment held and one waiting under moss's own post. Moss is the
//! author of that post, and an author sees no comment under it that is
//! not published. In both worlds moss hid fern's comment under moss's
//! post, and wren published a comment under quill's post; in the first
//! world wren deleted it, in the second quill hid it, so a hidden comment
//! looks to everyone but its writer and the post's author like a deleted
//! one. The test asserts that the worlds differ in quill's and
//! wren's unpublished comments before it compares, so an edit of the
//! worlds cannot make them the same where they must differ.
//!
//! Then moss, and a caller without a signature, go through every route of
//! the module with the same requests, writes included, among them reads,
//! deletions and replacements of quill's and wren's comment ids and
//! quill's envelopes sent as moss. Every answer must be exactly the same in
//! both worlds: status, headers and body. The routes come from the
//! module's API description, and the test fails if the module has a route
//! the script does not call. axum answers `HEAD` through the handler of
//! `GET`, so the script sends every `GET` as `HEAD` too.
//!
//! What a stranger learns from paging: a cursor holds the position of the
//! last comment of its page, and positions count every comment ever
//! published under the post, deleted ones included. So a reader learns
//! how many comments the post had published up to that point, never how
//! many wait or were sent back. The worlds therefore keep the published
//! history the same.

use crate::common;

use std::collections::BTreeSet;

use axum::body::Body;
use axum::http::StatusCode;
use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_protocol::ContentId;

const QUILL: u8 = 1;
const MOSS: u8 = 2;
const FERN: u8 = 3;
const WREN: u8 = 4;

/// Quill's post, where moss and fern comment.
fn quills_post() -> ContentId {
    post("quill's post")
}

/// Moss's post, where quill comments in both worlds and wren only in the
/// second.
fn mosss_post() -> ContentId {
    post("moss's post")
}

/// A post quill deleted.
fn deleted_post() -> ContentId {
    post("deleted post")
}

/// A post id the hub never published.
fn unknown_post() -> ContentId {
    post("unknown post")
}

/// The signed comments of both worlds, made once: a signature is
/// different each time, so the worlds must share the bytes.
struct Envelopes {
    /// Moss's: published, waiting, sent back, and two it sends in the
    /// script: a new one and the rephrasing of the one sent back.
    moss_published: Vec<u8>,
    moss_waiting: Vec<u8>,
    moss_rephrase: Vec<u8>,
    moss_new: Vec<u8>,
    moss_rephrased: Vec<u8>,
    moss_replacing_quill: Vec<u8>,
    /// Published in both worlds.
    quill_published: Vec<u8>,
    fern_published: Vec<u8>,
    /// Published in both worlds. Moss hides fern's in both; wren deletes
    /// its own in the first world, and quill hides it in the second.
    fern_on_moss: Vec<u8>,
    wren_on_quill: Vec<u8>,
    /// The second world's only.
    quill_waiting: Vec<u8>,
    quill_rephrase: Vec<u8>,
    quill_held: Vec<u8>,
    quill_deleted: Vec<u8>,
    wren_held: Vec<u8>,
    wren_waiting: Vec<u8>,
}

impl Envelopes {
    fn new() -> Self {
        let [quill, moss, fern, wren] = [QUILL, MOSS, FERN, WREN].map(|seed| Writer {
            account: account(seed),
            key: device_key(seed),
        });
        let (q, m) = (quills_post(), mosss_post());
        Self {
            moss_published: moss.comment(q, "A fine view."),
            moss_waiting: moss.comment(q, "Where is this?"),
            moss_rephrase: moss.comment(q, "rephrase: what a mess."),
            moss_new: moss.comment(q, "One more thing."),
            moss_rephrased: moss.comment(q, "It looks busy to me."),
            moss_replacing_quill: moss.comment(q, "In place of quill's."),
            quill_published: quill.comment(m, "Thank you."),
            fern_published: fern.comment(q, "Lovely."),
            fern_on_moss: fern.comment(m, "Well done."),
            wren_on_quill: wren.comment(q, "Nice."),
            quill_waiting: quill.comment(m, "Still thinking."),
            quill_rephrase: quill.comment(m, "rephrase: dull."),
            quill_held: quill.comment(q, "hold: a threat."),
            quill_deleted: quill.comment(m, "Never mind."),
            wren_held: wren.comment(m, "hold: go away."),
            wren_waiting: wren.comment(m, "Me too."),
        }
    }

    /// The ids of the comments of the second world only.
    fn second_world_only(&self) -> [&[u8]; 6] {
        [
            &self.quill_waiting,
            &self.quill_rephrase,
            &self.quill_held,
            &self.quill_deleted,
            &self.wren_held,
            &self.wren_waiting,
        ]
    }
}

/// Builds the world `which` on an empty database.
async fn build(site: &Site, e: &Envelopes, which: u8) {
    let quill = site.writer(account(QUILL), QUILL).await;
    let moss = site.writer(account(MOSS), MOSS).await;
    let fern = site.writer(account(FERN), FERN).await;
    let wren = site.writer(account(WREN), WREN).await;
    site.publish_post(quills_post(), quill.account).await;
    site.publish_post(mosss_post(), moss.account).await;
    site.publish_post(deleted_post(), quill.account).await;
    site.delete_post(deleted_post()).await;
    site.run_outbox().await;

    // Every world sends these at the same times, so their receipt times,
    // publication times and positions are the same.
    let mut at = START;
    let mut send = async |writer: ws_protocol::AccountId, envelope: &[u8]| {
        site.set_time(at).await;
        at += 1;
        site.comment(writer, envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
    };
    send(moss.account, &e.moss_published).await;
    send(fern.account, &e.fern_published).await;
    send(quill.account, &e.quill_published).await;
    send(moss.account, &e.moss_rephrase).await;
    send(fern.account, &e.fern_on_moss).await;
    send(wren.account, &e.wren_on_quill).await;
    if which == 2 {
        // Sent between the others, and reviewed in the same round.
        site.set_time(START + 3).await;
        for (writer, envelope) in [
            (quill.account, &e.quill_rephrase),
            (quill.account, &e.quill_held),
            (wren.account, &e.wren_held),
        ] {
            site.comment(writer, envelope)
                .await
                .assert_status(StatusCode::ACCEPTED);
        }
    }
    site.set_time(START + 10).await;
    site.review().await;
    let hide = async |author: ws_protocol::AccountId, envelope: &[u8]| {
        let path = format!("/comments/{}/hidden", comment_id(envelope));
        site.call("PUT", &path, Some(author))
            .await
            .assert_status(StatusCode::NO_CONTENT);
    };
    hide(moss.account, &e.fern_on_moss).await;
    if which == 2 {
        hide(quill.account, &e.wren_on_quill).await;
    } else {
        site.delete(wren.account, &comment_id(&e.wren_on_quill))
            .await
            .assert_status(StatusCode::NO_CONTENT);
    }
    let send = async |writer: ws_protocol::AccountId, envelope: &[u8]| {
        site.comment(writer, envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
    };
    send(moss.account, &e.moss_waiting).await;
    if which == 2 {
        send(quill.account, &e.quill_waiting).await;
        send(wren.account, &e.wren_waiting).await;
        send(quill.account, &e.quill_deleted).await;
        site.delete(quill.account, &comment_id(&e.quill_deleted))
            .await
            .assert_status(StatusCode::NO_CONTENT);
    }
    let _ = (fern, wren);
}

/// Every route of the module as (path, method), from its API description.
fn routes(site: &Site) -> BTreeSet<(String, String)> {
    let doc = serde_json::to_value(&site.openapi).unwrap_or_else(|err| panic!("{err}"));
    let mut routes = BTreeSet::new();
    for (path, item) in doc["paths"].as_object().into_iter().flatten() {
        for (method, _) in item.as_object().into_iter().flatten() {
            routes.insert((path.clone(), method.clone()));
        }
    }
    routes
}

/// One request of the script.
struct Step {
    method: &'static str,
    path: String,
    body: Option<Value>,
}

fn step(method: &'static str, path: String) -> Step {
    Step {
        method,
        path,
        body: None,
    }
}

/// The requests for one route, by its path in the API description.
fn requests(e: &Envelopes, template: &str, method: &str) -> Option<Vec<Step>> {
    let mut ids: Vec<String> = [
        &e.moss_published,
        &e.moss_waiting,
        &e.moss_rephrase,
        &e.quill_published,
        &e.fern_published,
        &e.moss_new,
        &e.fern_on_moss,
        &e.wren_on_quill,
    ]
    .iter()
    .map(|envelope| comment_id(envelope))
    .collect();
    ids.extend(
        e.second_world_only()
            .iter()
            .map(|envelope| comment_id(envelope)),
    );
    ids.push(ContentId::of(b"no comment").to_text());
    ids.push("not-an-id".to_owned());
    let lists = |path: &str| {
        ["", "?limit=1", "?limit=50", "?limit=0", "?cursor=nope"]
            .map(|query| step("GET", format!("{path}{query}")))
            .into_iter()
    };
    match (method, template) {
        ("get", "/comments/{comment_id}") => Some(
            ids.iter()
                .map(|id| step("GET", format!("/comments/{id}")))
                .collect(),
        ),
        ("get", "/comments/withheld/{comment_id}") => Some(
            ids.iter()
                .map(|id| step("GET", format!("/comments/withheld/{id}")))
                .collect(),
        ),
        ("delete", "/comments/{comment_id}") => Some(
            ids.iter()
                .filter(|id| **id != comment_id(&e.moss_published))
                .map(|id| step("DELETE", format!("/comments/{id}")))
                .collect(),
        ),
        // Moss hides quill's comment under moss's post and shows it again,
        // and leaves fern's hidden, so the post's list ends as it began.
        ("put" | "delete", "/comments/{comment_id}/hidden") => Some(
            ids.iter()
                .filter(|id| method == "put" || **id != comment_id(&e.fern_on_moss))
                .map(|id| step(method_of(method), format!("/comments/{id}/hidden")))
                .collect(),
        ),
        ("put" | "delete", "/comments/{comment_id}/pinned") => Some(
            ids.iter()
                .map(|id| step(method_of(method), format!("/comments/{id}/pinned")))
                .collect(),
        ),
        ("put" | "delete", "/comments/by-post/{post_id}/closed") => Some(
            [
                quills_post().to_text(),
                mosss_post().to_text(),
                deleted_post().to_text(),
                unknown_post().to_text(),
                "not-a-post".to_owned(),
            ]
            .iter()
            .map(|post| {
                step(
                    method_of(method),
                    format!("/comments/by-post/{post}/closed"),
                )
            })
            .collect(),
        ),
        ("get", "/comments/mine") => Some(lists("/comments/mine").collect()),
        (
            "get",
            "/comments/by-post/{post_id}"
            | "/comments/by-post/{post_id}/hidden"
            | "/comments/by-post/{post_id}/in-project",
        ) => Some(
            [
                quills_post().to_text(),
                mosss_post().to_text(),
                deleted_post().to_text(),
                unknown_post().to_text(),
                "not-a-post".to_owned(),
            ]
            .iter()
            .flat_map(|post| lists(&template.replace("{post_id}", post)))
            .collect(),
        ),
        ("put", "/comments/{comment_id}") => {
            let put = |envelope: &[u8], replaces: Option<&[u8]>| {
                let mut body = json!({"comment": b64(envelope)});
                if let Some(replaced) = replaces {
                    body["replaces"] = json!(comment_id(replaced));
                }
                Step {
                    method: "PUT",
                    path: format!("/comments/{}", comment_id(envelope)),
                    body: Some(body),
                }
            };
            let mut steps: Vec<Step> = e
                .second_world_only()
                .iter()
                .map(|envelope| put(envelope, None))
                .collect();
            steps.extend([
                put(&e.moss_replacing_quill, Some(&e.quill_rephrase)),
                put(&e.moss_replacing_quill, Some(&e.wren_held)),
                put(&e.moss_waiting, None),
                put(&e.moss_new, None),
                put(&e.moss_rephrased, Some(&e.moss_rephrase)),
            ]);
            Some(steps)
        }
        _ => None,
    }
}

/// The request method of a method of the API description.
fn method_of(method: &str) -> &'static str {
    match method {
        "put" => "PUT",
        "delete" => "DELETE",
        _ => "GET",
    }
}

/// The order of the methods: reads, writes, then the reads again.
const ORDER: [&str; 4] = ["get", "put", "delete", "get"];

/// Runs the script as `caller` and returns every request with its
/// answer, following each page's cursor to the end.
async fn script(
    site: &Site,
    e: &Envelopes,
    routes: &BTreeSet<(String, String)>,
    caller: Option<ws_protocol::AccountId>,
) -> Vec<(String, Reply)> {
    let mut out = Vec::new();
    for method in ORDER {
        for (template, route_method) in routes {
            if route_method != method {
                continue;
            }
            let steps = requests(e, template, method)
                .unwrap_or_else(|| panic!("the privacy script does not call {method} {template}"));
            for step in steps {
                let body = step
                    .body
                    .as_ref()
                    .map_or_else(Body::empty, |body| Body::from(body.to_string()));
                let reply = site
                    .send(request(step.method, &step.path, caller, body))
                    .await;
                let mut next = reply.cursor();
                out.push((
                    format!("{} {}", step.method, step.path),
                    signed_contents(reply),
                ));
                if step.method != "GET" {
                    continue;
                }
                let head = site.call("HEAD", &step.path, caller).await;
                out.push((format!("HEAD {}", step.path), head));
                let base = step.path.split('?').next().unwrap_or_default().to_owned();
                while let Some(cursor) = next {
                    let path = format!("{base}?limit=1&cursor={cursor}");
                    let reply = site.call("GET", &path, caller).await;
                    next = reply.cursor();
                    out.push((format!("GET {path}"), signed_contents(reply)));
                }
            }
        }
    }
    out
}

/// `reply` with each comment record replaced by what it signs. The hub
/// signs a record when it receives the comment, and a signature differs
/// each time, so the bytes of a record differ between the worlds while
/// what it says is the same. The test checks the signature here, so a
/// record the hub signed wrongly in one world still shows.
fn signed_contents(mut reply: Reply) -> Reply {
    fn walk(value: &mut Value) {
        match value {
            Value::Object(map) => {
                for (key, value) in map.iter_mut() {
                    match (key.as_str(), &value) {
                        ("record", Value::String(text)) => {
                            *value = Value::String(record_contents(text));
                        }
                        _ => walk(value),
                    }
                }
            }
            Value::Array(list) => list.iter_mut().for_each(walk),
            _ => {}
        }
    }
    walk(&mut reply.body);
    reply
}

fn record_contents(text: &str) -> String {
    use ws_protocol::comment::SignedCommentRecord;
    use ws_protocol::post::{DirectoryAnswers, KeyStatus};
    let media = TestMediaKey::from_seed(&MEDIA_SEED);
    let directory = DirectoryAnswers::from_hub_records()
        .with_hub_media_key(media.verifying_key(), KeyStatus::Active);
    let verified = SignedCommentRecord::from_bytes(&unb64(text))
        .and_then(|record| {
            record.verify(&directory, ws_protocol::UnixTime::from_secs(START + 3600))
        })
        .unwrap_or_else(|err| panic!("a record that does not verify: {err}"));
    let payload = verified
        .contents()
        .to_payload_bytes()
        .unwrap_or_else(|err| panic!("{err}"));
    format!("signed {}", hex(&payload))
}

/// What the writer sees of its own comments, read by `account` itself.
async fn own_view(site: &Site, account: ws_protocol::AccountId) -> Value {
    signed_contents(site.mine(account, "limit=50").await).body
}

/// Every object key anywhere in `value`.
fn keys_of(value: &Value, keys: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                keys.insert(key.clone());
                keys_of(value, keys);
            }
        }
        Value::Array(list) => list.iter().for_each(|value| keys_of(value, keys)),
        _ => {}
    }
}

async fn reset(site: &Site) {
    sqlx::query(
        "TRUNCATE comments.comments, comments.commented_posts, comments.closed_posts,
                  comments.review_decisions,
                  test_posts.posts, test_directory.devices, test_identity.accounts,
                  test_identity.deleted, ws_core.events CASCADE",
    )
    .execute(&site.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    for sql in [
        "UPDATE test_directory.clock SET value = $1",
        "UPDATE test_directory.system_time SET value = $1",
    ] {
        sqlx::query(sql)
            .bind(i64::try_from(START).unwrap_or(0))
            .execute(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }
}

#[sqlx::test(migrations = false)]
async fn no_answer_tells_moss_or_a_stranger_about_others_unpublished_comments(pool: PgPool) {
    let site = Site::start(pool).await;
    let e = Envelopes::new();
    let routes = routes(&site);
    for (template, method) in &routes {
        assert!(
            requests(&e, template, method).is_some(),
            "{method} {template} is not in the privacy script"
        );
    }
    assert_eq!(routes.len(), 14, "{routes:?}");

    let mut worlds = Vec::new();
    let mut others_have = Vec::new();
    let mut moss_has = Vec::new();
    for which in [1, 2] {
        reset(&site).await;
        build(&site, &e, which).await;
        others_have.push((
            own_view(&site, account(QUILL)).await,
            own_view(&site, account(WREN)).await,
        ));
        moss_has.push(own_view(&site, account(MOSS)).await);
        let moss = script(&site, &e, &routes, Some(account(MOSS))).await;
        let stranger = script(&site, &e, &routes, None).await;
        worlds.push((moss, stranger));
    }

    // The worlds differ in quill's and wren's comments that are not
    // published, and are the same in moss's.
    assert_ne!(others_have[0].0, others_have[1].0);
    assert_ne!(others_have[0].1, others_have[1].1);
    assert_eq!(others_have[0].0["comments"], json!([]));
    assert_eq!(
        others_have[1].0["comments"].as_array().map(|list| list
            .iter()
            .map(|c| c["state"].as_str().unwrap_or_default().to_owned())
            .collect::<BTreeSet<_>>()),
        Some(BTreeSet::from(
            ["waiting", "rephrase", "held"].map(str::to_owned)
        ))
    );
    assert_eq!(moss_has[0], moss_has[1]);

    let (one, two) = (&worlds[0], &worlds[1]);
    assert_eq!(one.0.len(), two.0.len());
    assert_eq!(one.1.len(), two.1.len());
    for ((request, a), (_, b)) in one.0.iter().zip(&two.0) {
        assert_eq!(
            a, b,
            "moss: {request} answers differently in the two worlds"
        );
    }
    for ((request, a), (_, b)) in one.1.iter().zip(&two.1) {
        assert_eq!(
            a, b,
            "stranger: {request} answers differently in the two worlds"
        );
    }

    // The script saw what everyone may see, so the comparison is not
    // empty: the published comments of both posts, and moss's own.
    let page = |who: &Vec<(String, Reply)>, post: ContentId| {
        who.iter()
            .find(|(request, _)| *request == format!("GET /comments/by-post/{}", post.to_text()))
            .map(|(_, reply)| reply.clone())
            .unwrap_or_else(|| panic!("no page of {post:?}"))
    };
    assert_eq!(
        page(&one.0, quills_post()).comment_ids(),
        [comment_id(&e.moss_published), comment_id(&e.fern_published)]
    );
    assert_eq!(
        page(&one.0, mosss_post()).comment_ids(),
        [comment_id(&e.quill_published)]
    );
    let hidden = |who: &Vec<(String, Reply)>, post: ContentId| {
        let request = format!("GET /comments/by-post/{}/hidden", post.to_text());
        who.iter()
            .find(|(r, _)| *r == request)
            .map(|(_, reply)| reply.clone())
            .unwrap_or_else(|| panic!("no {request}"))
    };
    assert_eq!(
        hidden(&one.0, mosss_post()).comment_ids(),
        [comment_id(&e.fern_on_moss)]
    );
    hidden(&one.0, quills_post()).assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    // A page is the same answer for every caller: moss, a stranger, and
    // the post's author.
    for post in [quills_post(), mosss_post()] {
        assert_eq!(page(&one.0, post), page(&one.1, post));
    }
    let as_author = site
        .call(
            "GET",
            &format!("/comments/by-post/{}", mosss_post().to_text()),
            Some(account(MOSS)),
        )
        .await;
    let unsigned = site.page(mosss_post(), "").await;
    assert_eq!(as_author, unsigned);

    // No answer to anyone holds a count.
    for (request, reply) in one.0.iter().chain(&one.1) {
        let mut keys = BTreeSet::new();
        keys_of(&reply.body, &mut keys);
        for key in &keys {
            assert!(
                !["total", "count", "comment_count", "comments_count"].contains(&key.as_str()),
                "{request}: {:#}",
                reply.body
            );
        }
        if request.starts_with("GET /comments/by-post/") && reply.status == StatusCode::OK {
            let keys: BTreeSet<&str> = reply
                .body
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, _)| k.as_str())
                .collect();
            assert_eq!(
                keys,
                BTreeSet::from(["comments", "directory", "next_cursor"])
            );
        }
    }

    // Moss's writes went through in both worlds.
    let status = |request: String| {
        one.0
            .iter()
            .find(|(r, _)| *r == request)
            .map(|(_, reply)| reply.status)
    };
    assert_eq!(
        status(format!("PUT /comments/{}", comment_id(&e.moss_new))),
        Some(StatusCode::ACCEPTED)
    );
    assert_eq!(
        status(format!("PUT /comments/{}", comment_id(&e.moss_rephrased))),
        Some(StatusCode::ACCEPTED)
    );
    assert_eq!(
        status(format!("DELETE /comments/{}", comment_id(&e.moss_waiting))),
        Some(StatusCode::NO_CONTENT)
    );
    // Each HEAD has the status and headers of its GET.
    for pair in one.0.windows(2) {
        let [(get, got), (head, headed)] = pair else {
            continue;
        };
        let Some(path) = head.strip_prefix("HEAD ") else {
            continue;
        };
        assert_eq!(*get, format!("GET {path}"));
        assert_eq!(headed.status, got.status, "{head}");
        assert_eq!(headed.headers, got.headers, "{head}");
    }
    // The stranger was refused every signed route.
    for (request, reply) in &one.1 {
        let signed = ["/hidden", "/in-project"];
        let public = request.starts_with("GET /comments/by-post/")
            && !signed.iter().any(|part| request.contains(part));
        if public || request.starts_with("HEAD ") {
            continue;
        }
        reply.assert_refused(StatusCode::UNAUTHORIZED, "missing_signature");
    }
}

/// A comment's id, state, position, next review and failed reviews, all
/// and counted.
type StoredRow = (Vec<u8>, String, Option<i64>, i64, i32, i32);

#[sqlx::test(migrations = false)]
async fn the_comments_module_stores_nothing_about_reads(pool: PgPool) {
    let site = Site::start(pool).await;
    let e = Envelopes::new();
    build(&site, &e, 2).await;
    let snapshot = |site: Site| async move {
        let rows: Vec<StoredRow> = sqlx::query_as(
            "SELECT comment_id, state, position, review_after, failed_reviews, counted_failures
             FROM comments.comments ORDER BY comment_id",
        )
        .fetch_all(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        let posts: Vec<(Vec<u8>, i64)> = sqlx::query_as(
            "SELECT post_id, last_position FROM comments.commented_posts ORDER BY post_id",
        )
        .fetch_all(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        let closed: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
            "SELECT post_id, post_account FROM comments.closed_posts ORDER BY post_id",
        )
        .fetch_all(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        let health: Vec<(i64, i64, i64)> = sqlx::query_as(
            "SELECT minute, verdicts, failures FROM comments.reviewer_health ORDER BY minute",
        )
        .fetch_all(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        let events: i64 = sqlx::query_scalar("SELECT count(*) FROM ws_core.events")
            .fetch_one(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        (rows, posts, closed, health, events)
    };
    let before = snapshot(site.clone()).await;
    for caller in [
        Some(account(QUILL)),
        Some(account(MOSS)),
        Some(account(0x99)),
        None,
    ] {
        for path in [
            format!("/comments/by-post/{}", quills_post().to_text()),
            format!("/comments/by-post/{}", mosss_post().to_text()),
            format!("/comments/by-post/{}", unknown_post().to_text()),
            format!("/comments/by-post/{}/hidden", mosss_post().to_text()),
            format!("/comments/{}", comment_id(&e.quill_waiting)),
            format!("/comments/{}", comment_id(&e.moss_published)),
            "/comments/mine".to_owned(),
        ] {
            site.call("GET", &path, caller).await;
        }
    }
    assert_eq!(snapshot(site.clone()).await, before);
}
