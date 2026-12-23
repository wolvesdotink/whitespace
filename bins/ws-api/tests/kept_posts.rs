//! A reported post that its author deletes before the decision, with the
//! real posts, moderation, staff and identity modules.

mod common;

use axum::http::StatusCode;
use common::comments::publish;
use common::reports::{Site, removed, text};
use common::staff::{enrolled_owner, staff_reply};
use common::storage::{photo_post, start_hosted};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::ContentId;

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

#[sqlx::test(migrations = false)]
async fn the_photo_of_a_withheld_or_kept_post_is_shown_to_moderators_alone(pool: PgPool) {
    let moderator =
        SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|e| panic!("{e}"));
    let (setup, _hosted, _dir) = start_hosted(&pool, Some(moderator.verifying_key())).await;
    let site = Site {
        moderator_id: enrolled_owner(&setup, &moderator).await,
        owner: setup.device().await,
        reporter: setup.device().await,
        setup,
        moderator,
    };
    let author = common::devices::hex(site.owner.account.as_bytes());
    // PNGs of 64 by 64 pixels.
    let photos = [1, 2].map(|seed| common::images::png(83 + 64 * 193 + 5, seed));
    let mut posts = Vec::new();
    let mut cases = Vec::new();
    for photo in &photos {
        let post = photo_post(&site.setup, &site.owner, photo).await;
        let content = json!({"kind": "post", "post_id": post, "author": author});
        cases.push(site.case_of(json!({ "post_id": post }), content).await);
        posts.push(post);
    }
    let public = async |photo: &[u8]| {
        let id = ContentId::of(photo).to_text();
        let object = common::get(&format!("/hosted-storage/v1/objects/{id}"));
        site.setup.send(object).await.status
    };
    let shown = async |case: &str, photo: &[u8]| {
        let id = ContentId::of(photo).to_text();
        let path = format!("/moderation/cases/{case}/post/images/{id}");
        let by = (&site.moderator, site.moderator_id.as_str());
        let reply = staff_reply(&site.setup, by, "GET", &path, None).await;
        (reply.status == StatusCode::OK).then(|| {
            assert_eq!(reply.header("x-content-type-options"), "nosniff");
            reply.body.to_vec()
        })
    };

    site.decide(&cases[0], removed()).await;
    site.run_outbox().await;
    assert_eq!(public(&photos[0]).await, StatusCode::NOT_FOUND);
    assert_eq!(
        shown(&cases[0], &photos[0]).await.as_ref(),
        Some(&photos[0])
    );
    // A case shows the images of its own post alone.
    assert_eq!(shown(&cases[0], &photos[1]).await, None);
    site.reverse(&site.owner, json!({"case_id": cases[0]}), None)
        .await;
    site.run_outbox().await;
    let renewal = ws_media::renew_leases(&site.setup.state).await;
    assert!(renewal.is_ok_and(|report| report.failed == 0));
    assert_eq!(public(&photos[0]).await, StatusCode::OK);

    let path = format!("/posts/{}", posts[1]);
    let deletion = site.setup.call(&site.owner, "DELETE", &path).await;
    assert_eq!(deletion.status, StatusCode::NO_CONTENT);
    site.run_outbox().await;
    assert_eq!(public(&photos[1]).await, StatusCode::NOT_FOUND);
    assert_eq!(
        shown(&cases[1], &photos[1]).await.as_ref(),
        Some(&photos[1])
    );
    let log = site.staff("GET", "/staff/log", None).await;
    assert_eq!(
        (&log["entries"][0]["action"], &log["entries"][0]["resource"]),
        (&json!("case_read"), &json!(cases[1]))
    );
    // To its account, the manifest is as deleted as that of any deleted post.
    let export = site.export(&site.owner).await;
    for (case, listed) in cases.iter().zip([true, false]) {
        let path = format!("/moderation/cases/{case}/post");
        let manifest = text(&site.staff("GET", &path, None).await["manifest"]);
        assert!(!manifest.is_empty());
        assert_eq!(export.contains(&manifest), listed);
    }
    let cleared = json!({"outcome": "no_action", "explanation": "It shows nobody."});
    site.decide(&cases[1], cleared).await;
    let released = ws_posts::release_kept(&site.setup.state).await;
    assert_eq!(released, Ok(()));
    assert_eq!(shown(&cases[1], &photos[1]).await, None);
}
