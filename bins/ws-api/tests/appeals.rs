//! Comment appeals with the real comments and moderation modules: a
//! writer whose comment the reviewer held or sent back appeals to a
//! moderator, who upholds or rejects the appeal.

use crate::common;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::comments::{comment, comment_id, publish, send};
use common::devices::{Device, Setup, hex, request};
use common::notifications::{a_minute_later, told};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::{CommentReviewer, ReviewFuture, ReviewInput, ReviewReason, Verdict};
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::identity::{HttpRequest, RequestDomain, RequestNonce, RequestSignature};
use ws_protocol::{AccountId, ContentId};
use ws_staff::FirstOwner;

struct HoldingReviewer;
impl CommentReviewer for HoldingReviewer {
    fn review<'a>(&'a self, _: &'a ReviewInput) -> ReviewFuture<'a> {
        Box::pin(async { Ok(Verdict::Hold(ReviewReason::Threat)) })
    }
}
struct RephrasingReviewer;
impl CommentReviewer for RephrasingReviewer {
    fn review<'a>(&'a self, _: &'a ReviewInput) -> ReviewFuture<'a> {
        Box::pin(async { Ok(Verdict::Rephrase(ReviewReason::PersonalAttack)) })
    }
}

async fn review_with(s: &Setup, r: impl CommentReviewer + 'static) -> ws_comments::Round {
    ws_comments::review_round(&s.state.clone().with_comment_reviewer(r))
        .await
        .unwrap_or_else(|err| panic!("{err}"))
}

async fn staff(
    s: &Setup,
    (key, id): (&SigningKey, &str),
    method: &str,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let body = body.map(|b| b.to_string()).unwrap_or_default();
    let bytes: Vec<u8> = (0..16)
        .filter_map(|i| u8::from_str_radix(id.get(2 * i..2 * i + 2)?, 16).ok())
        .collect();
    let acct = AccountId::from_bytes(bytes.try_into().unwrap_or_else(|_| panic!("{id}")));
    let sig = RequestSignature::sign_in(
        RequestDomain::Staff,
        key,
        acct,
        &s.audience,
        &HttpRequest::new(method, path, "", body.as_bytes()),
        s.now(),
        RequestNonce::generate().unwrap_or_else(|e| panic!("{e}")),
    )
    .unwrap_or_else(|e| panic!("{e}"))
    .to_header_value();
    let r = s.send(request(method, path, body, Some(&sig))).await;
    (
        r.status,
        serde_json::from_slice(&r.body).unwrap_or(Value::Null),
    )
}

async fn held(s: &Setup, w: &Device, post: &str) -> String {
    let env = comment(w, post, "I disagree with the premise.");
    let id = comment_id(&env);
    assert_eq!(send(s, w, &env).await.status, StatusCode::ACCEPTED);
    assert!(review_with(s, HoldingReviewer).await.decided >= 1);
    id
}

fn new_key() -> SigningKey {
    SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|e| panic!("{e}"))
}

async fn enrol_owner(s: &Setup, k: &SigningKey) -> String {
    match ws_staff::enrol_first_owner(s.state.pool(), k.verifying_key()).await {
        Ok(FirstOwner::Enrolled(id) | FirstOwner::Recorded(id)) => hex(id.as_bytes()),
        o => panic!("{o:?}"),
    }
}

async fn enrol_mod(s: &Setup, owner: (&SigningKey, &str), k: &SigningKey) -> String {
    let body = json!({"key": URL_SAFE_NO_PAD.encode(k.verifying_key().as_bytes()), "roles": ["moderator"]});
    let (st, b) = staff(s, owner, "POST", "/staff/members", Some(body)).await;
    assert_eq!(st, StatusCode::OK, "{b}");
    b["staff"].as_str().unwrap_or_default().to_owned()
}

async fn appeal(s: &Setup, w: &Device, cid: &str) -> (StatusCode, Value) {
    let r = appeal_raw(s, w, cid).await;
    (r.status, r.json())
}

