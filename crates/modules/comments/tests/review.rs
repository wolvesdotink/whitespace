//! The review: each verdict, what happens without a reviewer or when it
//! fails, and that a review repeated, cut off or run twice at once leaves
//! one outcome. The stand-in reviewer of `tests/common` passes every text
//! except those that start with "rephrase" or "hold".

mod common;

use axum::http::StatusCode;
use common::*;
use ws_comments::Round;
use ws_core::ReviewInput;

fn round(decided: usize, failed: usize, unchanged: usize) -> Round {
    Round {
        decided,
        failed,
        unchanged,
    }
}

#[sqlx::test(migrations = false)]
async fn a_pass_publishes_and_a_sent_back_comment_stays_with_its_writer(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let passed = ada.comment(post, "The light is lovely.");
    let rephrase = ada.comment(post, "rephrase me.");
    let held = ada.comment(post, "hold me.");
    for (i, envelope) in [&passed, &rephrase, &held].iter().enumerate() {
        site.set_time(START + i as u64).await;
        site.comment(ada.account, envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
    }
    site.set_time(START + 4).await;
    assert_eq!(site.review().await, round(3, 0, 0));

    // The reviewer read the text and the language, and nothing else.
    assert_eq!(
        site.reviewer.inputs(),
        [
            ReviewInput::new("The light is lovely.".to_owned(), None),
            ReviewInput::new("rephrase me.".to_owned(), None),
            ReviewInput::new("hold me.".to_owned(), None),
        ]
    );

    let own = site.own(ada.account, &comment_id(&passed)).await;
    let body = own.assert_status(StatusCode::OK);
    assert_eq!(body["state"], "published");
    assert_eq!(body["reason"], serde_json::Value::Null);
    assert_eq!(body["published_at"], START + 4);
    for (envelope, state, reason) in [
        (&rephrase, "rephrase", "mockery"),
        (&held, "held", "threat"),
    ] {
        let own = site.own(ada.account, &comment_id(envelope)).await;
        let body = own.assert_status(StatusCode::OK);
        assert_eq!(body["state"], state);
        assert_eq!(body["reason"], reason);
        assert_eq!(body["published_at"], serde_json::Value::Null);
        // The post's author never sees it.
        site.own(account(9), &comment_id(envelope))
            .await
            .assert_refused(StatusCode::NOT_FOUND, "comment_not_found");
    }
    // Everyone sees the published one, and only that.
    let page = site.page(post, "").await;
    assert_eq!(page.comment_ids(), [comment_id(&passed)]);
    let shown = &page.body["comments"][0];
    assert_eq!(shown["comment"], b64(&passed));
    assert_eq!(shown["published_at"], START + 4);
    assert_eq!(
        shown["record"],
        body_record(&site, ada.account, &passed).await
    );
    // A second round finds nothing to do.
    assert_eq!(site.review().await, Round::default());
    assert_eq!(site.reviewer.inputs().len(), 3);
}

async fn body_record(
    site: &Site,
    account: ws_protocol::AccountId,
    envelope: &[u8],
) -> serde_json::Value {
    site.own(account, &comment_id(envelope)).await.body["record"].clone()
}

#[sqlx::test(migrations = false)]
async fn the_language_of_a_comment_reaches_the_reviewer(pool: sqlx::PgPool) {
    use ws_protocol::comment::Comment;
    use ws_protocol::post::LanguageTag;
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let envelope = Comment::new(
        ada.account,
        post,
        ws_protocol::UnixTime::from_secs(START),
        "Schön.",
    )
    .map(|c| {
        c.with_language(Some(
            LanguageTag::parse("de").unwrap_or_else(|err| panic!("{err}")),
        ))
    })
    .and_then(|c| c.sign(&ada.key))
    .unwrap_or_else(|err| panic!("{err}"));
    site.comment(ada.account, envelope.as_bytes())
        .await
        .assert_status(StatusCode::ACCEPTED);
    site.review().await;
    assert_eq!(
        site.reviewer.inputs(),
        [ReviewInput::new("Schön.".to_owned(), Some("de".to_owned()))]
    );
}

#[sqlx::test(migrations = false)]
async fn without_a_reviewer_comments_wait_until_one_comes(pool: sqlx::PgPool) {
    let site = Site::without_reviewer(pool.clone()).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let envelope = ada.comment(post, "Lovely.");
    site.comment(ada.account, &envelope)
        .await
        .assert_status(StatusCode::ACCEPTED);
    site.set_time(START + 86_400).await;
    assert_eq!(site.review().await, Round::default());
    assert_eq!(
        site.own(ada.account, &comment_id(&envelope)).await.body["state"],
        "waiting"
    );
    assert!(site.page(post, "").await.comment_ids().is_empty());

    // A worker with a reviewer starts on the same database.
    let reviewing = Site::start(pool).await;
    assert_eq!(reviewing.review().await, round(1, 0, 0));
    assert_eq!(
        site.page(post, "").await.comment_ids(),
        [comment_id(&envelope)]
    );
}

#[sqlx::test(migrations = false)]
async fn a_failing_reviewer_leaves_comments_waiting_and_they_publish_once_it_recovers(
    pool: sqlx::PgPool,
) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let envelope = ada.comment(post, "Lovely.");
    site.comment(ada.account, &envelope)
        .await
        .assert_status(StatusCode::ACCEPTED);
    site.reviewer.fail();
    assert_eq!(site.review().await, round(0, 1, 0));
    assert_eq!(
        site.own(ada.account, &comment_id(&envelope)).await.body["state"],
        "waiting"
    );
    // It waits before the next attempt, and longer after each failure.
    assert_eq!(site.review().await, Round::default());
    site.set_time(START + 10).await;
    assert_eq!(site.review().await, round(0, 1, 0));
    site.set_time(START + 29).await;
    assert_eq!(site.review().await, Round::default());
    site.set_time(START + 30).await;
    assert_eq!(site.review().await, round(0, 1, 0));
    assert_eq!(site.reviewer.inputs().len(), 3);
    assert!(site.page(post, "").await.comment_ids().is_empty());

    site.reviewer.recover();
    site.set_time(START + 30 + 3600).await;
    assert_eq!(site.review().await, round(1, 0, 0));
    assert_eq!(
        site.page(post, "").await.comment_ids(),
        [comment_id(&envelope)]
    );
}

