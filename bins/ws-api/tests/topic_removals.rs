//! A moderator takes a wrong topic off a post, with the real posts, moderation,
//! notifications, staff and identity modules.

use crate::common;

use axum::http::StatusCode;
use common::comments::publish;
use common::notifications;
use common::reports::{Site, id, removal, reversed};
use serde_json::{Value, json};
use sqlx::PgPool;

fn takes_off(topic: &str) -> Value {
    let mut decision = removal();
    decision["outcome"] = json!("topic_removed");
    decision["rule"] = json!("other");
    decision["topic"] = json!(topic);
    decision
}

impl Site {
    /// What the hub answers the owner, who gives the post `topic`.
    async fn give(&self, post: &str, topic: Value) -> StatusCode {
        let path = format!("/posts/{post}/topic");
        let body = json!({"topic": topic});
        let reply = self.send(&self.owner, "PUT", &path, &body).await;
        if reply.status == StatusCode::CONFLICT {
            assert_eq!(reply.json()["code"], "topic_removed");
        }
        reply.status
    }

    /// The topic everybody reads on the post, which stays.
    async fn topic(&self, post: &str) -> Value {
        let read = self
            .setup
            .call(&self.reporter, "GET", &format!("/posts/{post}"))
            .await;
        assert_eq!(read.status, StatusCode::OK, "{:?}", read.body);
        read.json()["topic"].clone()
    }

    async fn removal_case(&self, post: &str) -> String {
        let content = json!({"kind": "post", "author": id(&self.owner), "post_id": post});
        self.case_of(json!({"post_id": post}), content).await
    }
}

const TAKEN: StatusCode = StatusCode::NO_CONTENT;
const REFUSED: StatusCode = StatusCode::CONFLICT;

#[sqlx::test(migrations = false)]
async fn a_wrong_topic_goes_and_the_post_stays_until_a_complaint_gives_it_back(pool: PgPool) {
    let site = Site::start(pool).await;
    let post = publish(&site.setup, &site.owner, "Moss.").await;
    assert_eq!(site.give(&post, json!("music")).await, TAKEN);
    let case_id = site.removal_case(&post).await;
    let read = format!("/moderation/cases/{case_id}/post");
    assert_eq!(site.staff("GET", &read, None).await["topic"], "music");

    // The author changes it before the decision: nobody saw that one.
    assert_eq!(site.give(&post, json!("film")).await, TAKEN);
    let path = format!("/moderation/cases/{case_id}/decision");
    let stale = site
        .try_staff("POST", &path, Some(takes_off("music")))
        .await;
    assert_eq!(stale.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(stale.1["pointer"], "/topic");
    assert_eq!(site.topic(&post).await, "film");

    let decided = site.decide(&case_id, takes_off("film")).await;
    assert_eq!(
        (&decided["topic"], &decided["withheld"]),
        (&json!("film"), &json!(false))
    );
    // A repeat finds the topic gone and the same decision.
    assert_eq!(site.decide(&case_id, takes_off("film")).await, decided);
    assert_eq!(site.topic(&post).await, Value::Null);
    let film = site
        .setup
        .call(&site.owner, "GET", "/posts/by-topic/film")
        .await;
    assert_eq!(film.json()["posts"], json!([]));
    assert_eq!(site.give(&post, json!("film")).await, REFUSED);
    assert_eq!(site.give(&post, Value::Null).await, TAKEN);

    let told = notifications::told(&site.setup, &site.owner, 0).await;
    let about: Vec<_> = told.into_iter().map(|(_, about)| about).collect();
    assert_eq!(
        about,
        [json!({"kind": "topic_removed", "case_id": case_id})]
    );
    let statement = site.own(&site.owner, "/moderation/statements").await["statements"][0].clone();
    assert_eq!(statement["outcome"], "topic_removed");
    assert_eq!(statement["topic"], "film");
    assert_eq!(statement["complaint"]["state"], "possible");
    let report = site.own(&site.reporter, "/moderation/reports").await["reports"][0].clone();
    assert_eq!(report["decision"]["outcome"], "topic_removed");

    // It warns nobody.
    let other = publish(&site.setup, &site.owner, "Fern.").await;
    let next = format!("/moderation/cases/{}", site.removal_case(&other).await);
    let record = site.staff("GET", &next, None).await["author_record"].clone();
    assert_eq!(record["removals"], json!([]));

    site.reverse(&site.owner, json!({"case_id": case_id}), None)
        .await;
    assert_eq!(site.topic(&post).await, "film");
    assert_eq!(site.give(&post, json!("film")).await, TAKEN);
}

#[sqlx::test(migrations = false)]
async fn a_reversal_leaves_the_topic_the_author_chose_since(pool: PgPool) {
    let site = Site::start(pool).await;
    let post = publish(&site.setup, &site.owner, "Moss.").await;
    assert_eq!(site.give(&post, json!("music")).await, TAKEN);
    let case_id = site.removal_case(&post).await;
    site.decide(&case_id, takes_off("music")).await;
    assert_eq!(site.give(&post, json!("nature")).await, TAKEN);

    let of = json!({"case_id": case_id});
    let complaint = site.contest(&site.owner, of).await;
    site.staff("POST", &complaint, Some(reversed(None))).await;
    assert_eq!(site.topic(&post).await, "nature");
    assert_eq!(site.give(&post, json!("music")).await, TAKEN);
}