async fn appeal_raw(s: &Setup, w: &Device, cid: &str) -> common::Reply {
    s.send(s.signed(
        w,
        "POST",
        "/moderation/appeals",
        &json!({"comment_id": cid}).to_string(),
    ))
    .await
}

fn case_id(v: &Value) -> String {
    v["case_id"].as_str().unwrap_or_default().to_owned()
}

struct Fixture {
    setup: Setup,
    owner: SigningKey,
    oid: String,
    mk: SigningKey,
    mid: String,
    author: Device,
    writer: Device,
    post: String,
}

impl Fixture {
    fn by_mod(&self) -> (&SigningKey, &str) {
        (&self.mk, &self.mid)
    }

    fn by_own(&self) -> (&SigningKey, &str) {
        (&self.owner, &self.oid)
    }

    /// What the moderator reads at `path`.
    async fn read(&self, path: &str) -> Value {
        let (status, body) = staff(&self.setup, self.by_mod(), "GET", path, None).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        body
    }

    /// The writer's own view of the comment `id`.
    async fn own_view(&self, id: &str) -> Value {
        self.setup
            .call(&self.writer, "GET", &format!("/comments/{id}"))
            .await
            .json()
    }

    /// The comments everyone reads under the post.
    async fn listed(&self) -> Value {
        let path = format!("/comments/by-post/{}", self.post);
        self.setup.send(common::get(&path)).await.json()["comments"].clone()
    }

    /// The writer reads the statement of the appeal's decision, and can
    /// lodge no complaint against it.
    async fn check_statement(&self, case: &str, outcome: &str) {
        let read = self
            .setup
            .call(&self.writer, "GET", "/moderation/statements")
            .await
            .json();
        let statement = &read["comment_statements"][0];
        assert_eq!(
            (&statement["outcome"], &statement["complaint"]),
            (&json!(outcome), &json!({"state": "not_available"}))
        );
        // It names what the review had decided, and stands in its place.
        assert_eq!(
            (
                &statement["review"]["outcome"],
                &statement["review"]["reason"]
            ),
            (&json!("held"), &json!("threat"))
        );
        assert_eq!(read["review_statements"], json!([]));
        let body = json!({"case_id": case, "explanation": "I disagree."}).to_string();
        let signed = self
            .setup
            .signed(&self.writer, "POST", "/moderation/complaints", &body);
        let refused = self.setup.send(signed).await;
        assert_eq!(
            (refused.status, refused.json()["code"].as_str()),
            (StatusCode::NOT_FOUND, Some("decision_not_found"))
        );
    }

    /// What `reader` reads of the decisions of the review about their comments:
    /// the comment, the post, the outcome, the reason and the complaint.
    async fn reviews(&self, reader: &Device) -> Vec<Value> {
        let read = self
            .setup
            .call(reader, "GET", "/moderation/statements")
            .await
            .json();
        let reviews = read["review_statements"].as_array().cloned();
        let reviews = reviews.unwrap_or_else(|| panic!("{read}"));
        let mut shown: Vec<Value> = reviews
            .iter()
            .map(|entry| {
                let review = &entry["review"];
                assert!(review["decided_at"].is_i64(), "{entry}");
                json!([
                    entry["comment_id"],
                    entry["post_id"],
                    review["outcome"],
                    review["reason"],
                    entry["complaint"]
                ])
            })
            .collect();
        shown.sort_by_key(|entry| entry[2].to_string());
        shown
    }

    /// The comment of `case` cannot be published any more: upholding is
    /// refused, and the open case then takes a rejection.
    async fn only_rejects(&self, case: &str, why: &str) {
        let upheld = json!({"outcome": "appeal_upheld", "explanation": "The reviewer was wrong."});
        let (status, refused) = decide(self, self.by_mod(), case, upheld).await;
        assert_eq!(
            (status, refused["code"].as_str()),
            (StatusCode::CONFLICT, Some("cannot_publish")),
            "{why}"
        );
        let rejected = json!({"outcome": "appeal_rejected", "explanation": why});
        let (status, _) = decide(self, self.by_mod(), case, rejected).await;
        assert_eq!(status, StatusCode::CREATED, "{why}");
    }

