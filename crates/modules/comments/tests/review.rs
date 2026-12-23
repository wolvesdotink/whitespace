//! The review: each verdict, what happens without a reviewer or when it
//! panics, and that a review repeated, cut off or run twice at once leaves
//! one outcome. `tests/queue.rs` holds the queue's properties under
//! failing reviewers, the bound of waiting comments and the claim. The
//! stand-in reviewer of `tests/common` passes every text except those that
//! start with "rephrase", "hold", "hang", "fail" or "panic".

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::http::StatusCode;
use common::*;
use ws_comments::Round;

/// How many comments a round claims, as the crate README states it.
const ROUND_SIZE: usize = 10;

/// How long a claim lasts, in seconds: the 30-second timeout and a margin
/// of 30 seconds, as the crate README states it.
const LEASE: u64 = 60;

/// The wait after a comment's first failed review, in seconds.
const FIRST_RETRY: u64 = 30;
use ws_core::{CommentReviewer, ReviewFuture, ReviewInput, ReviewReason, Verdict};

fn round(decided: usize, failed: usize, unchanged: usize) -> Round {
    Round {
        decided,
        failed,
        unchanged,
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
    let counted = [
        ("held_threat", 1),
        ("published", 1),
        ("rephrase_mockery", 1),
    ];
    assert_eq!(
        verdicts_counted(&site).await,
        counted.map(|(v, n)| (v.to_owned(), n))
    );
}

async fn verdicts_counted(site: &Site) -> Vec<(String, i64)> {
    sqlx::query_as("SELECT verdict, verdicts FROM comments.review_counts ORDER BY verdict")
        .fetch_all(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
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

/// A reviewer that panics on one text fails that review only: the other
/// comments of the round are reviewed, a slow one too, which still runs
/// after the panic, and the panic counts as a failure of its comment.
#[sqlx::test(migrations = false)]
async fn a_reviewer_that_panics_on_one_comment_leaves_the_others_reviewed(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let bob = site.writer(account(2), 2).await;
    let cy = site.writer(account(3), 3).await;
    let dee = site.writer(account(4), 4).await;
    let panics = ada.comment(post, "panic on this.");
    let fine = bob.comment(post, "Fine.");
    let held = cy.comment(post, "hold this.");
    let slow = dee.comment(post, "slow but fine.");
    for (i, (writer, envelope)) in [
        (ada.account, &panics),
        (bob.account, &fine),
        (cy.account, &held),
        (dee.account, &slow),
    ]
    .into_iter()
    .enumerate()
    {
        site.set_time(START + i as u64).await;
        site.comment(writer, envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
    }
    let mut gate = site.reviewer.slow_gate();
    let (reviewed, ()) = tokio::join!(site.review(), async {
        // The slow review waits while the round meets the panic, which
        // ran first: it was received first.
        gate.arrival().await;
        for _ in 0..100 {
            tokio::task::yield_now().await;
        }
        gate.open();
    });
    assert_eq!(reviewed, round(3, 1, 0));
    assert_eq!(site.state_of(ada.account, &panics).await, "waiting");
    assert_eq!(site.state_of(bob.account, &fine).await, "published");
    assert_eq!(site.state_of(cy.account, &held).await, "held");
    assert_eq!(site.state_of(dee.account, &slow).await, "published");
}

/// The default round gives up on a review that never answers after
/// `REVIEW_TIMEOUT`, 30 seconds of tokio's clock, not sooner and not later.
/// The test pauses the clock, which then jumps to the next timer whenever
/// every task waits. The site's pool sets no timer that a jump could fire
/// early during a query.
#[sqlx::test(migrations = false)]
async fn the_default_round_gives_up_on_a_review_that_never_answers_after_thirty_seconds(
    pool: sqlx::PgPool,
) {
    let quiet = quiet_pool(&pool).await;
    let site = Site::start(quiet).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    site.comment(ada.account, &ada.comment(post, "hang on this."))
        .await
        .assert_status(StatusCode::ACCEPTED);
    tokio::time::pause();
    assert_eq!(site.review().await, round(0, 1, 0));
    let waited = site.reviewer.hung_for();
    assert_eq!(waited.len(), 1);
    assert!(
        waited[0] >= std::time::Duration::from_secs(30)
            && waited[0] < std::time::Duration::from_secs(31),
        "{waited:?}"
    );
}

/// Inserts `count` waiting copies of `envelope`, a comment of `writer` on
/// `post` of `author`, under the comment ids `from` to `from + count - 1`
/// of their own, received and due at [`START`]: more waiting comments
/// than sends could make, past the bound per account.
async fn insert_copies(
    pool: &sqlx::PgPool,
    envelope: &[u8],
    writer: ws_protocol::AccountId,
    post: ws_protocol::ContentId,
    author: ws_protocol::AccountId,
    from: i64,
    count: i64,
) {
    sqlx::query(
        "INSERT INTO comments.comments (comment_id, account, post_id, post_account, state,
                                        received_at, envelope, signer_key_id, record,
                                        media_key_id, review_after)
         SELECT '\\x01'::bytea || decode(lpad(to_hex(i), 64, '0'), 'hex'), $3, $4, $5,
                'waiting', $6, $7, decode(repeat('ab', 32), 'hex'), '\\x00',
                decode(repeat('cd', 32), 'hex'), $6
         FROM generate_series($1::bigint, $1::bigint + $2::bigint - 1) AS i",
    )
    .bind(from)
    .bind(count)
    .bind(&writer.as_bytes()[..])
    .bind(post.to_bytes().to_vec())
    .bind(&author.as_bytes()[..])
    .bind(i64::try_from(START).unwrap_or(0))
    .bind(envelope)
    .execute(pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
}

/// How many comments are published.
async fn published(pool: &sqlx::PgPool) -> usize {
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM comments.comments WHERE state = 'published'")
            .fetch_one(pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    usize::try_from(count).unwrap_or(usize::MAX)
}

/// Lets every other task run until the loop waits on its timer: until no
/// connection of `pool` is in use for 1000 turns of the scheduler in a
/// row, or for at most `turns` turns in all. Answers whether the loop
/// sleeps. A loop that never sleeps would keep a caller without the bound
/// waiting for ever.
async fn until_the_loop_sleeps(pool: &sqlx::PgPool, turns: usize) -> bool {
    let mut quiet = 0;
    for _ in 0..turns {
        if quiet >= 1000 {
            return true;
        }
        tokio::task::yield_now().await;
        if pool.num_idle() == usize::try_from(pool.size()).unwrap_or(usize::MAX) {
            quiet += 1;
        } else {
            quiet = 0;
        }
    }
    false
}

/// What a test of the loop counts, see [`until_all_or_asleep`].
#[derive(Clone, Copy)]
enum Progress {
    /// Comments published.
    Published,
    /// Calls the reviewer got.
    Asked,
}

/// Lets the loop run until `progress` reaches 1000, or until the loop
/// sleeps twice with no progress in between: the clock stands still, so it
/// sleeps for good. Answers what `progress` reached. The bound on the
/// steps ends a loop that neither sleeps nor gets on.
async fn until_all_or_asleep(site: &Site, progress: Progress) -> usize {
    let mut reached = 0;
    let mut slept_at = None;
    for _ in 0..2_000 {
        let slept = until_the_loop_sleeps(&site.pool, 100_000).await;
        reached = match progress {
            Progress::Published => published(&site.pool).await,
            Progress::Asked => site.reviewer.inputs().len(),
        };
        if reached >= 1000 || (slept && slept_at == Some(reached)) {
            break;
        }
        slept_at = slept.then_some(reached);
    }
    reached
}

/// The module's review task, running on tokio's paused clock beside a
/// task that is always ready, so the clock moves only when the test
/// advances it, also while the test waits on the database.
struct Loop {
    shutdown: ws_core::CancellationToken,
    running: tokio::task::JoinHandle<ws_core::TaskExit>,
    still: tokio::task::JoinHandle<()>,
}

impl Loop {
    fn start(site: &Site) -> Self {
        use ws_core::Module;
        let tasks = ws_comments::Comments::new().tasks();
        let [review, _release] = &tasks[..] else {
            panic!("the module has two tasks");
        };
        let shutdown = ws_core::CancellationToken::new();
        tokio::time::pause();
        let still = tokio::spawn(async {
            loop {
                tokio::task::yield_now().await;
            }
        });
        let running = tokio::spawn(review.run(site.state.clone(), shutdown.clone()));
        Self {
            shutdown,
            running,
            still,
        }
    }

    async fn stop(self) {
        self.shutdown.cancel();
        self.running.await.unwrap_or_else(|err| panic!("{err}"));
        self.still.abort();
    }
}

/// After a full round the loop starts the next at once: with 1000
/// comments due and a reviewer that passes them, all 1000 are published
/// before tokio's paused clock moves at all, let alone by the 2-second
/// interval the loop waits after a round that was not full.
#[sqlx::test(migrations = false)]
async fn after_a_full_round_the_loop_starts_the_next_at_once(pool: sqlx::PgPool) {
    let site = Site::start(quiet_pool(&pool).await).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let envelope = ada.comment(post, "Lovely light.");
    insert_copies(
        &site.pool,
        &envelope,
        ada.account,
        post,
        account(9),
        1,
        1000,
    )
    .await;
    let review = Loop::start(&site);
    let decided = until_all_or_asleep(&site, Progress::Published).await;
    review.stop().await;
    assert_eq!(decided, 1000);
    assert_eq!(site.reviewer.inputs().len(), 1000);
}

/// A full round goes on to the next at once also when every review of it
/// failed: with 1000 comments due and a reviewer that fails every call,
/// the reviewer is asked about all 1000 before tokio's paused clock moves.
#[sqlx::test(migrations = false)]
async fn after_a_full_round_of_failures_the_loop_starts_the_next_at_once(pool: sqlx::PgPool) {
    let site = Site::start(quiet_pool(&pool).await).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let envelope = ada.comment(post, "Lovely light.");
    insert_copies(
        &site.pool,
        &envelope,
        ada.account,
        post,
        account(9),
        1,
        1000,
    )
    .await;
    site.reviewer.fail();
    let review = Loop::start(&site);
    let asked = until_all_or_asleep(&site, Progress::Asked).await;
    review.stop().await;
    assert_eq!(asked, 1000);
    assert_eq!(published(&site.pool).await, 0);
}

/// Passes every comment, takes one review at a time, and records the most
/// that were open at once.
#[derive(Clone, Default)]
struct OneAtATime {
    open: Arc<AtomicUsize>,
    most: Arc<AtomicUsize>,
}

impl CommentReviewer for OneAtATime {
    fn review<'a>(&'a self, _: &'a ReviewInput) -> ReviewFuture<'a> {
        Box::pin(async move {
            let open = self.open.fetch_add(1, Ordering::SeqCst) + 1;
            self.most.fetch_max(open, Ordering::SeqCst);
            tokio::task::yield_now().await;
            self.open.fetch_sub(1, Ordering::SeqCst);
            Ok(Verdict::Pass)
        })
    }

    fn at_once(&self) -> u8 {
        1
    }
}

/// A reviewer that takes one review at a time is never asked for two, and
/// a round of one is full: 20 due comments are published before tokio's
/// paused clock moves.
#[sqlx::test(migrations = false)]
async fn a_reviewer_that_takes_one_at_a_time_gets_one_at_a_time(pool: sqlx::PgPool) {
    let mut site = Site::start(quiet_pool(&pool).await).await;
    let reviewer = OneAtATime::default();
    site.state = site.state.clone().with_comment_reviewer(reviewer.clone());
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let envelope = ada.comment(post, "Lovely light.");
    insert_copies(&site.pool, &envelope, ada.account, post, account(9), 1, 20).await;
    let review = Loop::start(&site);
    let decided = until_all_or_asleep(&site, Progress::Published).await;
    review.stop().await;
    assert_eq!(decided, 20);
    assert_eq!(reviewer.most.load(Ordering::SeqCst), 1);
}

/// After a round that was not full the loop waits 2 seconds: on an idle
/// queue that gets one comment each second of tokio's paused clock, the
/// comments are decided at moments at least 2 seconds apart, and each
/// within 3 seconds of its arrival (the loop's 2 seconds, which tokio
/// rounds up past the second the test moves the clock to).
#[sqlx::test(migrations = false)]
async fn after_a_round_that_was_not_full_the_loop_waits_two_seconds(pool: sqlx::PgPool) {
    let site = Site::start(quiet_pool(&pool).await).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let envelope = ada.comment(post, "Lovely light.");
    let review = Loop::start(&site);
    // The bound on the turns ends each step of a loop that never sleeps,
    // and the decision times show such a loop.
    let turns = 200_000;
    let seconds: usize = 20;
    let mut decided = Vec::new();
    for second in 0..seconds {
        until_the_loop_sleeps(&site.pool, turns).await;
        decided.push(published(&site.pool).await);
        let id = i64::try_from(second).unwrap_or(0) + 1;
        insert_copies(&site.pool, &envelope, ada.account, post, account(9), id, 1).await;
        tokio::time::advance(std::time::Duration::from_secs(1)).await;
    }
    until_the_loop_sleeps(&site.pool, turns).await;
    decided.push(published(&site.pool).await);
    review.stop().await;
    // The second at which the comment that arrived at second i was found
    // published.
    let at: Vec<usize> = (0..seconds)
        .map_while(|i| decided.iter().position(|&count| count > i))
        .collect();
    for (arrived, &done) in at.iter().enumerate() {
        assert!(done <= arrived + 3, "arrived at {arrived}: {decided:?}");
    }
    let mut moments = at.clone();
    moments.dedup();
    for pair in moments.windows(2) {
        assert!(pair[1] - pair[0] >= 2, "decided at {moments:?}");
    }
    // Every comment that arrived 3 seconds or more before the end was
    // decided.
    assert!(at.len() >= seconds - 3, "{decided:?}");
}

/// One account's backlog of comments the reviewer never answers does not
/// delay another account's comment: a round takes each account's oldest
/// due comment before anyone's second and asks about all at once, so the
/// other comment is decided in the first round, which asks the reviewer
/// at most `ROUND_SIZE` times. The round runs on tokio's paused clock, so
/// its hanging reviews time out without real waiting.
#[sqlx::test(migrations = false)]
async fn one_writer_s_backlog_does_not_delay_another_writer_s_comment(pool: sqlx::PgPool) {
    let site = Site::start(quiet_pool(&pool).await).await;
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

    tokio::time::pause();
    assert_eq!(site.review().await, round(1, ROUND_SIZE - 1, 0));
    assert_eq!(site.state_of(bob.account, &late).await, "published");
    assert_eq!(site.reviewer.inputs().len(), ROUND_SIZE);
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
    assert_eq!(verdicts_counted(&site).await, [("published".to_owned(), 1)]);
    // Reviewing again changes nothing.
    assert_eq!(site.review().await, Round::default());
}

/// A verdict that arrives after another worker decided the comment
/// changes nothing: the comment keeps the first verdict recorded, and the
/// late pass gives it no position and the post no row of positions.
#[sqlx::test(migrations = false)]
async fn a_late_verdict_after_another_worker_decided_changes_nothing(pool: sqlx::PgPool) {
    let slow = Site::start(pool.clone()).await;
    let fast = Site::start(pool).await;
    fast.reviewer.always(Verdict::Hold(ReviewReason::Threat));
    let post = post("a photo");
    slow.publish_post(post, account(9)).await;
    let ada = slow.writer(account(1), 1).await;
    let envelope = ada.comment(post, "Lovely.");
    slow.comment(ada.account, &envelope)
        .await
        .assert_status(StatusCode::ACCEPTED);
    let mut gate = slow.reviewer.gate();
    let (late, ()) = tokio::join!(slow.review(), async {
        gate.arrival().await;
        // The slow worker's claim runs out, and the other worker holds the
        // comment before the slow one's pass arrives.
        fast.set_time(START + LEASE).await;
        assert_eq!(fast.review().await, round(1, 0, 0));
        gate.open();
    });
    assert_eq!(late, round(0, 0, 1));
    let seen = slow.own(ada.account, &comment_id(&envelope)).await;
    let body = seen.assert_status(StatusCode::OK);
    assert_eq!(body["state"], "held");
    assert_eq!(body["reason"], "threat");
    assert_eq!(body["published_at"], serde_json::Value::Null);
    assert_eq!(body["record"], serde_json::Value::Null);
    assert!(slow.page(post, "").await.comment_ids().is_empty());
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM comments.commented_posts")
        .fetch_one(&slow.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(rows, 0);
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
    site.set_time(START + LEASE + FIRST_RETRY - 1).await;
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

#[sqlx::test(migrations = false)]
async fn a_comment_that_waits_at_a_block_waits_until_it_is_lifted(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let envelope = ada.comment(post, "slow good comment");
    site.comment(ada.account, &envelope)
        .await
        .assert_status(StatusCode::ACCEPTED);

    // The block comes while the reviewer reads the comment.
    let mut gate = site.reviewer.slow_gate();
    let state = site.state.clone();
    let review = tokio::spawn(async move { ws_comments::review_round(&state).await });
    gate.arrival().await;
    TestBlockCheck::block(&site.pool, account(9), ada.account).await;
    gate.open();
    assert_eq!(review.await.unwrap().unwrap(), round(0, 0, 1));

    // While the block stands, no reviewer gets the comment again.
    site.set_time(START + 2 * 3600).await;
    site.review().await;
    assert_eq!(site.reviewer.calls_about("slow good comment"), 1);
    assert_eq!(site.state_of(ada.account, &envelope).await, "waiting");

    TestBlockCheck::unblock(&site.pool).await;
    site.set_time(START + 4 * 3600).await;
    site.review().await;
    assert_eq!(site.all_published(post, 50).await, [comment_id(&envelope)]);
}
