//! The review: each verdict, what happens without a reviewer or when it
//! fails, and that a review repeated, cut off or run twice at once leaves
//! one outcome. And the queue's four properties: no account stalls
//! another, one review per comment at a time, an outage loses nothing, and
//! a comment the reviewer cannot answer leaves the queue. The stand-in
//! reviewer of `tests/common` passes every text except those that start
//! with "rephrase", "hold", "hang", "fail" or "panic".

mod common;

use axum::http::StatusCode;
use common::*;
use ws_comments::{LEASE, OUTAGE_RETRY, ROUND_SIZE, Round};
use ws_core::ReviewInput;

fn round(decided: usize, failed: usize, unchanged: usize) -> Round {
    Round {
        decided,
        failed,
        unchanged,
        ..Round::default()
    }
}

fn unreviewable(decided: usize, unreviewable: usize) -> Round {
    Round {
        decided,
        unreviewable,
        ..Round::default()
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
    let mut inputs = site.reviewer.inputs();
    inputs.sort_by(|a, b| a.text.cmp(&b.text));
    assert_eq!(
        inputs,
        [
            ReviewInput::new("The light is lovely.".to_owned(), None),
            ReviewInput::new("hold me.".to_owned(), None),
            ReviewInput::new("rephrase me.".to_owned(), None),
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

/// While the reviewer answers no one, comments wait however long it takes
/// and none is used up: a failure in a round without any verdict is an
/// outage, not counted against the comment. Once the reviewer recovers, a
/// waiting comment is asked again at most `OUTAGE_RETRY` seconds after its
/// last failure.
#[sqlx::test(migrations = false)]
async fn an_outage_uses_up_no_comment_and_a_recovered_reviewer_answers_within_the_retry(
    pool: sqlx::PgPool,
) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let bob = site.writer(account(2), 2).await;
    let first = ada.comment(post, "Lovely.");
    let second = bob.comment(post, "Agreed.");
    for (writer, envelope) in [(ada.account, &first), (bob.account, &second)] {
        site.comment(writer, envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
    }
    site.reviewer.fail();
    // A day of outage: every round fails both, and neither is used up.
    let mut now = START;
    for _ in 0..50 {
        assert_eq!(site.review().await, round(0, 2, 0));
        // Not due again before the retry.
        site.set_time(now + OUTAGE_RETRY - 1).await;
        assert_eq!(site.review().await, Round::default());
        now += OUTAGE_RETRY;
        site.set_time(now).await;
    }
    site.set_time(now + 86_400).await;
    now += 86_400;
    assert_eq!(site.review().await, round(0, 2, 0));
    assert_eq!(site.state_of(ada.account, &first).await, "waiting");
    assert_eq!(site.state_of(bob.account, &second).await, "waiting");
    assert!(site.page(post, "").await.comment_ids().is_empty());

    // The reviewer recovers just after that round failed.
    site.reviewer.recover();
    site.set_time(now + OUTAGE_RETRY - 1).await;
    assert_eq!(site.review().await, Round::default());
    site.set_time(now + OUTAGE_RETRY).await;
    assert_eq!(site.review().await, round(2, 0, 0));
    // Both were received in one second, so they are published by comment
    // id.
    let mut both = [comment_id(&first), comment_id(&second)];
    both.sort();
    assert_eq!(site.page(post, "").await.comment_ids(), both);
}

/// A comment whose reviews fail while the reviewer answers about other
/// comments leaves the queue after three such failures, as unreviewable:
/// its writer sees it, with no reason, and may send it again in its place.
/// A failure in a round with no other verdict does not count.
#[sqlx::test(migrations = false)]
async fn a_comment_the_reviewer_cannot_answer_becomes_unreviewable_and_can_be_sent_again(
    pool: sqlx::PgPool,
) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let bob = site.writer(account(2), 2).await;
    let stuck = ada.comment(post, "fail on this one.");
    site.comment(ada.account, &stuck)
        .await
        .assert_status(StatusCode::ACCEPTED);
    // Alone in its rounds, its failures look like an outage and count not.
    let mut now = START;
    for _ in 0..5 {
        assert_eq!(site.review().await, round(0, 1, 0));
        now += OUTAGE_RETRY;
        site.set_time(now).await;
    }
    assert_eq!(site.state_of(ada.account, &stuck).await, "waiting");

    // Beside comments the reviewer answers, they count: retried after 30,
    // then 60 seconds, and the third makes it unreviewable.
    for (i, wait) in [30, 60, 0].iter().enumerate() {
        let fine = bob.comment_at(post, &format!("Fine {i}."), now);
        site.comment(bob.account, &fine)
            .await
            .assert_status(StatusCode::ACCEPTED);
        if *wait > 0 {
            assert_eq!(site.review().await, round(1, 1, 0));
            site.set_time(now + wait - 1).await;
            assert_eq!(site.review().await, Round::default());
            now += wait;
            site.set_time(now).await;
        } else {
            assert_eq!(site.review().await, unreviewable(1, 1));
        }
    }
    let seen = site.own(ada.account, &comment_id(&stuck)).await;
    let body = seen.assert_status(StatusCode::OK);
    assert_eq!(body["state"], "unreviewable");
    assert_eq!(body["reason"], serde_json::Value::Null);
    assert_eq!(body["record"], serde_json::Value::Null);
    assert_eq!(
        site.mine(ada.account, "").await.comment_ids(),
        [comment_id(&stuck)]
    );
    // It left the queue: no round asks about it again.
    let asked = site.reviewer.inputs().len();
    site.set_time(now + 86_400).await;
    assert_eq!(site.review().await, Round::default());
    assert_eq!(site.reviewer.inputs().len(), asked);
    // Nobody else sees it.
    site.own(account(9), &comment_id(&stuck))
        .await
        .assert_refused(StatusCode::NOT_FOUND, "comment_not_found");
    assert!(
        !site
            .page(post, "")
            .await
            .comment_ids()
            .contains(&comment_id(&stuck))
    );

    // The writer sends it again, worded anew, in its place.
    let again = ada.comment_at(post, "Worded anew.", now + 86_400);
    site.replace(ada.account, &again, &comment_id(&stuck))
        .await
        .assert_status(StatusCode::ACCEPTED);
    site.own(ada.account, &comment_id(&stuck))
        .await
        .assert_refused(StatusCode::NOT_FOUND, "comment_not_found");
    assert_eq!(site.review().await, round(1, 0, 0));
}

/// A reviewer that panics on one text fails that review only: the other
/// comments of the round are reviewed, and the panic counts as a failure
/// of its comment.
#[sqlx::test(migrations = false)]
async fn a_reviewer_that_panics_on_one_comment_leaves_the_others_reviewed(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let bob = site.writer(account(2), 2).await;
    let cy = site.writer(account(3), 3).await;
    let panics = ada.comment(post, "panic on this.");
    let fine = bob.comment(post, "Fine.");
    let held = cy.comment(post, "hold this.");
    for (writer, envelope) in [
        (ada.account, &panics),
        (bob.account, &fine),
        (cy.account, &held),
    ] {
        site.comment(writer, envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
    }
    assert_eq!(site.review().await, round(2, 1, 0));
    assert_eq!(site.state_of(ada.account, &panics).await, "waiting");
    assert_eq!(site.state_of(bob.account, &fine).await, "published");
    assert_eq!(site.state_of(cy.account, &held).await, "held");
}

/// One account's backlog of comments the reviewer never answers does not
/// delay another account's comment: a round takes each account's oldest
/// due comment before anyone's second and asks about all at once, so the
/// other comment is decided in the first round, which asks the reviewer
/// at most `ROUND_SIZE` times.
#[sqlx::test(migrations = false)]
async fn one_writer_s_backlog_does_not_delay_another_writer_s_comment(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let bob = site.writer(account(2), 2).await;
    for i in 0..19u64 {
        site.set_time(START + i).await;
        let envelope = ada.comment_at(post, &format!("hang {i}."), START + i);
        site.comment(ada.account, &envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
    }
    site.set_time(START + 19).await;
    let late = bob.comment_at(post, "Sent last.", START + 19);
    site.comment(bob.account, &late)
        .await
        .assert_status(StatusCode::ACCEPTED);

    let size = usize::try_from(ROUND_SIZE).unwrap_or(usize::MAX);
    assert_eq!(site.review_within(200).await, round(1, size - 1, 0));
    assert_eq!(site.state_of(bob.account, &late).await, "published");
    assert_eq!(site.reviewer.inputs().len(), size);
}

/// Two workers at once never ask the reviewer about the same comment: a
/// round claims its comments, and another round skips them.
#[sqlx::test(migrations = false)]
async fn two_workers_at_once_ask_the_reviewer_once_per_comment(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let mut sent = Vec::new();
    for w in 1..=4u8 {
        let writer = site.writer(account(w), w).await;
        for i in 0..5 {
            let envelope = writer.comment(post, &format!("From {w}, number {i}."));
            site.comment(writer.account, &envelope)
                .await
                .assert_status(StatusCode::ACCEPTED);
            sent.push(comment_id(&envelope));
        }
    }
    let mut gate = site.reviewer.gate();
    // Both rounds run while every review waits at the gate.
    let (first, second, ()) = tokio::join!(site.review(), site.review(), async {
        for _ in 0..sent.len() {
            gate.arrival().await;
        }
        gate.open();
    });
    assert_eq!(first.decided + second.decided, sent.len());
    let texts = site.reviewer.texts();
    let mut distinct = texts.clone();
    distinct.dedup();
    assert_eq!(texts.len(), sent.len());
    assert_eq!(distinct, texts);
    let mut published = site.all_published(post, 50).await;
    published.sort();
    sent.sort();
    assert_eq!(published, sent);
}

/// A claim that ran out while its reviewer was slow lets another worker
/// review the comment too. Both reach the reviewer, and the comment is
/// published once.
#[sqlx::test(migrations = false)]
async fn two_reviews_after_a_claim_ran_out_publish_the_comment_once(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let envelope = ada.comment(post, "Lovely.");
    site.comment(ada.account, &envelope)
        .await
        .assert_status(StatusCode::ACCEPTED);
    let mut gate = site.reviewer.gate();
    let (first, second) = tokio::join!(site.review(), async {
        gate.arrival().await;
        // Claimed: another worker finds nothing while the claim lasts.
        site.set_time(START + LEASE - 1).await;
        assert_eq!(site.review().await, Round::default());
        site.set_time(START + LEASE).await;
        let (second, ()) = tokio::join!(site.review(), async {
            gate.arrival().await;
            gate.open();
        });
        second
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

/// Only the holder of a comment's claim records a failure of its review:
/// a worker whose claim ran out, and whose review then fails, changes
/// nothing, so it cannot shorten or extend the newer claim, nor count a
/// failure twice.
#[sqlx::test(migrations = false)]
async fn a_failure_after_the_claim_ran_out_records_nothing(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let envelope = ada.comment(post, "fail on this one.");
    site.comment(ada.account, &envelope)
        .await
        .assert_status(StatusCode::ACCEPTED);
    let mut gate = site.reviewer.gate();
    let (first, second) = tokio::join!(site.review(), async {
        gate.arrival().await;
        site.set_time(START + LEASE).await;
        let (second, ()) = tokio::join!(site.review(), async {
            gate.arrival().await;
            gate.open();
        });
        second
    });
    let mut rounds = [first, second];
    rounds.sort_by_key(|r| r.failed);
    assert_eq!(rounds, [round(0, 0, 1), round(0, 1, 0)]);
    assert_eq!(site.state_of(ada.account, &envelope).await, "waiting");
    // The newer claim's failure decides when it is due again.
    site.set_time(START + LEASE + OUTAGE_RETRY - 1).await;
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
    // The stopped worker's claim keeps the comment until it runs out, and
    // then the next worker reviews it.
    gate.open();
    site.set_time(START + LEASE - 1).await;
    assert_eq!(site.review().await, Round::default());
    site.set_time(START + LEASE).await;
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
    // The first is gone for good: deleted, out of the writer's list.
    site.own(ada.account, &first_id)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "comment_not_found");
    assert!(
        !site
            .mine(ada.account, "")
            .await
            .comment_ids()
            .contains(&first_id)
    );
    let state: String =
        sqlx::query_scalar("SELECT state FROM comments.comments WHERE comment_id = $1")
            .bind(&unhex(&first_id)[..])
            .fetch_one(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(state, "deleted");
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