    /// Turns comments under the post off with `PUT`, on with `DELETE`.
    async fn switch(&self, method: &str, query: &str) {
        let path = format!("/comments/by-post/{}/closed{query}", self.post);
        let reply = self.setup.call(&self.author, method, &path).await;
        assert_eq!(reply.status, StatusCode::NO_CONTENT);
    }
}

async fn delete_account(s: &Setup, d: &Device) {
    let reply = s.send(s.deletion(d)).await;
    assert!(reply.status.is_success());
}

async fn fixture(pool: PgPool) -> Fixture {
    let owner = new_key();
    let setup = Setup::start_with_owner(pool, owner.verifying_key()).await;
    let oid = enrol_owner(&setup, &owner).await;
    let mk = new_key();
    let mid = enrol_mod(&setup, (&owner, &oid), &mk).await;
    let author = setup.device().await;
    let writer = setup.device().await;
    let post = publish(&setup, &author, "A forest path.").await;
    Fixture {
        setup,
        owner,
        oid,
        mk,
        mid,
        author,
        writer,
        post,
    }
}

async fn decide(
    f: &Fixture,
    by: (&SigningKey, &str),
    case: &str,
    body: Value,
) -> (StatusCode, Value) {
    staff(
        &f.setup,
        by,
        "POST",
        &format!("/moderation/cases/{case}/decision"),
        Some(body),
    )
    .await
}

#[sqlx::test(migrations = false)]
async fn who_may_appeal_and_the_one_404_for_everything_else(pool: PgPool) {
    let f = fixture(pool).await;
    let other = f.setup.device().await;
    let h = held(&f.setup, &f.writer, &f.post).await;
    // A rephrase comment can also be appealed.
    let renv = comment(&f.writer, &f.post, "You should rethink your life.");
    let rid = comment_id(&renv);
    assert_eq!(
        send(&f.setup, &f.writer, &renv).await.status,
        StatusCode::ACCEPTED
    );
    assert_eq!(review_with(&f.setup, RephrasingReviewer).await.decided, 1);

    let (st, rcv) = appeal(&f.setup, &f.writer, &h).await;
    assert_eq!(st, StatusCode::CREATED, "{rcv}");
    let ch = case_id(&rcv);
    let (st, rcv) = appeal(&f.setup, &f.writer, &rid).await;
    assert_eq!(st, StatusCode::CREATED);
    let crp = case_id(&rcv);
    // Repeat answers the first.
    let (st, again) = appeal(&f.setup, &f.writer, &h).await;
    assert_eq!((st, case_id(&again)), (StatusCode::OK, ch.clone()));

    // Published, waiting, deleted, another account's, unknown: all one 404.
    let penv = comment(&f.writer, &f.post, "A fine walk.");
    let pid = comment_id(&penv);
    send(&f.setup, &f.writer, &penv).await;
    review_with(&f.setup, common::comments::PassingReviewer).await;
    let denv = comment(&f.writer, &f.post, "Delete me.");
    let did = comment_id(&denv);
    send(&f.setup, &f.writer, &denv).await;
    review_with(&f.setup, HoldingReviewer).await;
    f.setup
        .call(&f.writer, "DELETE", &format!("/comments/{did}"))
        .await;
    let wenv = comment(&f.writer, &f.post, "Still waiting.");
    let wid = comment_id(&wenv);
    send(&f.setup, &f.writer, &wenv).await;
    let unknown = ContentId::of(b"unknown").to_text();
    let first = appeal_raw(&f.setup, &f.writer, &pid).await;
    assert_eq!(first.status, StatusCode::NOT_FOUND, "published");
    assert_eq!(first.json()["code"], "comment_not_found");
    let ct = first.header("content-type").to_owned();
    let first_body = first.json();
    for (l, d, c) in [
        ("waiting", &f.writer, wid.as_str()),
        ("deleted", &f.writer, did.as_str()),
        ("other account", &other, h.as_str()),
        ("unknown", &f.writer, &unknown),
    ] {
        let r = appeal_raw(&f.setup, d, c).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{l}");
        assert_eq!(r.json(), first_body, "{l}");
        assert_eq!(r.header("content-type"), ct, "{l}");
    }

    // Queue lists both appeal cases; staff reads held and rephrase state.
    let q = f.read("/moderation/cases").await;
    let cases = q["cases"].as_array().cloned().unwrap_or_default();
    assert_eq!(cases.len(), 2);
    for c in &cases {
        assert_eq!(
            (c["started_by"].as_str(), c["report_count"].as_u64()),
            (Some("appeal"), Some(0))
        );
    }
    for (case, state) in [(&ch, "held"), (&crp, "rephrase")] {
        let read = f.read(&format!("/moderation/cases/{case}/comment")).await;
        assert_eq!(read["state"], state);
        assert!(
            read["reason"].is_string() && read["comment"].is_string(),
            "{read}"
        );
    }
    assert_eq!(f.own_view(&h).await["appeal"], "open");
}

