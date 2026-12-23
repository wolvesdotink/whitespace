//! A reported post that its author deletes before the decision, with the
//! real posts, moderation, staff and identity modules.

mod common;

use axum::http::StatusCode;
use common::comments::publish;
use common::reports::Site;
use serde_json::{Value, json};
use sqlx::PgPool;

#[sqlx::test(migrations = false)]
async fn a_reported_post_its_author_deletes_stays_for_its_case_alone_and_not_for_good(
    pool: PgPool,
) {
    let site = Site::start(pool.clone()).await;
    let mut posts = Vec::new();
    let mut cases = Vec::new();
    let author = common::devices::hex(site.owner.account.as_bytes());
    for text in [
        "Good night.",
        "My brother again.",
        "Such a brother.",
        "A poem.",
    ] {
        posts.push(publish(&site.setup, &site.owner, text).await);
    }
    for post in &posts[1..] {
        let content = json!({"kind": "post", "post_id": post, "author": author});
        cases.push(site.case_of(json!({ "post_id": post }), content).await);
    }
    let removal = json!({"outcome": "removed", "ground": "guideline", "rule": "harassment",
                         "explanation": "It mocks a person."});
    site.decide(&cases[2], removal.clone()).await;
    site.reverse(&site.owner, json!({"case_id": cases[2]}), None)
        .await;
    let served = site
        .setup
        .send(common::get(&format!("/posts/{}", posts[1])));
    let served = served.await.json();
    for post in &posts {
        let path = format!("/posts/{post}");
        let deletion = site.setup.call(&site.owner, "DELETE", &path).await;
        assert_eq!(deletion.status, StatusCode::NO_CONTENT);
    }
    // Its likes and comments go now, as those of any deleted post.
    let told: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ws_core.events WHERE topic = 'posts.post_deleted'",
    )
    .fetch_one(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(told, 4);
    let round = async || {
        let released = ws_posts::release_kept(&site.setup.state).await;
        assert_eq!(released, Ok(()));
    };
    let shown = async |case: &String| {
        let path = format!("/moderation/cases/{case}/post");
        let post = site.staff("GET", &path, None).await;
        (post["state"].clone(), post["post"].clone())
    };
    let withheld = async |post: &String| {
        let path = format!("/posts/withheld/{post}");
        site.setup.call(&site.owner, "GET", &path).await.status
    };
    round().await;
    assert_eq!(
        shown(&cases[0]).await,
        (json!("deleted"), served["post"].clone())
    );
    assert_eq!(shown(&cases[2]).await.0, "gone", "a reversed removal");

    // Nobody else can tell it from a post that no one reported.
    for post in &posts {
        let read = site
            .setup
            .send(common::get(&format!("/posts/{post}")))
            .await;
        assert_eq!(read.status, StatusCode::NOT_FOUND);
        assert_eq!(withheld(post).await, StatusCode::NOT_FOUND);
    }
    let export = site.export(&site.owner).await;
    let deleted: Vec<Value> = export
        .lines()
        .filter(|line| line.contains("\"deleted_post\""))
        .map(|line| serde_json::from_str(line).unwrap_or(Value::Null))
        .collect();
    let members = |of: &Value| {
        let names = of.as_object().into_iter().flatten();
        names.map(|(name, _)| name.clone()).collect::<Vec<_>>()
    };
    assert_eq!(deleted.len(), 4, "{export}");
    for (post, id) in deleted.iter().zip(&posts) {
        // In the order of publication, as deleted posts are.
        assert_eq!(post.pointer("/data/post_id"), Some(&json!(id)));
        for part in ["/data", "/data/request"] {
            let [post, unreported] = [post, &deleted[0]].map(|of| of.pointer(part));
            let [post, unreported] =
                [post, unreported].map(|of| members(of.unwrap_or(&Value::Null)));
            assert!(!post.is_empty() && post == unreported, "{export}");
        }
    }

    // Without a removal it goes. A removal keeps it while its author, who
    // can read it from then on, may complain.
    let cleared = json!({"outcome": "no_action", "explanation": "It names nobody."});
    site.decide(&cases[0], cleared).await;
    let removed = site.decide(&cases[1], removal).await;
    assert_eq!(removed["withheld"], true);
    for (days, state) in [(183, "withheld_deleted"), (184, "gone")] {
        sqlx::query(
            "UPDATE moderation.decisions
             SET decided_at = floor(extract(epoch FROM now()))::bigint - $1 * 86400",
        )
        .bind(days)
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        round().await;
        assert_eq!(shown(&cases[0]).await.0, "gone", "{days} days");
        assert_eq!(shown(&cases[1]).await.0, state, "{days} days");
        let read = if state == "gone" {
            StatusCode::NOT_FOUND
        } else {
            StatusCode::OK
        };
        assert_eq!(withheld(&posts[2]).await, read, "{days} days");
    }
}
