//! The review queue's properties as the crate README states them, on the
//! hub clock of the stand-in directory: a reviewer that fails some of its
//! calls uses up no comment; a comment the reviewer never answers leaves
//! the queue only after five failures that count, and no sooner than an
//! hour after receipt; failures back off; every worker reads the same
//! health; an outage loses nothing and ends with a bounded wait; an
//! account has at most 20 waiting comments; a claim takes exactly the
//! due comments, in the stated order; and the health rule, its window and
//! the hour hold at their bounds.

use crate::common;

use axum::http::StatusCode;
use common::*;
use ws_comments::Round;
use ws_protocol::{AccountId, ContentId};

/// The wait after the n-th failed review, as the README states it: 30
/// seconds, doubled after each further failure, at most 15 minutes.
fn back_off(failed: u32) -> u64 {
    (30u64 << failed.saturating_sub(1).min(10)).min(900)
}

/// Writers whose comments the stand-in reviewer passes, to show the
/// reviewer healthy: each call sends `per_writer` comments from each, which
/// the next rounds decide.
struct Feed {
    writers: Vec<Writer>,
    sent: usize,
}

impl Feed {
    async fn new(site: &Site, first_seed: u8, count: u8) -> Self {
        let mut writers = Vec::new();
        for seed in first_seed..first_seed + count {
            writers.push(site.writer(account(seed), seed).await);
        }
        Self { writers, sent: 0 }
    }

    /// Sends 5 comments from each writer at `now`, and decides them with
    /// rounds of `reviewing`.
    async fn verdicts(&mut self, site: &Site, reviewing: &Site, post: ContentId, now: u64) {
        site.set_time(now).await;
        for writer in &self.writers {
            for _ in 0..5 {
                self.sent += 1;
                let envelope = writer.comment_at(post, &format!("Fed {}.", self.sent), now);
                site.comment(writer.account, &envelope)
                    .await
                    .assert_status(StatusCode::ACCEPTED);
            }
        }
        let round = reviewing.review_until_idle().await;
        assert_eq!(round.decided, self.writers.len() * 5);
    }
}

/// The writers' comments that are not published, by state, as each writer
/// reads its own list.
async fn states(site: &Site, writers: &[AccountId]) -> Vec<String> {
    let mut all = Vec::new();
    for writer in writers {
        let mut cursor = String::new();
        loop {
            let reply = site.mine(*writer, &cursor).await;
            let body = reply.assert_status(StatusCode::OK);
            for comment in body["comments"].as_array().into_iter().flatten() {
                all.push(comment["state"].as_str().unwrap_or_default().to_owned());
            }
            match reply.cursor() {
                Some(next) => cursor = format!("cursor={next}"),
                None => break,
            }
        }
    }
    all
}

/// 200 comments of 50 writers arrive over ten minutes while the reviewer
/// fails `k` of every `m` calls. Runs rounds every ten seconds of the hub
/// clock until all are published, and checks that none was used up.
async fn a_degraded_reviewer_uses_up_nothing(pool: sqlx::PgPool, k: u64, m: u64) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(200)).await;
    let mut writers = Vec::new();
    for seed in 1..=50u8 {
        writers.push(site.writer(account(seed), seed).await);
    }
    let mut pending = Vec::new();
    for i in 0..200u64 {
        let writer = &writers[(i % 50) as usize];
        let at = START + i * 3;
        pending.push((
            at,
            writer.account,
            writer.comment_at(post, &format!("Kind {i}."), at),
        ));
    }
    site.reviewer.fail_calls(k, m);
    let accounts: Vec<AccountId> = writers.iter().map(|w| w.account).collect();
    let mut now = START;
    let mut unreviewable = 0;
    let mut decided = 0;
    let mut sent = 0;
    while decided < 200 {
        assert!(now < START + 86_400, "not all published after a day");
        site.set_time(now).await;
        while let Some((at, writer, envelope)) = pending.get(sent) {
            if *at > now {
                break;
            }
            site.comment(*writer, envelope)
                .await
                .assert_status(StatusCode::ACCEPTED);
            sent += 1;
        }
        let round = site.review_until_idle().await;
        unreviewable += round.unreviewable;
        decided += round.decided;
        now += 10;
    }
    assert_eq!(unreviewable, 0);
    assert!(states(&site, &accounts).await.is_empty());
    assert_eq!(site.all_published(post, 50).await.len(), 200);
}

#[sqlx::test(migrations = false)]
async fn a_reviewer_that_fails_every_third_call_uses_up_no_comment(pool: sqlx::PgPool) {
    a_degraded_reviewer_uses_up_nothing(pool, 1, 3).await;
}