#[sqlx::test(migrations = false)]
async fn only_the_writer_reads_what_the_review_decided_and_where_their_appeal_stands(pool: PgPool) {
    let f = fixture(pool).await;
    let (s, writer) = (&f.setup, &f.writer);
    let h = held(s, writer, &f.post).await;
    let envelope = comment(writer, &f.post, "You should rethink your life.");
    let sent_back = comment_id(&envelope);
    send(s, writer, &envelope).await;
    review_with(s, RephrasingReviewer).await;
    let entry = |id: &str, outcome: &str, reason: &str, complaint: Value| {
        json!([id, f.post, outcome, reason, complaint])
    };
    let possible = json!({"state": "possible"});
    let rephrase = |complaint| entry(&sent_back, "rephrase", "personal_attack", complaint);
    assert_eq!(
        f.reviews(writer).await,
        [
            entry(&h, "held", "threat", possible.clone()),
            rephrase(possible.clone())
        ]
    );
    assert_eq!(f.reviews(&f.author).await, Vec::<Value>::new());
    for (reader, holds) in [(writer, true), (&f.author, false)] {
        let bundle = s.export(reader).await.1.unwrap_or_default();
        let bundle = String::from_utf8_lossy(&bundle);
        assert_eq!(bundle.contains("\"review_statement\""), holds);
        assert_eq!(bundle.contains(&h), holds);
    }

    let (_, received) = appeal(s, writer, &h).await;
    let lodged = json!({
        "state": "lodged",
        "complaint_id": received["case_id"],
        "lodged_at": received["received_at"],
    });
    s.call(writer, "DELETE", &format!("/comments/{sent_back}"))
        .await;
    assert_eq!(
        f.reviews(writer).await,
        [
            entry(&h, "held", "threat", lodged),
            rephrase(json!({"state": "not_available"}))
        ]
    );
}

