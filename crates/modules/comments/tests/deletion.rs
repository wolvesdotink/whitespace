//! What account deletion, post deletion and the export do with comments,
//! and which of the comments in every state the module answers as
//! published to other modules. A deletion commits first and publishes its
//! event; the module's handler removes the rows when the outbox runs.

use crate::common;

use axum::http::StatusCode;
use common::*;
use serde_json::{Value, json};
use ws_comments::CommentRecords;
use ws_core::{CommentOf, PublishedComments, ReviewReason, ReviewVerdict};
use ws_protocol::{AccountId, ContentId};

/// Comments of `writer` on `post` of `author` in every state: published,
/// waiting, sent back, held, hidden, withheld, deleted, and one that
/// replaced the one sent back. Returns the ids of those still shown to the
/// writer, the withheld one last.
async fn every_state(
    site: &Site,
    writer: &Writer,
    (post, author): (ContentId, AccountId),
    tag: &str,
) -> Vec<String> {
    let published = writer.comment(post, &format!("Published {tag}."));
    let rephrase = writer.comment(post, &format!("rephrase {tag}."));
    let held = writer.comment(post, &format!("hold {tag}."));
    let deleted = writer.comment(post, &format!("Deleted {tag}."));
    let hidden = writer.comment(post, &format!("Hidden {tag}."));
    let withheld = writer.comment(post, &format!("Withheld {tag}."));
    for envelope in [&published, &rephrase, &held, &deleted, &hidden, &withheld] {
        site.comment(writer.account, envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
    }
    site.review().await;
    site.call(
        "PUT",
        &format!("/comments/{}/hidden", comment_id(&hidden)),
        Some(author),
    )
    .await
    .assert_status(StatusCode::NO_CONTENT);
    assert!(site.withhold(&comment_id(&withheld), [7; 16]).await);
    site.delete(writer.account, &comment_id(&deleted))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    let second = writer.comment(post, &format!("rephrase again {tag}."));
    site.replace(writer.account, &second, &comment_id(&rephrase))
        .await
        .assert_status(StatusCode::ACCEPTED);
    site.review().await;
    let waiting = writer.comment(post, &format!("Waiting {tag}."));
    site.comment(writer.account, &waiting)
        .await
        .assert_status(StatusCode::ACCEPTED);
    vec![
        comment_id(&published),
        comment_id(&held),
        comment_id(&second),
        comment_id(&waiting),
        comment_id(&hidden),
        comment_id(&withheld),
    ]
}

async fn rows(site: &Site) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM comments.comments")
        .fetch_one(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
}

#[sqlx::test(migrations = false)]
async fn a_deleted_account_takes_its_comments_in_every_state(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let bob = site.writer(account(2), 2).await;
    every_state(&site, &ada, (post, account(9)), "ada").await;
    let kept = every_state(&site, &bob, (post, account(9)), "bob").await;
    site.close(account(9), post)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    assert!(site.rows_naming(ada.account).await > 0);
    let bobs_rows = rows(&site).await - site.rows_naming(ada.account).await;

    site.delete_account(ada.account).await;
    // Before the handler runs, the page already leaves them out.
    assert_eq!(site.all_published(post, 50).await, [kept[0].clone()]);
    site.run_outbox().await;
    assert_eq!(site.rows_naming(ada.account).await, 0);
    assert_eq!(rows(&site).await, bobs_rows);
    assert_eq!(site.decisions(ada.account).await, []);
    assert_eq!(site.decisions(bob.account).await.len(), 3);
    // Bob's comments stay, in their states.
    assert_eq!(site.all_published(post, 50).await, [kept[0].clone()]);
    assert_eq!(site.mine(bob.account, "").await.comment_ids().len(), 4);
    // The post's position counter stays: bob's waiting comment and his
    // next one come after.
    site.open(account(9), post)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.set_time(START + 1).await;
    let next = bob.comment(post, "After.");
    site.comment(bob.account, &next)
        .await
        .assert_status(StatusCode::ACCEPTED);
    site.review().await;
    assert_eq!(
        site.all_published(post, 50).await,
        [kept[0].clone(), kept[3].clone(), comment_id(&next)]
    );
}

#[sqlx::test(migrations = false)]
async fn a_deleted_account_takes_the_comments_on_its_posts(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let ada = site.writer(account(1), 1).await;
    let theirs = post("the author's photo");
    let other = post("another author's photo");
    site.publish_post(theirs, account(9)).await;
    site.publish_post(other, account(8)).await;
    every_state(&site, &ada, (theirs, account(9)), "on theirs").await;
    let kept = every_state(&site, &ada, (other, account(8)), "on other").await;
    site.close(account(9), theirs)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    assert!(site.rows_naming(account(9)).await > 0);

    site.delete_account(account(9)).await;
    site.run_outbox().await;
    assert_eq!(site.rows_naming(account(9)).await, 0);
    assert_eq!(site.rows_of_post(theirs).await, 0);
    // The writer's comments elsewhere stay.
    assert_eq!(site.all_published(other, 50).await, [kept[0].clone()]);
    let mine = site.mine(ada.account, "").await.comment_ids();
    assert_eq!(mine.len(), 4);
    assert!(mine.iter().all(|id| kept.contains(id)));
}

#[sqlx::test(migrations = false)]
async fn a_deleted_post_takes_its_comments_in_every_state(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let ada = site.writer(account(1), 1).await;
    let gone = post("gone");
    let kept_post = post("kept");
    site.publish_post(gone, account(9)).await;
    site.publish_post(kept_post, account(9)).await;
    every_state(&site, &ada, (gone, account(9)), "gone").await;
    let kept = every_state(&site, &ada, (kept_post, account(9)), "kept").await;
    site.close(account(9), gone)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    assert!(site.rows_of_post(gone).await > 0);
    let before = site.rows_of_post(kept_post).await;

    site.delete_post(gone).await;
    site.page(gone, "")
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    site.run_outbox().await;
    assert_eq!(site.rows_of_post(gone).await, 0);
    assert_eq!(site.rows_of_post(kept_post).await, before);
    assert_eq!(site.all_published(kept_post, 50).await, [kept[0].clone()]);
    // Running the handlers again changes nothing.
    site.run_outbox().await;
    assert_eq!(site.rows_of_post(kept_post).await, before);
}

#[sqlx::test(migrations = false)]
async fn what_the_review_decided_outlives_its_comment_by_184_days(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let ada = site.writer(account(1), 1).await;
    let (kept_post, gone) = (post("kept"), post("gone"));
    for post in [kept_post, gone] {
        site.publish_post(post, account(9)).await;
    }
    let stands = ada.comment(kept_post, "hold me.");
    let deleted = ada.comment(kept_post, "hold me too.");
    let with_post = ada.comment(gone, "rephrase me.");
    let passed = ada.comment(kept_post, "The light is lovely.");
    for envelope in [&stands, &deleted, &with_post, &passed] {
        site.comment(ada.account, envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
    }
    site.review().await;
    site.delete(ada.account, &comment_id(&deleted))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.delete_post(gone).await;
    site.run_outbox().await;

    let threat = ReviewVerdict::Held(ReviewReason::Threat);
    let mut expected = [
        (comment_id(&stands), Some(kept_post), threat, true),
        (comment_id(&deleted), Some(kept_post), threat, false),
        (
            comment_id(&with_post),
            None,
            ReviewVerdict::Rephrase(ReviewReason::Mockery),
            false,
        ),
    ];
    expected.sort_by(|a, b| a.0.cmp(&b.0));
    // By their ids: the second of a decision is not the test's to say.
    let read = || async {
        let decisions = site.decisions(ada.account).await.into_iter();
        let mut found: Vec<_> = decisions
            .map(|d| (d.comment_id.to_text(), d.post_id, d.verdict, d.appealable))
            .collect();
        found.sort_by(|a, b| a.0.cmp(&b.0));
        found
    };
    let clear = || async {
        ws_comments::clear_decisions(&site.state)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    };
    clear().await;
    assert_eq!(read().await, expected);
    assert_eq!(site.decisions(account(9)).await, [], "the post's author");

    sqlx::query("UPDATE comments.review_decisions SET decided_at = decided_at - 184 * 86400")
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    clear().await;
    assert_eq!(
        read().await,
        [(comment_id(&stands), Some(kept_post), threat, true)]
    );
}

#[sqlx::test(migrations = false)]
async fn the_export_holds_every_own_comment_with_its_state_and_reason(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let bob = site.writer(account(2), 2).await;
    let mut sent = Vec::new();
    for (i, text) in [
        "Published.",
        "rephrase this.",
        "hold this.",
        "Deleted.",
        "Hidden.",
    ]
    .iter()
    .enumerate()
    {
        site.set_time(START + i as u64).await;
        let envelope = ada.comment(post, text);
        site.comment(ada.account, &envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
        sent.push(envelope);
    }
    site.set_time(START + 10).await;
    site.review().await;
    site.delete(ada.account, &comment_id(&sent[3]))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.call(
        "PUT",
        &format!("/comments/{}/hidden", comment_id(&sent[4])),
        Some(account(9)),
    )
    .await
    .assert_status(StatusCode::NO_CONTENT);
    site.set_time(START + 11).await;
    let rephrased = ada.comment(post, "Put better.");
    site.replace(ada.account, &rephrased, &comment_id(&sent[1]))
        .await
        .assert_status(StatusCode::ACCEPTED);
    // Bob's comment and the comment under ada's own post are not ada's.
    let theirs = post_of_ada(&site, ada.account).await;
    site.comment(bob.account, &bob.comment(theirs, "Bob's."))
        .await
        .assert_status(StatusCode::ACCEPTED);
    site.comment(bob.account, &bob.comment(post, "Bob's too."))
        .await
        .assert_status(StatusCode::ACCEPTED);

    sqlx::query("UPDATE comments.comments SET appeal = 'open' WHERE state = 'held'")
        .execute(&site.pool)
        .await
        .unwrap();

    let records = site.export(ada.account).await;
    let id = |envelope: &[u8]| comment_id(envelope);
    // The answer for one comment also holds what it takes to verify it, and the
    // export what the signed bytes say.
    let own = async |envelope: &[u8], text: &str| {
        let mut own = site.own(ada.account, &id(envelope)).await.body;
        own.as_object_mut().unwrap().remove("directory");
        own["words"] = json!([text]);
        own
    };
    let published = own(&sent[0], "Published.").await;
    let record = |kind: &str, data: Value| json!({"kind": kind, "data": data});
    assert_eq!(
        records,
        [
            record("comment", published.clone()),
            // A deleted comment's row keeps its id, its post and its
            // receipt time about it, and the export carries each.
            record(
                "deleted_comment",
                json!({
                    "comment_id": id(&sent[1]),
                    "post_id": post.to_text(),
                    "received_at": START + 1,
                })
            ),
            record("comment", own(&sent[2], "hold this.").await),
            record(
                "deleted_comment",
                json!({
                    "comment_id": id(&sent[3]),
                    "post_id": post.to_text(),
                    "received_at": START + 3,
                })
            ),
            record("comment", own(&sent[4], "Hidden.").await),
            record("comment", own(&rephrased, "Put better.").await),
        ]
    );
    // What the records say, not only that they match the routes.
    assert_eq!(records[0]["data"]["state"], "published");
    assert_eq!(records[0]["data"]["published_at"], START + 10);
    assert!(records[0]["data"]["record"].is_string());
    assert_eq!(records[0]["data"]["comment"], b64(&sent[0]));
    assert_eq!(records[2]["data"]["state"], "held");
    assert_eq!(records[2]["data"]["reason"], "threat");
    assert_eq!(records[2]["data"]["appeal"], "open");
    assert_eq!(records[4]["data"]["state"], "hidden");
    assert_eq!(records[4]["data"]["reason"], Value::Null);
    assert_eq!(records[4]["data"]["published_at"], START + 10);
    assert_eq!(records[5]["data"]["state"], "waiting");
    assert_eq!(records[5]["data"]["replaces"], id(&sent[1]));
    assert_eq!(records[5]["data"]["record"], Value::Null);
    // For whom each of ada's own posts takes comments, where not from all.
    let (closed, limited) = (theirs, self::post("another"));
    site.publish_post(limited, ada.account).await;
    site.close(ada.account, closed).await;
    site.limit(ada.account, limited).await;
    let mut limits = [(closed, "nobody"), (limited, "followers")];
    limits.sort_by_key(|(id, _)| id.to_bytes());
    let limits = limits.map(|(id, from)| {
        let data = json!({"post_id": id.to_text(), "comments_from": from});
        record("comment_limit", data)
    });
    assert_eq!(site.export(ada.account).await[6..], limits);
    // Bob's export holds only bob's.
    assert_eq!(site.export(bob.account).await.len(), 2);
}

/// A post of ada's own.
async fn post_of_ada(site: &Site, ada: AccountId) -> ContentId {
    let theirs = post("ada's photo");
    site.publish_post(theirs, ada).await;
    theirs
}

#[sqlx::test(migrations = false)]
async fn the_export_pages_through_many_comments_oldest_first(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let mut ids = Vec::new();
    for i in 0..205u64 {
        site.set_time(START + i / 2).await;
        let envelope = ada.comment(post, &format!("Comment {i}."));
        site.comment(ada.account, &envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
        ids.push((START + i / 2, comment_id(&envelope)));
        // A writer has at most 20 waiting comments: publish them in
        // twenties.
        if i % 20 == 19 {
            site.review_until_idle().await;
        }
    }
    site.review_until_idle().await;
    ids.sort();
    let records = site.export(ada.account).await;
    let exported: Vec<(u64, String)> = records
        .iter()
        .map(|r| {
            (
                r["data"]["received_at"].as_u64().unwrap_or_default(),
                r["data"]["comment_id"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            )
        })
        .collect();
    assert_eq!(exported, ids);
}

#[sqlx::test(migrations = false)]
async fn only_a_published_comment_answers_as_published_with_its_writer_and_post(
    pool: sqlx::PgPool,
) {
    let site = Site::start(pool).await;
    let ada = site.writer(account(1), 1).await;
    let under = post("under");
    site.publish_post(under, account(9)).await;
    let mut ids = every_state(&site, &ada, (under, account(9)), "all").await;
    ids.push(post("never sent").to_text());
    let mut conn = site
        .pool
        .acquire()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let mut answered = Vec::new();
    for id in &ids {
        let id = ContentId::from_text(id).unwrap_or_else(|err| panic!("{err:?}"));
        answered.push(
            CommentRecords
                .published_comment(&mut conn, &id, false)
                .await
                .unwrap_or_else(|err| panic!("{err}")),
        );
    }
    let published = CommentOf {
        writer: account(1),
        post_id: under,
        project: None,
    };
    // Published, held, the rephrasing, waiting, hidden, withheld, and
    // never sent.
    assert_eq!(
        answered,
        [Some(published), None, None, None, None, None, None]
    );
}