#[sqlx::test(migrations = false)]
async fn a_reviewer_that_fails_four_calls_in_five_uses_up_no_comment(pool: sqlx::PgPool) {
    a_degraded_reviewer_uses_up_nothing(pool, 4, 5).await;
}

/// On a busy hub, one comment in 50 is one the reviewer never answers,
/// and every other passes: 4 comments every 30 seconds of the hub clock
/// for two hours, 960 comments of 49 writers. Each unanswerable comment
/// leaves the queue as unreviewable at its first review an hour or more
/// after receipt, 3630 seconds, after 9 calls, and is never asked again;
/// no honest comment is used up. Their retries add nothing to the
/// reviewer's health, so they cannot hold it down by being asked again.
#[sqlx::test(migrations = false)]
async fn comments_the_reviewer_never_answers_leave_a_busy_hub_and_use_up_no_honest_one(
    pool: sqlx::PgPool,
) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(200)).await;
    let mut writers = Vec::new();
    for seed in 1..=49u8 {
        writers.push(site.writer(account(seed), seed).await);
    }
    let steps = 240u64;
    let mut stuck = Vec::new();
    let mut honest = 0;
    let mut unreviewable = 0;
    for step in 0..steps {
        let now = START + step * 30;
        site.set_time(now).await;
        for j in 0..4 {
            let i = step * 4 + j;
            let writer = &writers[(i % 49) as usize];
            let text = if i % 50 == 0 {
                format!("fail: never answered {i}.")
            } else {
                honest += 1;
                format!("Kind {i}.")
            };
            let envelope = writer.comment_at(post, &text, now);
            site.comment(writer.account, &envelope)
                .await
                .assert_status(StatusCode::ACCEPTED);
            if i % 50 == 0 {
                stuck.push((now, writer.account, envelope, text));
            }
        }
        unreviewable += site.review_until_idle().await.unreviewable;
    }
    let end = START + (steps - 1) * 30;
    let mut given_up = 0;
    for (received, writer, envelope, text) in &stuck {
        if received + 3630 <= end {
            assert_eq!(
                site.state_of(*writer, envelope).await,
                "unreviewable",
                "received at {}",
                received - START
            );
            assert_eq!(site.reviewer.calls_about(text), 9, "{text}");
            given_up += 1;
        } else {
            assert_eq!(site.state_of(*writer, envelope).await, "waiting");
        }
    }
    assert_eq!(given_up, 10);
    assert_eq!(unreviewable, given_up);
    assert_eq!(site.all_published(post, 50).await.len(), honest);
}

/// Steps the hub clock to each time of `attempts`, and checks that the
/// reviewer is asked about `text` then and not a second before. A feed of
/// verdicts a second before each time listed in `fed` keeps the reviewer
/// healthy for it.
async fn ask_at(
    site: &Site,
    feed: &mut Feed,
    post: ContentId,
    text: &str,
    attempts: &[u64],
    fed: &[u64],
) {
    for &at in attempts {
        let before = site.reviewer.calls_about(text);
        if fed.contains(&at) {
            feed.verdicts(site, site, post, at - 1).await;
        } else {
            site.set_time(at - 1).await;
            site.review_until_idle().await;
        }
        assert_eq!(site.reviewer.calls_about(text), before, "asked before {at}");
        site.set_time(at).await;
        site.review_until_idle().await;
        assert_eq!(
            site.reviewer.calls_about(text),
            before + 1,
            "not asked at {at}"
        );
    }
}