#[sqlx::test(migrations = false)]
async fn two_reviews_of_one_comment_at_once_publish_it_once(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let envelope = ada.comment(post, "Lovely.");
    site.comment(ada.account, &envelope)
        .await
        .assert_status(StatusCode::ACCEPTED);
    let mut gate = site.reviewer.gate();
    // Two workers take the same comment, and both reach the reviewer
    // before either records a verdict.
    let (first, second, ()) = tokio::join!(site.review(), site.review(), async {
        gate.arrival().await;
        gate.arrival().await;
        gate.open();
    });
    let mut rounds = [first, second];
    rounds.sort_by_key(|r| r.decided);
    assert_eq!(rounds, [round(0, 0, 1), round(1, 0, 0)]);
    assert_eq!(
        site.page(post, "").await.comment_ids(),
        [comment_id(&envelope)]
    );
    let positions: i64 = sqlx::query_scalar("SELECT last_position FROM comments.commented_posts")
        .fetch_one(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(positions, 1);
    // Reviewing again changes nothing.
    assert_eq!(site.review().await, Round::default());
}

#[sqlx::test(migrations = false)]
async fn a_review_cut_off_before_its_verdict_is_done_again(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let envelope = ada.comment(post, "Lovely.");
    site.comment(ada.account, &envelope)
        .await
        .assert_status(StatusCode::ACCEPTED);
    let mut gate = site.reviewer.gate();
    // The worker stops while the reviewer reads the comment.
    tokio::select! {
        _ = site.review() => panic!("the round ended at a closed gate"),
        () = gate.arrival() => {}
    }
    assert_eq!(
        site.own(ada.account, &comment_id(&envelope)).await.body["state"],
        "waiting"
    );
    // The next worker reviews it again, at once.
    gate.open();
    assert_eq!(site.review().await, round(1, 0, 0));
    assert_eq!(site.reviewer.inputs().len(), 2);
    assert_eq!(
        site.page(post, "").await.comment_ids(),
        [comment_id(&envelope)]
    );
}

#[sqlx::test(migrations = false)]
async fn a_comment_deleted_during_its_review_stays_deleted(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let envelope = ada.comment(post, "Lovely.");
    let id = comment_id(&envelope);
    site.comment(ada.account, &envelope)
        .await
        .assert_status(StatusCode::ACCEPTED);
    let mut gate = site.reviewer.gate();
    let (reviewed, ()) = tokio::join!(site.review(), async {
        gate.arrival().await;
        site.delete(ada.account, &id)
            .await
            .assert_status(StatusCode::NO_CONTENT);
        gate.open();
    });
    assert_eq!(reviewed, round(0, 0, 1));
    assert!(site.page(post, "").await.comment_ids().is_empty());
    site.own(ada.account, &id)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "comment_not_found");
}

