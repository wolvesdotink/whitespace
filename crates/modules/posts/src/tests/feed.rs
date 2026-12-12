//! Publications that run at the same time: their sequence numbers follow
//! the order of the commits, and their publication times never decrease
//! along the numbers, because each publication reads the clock while it
//! holds the counter. The receipt time stays the reading taken before the
//! wait for the counter.
//!
//! Each test fixes the order with a test hook (`crate::hooks`) and the
//! clock with the stand-in directory. No test sleeps for a fixed time.

use axum::http::StatusCode;
use sqlx::PgPool;
use tokio::task::JoinHandle;

use super::common::*;
use super::gated_site;
use crate::hooks::Point;

async fn join<T>(task: JoinHandle<T>) -> T {
    task.await.unwrap_or_else(|err| panic!("{err}"))
}

fn spawn_publish(site: &Site, creator: &Creator, envelope: &[u8]) -> JoinHandle<Reply> {
    let site = site.clone();
    let account = creator.account;
    let envelope = envelope.to_vec();
    tokio::spawn(async move { site.publish_as(account, &envelope).await })
}

#[track_caller]
fn assert_never_decreasing(times: &[u64]) {
    assert!(
        times.windows(2).all(|pair| pair[0] <= pair[1]),
        "a publication time decreased along the sequence: {times:?}"
    );
}

/// The case that used to put a post below a later one: a publication that
/// checked its post before another publication started, and commits after
/// it. It reads the publication time only once it holds the counter, so it
/// gets the later time, and keeps the receipt time it read before.
#[sqlx::test(migrations = false)]
async fn a_publication_that_checked_first_and_commits_last_reads_the_later_time(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let early = quill.post("Checked first.");
    let late = wren.post_at(&["Committed first."], START + 5);

    let gate = gates.arm(Point::PublishChecked);
    let first = spawn_publish(&site, &quill, &early);
    gate.reached().await;
    site.set_clock(START + 5).await;
    let second = site.publish(&wren, &late).await;
    second.assert_status(StatusCode::CREATED);
    gate.release();
    let first = join(first).await;
    first.assert_status(StatusCode::CREATED);

    assert_eq!(signed_times(&second.record()), (START + 5, START + 5));
    assert_eq!(signed_times(&first.record()), (START, START + 5));
    assert_never_decreasing(&site.signed_times_by_seq().await);
}

/// A publication that holds the counter has read the clock. Another one
/// arrives, reads its receipt time, and waits for the counter, and the
/// clock moves on meanwhile: the second signs the receipt time it read on
/// arrival and the later time as its publication time, after the first
/// committed the earlier one.
#[sqlx::test(migrations = false)]
async fn a_publication_that_waits_for_the_counter_reads_the_clock_after_it(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    // Records the hub media key, so that the counter is the only row the
    // second publication below can wait for.
    site.publish(&wren, &wren.post("Records the media key."))
        .await
        .assert_status(StatusCode::CREATED);
    let a = quill.post("Holds the counter.");
    let b = wren.post_at(&["Waits for it."], START + 9);

    let gate = gates.arm(Point::PublishLocked);
    let first = spawn_publish(&site, &quill, &a);
    gate.reached().await;
    let second = spawn_publish(&site, &wren, &b);
    site.wait_for_lock_waiters(1).await;
    site.set_clock(START + 9).await;
    gate.release();
    let first = join(first).await;
    first.assert_status(StatusCode::CREATED);
    let second = join(second).await;
    second.assert_status(StatusCode::CREATED);

    assert_eq!(signed_times(&first.record()), (START, START));
    assert_eq!(signed_times(&second.record()), (START, START + 9));
    assert_never_decreasing(&site.signed_times_by_seq().await);
    // The record the hub serves verifies, with its two times.
    let read = site.read(&post_id(&b)).await;
    let media_key = ws_posts::HubMediaKey::from_seed(&MEDIA_SEED);
    let published = site
        .verify_read(&read, media_key.verifying_key(), START + 9)
        .await;
    let record = published.publication().contents();
    assert_eq!(record.received_at().as_secs(), START);
    assert_eq!(record.published_at().as_secs(), START + 9);
}