/// A comment the reviewer never answers leaves the queue as unreviewable
/// only after its fifth failure that counts, one that comes while others
/// show the reviewer healthy, and no sooner than an hour after the hub
/// received it. Its failures on a quiet hub do not count however long
/// they go on, and each failure, counted or not, makes it wait longer.
#[sqlx::test(migrations = false)]
async fn a_comment_the_reviewer_never_answers_becomes_unreviewable_after_five_counted_failures_and_an_hour(
    pool: sqlx::PgPool,
) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(200)).await;
    let ada = site.writer(account(1), 1).await;
    let bob = site.writer(account(2), 2).await;
    let mut feed = Feed::new(&site, 10, 5).await;
    let quiet = "fail: alone at first.";
    let stuck = ada.comment(post, quiet);
    site.comment(ada.account, &stuck)
        .await
        .assert_status(StatusCode::ACCEPTED);
    // An hour with no other comment: eight failures, none counted.
    let mut quiet_attempts = vec![START];
    for failed in 1..9 {
        let last = *quiet_attempts.last().unwrap_or(&START);
        quiet_attempts.push(last + back_off(failed));
    }
    assert_eq!(quiet_attempts[8], START + 3630);
    site.set_time(START).await;
    site.review_until_idle().await;
    ask_at(&site, &mut feed, post, quiet, &quiet_attempts[1..8], &[]).await;
    assert_eq!(site.state_of(ada.account, &stuck).await, "waiting");

    // From now on others keep the reviewer healthy. A second comment the
    // reviewer never answers arrives an hour after the first.
    let busy_from = START + 3600;
    feed.verdicts(&site, &site, post, busy_from - 1).await;
    let late = "fail: among others.";
    site.set_time(busy_from).await;
    let fresh = bob.comment_at(post, late, busy_from);
    site.comment(bob.account, &fresh)
        .await
        .assert_status(StatusCode::ACCEPTED);
    site.review_until_idle().await;
    assert_eq!(site.reviewer.calls_about(late), 1);

    // The first: counted failures at 3630, 4530, 5430, 6330 leave it
    // waiting, the fifth at 7230 gives up. The second: five counted
    // failures by 4050, but it waits until an hour after its receipt.
    let first: Vec<u64> = [3630, 4530, 5430, 6330].map(|s| START + s).to_vec();
    let mut second = vec![busy_from];
    for failed in 1..9 {
        let last = *second.last().unwrap_or(&busy_from);
        second.push(last + back_off(failed));
    }
    assert_eq!(second[8], busy_from + 3630);
    let mut times: Vec<u64> = first.iter().chain(&second[1..8]).copied().collect();
    times.sort_unstable();
    times.dedup();
    for at in times {
        feed.verdicts(&site, &site, post, at - 1).await;
        site.set_time(at).await;
        site.review_until_idle().await;
        assert_eq!(
            site.state_of(ada.account, &stuck).await,
            "waiting",
            "at {at}"
        );
        assert_eq!(
            site.state_of(bob.account, &fresh).await,
            "waiting",
            "at {at}"
        );
    }
    assert_eq!(site.reviewer.calls_about(quiet), 8 + 4);
    assert_eq!(site.reviewer.calls_about(late), 8);
    let give_up = START + 7230;
    assert_eq!(give_up, second[8]);
    feed.verdicts(&site, &site, post, give_up - 1).await;
    site.set_time(give_up).await;
    assert_eq!(site.review_until_idle().await.unreviewable, 2);
    for (writer, envelope) in [(ada.account, &stuck), (bob.account, &fresh)] {
        let seen = site.own(writer, &comment_id(envelope)).await;
        let body = seen.assert_status(StatusCode::OK);
        assert_eq!(body["state"], "unreviewable");
        assert_eq!(body["reason"], serde_json::Value::Null);
        assert_eq!(body["record"], serde_json::Value::Null);
        let decisions = site.decisions(writer).await;
        let decided: Vec<_> = decisions
            .iter()
            .map(|decision| (decision.verdict, decision.appealable))
            .collect();
        assert_eq!(decided, [(ws_core::ReviewVerdict::Unreviewable, true)]);
    }
    let told: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ws_core.events WHERE topic = 'comments.comment_decided'",
    )
    .fetch_one(&site.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(told, 2, "each writer is told");
    // It left the queue: no round asks about it again.
    let asked = site.reviewer.inputs().len();
    site.set_time(give_up + 86_400).await;
    assert_eq!(site.review().await, Round::default());
    assert_eq!(site.reviewer.inputs().len(), asked);
    // Nobody else sees it.
    site.own(account(200), &comment_id(&stuck))
        .await
        .assert_refused(StatusCode::NOT_FOUND, "comment_not_found");

    // The writer sends it again, worded anew, in its place.
    let again = ada.comment_at(post, "Worded anew.", give_up + 86_400);
    site.replace(ada.account, &again, &comment_id(&stuck))
        .await
        .assert_status(StatusCode::ACCEPTED);
    site.own(ada.account, &comment_id(&stuck))
        .await
        .assert_refused(StatusCode::NOT_FOUND, "comment_not_found");
    assert_eq!(site.review().await.decided, 1);
}

