//! A moderator marks an advertisement that its author did not label, with the
//! real posts, moderation, notifications, staff and identity modules. That of a
//! story is in `story_reports.rs`, whose hub clock the tests set.

use crate::common;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::comments::publish;
use common::devices::now;
use common::notifications;
use common::reports::{Site, id, removal};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_protocol::ContentId;
use ws_protocol::post::{Block, Post, TextBlock};

fn marks() -> Value {
    let mut decision = removal();
    decision["outcome"] = json!("marked_as_ad");
    decision["rule"] = json!("unlabelled_ad");
    decision
}

impl Site {
    /// The case of a report that `post` lacks its label.
    async fn case(&self, post: &str) -> String {
        let content = json!({"kind": "post", "author": id(&self.owner), "post_id": post});
        let named = json!({"post_id": post, "category": "unlabelled_ad"});
        self.case_of(named, content).await
    }

    /// Where the hub refuses the mark in the case `case_id`.
    async fn refuses(&self, case_id: &str) -> Value {
        let path = format!("/moderation/cases/{case_id}/decision");
        let (status, answer) = self.try_staff("POST", &path, Some(marks())).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        answer["pointer"].clone()
    }

    /// The mark of the one post that `path` lists, for a reader.
    async fn listed_at(&self, path: &str) -> Value {
        let read = self.setup.call(&self.reporter, "GET", path).await;
        assert_eq!(read.status, StatusCode::OK, "{path}: {:?}", read.body);
        read.json()["posts"][0]["marked_as_ad"].clone()
    }
}

#[sqlx::test(migrations = false)]
async fn an_unlabelled_advertisement_stays_with_the_mark_until_a_complaint_takes_it_off(
    pool: PgPool,
) {
    let site = Site::start(pool).await;
    let post = publish(&site.setup, &site.owner, "Buy this moss.").await;
    let case_id = site.case(&post).await;
    let decided = site.decide(&case_id, marks()).await;
    assert_eq!(decided["withheld"], json!(false));
    // A repeat finds the mark there and the same decision.
    assert_eq!(site.decide(&case_id, marks()).await, decided);
    let again = site.case(&post).await;
    assert_eq!(site.refuses(&again).await, "/outcome");

    let author = id(&site.owner);
    let lists = [
        format!("/posts/by-account/{author}"),
        "/posts/search?q=moss".to_owned(),
    ];
    for list in &lists {
        assert_eq!(site.listed_at(list).await, json!(true), "{list}");
    }
    let read = format!("/moderation/cases/{case_id}/post");
    let shown = site.staff("GET", &read, None).await;
    assert_eq!(shown["marked_as_ad"], json!(true));
    let exported = site.export(&site.owner).await;
    assert!(exported.contains(r#""marked_as_ad":true"#), "{exported}");

    let told = notifications::told(&site.setup, &site.owner, 0).await;
    let about: Vec<_> = told.into_iter().map(|(_, about)| about).collect();
    assert_eq!(about, [json!({"kind": "marked_as_ad", "case_id": case_id})]);
    let statement = site.own(&site.owner, "/moderation/statements").await["statements"][0].clone();
    assert_eq!(statement["outcome"], "marked_as_ad");
    assert_eq!(statement["complaint"]["state"], "possible");
    let reports = site.own(&site.reporter, "/moderation/reports").await;
    let outcomes = reports["reports"].as_array().into_iter().flatten();
    let outcomes: Vec<_> = outcomes
        .filter_map(|r| r["decision"]["outcome"].as_str())
        .collect();
    assert_eq!(outcomes, ["marked_as_ad"]);
    // It warns nobody.
    let next = format!("/moderation/cases/{again}");
    let record = site.staff("GET", &next, None).await["author_record"].clone();
    assert_eq!(record["removals"], json!([]));

    site.reverse(&site.owner, json!({"case_id": case_id}), None)
        .await;
    for list in &lists {
        assert_eq!(site.listed_at(list).await, Value::Null, "{list}");
    }
}

#[sqlx::test(migrations = false)]
async fn a_post_with_the_mark_can_be_deleted_and_published_again_with_the_label(pool: PgPool) {
    let site = Site::start(pool).await;
    let post = publish(&site.setup, &site.owner, "Buy this moss.").await;
    let case_id = site.case(&post).await;
    site.decide(&case_id, marks()).await;
    let gone = site
        .setup
        .call(&site.owner, "DELETE", &format!("/posts/{post}"))
        .await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{:?}", gone.body);

    let block = TextBlock::new("Buy this moss.").map(Block::Text).unwrap();
    let labelled = Post::new(site.owner.account, now(), None, vec![block])
        .and_then(|post| post.with_paid_partnership(true).sign(&site.owner.key))
        .unwrap();
    let labelled_id = ContentId::of(labelled.as_bytes()).to_text();
    let body = json!({"post": URL_SAFE_NO_PAD.encode(labelled.as_bytes())});
    let path = format!("/posts/{labelled_id}");
    let sent = site.send(&site.owner, "PUT", &path, &body).await;
    assert_eq!(sent.status, StatusCode::CREATED, "{:?}", sent.body);
    let list = format!("/posts/by-account/{}", id(&site.owner));
    assert_eq!(site.listed_at(&list).await, Value::Null);

    // The hub's word does not stand beside the author's own.
    let case_id = site.case(&labelled_id).await;
    assert_eq!(site.refuses(&case_id).await, "/outcome");
}

#[sqlx::test(migrations = false)]
async fn a_post_that_an_order_names_gets_no_mark(pool: PgPool) {
    let site = Site::start(pool).await;
    let post = publish(&site.setup, &site.owner, "Buy this moss.").await;
    let case_id = site.case(&post).await;
    site.enter("AO-1", json!({"post_id": post})).await;
    assert_eq!(site.refuses(&case_id).await, "/outcome");
    let list = format!("/posts/by-account/{}", id(&site.owner));
    assert_eq!(site.listed_at(&list).await, Value::Null);
}

#[sqlx::test(migrations = false)]
async fn a_deleted_post_and_a_profile_get_no_mark(pool: PgPool) {
    let site = Site::start(pool).await;
    let post = publish(&site.setup, &site.owner, "Buy this moss.").await;
    let case_id = site.case(&post).await;
    let path = format!("/posts/{post}");
    let gone = site.setup.call(&site.owner, "DELETE", &path).await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{:?}", gone.body);
    assert_eq!(site.refuses(&case_id).await, "/outcome");

    let words = json!({"handle": "moss", "display_name": "Moss"});
    let saved = site.send(&site.owner, "PUT", "/profiles/me", &words).await;
    assert!(saved.status.is_success(), "{:?}", saved.body);
    let profile = json!({"kind": "profile", "author": id(&site.owner)});
    let named = json!({"account": id(&site.owner)});
    let case_id = site.case_of(named, profile).await;
    assert_eq!(site.refuses(&case_id).await, "/outcome");
}