#[sqlx::test(migrations = false)]
async fn the_writer_of_a_comment_that_could_not_be_reviewed_can_ask_a_person(pool: PgPool) {
    let f = fixture(pool).await;
    let ids = [
        held(&f.setup, &f.writer, &f.post).await,
        held(
            &f.setup,
            &f.writer,
            &publish(&f.setup, &f.author, "Another.").await,
        )
        .await,
    ];
    sqlx::raw_sql(
        "UPDATE comments.comments SET state = 'unreviewable', reason = NULL;
         UPDATE comments.review_decisions SET verdict = 'unreviewable', reason = NULL;",
    )
    .execute(f.setup.state.pool())
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    for (id, outcome, state) in [
        (&ids[0], "appeal_upheld", json!(["published", null])),
        (
            &ids[1],
            "appeal_rejected",
            json!(["unreviewable", "rejected"]),
        ),
    ] {
        let (status, received) = appeal(&f.setup, &f.writer, id).await;
        assert_eq!(status, StatusCode::CREATED, "{received}");
        let case = case_id(&received);
        let read = f.read(&format!("/moderation/cases/{case}/comment")).await;
        assert_eq!(
            (&read["state"], &read["reason"]),
            (&json!("unreviewable"), &Value::Null)
        );
        let body = json!({"outcome": outcome, "explanation": "I read it."});
        assert_eq!(
            decide(&f, f.by_mod(), &case, body).await.0,
            StatusCode::CREATED
        );
        let own = f.own_view(id).await;
        assert_eq!(json!([own["state"], own["appeal"]]), state);
    }
}

#[sqlx::test(migrations = false)]
async fn the_pages_of_statements_hold_each_decision_of_a_moderator_and_of_the_review_once(
    pool: PgPool,
) {
    let f = fixture(pool).await;
    let h = held(&f.setup, &f.writer, &f.post).await;
    let case = case_id(&appeal(&f.setup, &f.writer, &h).await.1);
    let body = json!({"outcome": "appeal_rejected", "explanation": "I read it."});
    decide(&f, f.by_mod(), &case, body).await;
    // Sixty decisions of the review around the moderator's, one a second.
    sqlx::query(
        "INSERT INTO comments.review_decisions (comment_id, account, verdict, reason, decided_at)
         SELECT decode('01' || repeat(lpad(n::text, 2, '0'), 32), 'hex'), $1, 'held', 'threat',
                extract(epoch FROM now())::bigint + n - 30
         FROM generate_series(1, 60) AS n",
    )
    .bind(&f.writer.account.as_bytes()[..])
    .execute(f.setup.state.pool())
    .await
    .unwrap_or_else(|err| panic!("{err}"));

    let mut path = "/moderation/statements".to_owned();
    let mut pages = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    loop {
        let read = f.setup.call(&f.writer, "GET", &path).await.json();
        let list = |name: &str| read[name].as_array().cloned().unwrap_or_default();
        let (decided, reviews) = (list("comment_statements"), list("review_statements"));
        seen.extend(reviews.iter().map(|entry| entry["comment_id"].to_string()));
        pages.push((decided.len(), reviews.len()));
        let Some(cursor) = read["next_cursor"].as_str() else {
            break;
        };
        path = format!("/moderation/statements?cursor={cursor}");
    }
    assert_eq!((pages, seen.len()), (vec![(1, 49), (0, 11)], 60));
}

#[sqlx::test(migrations = false)]
async fn appeal_upheld_publishes_the_comment(pool: PgPool) {
    let f = fixture(pool).await;
    let mk2 = new_key();
    let mid2 = enrol_mod(&f.setup, (&f.owner, &f.oid), &mk2).await;
    let h = held(&f.setup, &f.writer, &f.post).await;
    let (_, rcv) = appeal(&f.setup, &f.writer, &h).await;
    let cid = case_id(&rcv);
    let dec = json!({"outcome": "appeal_upheld", "explanation": "The reviewer was wrong."});

    let (st, d) = decide(&f, f.by_mod(), &cid, dec.clone()).await;
    assert_eq!(
        (st, d["outcome"].as_str()),
        (StatusCode::CREATED, Some("appeal_upheld"))
    );
    assert_eq!(f.listed().await[0]["comment_id"], json!(h));
    let v = f.own_view(&h).await;
    assert_eq!(
        (v["state"].as_str(), &v["appeal"]),
        (Some("published"), &Value::Null)
    );
    f.check_statement(&cid, "appeal_upheld").await;
    let read = f.read(&format!("/moderation/cases/{cid}/comment")).await;
    assert_eq!(read["state"], "published");
    // Same decision again: 200. Another moderator, same body: case_closed.
    assert_eq!(
        decide(&f, f.by_mod(), &cid, dec.clone()).await.0,
        StatusCode::OK
    );
    let (st, cl) = decide(&f, (&mk2, &mid2), &cid, dec).await;
    assert_eq!(
        (st, cl["code"].as_str()),
        (StatusCode::CONFLICT, Some("case_closed"))
    );
}