/// On a hub with no other comment, a comment the reviewer never answers
/// waits for ever, and is asked no more often than the back-off allows:
/// at 0, 30, 90, 210, 450, 930, 1830 and 2730 seconds, then every 15
/// minutes, four times an hour.
#[sqlx::test(migrations = false)]
async fn a_comment_the_reviewer_never_answers_on_a_quiet_hub_waits_and_backs_off(
    pool: sqlx::PgPool,
) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(200)).await;
    let ada = site.writer(account(1), 1).await;
    let text = "fail: nobody else here.";
    let stuck = ada.comment(post, text);
    site.comment(ada.account, &stuck)
        .await
        .assert_status(StatusCode::ACCEPTED);
    let hours = 6;
    let mut asked_at = Vec::new();
    for step in 0..=(hours * 360) {
        let now = START + step * 10;
        site.set_time(now).await;
        let before = site.reviewer.calls_about(text);
        site.review_until_idle().await;
        if site.reviewer.calls_about(text) > before {
            asked_at.push(now - START);
        }
    }
    let mut expected = vec![0u64];
    while let Some(&last) = expected.last() {
        let next = last + back_off(u32::try_from(expected.len()).unwrap_or(u32::MAX));
        if next > hours * 3600 {
            break;
        }
        expected.push(next);
    }
    assert_eq!(expected[..9], [0, 30, 90, 210, 450, 930, 1830, 2730, 3630]);
    assert_eq!(asked_at, expected);
    assert_eq!(asked_at.len(), 28);
    assert_eq!(site.state_of(ada.account, &stuck).await, "waiting");
}

/// Every worker adds to the same health: failures that one worker sees,
/// in rounds of its own without a verdict, count by the verdicts another
/// worker recorded, and so the comment becomes unreviewable.
#[sqlx::test(migrations = false)]
async fn two_workers_add_to_the_same_health(pool: sqlx::PgPool) {
    let answering = Site::start(pool.clone()).await;
    let failing = Site::start(pool).await;
    failing.reviewer.fail();
    let post = post("a photo");
    answering.publish_post(post, account(200)).await;
    let ada = answering.writer(account(1), 1).await;
    let mut feed = Feed::new(&answering, 10, 5).await;
    let text = "Fine, but the other worker cannot say.";
    let comment = ada.comment(post, text);
    let mut attempts = vec![START];
    for failed in 1..9 {
        let last = *attempts.last().unwrap_or(&START);
        attempts.push(last + back_off(failed));
    }
    feed.verdicts(&answering, &answering, post, START - 1).await;
    answering.set_time(START).await;
    answering
        .comment(ada.account, &comment)
        .await
        .assert_status(StatusCode::ACCEPTED);
    for (i, &at) in attempts.iter().enumerate() {
        if i > 0 {
            feed.verdicts(&answering, &answering, post, at - 1).await;
        }
        failing.set_time(at).await;
        let round = failing.review().await;
        let expected = if i == 8 { "unreviewable" } else { "waiting" };
        assert_eq!(
            answering.state_of(ada.account, &comment).await,
            expected,
            "at {i}"
        );
        assert_eq!(round.decided, 0);
    }
    assert_eq!(failing.reviewer.calls_about(text), 9);
    assert_eq!(answering.reviewer.calls_about(text), 0);
}

/// While the reviewer is down, comments wait however long it takes and
/// none is used up. Once it recovers, a comment first asked at the start
/// of an outage of D seconds is asked again within D plus 30 seconds of
/// its end, and never later than 15 minutes after it. Each outage lasts
/// at least two minutes or six hours, and then goes on until the
/// comment's next failed review and ends 10 seconds after it, where the
/// wait after it is longest.
#[sqlx::test(migrations = false)]
async fn after_an_outage_the_first_review_comes_within_the_bound(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(200)).await;
    let ada = site.writer(account(1), 1).await;
    let mut start = START;
    for (i, at_least) in [120u64, 6 * 3600].into_iter().enumerate() {
        site.set_time(start).await;
        let text = format!("Patient {i}.");
        let envelope = ada.comment_at(post, &text, start);
        site.comment(ada.account, &envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
        site.reviewer.fail();
        let mut now = start;
        let end = loop {
            site.set_time(now).await;
            let before = site.reviewer.calls_about(&text);
            assert_eq!(site.review_until_idle().await.decided, 0);
            let failed_now = site.reviewer.calls_about(&text) > before;
            now += 10;
            if now - start > at_least && failed_now {
                break now;
            }
        };
        assert_eq!(site.state_of(ada.account, &envelope).await, "waiting");
        site.reviewer.recover();
        let bound = (end - start + 30).min(900);
        loop {
            assert!(
                now <= end + bound,
                "not reviewed within {bound} s of the end"
            );
            site.set_time(now).await;
            if site.review_until_idle().await.decided == 1 {
                break;
            }
            now += 10;
        }
        let seen = site.own(ada.account, &comment_id(&envelope)).await;
        assert_eq!(seen.assert_status(StatusCode::OK)["published_at"], now);
        start = now + 10;
    }
}

