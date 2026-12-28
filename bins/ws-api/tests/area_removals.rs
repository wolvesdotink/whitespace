//! A moderator takes a place off a post, with the real posts, moderation,
//! notifications, staff and identity modules.

use crate::common;

use axum::http::StatusCode;
use common::comments::publish;
use common::notifications;
use common::reports::{Site, id, removal};
use serde_json::{Value, json};
use sqlx::PgPool;

fn takes_off(area: &str) -> Value {
    let mut decision = removal();
    decision["outcome"] = json!("area_removed");
    decision["rule"] = json!("privacy");
    decision["area"] = json!(area);
    decision
}

/// What the hub answers the owner of `post`, who says that it is about `area`.
async fn say(site: &Site, post: &str, area: Value) -> StatusCode {
    let path = format!("/posts/{post}/area");
    let reply = site
        .send(&site.owner, "PUT", &path, &json!({"area": area}))
        .await;
    if reply.status == StatusCode::CONFLICT {
        assert_eq!(reply.json()["code"], "area_removed");
    }
    reply.status
}

/// The place that everybody reads on the post, which stays.
async fn place(site: &Site, post: &str) -> Value {
    let path = format!("/posts/{post}");
    let read = site.setup.call(&site.reporter, "GET", &path).await;
    assert_eq!(read.status, StatusCode::OK, "{:?}", read.body);
    read.json()["area"]["id"].clone()
}

const TAKEN: StatusCode = StatusCode::NO_CONTENT;
const REFUSED: StatusCode = StatusCode::CONFLICT;

#[sqlx::test(migrations = false)]
async fn a_wrong_place_goes_and_the_post_stays_until_a_complaint_gives_it_back(pool: PgPool) {
    let site = Site::start(pool).await;
    let post = publish(&site.setup, &site.owner, "Moss.").await;
    assert_eq!(say(&site, &post, json!("q1731")).await, TAKEN);
    let content = json!({"kind": "post", "author": id(&site.owner), "post_id": post});
    let case_id = site.case_of(json!({"post_id": post}), content).await;
    let read = format!("/moderation/cases/{case_id}/post");
    let shown = site.staff("GET", &read, None).await["area"].clone();
    assert_eq!(shown["name"], json!({"de": "Dresden", "en": "Dresden"}));

    // The author changes it before the decision: nobody saw that one.
    assert_eq!(say(&site, &post, json!("q2079")).await, TAKEN);
    let path = format!("/moderation/cases/{case_id}/decision");
    let stale = site
        .try_staff("POST", &path, Some(takes_off("q1731")))
        .await;
    assert_eq!(stale.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(stale.1["pointer"], "/area");
    assert_eq!(place(&site, &post).await, "q2079");

    let decided = site.decide(&case_id, takes_off("q2079")).await;
    assert_eq!(
        (&decided["area"]["id"], &decided["withheld"]),
        (&json!("q2079"), &json!(false))
    );
    // A repeat finds the place gone and the same decision.
    assert_eq!(site.decide(&case_id, takes_off("q2079")).await, decided);
    assert_eq!(place(&site, &post).await, Value::Null);
    assert_eq!(say(&site, &post, json!("q2079")).await, REFUSED);
    assert_eq!(say(&site, &post, json!("de-sn")).await, TAKEN);
    assert_eq!(say(&site, &post, Value::Null).await, TAKEN);

    let told = notifications::told(&site.setup, &site.owner, 0).await;
    let about: Vec<_> = told.into_iter().map(|(_, about)| about).collect();
    assert_eq!(about, [json!({"kind": "area_removed", "case_id": case_id})]);
    let statement = site.own(&site.owner, "/moderation/statements").await["statements"][0].clone();
    assert_eq!(statement["outcome"], "area_removed");
    assert_eq!(statement["area"], decided["area"]);
    assert_eq!(statement["complaint"]["state"], "possible");
    let report = site.own(&site.reporter, "/moderation/reports").await["reports"][0].clone();
    assert_eq!(report["decision"]["outcome"], "area_removed");

    // It warns nobody.
    let other = publish(&site.setup, &site.owner, "Fern.").await;
    let content = json!({"kind": "post", "author": id(&site.owner), "post_id": other});
    let next = site.case_of(json!({"post_id": other}), content).await;
    let next = site
        .staff("GET", &format!("/moderation/cases/{next}"), None)
        .await;
    assert_eq!(next["author_record"]["removals"], json!([]));

    site.reverse(&site.owner, json!({"case_id": case_id}), None)
        .await;
    assert_eq!(place(&site, &post).await, "q2079");
    assert_eq!(say(&site, &post, json!("q2079")).await, TAKEN);
}
