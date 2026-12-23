//! The queue of the videos that a service makes smaller versions of. The test
//! moves the times in the table instead of waiting for them.

use std::sync::Mutex;

use sqlx::{PgConnection, PgPool};
use ws_core::{LookupFuture, ManifestUse, ManifestUsers};
use ws_protocol::ContentId;

use super::common::*;
use super::gated_site;
use crate::hooks::Point;
use crate::store::renditions::{self, Conversion, Progress, RECIPE};

/// The next job, as a process takes it.
async fn claim(site: &Site) -> Option<Conversion> {
    renditions::claim(&site.pool, &TestDirectory, &TestPosts)
        .await
        .unwrap_or_else(|err| panic!("{err:?}"))
}

/// The next job, of which there must be one.
async fn job(site: &Site) -> Conversion {
    claim(site).await.unwrap_or_else(|| panic!("no job"))
}

async fn settle(site: &Site, job: &Conversion, progress: Progress<'_>) -> bool {
    renditions::settle(&site.pool, &TestDirectory, &TestPosts, job, progress)
        .await
        .unwrap_or_else(|err| panic!("{err:?}"))
}

async fn sql(site: &Site, sql: &'static str) {
    sqlx::query(sql)
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
}

/// The rows of the table: state, account, tries, minutes until free.
async fn rows(site: &Site) -> Vec<(String, Option<Vec<u8>>, i32, i32)> {
    sqlx::query_as(
        "SELECT state, account, tries, round(extract(epoch FROM free_at - now()) / 60)::int
         FROM media.renditions ORDER BY original",
    )
    .fetch_all(&site.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"))
}

/// The video of `seed`, and a manifest of it that `creator` registered `age`
/// seconds after the start. No post names it yet.
async fn unpublished(site: &Site, creator: &Creator, seed: u8, age: u64) -> (ContentId, ContentId) {
    registered(site, creator, seed, age, None).await
}

/// As [`unpublished`], with a manifest that ends at `ends`.
async fn registered(
    site: &Site,
    creator: &Creator,
    seed: u8,
    age: u64,
    ends: Option<u64>,
) -> (ContentId, ContentId) {
    site.set_clock(START + age).await;
    let bytes = object(seed, 3000);
    site.storage.put(&bytes);
    // The queue reads the media type alone, so a photo stands in for a video.
    let envelope = creator.manifest_with(&[Item::of(&bytes)], START + age, ends);
    site.register(creator, &envelope).await;
    sql(site, "UPDATE media.manifest_objects SET media_type = 16").await;
    let scanned = "INSERT INTO media.video_scans (content_id, media_type, parser, state,
                       duration_ms, sound, object_ids, object_sizes, object_roles)
                   SELECT content_id, 16, 'test', 'accepted', 1000, true, '{}', '{}', '{}'
                   FROM media.manifest_objects ON CONFLICT DO NOTHING";
    sql(site, scanned).await;
    (ContentId::of(&bytes), ContentId::of(&envelope))
}

/// As [`unpublished`], with a post.
async fn posted(site: &Site, creator: &Creator, seed: u8, age: u64) -> (ContentId, ContentId) {
    let (video, manifest) = unpublished(site, creator, seed, age).await;
    site.name_manifest(&manifest, true).await;
    (video, manifest)
}