/// An account has at most 20 waiting comments. The 21st send is refused
/// with `too_many_waiting` before anything is stored; another account is
/// not held back; sending one the hub holds still answers it; and once
/// one is decided or deleted, the next send is accepted. A replacement
/// counts as a send.
#[sqlx::test(migrations = false)]
async fn an_account_has_at_most_twenty_waiting_comments(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(200)).await;
    let ada = site.writer(account(1), 1).await;
    let bob = site.writer(account(2), 2).await;
    let sent_back = ada.comment(post, "rephrase: first try.");
    site.comment(ada.account, &sent_back)
        .await
        .assert_status(StatusCode::ACCEPTED);
    assert_eq!(site.review().await.decided, 1);
    let mut waiting = Vec::new();
    for i in 0..20 {
        let envelope = ada.comment(post, &format!("Waiting {i}."));
        site.comment(ada.account, &envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
        waiting.push(envelope);
    }
    let one_more = ada.comment(post, "One more.");
    site.comment(ada.account, &one_more)
        .await
        .assert_refused(StatusCode::CONFLICT, "too_many_waiting");
    site.own(ada.account, &comment_id(&one_more))
        .await
        .assert_refused(StatusCode::NOT_FOUND, "comment_not_found");
    site.replace(ada.account, &one_more, &comment_id(&sent_back))
        .await
        .assert_refused(StatusCode::CONFLICT, "too_many_waiting");
    assert_eq!(site.state_of(ada.account, &sent_back).await, "rephrase");
    // Sending again one the hub holds answers it, at the bound too.
    site.comment(ada.account, &waiting[0])
        .await
        .assert_status(StatusCode::OK);
    // Another account is not held back.
    site.comment(bob.account, &bob.comment(post, "Mine."))
        .await
        .assert_status(StatusCode::ACCEPTED);

    // Deleted: the next is accepted, and the one after is refused.
    site.delete(ada.account, &comment_id(&waiting[0]))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.replace(ada.account, &one_more, &comment_id(&sent_back))
        .await
        .assert_status(StatusCode::ACCEPTED);
    let another = ada.comment(post, "Another.");
    site.comment(ada.account, &another)
        .await
        .assert_refused(StatusCode::CONFLICT, "too_many_waiting");
    // Decided: the next is accepted.
    assert_eq!(site.review().await.decided, 10);
    site.comment(ada.account, &another)
        .await
        .assert_status(StatusCode::ACCEPTED);
}

/// Sends at the same moment cannot pass the bound: the writer's sending
/// lock serialises them, so of five sends at once to an account with 19
/// waiting comments exactly one is accepted.
#[sqlx::test(migrations = false)]
async fn sends_at_once_do_not_pass_the_bound(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(200)).await;
    let ada = site.writer(account(1), 1).await;
    for i in 0..19 {
        site.comment(ada.account, &ada.comment(post, &format!("hang {i}.")))
            .await
            .assert_status(StatusCode::ACCEPTED);
    }
    let racing: Vec<Vec<u8>> = (0..5)
        .map(|i| ada.comment(post, &format!("Racing {i}.")))
        .collect();
    let (a, b, c, d, e) = tokio::join!(
        site.comment(ada.account, &racing[0]),
        site.comment(ada.account, &racing[1]),
        site.comment(ada.account, &racing[2]),
        site.comment(ada.account, &racing[3]),
        site.comment(ada.account, &racing[4]),
    );
    let replies = [a, b, c, d, e];
    let accepted = replies
        .iter()
        .filter(|r| r.status == StatusCode::ACCEPTED)
        .count();
    assert_eq!(accepted, 1, "{replies:?}");
    for reply in replies.iter().filter(|r| r.status != StatusCode::ACCEPTED) {
        reply.assert_refused(StatusCode::CONFLICT, "too_many_waiting");
    }
    let waiting = states(&site, &[ada.account]).await;
    assert_eq!(waiting.len(), 20);
}