/// Many publications at once, with the clock moving while they run: the
/// times in their records never decrease along the sequence numbers.
#[sqlx::test(migrations = false)]
async fn publication_times_never_decrease_under_concurrent_publishes(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let mut creators = Vec::new();
    for seed in 1..=6 {
        creators.push(site.creator(account(seed), seed).await);
    }
    // Each round holds one publication in the counter section while the
    // next round's publications queue behind it and the clock moves.
    let mut tasks = Vec::new();
    for round in 0..3u64 {
        let gate = gates.arm(Point::PublishLocked);
        let held = &creators[usize::try_from(2 * round).unwrap_or(0)];
        tasks.push(spawn_publish(
            &site,
            held,
            &held.post_at(&[&format!("Held {round}.")], START + 10 * round),
        ));
        gate.reached().await;
        let queued = &creators[usize::try_from(2 * round + 1).unwrap_or(0)];
        tasks.push(spawn_publish(
            &site,
            queued,
            &queued.post_at(&[&format!("Queued {round}.")], START + 10 * round),
        ));
        site.wait_for_lock_waiters(1).await;
        site.set_clock(START + 10 * round + 7).await;
        gate.release();
        // The queued one runs once the held one commits.
        for task in tasks.drain(..) {
            join(task).await.assert_status(StatusCode::CREATED);
        }
    }
    let times = site.signed_times_by_seq().await;
    assert_eq!(times.len(), 6);
    assert_never_decreasing(&times);
}

/// The feed's order agrees with the publication times the records state:
/// they never increase down the feed, also for posts that were published
/// at the same time and in the same second.
#[sqlx::test(migrations = false)]
async fn the_feed_order_agrees_with_the_signed_publication_times(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let reader = account(30);
    let mut creators = Vec::new();
    for seed in 1..=4 {
        let creator = site.creator(account(seed), seed).await;
        site.follow(reader, creator.account).await;
        creators.push(creator);
    }
    for round in 0..3u64 {
        // One publication checked and waiting before the counter, one
        // holding the counter, and a third queued behind it, while the
        // clock moves on.
        let checked = gates.arm(Point::PublishChecked);
        let a = &creators[0];
        let first = spawn_publish(&site, a, &a.post_at(&[&format!("A{round}.")], START));
        checked.reached().await;
        let locked = gates.arm(Point::PublishLocked);
        let b = &creators[1];
        let second = spawn_publish(&site, b, &b.post_at(&[&format!("B{round}.")], START));
        locked.reached().await;
        let c = &creators[2];
        let third = spawn_publish(&site, c, &c.post_at(&[&format!("C{round}.")], START));
        site.wait_for_lock_waiters(1).await;
        site.set_clock(START + 2 * round + 1).await;
        checked.release();
        locked.release();
        for task in [first, second, third] {
            join(task).await.assert_status(StatusCode::CREATED);
        }
        let d = &creators[3];
        site.publish(d, &d.post_at(&[&format!("D{round}.")], START))
            .await
            .assert_status(StatusCode::CREATED);
    }
    for limit in ["1", "5", "50"] {
        let mut times = Vec::new();
        let mut query = format!("limit={limit}");
        loop {
            let page = site.feed(reader, &query).await;
            for post in page.body["posts"].as_array().into_iter().flatten() {
                let record = unb64(post["publication"].as_str().unwrap_or_default());
                times.push(signed_time(&record));
            }
            match page.text("next_cursor") {
                Some(cursor) => query = format!("limit={limit}&cursor={cursor}"),
                None => break,
            }
        }
        assert_eq!(times.len(), 12, "{limit}");
        times.reverse();
        assert_never_decreasing(&times);
    }
}

#[sqlx::test(migrations = false)]
async fn no_lower_number_becomes_visible_after_a_higher_one(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let reader = account(3);
    site.follow(reader, quill.account).await;
    site.follow(reader, wren.account).await;
    // A publication of an account the reader does not follow records the
    // hub media key, so that the counter is the only row the second
    // publication below can wait for.
    let other = site.creator(account(4), 4).await;
    site.publish(&other, &other.post("Records the media key."))
        .await
        .assert_status(StatusCode::CREATED);
    let mark = site.feed(reader, "").await.text("mark");
    let a = quill.post("Holds the counter.");
    let b = wren.post("Waits for it.");

    // The first publication took its number and holds the counter. The
    // second waits for the counter, so it cannot commit a higher number
    // before the first commits its lower one.
    let gate = gates.arm(Point::PublishCounted);
    let first = spawn_publish(&site, &quill, &a);
    gate.reached().await;
    let second = spawn_publish(&site, &wren, &b);
    site.wait_for_lock_waiters(1).await;
    // It waits in the counter lock.
    let waiting: Vec<String> = sqlx::query_scalar(
        "SELECT a.query FROM pg_stat_activity a
         WHERE a.datname = current_database()
           AND a.pid IN (SELECT pid FROM pg_locks WHERE NOT granted)",
    )
    .fetch_all(&site.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert!(waiting[0].contains("publication_counter"), "{waiting:?}");
    // A first page now sees neither, and its mark has not moved.
    let between = site.feed(reader, "").await;
    assert!(between.post_ids().is_empty());
    assert_eq!(between.text("mark"), mark);
    gate.release();
    join(first).await.assert_status(StatusCode::CREATED);
    join(second).await.assert_status(StatusCode::CREATED);

    let after = site.feed(reader, "").await;
    assert_eq!(after.post_ids(), [post_id(&b), post_id(&a)]);
}
