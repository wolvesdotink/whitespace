//! Comment appeals with the real comments and moderation modules: a
//! writer whose comment the reviewer held or sent back appeals to a
//! moderator, who upholds or rejects the appeal.

mod common;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::comments::{comment, comment_id, publish, send};
use common::devices::{Device, Setup, hex, request};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::{CommentReviewer, ReviewFuture, ReviewInput, ReviewReason, Verdict};
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::identity::{
    AccountDeletion, HttpRequest, RequestDomain, RequestNonce, RequestSignature,
};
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
    let (st, _) = appeal(&f.setup, &f.writer, &rid).await;
    assert_eq!(st, StatusCode::CREATED);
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
    let (_, q) = staff(&f.setup, f.by_mod(), "GET", "/moderation/cases", None).await;
    let cases = q["cases"].as_array().cloned().unwrap_or_default();
    assert_eq!(cases.len(), 2);
    for c in &cases {
        assert_eq!(
            (c["started_by"].as_str(), c["report_count"].as_u64()),
            (Some("appeal"), Some(0))
        );
    }
    let (st, cc) = staff(
        &f.setup,
        f.by_mod(),
        "GET",
        &format!("/moderation/cases/{ch}/comment"),
        None,
    )
    .await;
    assert_eq!((st, cc["state"].as_str()), (StatusCode::OK, Some("held")));
    assert!(cc["reason"].is_string() && cc["comment"].is_string());
    let crp = case_id(&appeal(&f.setup, &f.writer, &rid).await.1);
    let (_, rc) = staff(
        &f.setup,
        f.by_mod(),
        "GET",
        &format!("/moderation/cases/{crp}/comment"),
        None,
    )
    .await;
    assert_eq!(rc["state"], "rephrase");

    let view = f
        .setup
        .call(&f.writer, "GET", &format!("/comments/{h}"))
        .await;
    assert_eq!(view.json()["appeal"], "open");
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
    // Published in the post's list.
    let page = f
        .setup
        .send(common::get(&format!("/comments/by-post/{}", f.post)))
        .await;
    assert_eq!(page.json()["comments"][0]["comment_id"], json!(h));
    // Writer's view: published, no appeal.
    let v = f
        .setup
        .call(&f.writer, "GET", &format!("/comments/{h}"))
        .await
        .json();
    assert_eq!(
        (v["state"].as_str(), &v["appeal"]),
        (Some("published"), &Value::Null)
    );
    // Statement with not_available complaint.
    let stmts = f
        .setup
        .call(&f.writer, "GET", "/moderation/statements")
        .await
        .json();
    let cs = &stmts["comment_statements"][0];
    assert_eq!(
        (cs["outcome"].as_str(), &cs["complaint"]),
        (Some("appeal_upheld"), &json!({"state": "not_available"}))
    );
    // Staff reads the comment as published now.
    let (_, cc) = staff(
        &f.setup,
        f.by_mod(),
        "GET",
        &format!("/moderation/cases/{cid}/comment"),
        None,
    )
    .await;
    assert_eq!(cc["state"], "published");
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
    // Complaint against the decision is refused.
    let cb = json!({"case_id": cid, "explanation": "I disagree."}).to_string();
    let cr = f
        .setup
        .send(
            f.setup
                .signed(&f.writer, "POST", "/moderation/complaints", &cb),
        )
        .await;
    assert_eq!(
        (cr.status, cr.json()["code"].as_str()),
        (StatusCode::NOT_FOUND, Some("decision_not_found"))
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

    let v = f
        .setup
        .call(&f.writer, "GET", &format!("/comments/{h}"))
        .await
        .json();
    assert_eq!(v["appeal"], "rejected");
    assert_eq!(
        f.setup
            .send(common::get(&format!("/comments/by-post/{}", f.post)))
            .await
            .json()["comments"],
        json!([])
    );
    // A second appeal answers the first; view still says rejected.
    let (st, again) = appeal(&f.setup, &f.writer, &h).await;
    assert_eq!((st, case_id(&again)), (StatusCode::OK, cid.clone()));
    assert_eq!(
        f.setup
            .call(&f.writer, "GET", &format!("/comments/{h}"))
            .await
            .json()["appeal"],
        "rejected"
    );
    let (_, q) = staff(&f.setup, f.by_mod(), "GET", "/moderation/cases", None).await;
    assert!(q["cases"].as_array().unwrap_or(&vec![]).is_empty());
    // Statement and complaint.
    let stmts = f
        .setup
        .call(&f.writer, "GET", "/moderation/statements")
        .await
        .json();
    assert_eq!(stmts["comment_statements"][0]["outcome"], "appeal_rejected");
    assert_eq!(
        stmts["comment_statements"][0]["complaint"],
        json!({"state": "not_available"})
    );
    let cb = json!({"case_id": cid, "explanation": "I disagree."}).to_string();
    let cr = f
        .setup
        .send(
            f.setup
                .signed(&f.writer, "POST", "/moderation/complaints", &cb),
        )
        .await;
    assert_eq!(
        (cr.status, cr.json()["code"].as_str()),
        (StatusCode::NOT_FOUND, Some("decision_not_found"))
    );
}