/// A writer the reviewer never answers, at the rate limit for a day of
/// the hub clock: one request of `comment_write` every 30 seconds, a send
/// while it has fewer than 20 waiting comments, otherwise a deletion of
/// its oldest, so that each new comment is asked again early, and once an
/// hour a send at the bound. It never
/// has more than 20 waiting, and costs the reviewer at most 400 calls in
/// any hour.
#[sqlx::test(migrations = false)]
async fn a_writer_at_the_rate_limit_for_a_day_keeps_at_most_twenty_waiting_and_a_bounded_cost(
    pool: sqlx::PgPool,
) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(200)).await;
    let eve = site.writer(account(1), 1).await;
    let mut waiting: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    let mut calls_per_hour = vec![0usize; 24];
    let mut sent = 0;
    for step in 0..(24 * 120u64) {
        let now = START + step * 30;
        site.set_time(now).await;
        if waiting.len() == 20 && step % 120 == 60 {
            // Once an hour a send at the bound, which is refused.
            sent += 1;
            let envelope = eve.comment_at(post, &format!("fail {sent}."), now);
            site.comment(eve.account, &envelope)
                .await
                .assert_refused(StatusCode::CONFLICT, "too_many_waiting");
        } else if waiting.len() < 20 {
            sent += 1;
            let envelope = eve.comment_at(post, &format!("fail {sent}."), now);
            site.comment(eve.account, &envelope)
                .await
                .assert_status(StatusCode::ACCEPTED);
            waiting.push_back(comment_id(&envelope));
        } else if let Some(oldest) = waiting.pop_front() {
            site.delete(eve.account, &oldest)
                .await
                .assert_status(StatusCode::NO_CONTENT);
        }
        let before = site.reviewer.inputs().len();
        let round = site.review_until_idle().await;
        assert_eq!(round.decided + round.unreviewable, 0);
        let hour = usize::try_from(step / 120).unwrap_or(0);
        calls_per_hour[hour] += site.reviewer.inputs().len() - before;
        if step % 120 == 119 {
            assert!(states(&site, &[eve.account]).await.len() <= 20);
        }
    }
    let most = calls_per_hour.iter().copied().max().unwrap_or(0);
    assert!(most <= 400, "{calls_per_hour:?}");
    // The attack ran: a fresh comment every minute, each asked again early.
    assert!(most >= 300, "{calls_per_hour:?}");
}

/// Inserts `count` waiting comments of `accounts` accounts directly, due
/// at `due`: rows a claim must pass over without reading them when they
/// are not due. Their envelopes are not comments, so a claim that took one
/// would fail the round.
async fn insert_waiting(pool: &sqlx::PgPool, count: i64, accounts: i64, due: i64) {
    sqlx::query(
        "INSERT INTO comments.comments (comment_id, account, post_id, post_account, state,
                                        received_at, envelope, signer_key_id, record,
                                        media_key_id, review_after)
         SELECT '\\x01'::bytea || decode(lpad(to_hex(i), 64, '0'), 'hex'),
                decode(lpad(to_hex(1000000 + i % $2::bigint), 32, '0'), 'hex'),
                '\\x01'::bytea || decode(repeat('ee', 32), 'hex'),
                decode(repeat('ee', 16), 'hex'),
                'waiting', $3::bigint - 100, '\\x00', decode(repeat('ab', 32), 'hex'), '\\x00',
                decode(repeat('cd', 32), 'hex'), $3::bigint
         FROM generate_series(1, $1::bigint) AS i",
    )
    .bind(count)
    .bind(accounts)
    .bind(due)
    .execute(pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
}