#[sqlx::test(migrations = false)]
async fn a_waiting_comment_of_a_deleted_writer_or_post_never_reaches_the_reviewer(
    pool: sqlx::PgPool,
) {
    let site = Site::start(pool).await;
    let kept = post("kept");
    let gone = post("gone");
    let orphan = post("orphan");
    site.publish_post(kept, account(9)).await;
    site.publish_post(gone, account(9)).await;
    site.publish_post(orphan, account(8)).await;
    let ada = site.writer(account(1), 1).await;
    let bob = site.writer(account(2), 2).await;
    for (writer, envelope) in [
        (ada.account, ada.comment(kept, "From ada.")),
        (bob.account, bob.comment(gone, "On a post that goes.")),
        (
            bob.account,
            bob.comment(orphan, "On a post whose author goes."),
        ),
    ] {
        site.comment(writer, &envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
    }
    // The deletions commit; their handlers have not run yet.
    site.delete_account(ada.account).await;
    site.delete_post(gone).await;
    site.delete_account(account(8)).await;
    assert_eq!(site.review().await, round(0, 0, 3));
    assert!(site.reviewer.inputs().is_empty());
    // Postponed, not retried at once.
    assert_eq!(site.review().await, Round::default());
    // The handlers remove them.
    site.run_outbox().await;
    assert_eq!(site.rows_naming(ada.account).await, 0);
    assert_eq!(site.rows_of_post(gone).await, 0);
    assert_eq!(site.rows_of_post(orphan).await, 0);
    site.set_time(START + 7200).await;
    assert_eq!(site.review().await, Round::default());
    assert!(site.reviewer.inputs().is_empty());
}

#[sqlx::test(migrations = false)]
async fn a_comment_sent_back_is_replaced_by_its_rephrasing(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let other = post("another photo");
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    site.publish_post(other, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let first = ada.comment(post, "rephrase: you are wrong.");
    let published = ada.comment(post, "Lovely.");
    let held = ada.comment(post, "hold this.");
    let waiting = ada.comment(post, "Waiting.");
    for envelope in [&first, &published, &held] {
        site.comment(ada.account, envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
    }
    site.review().await;
    site.set_time(START + 1).await;
    site.comment(ada.account, &waiting)
        .await
        .assert_status(StatusCode::ACCEPTED);
    site.set_time(START + 2).await;
    let first_id = comment_id(&first);

    // Only a comment sent back, on the same post, can be replaced.
    let second = ada.comment(post, "I see it differently.");
    for replaced in [&published, &held, &waiting] {
        site.replace(ada.account, &second, &comment_id(replaced))
            .await
            .assert_refused(StatusCode::CONFLICT, "not_replaceable");
    }
    site.replace(ada.account, &ada.comment(other, "Elsewhere."), &first_id)
        .await
        .assert_refused(StatusCode::CONFLICT, "not_replaceable");
    let bob = site.writer(account(2), 2).await;
    site.replace(bob.account, &bob.comment(post, "Not mine."), &first_id)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "comment_not_found");

    let sent = site.replace(ada.account, &second, &first_id).await;
    assert_eq!(
        sent.assert_status(StatusCode::ACCEPTED)["replaces"],
        first_id.as_str()
    );
    // Sent again, it answers the same.
    let again = site.replace(ada.account, &second, &first_id).await;
    assert_eq!(
        again.assert_status(StatusCode::OK)["replaces"],
        first_id.as_str()
    );
    let again = site.comment(ada.account, &second).await;
    assert_eq!(
        again.assert_status(StatusCode::OK)["replaces"],
        first_id.as_str()
    );
    // The first is gone for good.
    site.own(ada.account, &first_id)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "comment_not_found");
    site.comment(ada.account, &first)
        .await
        .assert_refused(StatusCode::CONFLICT, "comment_deleted");
    // The rephrasing is reviewed like any comment.
    site.review().await;
    assert_eq!(
        site.all_published(post, 10).await,
        [
            comment_id(&published),
            comment_id(&waiting),
            comment_id(&second)
        ]
    );
    assert_eq!(
        site.own(ada.account, &comment_id(&second)).await.body["replaces"],
        first_id.as_str()
    );
}

#[sqlx::test(migrations = false)]
async fn comments_appear_in_publication_order_and_paging_misses_none(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let bob = site.writer(account(2), 2).await;
    let mut expected = Vec::new();
    for i in 0..5u64 {
        site.set_time(START + i).await;
        let envelope = ada.comment(post, &format!("Comment {i}."));
        site.comment(ada.account, &envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
        expected.push(comment_id(&envelope));
    }
    site.review().await;
    let first = site.page(post, "limit=2").await;
    assert_eq!(first.comment_ids(), expected[..2]);
    let cursor = first.cursor().unwrap_or_else(|| panic!("no cursor"));

    // Between two pages: one comment is deleted, one sent back, two more
    // are published.
    site.delete(ada.account, &expected[2])
        .await
        .assert_status(StatusCode::NO_CONTENT);
    expected.remove(2);
    for (i, text) in ["rephrase this.", "Later.", "Later still."]
        .iter()
        .enumerate()
    {
        site.set_time(START + 10 + i as u64).await;
        let envelope = bob.comment(post, text);
        site.comment(bob.account, &envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
        if !text.starts_with("rephrase") {
            expected.push(comment_id(&envelope));
        }
    }
    site.review().await;

    let mut rest = Vec::new();
    let mut next = Some(cursor);
    while let Some(cursor) = next {
        let reply = site.page(post, &format!("limit=2&cursor={cursor}")).await;
        rest.extend(reply.comment_ids());
        next = reply.cursor();
    }
    assert_eq!(rest, expected[2..]);
    assert_eq!(site.all_published(post, 1).await, expected);
    assert_eq!(site.all_published(post, 50).await, expected);
}