#[sqlx::test(migrations = false)]
async fn a_decision_that_cannot_publish_leaves_the_case_open_and_rejection_then_works(
    pool: PgPool,
) {
    let f = fixture(pool).await;
    let upheld = json!({"outcome": "appeal_upheld", "explanation": "The reviewer was wrong."});
    let rejected = |reason: &str| json!({"outcome": "appeal_rejected", "explanation": reason});

    // Case 1: writer deleted the comment.
    let del = held(&f.setup, &f.writer, &f.post).await;
    let cdel = case_id(&appeal(&f.setup, &f.writer, &del).await.1);
    f.setup
        .call(&f.writer, "DELETE", &format!("/comments/{del}"))
        .await;
    let (st, r) = decide(&f, f.by_mod(), &cdel, upheld.clone()).await;
    assert_eq!(
        (st, r["code"].as_str()),
        (StatusCode::CONFLICT, Some("cannot_publish"))
    );
    assert_eq!(
        decide(&f, f.by_mod(), &cdel, rejected("Deleted.")).await.0,
        StatusCode::CREATED
    );

    // Case 2: comments closed on the post.
    let cl = held(&f.setup, &f.writer, &f.post).await;
    let ccl = case_id(&appeal(&f.setup, &f.writer, &cl).await.1);
    let close = format!("/comments/by-post/{}/closed", f.post);
    assert_eq!(
        f.setup
            .send(f.setup.signed(&f.author, "PUT", &close, ""))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    let (st, r) = decide(&f, f.by_mod(), &ccl, upheld.clone()).await;
    assert_eq!(
        (st, r["code"].as_str()),
        (StatusCode::CONFLICT, Some("cannot_publish"))
    );
    assert_eq!(
        decide(&f, f.by_mod(), &ccl, rejected("Closed.")).await.0,
        StatusCode::CREATED
    );
    assert_eq!(
        f.setup
            .send(f.setup.signed(&f.author, "DELETE", &close, ""))
            .await
            .status,
        StatusCode::NO_CONTENT
    );

    // Case 3: writer replaced the comment (rephrase, then replace).
    let renv = comment(&f.writer, &f.post, "I will replace this.");
    let rid = comment_id(&renv);
    send(&f.setup, &f.writer, &renv).await;
    review_with(&f.setup, RephrasingReviewer).await;
    let crep = case_id(&appeal(&f.setup, &f.writer, &rid).await.1);
    let rep = comment(&f.writer, &f.post, "Better version.");
    let repid = comment_id(&rep);
    let rb = json!({"comment": URL_SAFE_NO_PAD.encode(&rep), "replaces": rid}).to_string();
    assert_eq!(
        f.setup
            .send(
                f.setup
                    .signed(&f.writer, "PUT", &format!("/comments/{repid}"), &rb)
            )
            .await
            .status,
        StatusCode::ACCEPTED
    );
    let (st, r) = decide(&f, f.by_mod(), &crep, upheld.clone()).await;
    assert_eq!(
        (st, r["code"].as_str()),
        (StatusCode::CONFLICT, Some("cannot_publish"))
    );
    assert_eq!(
        decide(&f, f.by_mod(), &crep, rejected("Replaced.")).await.0,
        StatusCode::CREATED
    );

    // Case 4: post author's account deleted.
    let p2 = publish(&f.setup, &f.author, "About to leave.").await;
    let h4 = held(&f.setup, &f.writer, &p2).await;
    let c4 = case_id(&appeal(&f.setup, &f.writer, &h4).await.1);
    let era = AccountDeletion::new(f.author.account, f.setup.audience, f.setup.now())
        .sign(&f.author.root)
        .unwrap_or_else(|e| panic!("{e}"));
    let db = json!({"deletion": URL_SAFE_NO_PAD.encode(era.as_bytes())}).to_string();
    let dp = format!(
        "/identity/accounts/{}/deletion",
        hex(f.author.account.as_bytes())
    );
    assert!(
        f.setup
            .send(request("POST", &dp, db, None))
            .await
            .status
            .is_success()
    );
    let (st, r) = decide(&f, f.by_mod(), &c4, upheld.clone()).await;
    assert_eq!(
        (st, r["code"].as_str()),
        (StatusCode::CONFLICT, Some("cannot_publish"))
    );
    assert_eq!(
        decide(&f, f.by_mod(), &c4, rejected("Author gone."))
            .await
            .0,
        StatusCode::CREATED
    );

    // Case 5: writer's account deleted.
    let author2 = f.setup.device().await;
    let writer2 = f.setup.device().await;
    let p3 = publish(&f.setup, &author2, "Still here.").await;
    let h5 = held(&f.setup, &writer2, &p3).await;
    let c5 = case_id(&appeal(&f.setup, &writer2, &h5).await.1);
    let era2 = AccountDeletion::new(writer2.account, f.setup.audience, f.setup.now())
        .sign(&writer2.root)
        .unwrap_or_else(|e| panic!("{e}"));
    let db2 = json!({"deletion": URL_SAFE_NO_PAD.encode(era2.as_bytes())}).to_string();
    let dp2 = format!(
        "/identity/accounts/{}/deletion",
        hex(writer2.account.as_bytes())
    );
    assert!(
        f.setup
            .send(request("POST", &dp2, db2, None))
            .await
            .status
            .is_success()
    );
    let (st, r) = decide(&f, f.by_mod(), &c5, upheld).await;
    assert_eq!(
        (st, r["code"].as_str()),
        (StatusCode::CONFLICT, Some("cannot_publish"))
    );
    assert_eq!(
        decide(&f, f.by_mod(), &c5, rejected("Writer gone."))
            .await
            .0,
        StatusCode::CREATED
    );

    // Staff log holds case_read and case_decide; no comment or explanation
    // text appears anywhere in the serialized entries.
    staff(
        &f.setup,
        f.by_mod(),
        "GET",
        &format!("/moderation/cases/{cdel}"),
        None,
    )
    .await;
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