#[sqlx::test(migrations = false)]
async fn appeal_rejected_leaves_the_comment_and_a_second_appeal_answers_the_first(pool: PgPool) {
    let f = fixture(pool).await;
    let h = held(&f.setup, &f.writer, &f.post).await;
    let (_, rcv) = appeal(&f.setup, &f.writer, &h).await;
    let cid = case_id(&rcv);
    let (st, _) = decide(
        &f,
        f.by_mod(),
        &cid,
        json!({"outcome": "appeal_rejected", "explanation": "The reviewer was right."}),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    assert_eq!(f.listed().await, json!([]));
    // A second appeal answers the first and opens nothing.
    let (st, again) = appeal(&f.setup, &f.writer, &h).await;
    assert_eq!((st, case_id(&again)), (StatusCode::OK, cid.clone()));
    assert_eq!(f.own_view(&h).await["appeal"], "rejected");
    assert_eq!(f.read("/moderation/cases").await["cases"], json!([]));
    f.check_statement(&cid, "appeal_rejected").await;
}

#[sqlx::test(migrations = false)]
async fn a_writer_hears_what_the_review_kept_back_and_what_an_appeal_decided(pool: PgPool) {
    let f = fixture(pool).await;
    let (s, writer) = (&f.setup, &f.writer);
    let passed = comment(writer, &f.post, "A fine walk.");
    send(s, writer, &passed).await;
    common::comments::review(s).await;
    assert_eq!(told(s, writer, 0).await, [], "a published comment");

    let sent_back = comment(writer, &f.post, "You should rethink your life.");
    send(s, writer, &sent_back).await;
    review_with(s, RephrasingReviewer).await;
    let [upheld, rejected] = [
        held(s, writer, &f.post).await,
        held(s, writer, &publish(s, writer, "My own.").await).await,
    ];
    let shown = told(s, writer, 0).await;
    let kinds = |shown: &[(i64, Value)]| -> Vec<Value> {
        shown
            .iter()
            .map(|(_, about)| about["kind"].clone())
            .collect()
    };
    assert_eq!(kinds(&shown), ["comment_not_published"; 3]);
    let about = json!({"kind": "comment_not_published", "post_id": f.post});
    assert_eq!(shown.iter().filter(|(_, a)| *a == about).count(), 2);
    let path = format!("/comments/{}", comment_id(&sent_back));
    s.call(writer, "DELETE", &path).await;
    assert_eq!(told(s, writer, 0).await.len(), 2, "a deleted comment");

    a_minute_later(s).await;
    for (id, outcome) in [(&upheld, "appeal_upheld"), (&rejected, "appeal_rejected")] {
        let case = case_id(&appeal(s, writer, id).await.1);
        assert_eq!(told(s, writer, 3).await.len(), usize::from(*id == rejected));
        let body = json!({"outcome": outcome, "explanation": "I read it."});
        assert_eq!(
            decide(&f, f.by_mod(), &case, body).await.0,
            StatusCode::CREATED
        );
    }
    let decided = told(s, writer, 3).await;
    assert_eq!(kinds(&decided), ["appeal_decided"; 2]);
    assert_eq!(decided[1].1["post_id"], json!(f.post));
    assert_eq!(told(s, writer, 0).await, decided, "one entry for a comment");

    // The outbox says neither where the comment stands nor what became of it.
    let events: Vec<Value> = sqlx::query_scalar(
        "SELECT payload FROM ws_core.events WHERE topic = 'comments.comment_decided'
         ORDER BY occurred_at",
    )
    .fetch_all(s.state.pool())
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(events.len(), 5);
    let account = hex(writer.account.as_bytes());
    let event = json!({"comment_id": rejected, "writer": account});
    assert_eq!(events.last(), Some(&event));
}

#[sqlx::test(migrations = false)]
async fn a_decision_that_cannot_publish_leaves_the_case_open_and_rejection_then_works(
    pool: PgPool,
) {
    let f = fixture(pool).await;
    let s = &f.setup;

    let del = held(s, &f.writer, &f.post).await;
    let cdel = case_id(&appeal(s, &f.writer, &del).await.1);
    s.call(&f.writer, "DELETE", &format!("/comments/{del}"))
        .await;
    f.only_rejects(&cdel, "Deleted.").await;

    let cl = held(s, &f.writer, &f.post).await;
    let case = case_id(&appeal(s, &f.writer, &cl).await.1);
    f.switch("PUT", "").await;
    f.only_rejects(&case, "Closed.").await;
    f.switch("DELETE", "").await;

    let limited = held(s, &f.writer, &f.post).await;
    let case = case_id(&appeal(s, &f.writer, &limited).await.1);
    f.switch("PUT", "?except=followers").await;
    f.only_rejects(&case, "For followers.").await;
    f.switch("DELETE", "").await;

    let renv = comment(&f.writer, &f.post, "I will replace this.");
    let rid = comment_id(&renv);
    send(s, &f.writer, &renv).await;
    review_with(s, RephrasingReviewer).await;
    let case = case_id(&appeal(s, &f.writer, &rid).await.1);
    let rep = comment(&f.writer, &f.post, "Better version.");
    let path = format!("/comments/{}", comment_id(&rep));
    let body = json!({"comment": URL_SAFE_NO_PAD.encode(&rep), "replaces": rid}).to_string();
    let replaced = s.send(s.signed(&f.writer, "PUT", &path, &body)).await;
    assert_eq!(replaced.status, StatusCode::ACCEPTED);
    f.only_rejects(&case, "Replaced.").await;

    let blocked = held(s, &f.writer, &f.post).await;
    let case = case_id(&appeal(s, &f.writer, &blocked).await.1);
    let block = format!("/social/blocks/{}", hex(f.writer.account.as_bytes()));
    s.call(&f.author, "PUT", &block).await;
    f.only_rejects(&case, "Blocked.").await;
    s.call(&f.author, "DELETE", &block).await;

    let post = publish(s, &f.author, "About to leave.").await;
    let h4 = held(s, &f.writer, &post).await;
    let case = case_id(&appeal(s, &f.writer, &h4).await.1);
    delete_account(s, &f.author).await;
    f.only_rejects(&case, "Author gone.").await;

    let (author, writer) = (s.device().await, s.device().await);
    let post = publish(s, &author, "Still here.").await;
    let h5 = held(s, &writer, &post).await;
    let case = case_id(&appeal(s, &writer, &h5).await.1);
    delete_account(s, &writer).await;
    f.only_rejects(&case, "Writer gone.").await;

    // Staff log holds case_read and case_decide; no comment or explanation
    // text appears anywhere in the serialized entries.
    f.read(&format!("/moderation/cases/{cdel}")).await;
    let (_, log) = staff(&f.setup, f.by_own(), "GET", "/staff/log", None).await;
    let entries = log["entries"].as_array().unwrap_or_else(|| panic!("{log}"));
    let actions: Vec<&str> = entries
        .iter()
        .map(|e| e["action"].as_str().unwrap_or_default())
        .collect();
    assert!(
        actions.contains(&"case_read") && actions.contains(&"case_decide"),
        "{actions:?}"
    );
    let serialized = serde_json::to_string(&log["entries"]).unwrap_or_default();
    assert!(
        !serialized.contains("I disagree with the premise"),
        "comment text in staff log"
    );
    assert!(
        !serialized.contains("The reviewer was wrong"),
        "explanation in staff log"
    );
    assert!(!serialized.contains("Deleted."), "explanation in staff log");
}