/// Two processes that ask at once get one job, and one that stopped loses it
/// after its time. What is done names nobody and is not done again.
#[sqlx::test(migrations = false)]
async fn a_video_is_converted_by_one_process(pool: PgPool) {
    let (site, _gates) = gated_site(pool).await;
    let quill = site.creator(account(1), 1).await;
    let (video, _) = posted(&site, &quill, 1, 0).await;
    assert_eq!(rows(&site).await, [], "nobody asked yet");

    let mut hold = site.pool.begin().await.unwrap_or_else(|e| panic!("{e}"));
    sqlx::query("SELECT FROM media.manifests FOR UPDATE")
        .execute(&mut *hold)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let (first, second, ()) = tokio::join!(claim(&site), claim(&site), async {
        site.wait_for_lock_waiters(2).await;
        hold.commit().await.unwrap_or_else(|e| panic!("{e}"));
    });
    assert!(first.is_none() || second.is_none(), "{first:?} {second:?}");
    let lost = first.or(second).unwrap_or_else(|| panic!("no job"));
    assert_eq!((lost.original, lost.account), (video, quill.account));
    assert!(settle(&site, &lost, Progress::Working).await);
    assert!(claim(&site).await.is_none());

    sql(&site, "UPDATE media.renditions SET free_at = now()").await;
    let next = job(&site).await;
    assert_eq!((next.original, next.tries), (video, 2));
    assert!(!settle(&site, &lost, Progress::Working).await);
    let made = [Item::segment(b"a smaller version").entry()];
    assert!(!settle(&site, &lost, Progress::Done(&made)).await);
    assert!(settle(&site, &next, Progress::Done(&made)).await);
    assert!(claim(&site).await.is_none());
    let done = "SELECT recipe, object_ids FROM media.renditions WHERE account IS NULL";
    let done: (String, Vec<Vec<u8>>) = sqlx::query_as(done)
        .fetch_one(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(done.0, RECIPE);
    assert_eq!(done.1, [made[0].id().to_bytes()]);
}

/// Three tries that failed, or that their process did not survive, end a
/// video. One for which there was no server is none of them, but the video
/// waits longer each time.
#[sqlx::test(migrations = false)]
async fn three_failed_tries_end_a_video(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    posted(&site, &quill, 1, 0).await;
    let now = "UPDATE media.renditions SET free_at = now()";
    let owner = Some(quill.account.as_bytes().to_vec());
    let away = job(&site).await;
    assert!(settle(&site, &away, Progress::Postponed).await);
    sql(&site, now).await;
    let row = |state: &str, tries, minutes| [(state.to_owned(), owner.clone(), tries, minutes)];
    for (tries, minutes, pauses) in [(1, 1, [1, 2, 4]), (2, 10, [8, 10, 10])] {
        for pause in pauses {
            let away = job(&site).await;
            assert!(settle(&site, &away, Progress::Postponed).await);
            assert_eq!(rows(&site).await, row("working", tries - 1, pause));
            assert!(claim(&site).await.is_none());
            sql(&site, now).await;
        }
        let failed = job(&site).await;
        assert_eq!(failed.tries, tries);
        assert!(settle(&site, &failed, Progress::Failed).await);
        assert_eq!(rows(&site).await, row("working", tries, minutes));
        sql(&site, now).await;
    }
    let last = job(&site).await;
    assert!(settle(&site, &last, Progress::Failed).await);
    assert_eq!(rows(&site).await, row("stopped", 3, 0));

    sql(&site, "DELETE FROM media.renditions").await;
    for _ in 0..3 {
        job(&site).await;
        sql(&site, now).await;
    }
    assert!(claim(&site).await.is_none());
    assert_eq!(rows(&site).await, row("stopped", 3, 0));

    sql(&site, "DELETE FROM media.renditions").await;
    let hopeless = job(&site).await;
    assert!(settle(&site, &hopeless, Progress::Stopped).await);
    assert!(claim(&site).await.is_none());
}

/// Whatever takes a video away from its viewers takes it out of the queue: its
/// job may store nothing more from that moment on, and its row goes.
#[sqlx::test(migrations = false)]
async fn a_video_that_is_taken_away_leaves_the_queue(pool: PgPool) {
    let site = Site::start(pool).await;
    let delist = "INSERT INTO media.delisted SELECT original FROM media.renditions";
    for (seed, case) in (1..).zip(["deleted", "withheld", "delisted", "erased"]) {
        let quill = site.creator(account(seed), seed).await;
        let (video, manifest) = posted(&site, &quill, seed, 0).await;
        let begun = job(&site).await;
        assert_eq!(begun.original, video, "{case}");
        match case {
            "deleted" => site.name_manifest(&manifest, false).await,
            "withheld" => site.need_manifest(&manifest, ManifestUse::Withheld).await,
            "erased" => site.delete_account(quill.account).await,
            _ => sql(&site, delist).await,
        }
        match case {
            "deleted" | "withheld" => site.release(quill.account, &manifest).await,
            "erased" => site.run_outbox().await,
            _ => drop(site.renew().await),
        }
        assert_eq!(rows(&site).await, [], "{case}");
        assert!(!settle(&site, &begun, Progress::Working).await, "{case}");
        assert!(claim(&site).await.is_none(), "{case}");
        if case == "withheld" {
            site.name_manifest(&manifest, true).await;
            site.release(quill.account, &manifest).await;
            let again = job(&site).await;
            // The post goes, and the job asks before the handler ran.
            site.name_manifest(&manifest, false).await;
            assert!(!settle(&site, &again, Progress::Done(&[])).await);
            assert_eq!(rows(&site).await, []);
            site.release(quill.account, &manifest).await;
        }
    }
}

/// A claim that found the video before its deletion committed gives no job.
/// Of two deletions at once the second still finds the row.
#[sqlx::test(migrations = false)]
async fn a_claim_and_a_deletion_at_once_leave_no_row(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = site.creator(account(1), 1).await;
    let (_, first) = posted(&site, &quill, 1, 0).await;
    let (_, second) = posted(&site, &quill, 1, 5).await;
    let begun = job(&site).await;
    for manifest in [&first, &second] {
        site.name_manifest(manifest, false).await;
    }
    let (first, second) = (first.to_text(), second.to_text());
    let gate = gates.arm(Point::DeleteRecorded);
    tokio::join!(site.delete(quill.account, &first), async {
        gate.reached().await;
        tokio::join!(site.delete(quill.account, &second), async {
            site.wait_for_lock_waiters(1).await;
            gate.release();
        });
    });
    assert_eq!(rows(&site).await, []);
    assert!(!settle(&site, &begun, Progress::Working).await);

    let (_, third) = posted(&site, &quill, 2, 10).await;
    let id = third.to_text();
    site.name_manifest(&third, false).await;
    let gate = gates.arm(Point::DeleteRecorded);
    let (_, taken) = tokio::join!(site.delete(quill.account, &id), async {
        gate.reached().await;
        // To the posts module a post still names it.
        site.name_manifest(&third, true).await;
        let (taken, ()) = tokio::join!(claim(&site), async {
            site.wait_for_lock_waiters(1).await;
            gate.release();
        });
        taken
    });
    assert!(taken.is_none());
    assert_eq!(rows(&site).await, []);
}

/// The newest video comes first, but an account has one job at a time, and
/// one with many videos waits for everybody who had fewer turns.
#[sqlx::test(migrations = false)]
async fn many_videos_of_one_account_hold_back_nobody(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let mut videos = Vec::new();
    for (creator, seed) in [
        (&wren, 1),
        (&wren, 2),
        (&quill, 3),
        (&quill, 4),
        (&quill, 5),
    ] {
        videos.push(posted(&site, creator, seed, seed.into()).await.0);
    }
    let newest = job(&site).await;
    let other = job(&site).await;
    assert_eq!((newest.original, other.original), (videos[4], videos[1]));
    assert!(claim(&site).await.is_none(), "both have a job");
    assert!(settle(&site, &newest, Progress::Done(&[])).await);
    assert!(settle(&site, &other, Progress::Failed).await);
    for next in [videos[3], videos[0], videos[2]] {
        let job = job(&site).await;
        assert_eq!(job.original, next);
        assert!(settle(&site, &job, Progress::Done(&[])).await);
    }
}

/// A video waits for its post without keeping others waiting. The first
/// account that registered it has the job, and what is done stays for the
/// last one that has it.
#[sqlx::test(migrations = false)]
async fn a_video_of_two_accounts_is_the_job_of_the_first(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let (theirs, _) = posted(&site, &wren, 2, 0).await;
    let (video, manifest) = unpublished(&site, &quill, 1, 5).await;
    site.set_clock(START + 605).await;
    let other = job(&site).await;
    assert_eq!(other.original, theirs);
    assert!(settle(&site, &other, Progress::Done(&[])).await);
    let owner = Some(quill.account.as_bytes().to_vec());
    let waits = ("working".to_owned(), owner, 0, 10);
    assert!(rows(&site).await.contains(&waits), "as long as it is old");

    site.name_manifest(&manifest, true).await;
    let (_, copy) = posted(&site, &wren, 1, 700).await;
    // Nobody had a turn, so the order alone would choose the newer copy.
    let equal = "UPDATE media.renditions SET free_at = now(), begun_at = NULL";
    sql(&site, equal).await;
    let first = job(&site).await;
    assert_eq!((first.original, first.account), (video, quill.account));
    site.name_manifest(&manifest, false).await;
    site.release(quill.account, &manifest).await;
    let last = job(&site).await;
    assert_eq!((last.original, last.account), (video, wren.account));
    // Nor does the first have it whose bytes are gone.
    let (_, lost) = posted(&site, &wren, 3, 710).await;
    posted(&site, &quill, 3, 720).await;
    sql(&site, "UPDATE media.renditions SET begun_at = NULL").await;
    sqlx::query("UPDATE media.manifest_objects SET lost_at = 1 WHERE manifest_id = $1")
        .bind(&lost.to_bytes()[..])
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let next = job(&site).await;
    assert_eq!(next.account, quill.account);
    assert!(settle(&site, &next, Progress::Done(&[])).await);

    let (_, late) = posted(&site, &quill, 1, 800).await;
    assert!(settle(&site, &last, Progress::Done(&[])).await);
    for (creator, manifest, left) in [(&wren, copy, 1), (&quill, late, 0)] {
        site.name_manifest(&manifest, false).await;
        site.release(creator.account, &manifest).await;
        assert_eq!(rows(&site).await.len(), left + 2, "and the other videos");
    }
}

/// An account whose posts and stories with a video ended keeps nobody else
/// from having it converted, also after its job was stopped.
#[sqlx::test(migrations = false)]
async fn a_stopped_job_ends_with_what_showed_the_video(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let ends = START + 86_400;
    registered(&site, &quill, 1, 0, Some(ends)).await;
    let (video, post) = posted(&site, &quill, 1, 5).await;
    posted(&site, &wren, 1, 10).await;
    let stopped = job(&site).await;
    assert_eq!(stopped.account, quill.account);
    assert!(settle(&site, &stopped, Progress::Stopped).await);
    assert!(claim(&site).await.is_none());

    site.set_clock(ends).await;
    site.name_manifest(&post, false).await;
    site.release(quill.account, &post).await;
    let next = job(&site).await;
    assert_eq!((next.original, next.account), (video, wren.account));
}

/// Answers as [`TestPosts`], and once finishes `job` before it does.
struct Meanwhile {
    pool: PgPool,
    job: Mutex<Option<Conversion>>,
}

impl ManifestUsers for Meanwhile {
    fn manifest_use<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_id: &'a ContentId,
    ) -> LookupFuture<'a, ManifestUse> {
        let job = self.job.lock().unwrap_or_else(|err| panic!("{err}")).take();
        Box::pin(async move {
            if let Some(job) = job {
                let done = Progress::Done(&[]);
                let done = renditions::settle(&self.pool, &TestDirectory, &TestPosts, &job, done);
                assert!(matches!(done.await, Ok(true)));
            }
            TestPosts.manifest_use(conn, manifest_id).await
        })
    }

    fn content_manifest<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        post_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<ContentId>> {
        TestPosts.content_manifest(conn, post_id)
    }
}

/// A job that ends well just when its time is over, while another process
/// takes the video, has converted it.
#[sqlx::test(migrations = false)]
async fn a_job_that_ends_late_is_not_begun_again(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    posted(&site, &quill, 1, 0).await;
    let late = job(&site).await;
    sql(&site, "UPDATE media.renditions SET free_at = now()").await;
    let users = Meanwhile {
        pool: site.pool.clone(),
        job: Mutex::new(Some(late)),
    };
    let next = renditions::claim(&site.pool, &TestDirectory, &users).await;
    assert!(matches!(next, Ok(None)), "{next:?}");
    assert_eq!(rows(&site).await[0].0, "done");
}