/// With thousands of waiting comments that are not due, a round claims
/// exactly the due ones: each account's first due comment before any
/// account's second, and within a turn in the order they became due.
#[sqlx::test(migrations = false)]
async fn a_round_claims_exactly_the_due_comments_in_order(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(200)).await;
    let not_due = i64::try_from(START).unwrap_or(0) + 100_000;
    insert_waiting(&site.pool, 5000, 500, not_due).await;
    let ada = site.writer(account(1), 1).await;
    let mut ada_sent = Vec::new();
    for i in 0..12u64 {
        site.set_time(START + i).await;
        let envelope = ada.comment_at(post, &format!("Ada {i}."), START + i);
        site.comment(ada.account, &envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
        ada_sent.push(envelope);
    }
    let mut others = Vec::new();
    for seed in 2..=4u8 {
        let writer = site.writer(account(seed), seed).await;
        let at = START + 10 + u64::from(seed);
        site.set_time(at).await;
        let envelope = writer.comment_at(post, "Other.", at);
        site.comment(writer.account, &envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
        others.push((writer.account, envelope));
    }
    site.set_time(START + 20).await;
    // Turn one: ada's first and the three others; then ada's second to
    // seventh, one per turn.
    assert_eq!(site.review().await.decided, 10);
    for (i, envelope) in ada_sent.iter().enumerate() {
        let expected = if i < 7 { "published" } else { "waiting" };
        assert_eq!(
            site.state_of(ada.account, envelope).await,
            expected,
            "ada {i}"
        );
    }
    for (writer, envelope) in &others {
        assert_eq!(site.state_of(*writer, envelope).await, "published");
    }
    assert_eq!(site.review().await.decided, 5);
    assert_eq!(site.review().await, Round::default());
    assert_eq!(site.reviewer.inputs().len(), 15);

    // Twelve accounts with one due comment each: the ten that became due
    // first are claimed, though the one that became due first was
    // received last.
    let mut sent = Vec::new();
    for seed in 20..32u8 {
        let writer = site.writer(account(seed), seed).await;
        let at = START + 30 + u64::from(seed);
        site.set_time(at).await;
        let envelope = writer.comment_at(post, &format!("From {seed}."), at);
        site.comment(writer.account, &envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
        sent.push((writer.account, envelope));
    }
    let (last_writer, last) = &sent[11];
    sqlx::query("UPDATE comments.comments SET review_after = $2 WHERE comment_id = $1")
        .bind(&unhex(&comment_id(last))[..])
        .bind(i64::try_from(START + 30).unwrap_or(0))
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    site.set_time(START + 100).await;
    assert_eq!(site.review().await.decided, 10);
    assert_eq!(site.state_of(*last_writer, last).await, "published");
    for (i, (writer, envelope)) in sent.iter().take(11).enumerate() {
        let expected = if i < 9 { "published" } else { "waiting" };
        assert_eq!(
            site.state_of(*writer, envelope).await,
            expected,
            "writer {i}"
        );
    }
    assert_eq!(site.review().await.decided, 2);
    assert_eq!(site.review().await, Round::default());
}

/// A second comment that the round of [`fail_the_fifth_time`] reviews:
/// its text, its failed reviews and counted failures before the round,
/// and the state it is left in.
#[derive(Clone, Copy)]
struct Beside {
    text: &'static str,
    failed_reviews: i64,
    counted_failures: i64,
    left: &'static str,
}

/// Sends a comment the reviewer never answers, gives it 4 failed reviews
/// that counted, a receipt `age` seconds before `now`, and the health rows
/// `rows` of (minute, verdicts, failures) in place of any others, and
/// reviews it at `now`, in one round with the comment `beside` if there
/// is one. Answers its state: `unreviewable` when this failure counted,
/// `waiting` when it did not, and then deletes both comments.
async fn fail_the_fifth_time(
    site: &Site,
    writer: &Writer,
    post: ContentId,
    now: u64,
    age: u64,
    rows: &[(u64, i64, i64)],
    beside: Option<Beside>,
) -> serde_json::Value {
    site.set_time(now).await;
    let envelope = writer.comment_at(post, &format!("fail: at {now}."), now);
    site.comment(writer.account, &envelope)
        .await
        .assert_status(StatusCode::ACCEPTED);
    let db = |value: u64| i64::try_from(value).unwrap_or(i64::MAX);
    let set = |envelope: Vec<u8>, received_at: u64, failed_reviews: i64, counted: i64| async move {
        sqlx::query(
            "UPDATE comments.comments
             SET received_at = $2, failed_reviews = $3, counted_failures = $4, review_after = $5
             WHERE comment_id = $1",
        )
        .bind(&unhex(&comment_id(&envelope))[..])
        .bind(db(received_at))
        .bind(i32::try_from(failed_reviews).unwrap_or(i32::MAX))
        .bind(i32::try_from(counted).unwrap_or(i32::MAX))
        .bind(db(now))
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    };
    set(envelope.clone(), now - age, 4, 4).await;
    let second = match beside {
        Some(beside) => {
            let other = writer.comment_at(post, &format!("{} At {now}.", beside.text), now);
            site.comment(writer.account, &other)
                .await
                .assert_status(StatusCode::ACCEPTED);
            set(
                other.clone(),
                now,
                beside.failed_reviews,
                beside.counted_failures,
            )
            .await;
            Some((other, beside.left))
        }
        None => None,
    };
    sqlx::query("DELETE FROM comments.reviewer_health")
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    for &(minute, verdicts, failures) in rows {
        sqlx::query(
            "INSERT INTO comments.reviewer_health (minute, verdicts, failures)
             VALUES ($1, $2, $3)",
        )
        .bind(db(minute))
        .bind(verdicts)
        .bind(failures)
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    }
    let round = site.review().await;
    let reviewed = round.decided + round.failed + round.unreviewable;
    assert_eq!(reviewed, 1 + usize::from(second.is_some()), "{round:?}");
    let state = site.state_of(writer.account, &envelope).await;
    // Both comments go, so no later case asks about them.
    site.delete(writer.account, &comment_id(&envelope))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    if let Some((other, left)) = second {
        assert_eq!(site.state_of(writer.account, &other).await, left);
        site.delete(writer.account, &comment_id(&other))
            .await
            .assert_status(StatusCode::NO_CONTENT);
    }
    state
}

/// A case of the health rule: health rows of (minutes back from the
/// current one, verdicts, failures), the second within the current minute,
/// the comment reviewed in the same round if any, and the state the
/// comment is left in.
type Case = (
    &'static [(u64, i64, i64)],
    u64,
    Option<Beside>,
    &'static str,
);

/// The health rule at its bounds, as the README states it: a failure
/// counts while the window holds at least 20 first-review verdicts and at
/// most one failure in ten first reviews, and the window is the current
/// minute of the hub clock and the four before it. Only first reviews,
/// of comments with no failed review, add to the health: the failing
/// review is a retry, so it adds nothing itself, and neither does a
/// retry beside it that passes or fails.
#[sqlx::test(migrations = false)]
async fn a_failure_counts_exactly_while_the_window_shows_the_reviewer_healthy(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(200)).await;
    let ada = site.writer(account(1), 1).await;
    let old = 7200;
    let mut minute = START / 60 + 100;
    // A retry that passes, of a comment whose one failure counted: its
    // verdict is not a 20th.
    let passing_retry = Beside {
        text: "Lovely light.",
        failed_reviews: 1,
        counted_failures: 1,
        left: "published",
    };
    // A retry that fails again, of a comment whose one failure did not
    // count: its failure is not a fourth in 30.
    let failing_retry = Beside {
        text: "fail: again.",
        failed_reviews: 1,
        counted_failures: 0,
        left: "waiting",
    };
    let cases: [Case; 8] = [
        // Exactly one failure in ten first reviews counts; one more does not.
        (&[(0, 27, 3)], 30, None, "unreviewable"),
        (&[(0, 26, 3)], 30, None, "waiting"),
        // 20 verdicts count; 19 do not.
        (&[(0, 20, 0)], 30, None, "unreviewable"),
        (&[(0, 19, 0)], 30, None, "waiting"),
        // The oldest minute of the window counts at the last second of
        // the current one; a minute older does not at its first.
        (&[(4, 20, 0)], 59, None, "unreviewable"),
        (&[(5, 20, 0)], 0, None, "waiting"),
        // A retry adds nothing, whatever its outcome.
        (&[(0, 19, 0)], 30, Some(passing_retry), "waiting"),
        (&[(0, 27, 3)], 30, Some(failing_retry), "unreviewable"),
    ];
    for (i, (rows, second, beside, expected)) in cases.into_iter().enumerate() {
        minute += 10;
        let rows: Vec<(u64, i64, i64)> = rows
            .iter()
            .map(|&(back, verdicts, failures)| (minute - back, verdicts, failures))
            .collect();
        let state =
            fail_the_fifth_time(&site, &ada, post, minute * 60 + second, old, &rows, beside).await;
        assert_eq!(state, expected, "case {i}");
    }
}

/// A comment with five counted failures leaves the queue no sooner than
/// an hour after receipt: a failure 3599 seconds after it leaves it
/// waiting, one 3600 seconds after it gives up.
#[sqlx::test(migrations = false)]
async fn a_comment_leaves_no_sooner_than_an_hour_after_receipt(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(200)).await;
    let ada = site.writer(account(1), 1).await;
    let minute = START / 60 + 100;
    let healthy = [(minute, 20, 0)];
    let at = minute * 60 + 30;
    assert_eq!(
        fail_the_fifth_time(&site, &ada, post, at, 3599, &healthy, None).await,
        "waiting"
    );
    assert_eq!(
        fail_the_fifth_time(&site, &ada, post, at + 1, 3600, &healthy, None).await,
        "unreviewable"
    );
}

/// A claim reads the due comments in the order they became due, not the
/// order the hub received them: a comment received after 250 waiting
/// comments, but due before them because they wait out a back-off, is
/// claimed in the first round, though the 200 comments a claim reads
/// would all be the others in the order of receipt.
#[sqlx::test(migrations = false)]
async fn a_claim_reads_the_comments_that_became_due_first(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(200)).await;
    // Received at START + 1400, due at START + 1500. Their post is not
    // one the hub serves, so a round puts them off and asks nobody.
    let backed_off = i64::try_from(START).unwrap_or(0) + 1500;
    insert_waiting(&site.pool, 250, 250, backed_off).await;
    let ada = site.writer(account(1), 1).await;
    site.set_time(START + 1450).await;
    let envelope = ada.comment_at(post, "Due first.", START + 1450);
    site.comment(ada.account, &envelope)
        .await
        .assert_status(StatusCode::ACCEPTED);
    site.set_time(START + 2000).await;
    let round = site.review().await;
    assert_eq!((round.decided, round.unchanged), (1, 9), "{round:?}");
    assert_eq!(site.state_of(ada.account, &envelope).await, "published");
}
