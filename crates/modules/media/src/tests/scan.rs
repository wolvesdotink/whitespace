//! The bounds of scanning and the convergence of registrations that scan,
//! with a scanner that counts its calls and holds each until the test lets
//! it go. Each scan waits on a blocking thread; one that ran on the
//! runtime's only thread would stop the test, and the held scanner panics
//! after [`WAIT_LIMIT`] instead of waiting for ever.

use std::num::NonZeroUsize;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use sqlx::PgPool;
use ws_imaging::{ImageType, Refusal};
use ws_protocol::{AccountId, ContentId};

use super::common::{BASE_URL, FakeStorage, GRANT_SEED, Site, TERM, WAIT_LIMIT, account, object};
use crate::{GrantKey, HostedMedia, Limits, Scanner};

/// What [`HeldScanner`] saw.
#[derive(Default)]
struct Seen {
    /// Scans that run now, by their bytes.
    running: Vec<Vec<u8>>,
    /// The most scans that ran at once.
    most: usize,
    /// Every scan that started.
    calls: usize,
    /// Whether scans go through without being held.
    open: bool,
}

/// A scanner that accepts every object, counts the scans that run at once,
/// and holds each scan until the test opens it.
#[derive(Default)]
struct HeldScanner {
    seen: Mutex<Seen>,
    opened: Condvar,
}

impl HeldScanner {
    fn seen(&self) -> std::sync::MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Lets every held scan, and every later one, go through.
    fn open(&self) {
        self.seen().open = true;
        self.opened.notify_all();
    }

    /// Waits until `check` holds for what the scanner saw.
    async fn wait_for(&self, what: &str, check: impl Fn(&Seen) -> bool) {
        let deadline = Instant::now() + WAIT_LIMIT;
        while !check(&self.seen()) {
            assert!(Instant::now() < deadline, "the scanner never saw {what}");
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }
}

impl Scanner for HeldScanner {
    fn version(&self) -> &str {
        "test: held"
    }

    fn max_input_bytes(&self) -> u64 {
        u64::MAX
    }

    fn scan(&self, bytes: &[u8], _: ImageType) -> Result<(), Refusal> {
        let mut seen = self.seen();
        seen.calls += 1;
        seen.running.push(bytes.to_vec());
        seen.most = seen.most.max(seen.running.len());
        let (mut seen, timeout) = self
            .opened
            .wait_timeout_while(seen, WAIT_LIMIT, |seen| !seen.open)
            .unwrap_or_else(PoisonError::into_inner);
        assert!(!timeout.timed_out(), "a held scan was never let go");
        if let Some(at) = seen.running.iter().position(|running| running == bytes) {
            seen.running.remove(at);
        }
        Ok(())
    }
}

/// A site whose hub scans with `scanner` in `slots` slots, and the hosted
/// media it uses, to look at its gate.
async fn site(pool: PgPool, scanner: &Arc<HeldScanner>, slots: usize) -> (Site, HostedMedia) {
    site_with(pool, Arc::clone(scanner) as Arc<dyn Scanner>, slots).await
}

/// [`site`] with any scanner.
async fn site_with(pool: PgPool, scanner: Arc<dyn Scanner>, slots: usize) -> (Site, HostedMedia) {
    let storage = Arc::new(FakeStorage::new());
    let limits = Limits {
        lease_term_secs: TERM,
        ..Limits::default()
    };
    let hosted = HostedMedia::new(
        storage.clone(),
        GrantKey::from_seed(&GRANT_SEED),
        BASE_URL,
        limits,
    )
    .unwrap_or_else(|err| panic!("{err}"))
    .with_scanner(
        scanner,
        NonZeroUsize::new(slots).unwrap_or(NonZeroUsize::MIN),
    );
    let site = Site::build_with(pool, |media| media, Some(hosted.clone()), storage).await;
    (site, hosted)
}

/// Waits until `count` turns of the gate wait.
async fn wait_for_waiting(hosted: &HostedMedia, count: usize) {
    let deadline = Instant::now() + WAIT_LIMIT;
    while hosted.scans.waiting() != count {
        assert!(
            Instant::now() < deadline,
            "{} turns wait, not {count}",
            hosted.scans.waiting()
        );
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

/// Registers `envelope` as `caller` in a task of its own.
fn register(
    site: &Site,
    caller: AccountId,
    envelope: Vec<u8>,
) -> tokio::task::JoinHandle<StatusCode> {
    let site = site.clone();
    tokio::spawn(async move { site.register_as(caller, &envelope).await.status })
}

async fn finish(task: tokio::task::JoinHandle<StatusCode>) -> StatusCode {
    tokio::time::timeout(WAIT_LIMIT, task)
        .await
        .unwrap_or_else(|_| panic!("a registration did not finish"))
        .unwrap_or_else(|err| panic!("{err}"))
}

async fn kept_verdicts(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM media.scanned_objects")
        .fetch_one(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
}

#[sqlx::test(migrations = false)]
async fn scans_never_run_more_at_once_than_the_slots_allow(pool: PgPool) {
    let scanner = Arc::new(HeldScanner::default());
    let (site, hosted) = site(pool, &scanner, 2).await;
    let mut tasks = Vec::new();
    for seed in 1..=4 {
        let creator = site.creator(account(seed), seed).await;
        let bytes = object(seed, 100);
        site.storage.put(&bytes);
        tasks.push(register(
            &site,
            creator.account,
            creator.manifest(&[&bytes]),
        ));
    }
    // Two scan, and the other two wait for a slot.
    scanner
        .wait_for("two scans", |seen| seen.running.len() == 2)
        .await;
    wait_for_waiting(&hosted, 2).await;
    assert_eq!(scanner.seen().calls, 2);
    scanner.open();
    for task in tasks {
        assert_eq!(finish(task).await, StatusCode::CREATED);
    }
    let seen = scanner.seen();
    assert_eq!((seen.calls, seen.most), (4, 2));
}

#[sqlx::test(migrations = false)]
async fn an_account_scans_one_object_at_a_time_and_others_go_ahead(pool: PgPool) {
    let scanner = Arc::new(HeldScanner::default());
    let (site, hosted) = site(pool, &scanner, 2).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let (first, second, other) = (object(1, 100), object(2, 100), object(3, 100));
    for bytes in [&first, &second, &other] {
        site.storage.put(bytes);
    }
    let one = register(&site, quill.account, quill.manifest(&[&first]));
    scanner
        .wait_for("the first scan", |seen| seen.running.len() == 1)
        .await;
    // A second registration of the same account waits for its turn,
    // though a slot is free.
    let two = register(&site, quill.account, quill.manifest(&[&second]));
    wait_for_waiting(&hosted, 1).await;
    // Another account takes the free slot.
    let three = register(&site, wren.account, wren.manifest(&[&other]));
    scanner
        .wait_for("two scans", |seen| seen.running.len() == 2)
        .await;
    assert_eq!(scanner.seen().running, vec![first, other]);
    assert_eq!(hosted.scans.waiting(), 1);
    scanner.open();
    for task in [one, two, three] {
        assert_eq!(finish(task).await, StatusCode::CREATED);
    }
    assert_eq!(scanner.seen().most, 2);
    assert_eq!(hosted.scans.accounts(), 0, "the gate keeps no idle account");
}

#[sqlx::test(migrations = false)]
async fn a_manifest_registered_twice_is_scanned_once(pool: PgPool) {
    let scanner = Arc::new(HeldScanner::default());
    scanner.open();
    let (site, _) = site(pool, &scanner, 2).await;
    let quill = site.creator(account(1), 1).await;
    let (a, b) = (object(1, 100), object(2, 100));
    site.storage.put(&a);
    site.storage.put(&b);
    let manifest = quill.manifest(&[&a, &b]);
    site.register(&quill, &manifest)
        .await
        .assert_status(StatusCode::CREATED);
    site.register(&quill, &manifest)
        .await
        .assert_status(StatusCode::OK);
    // Another manifest of the same bytes reuses the verdicts.
    site.register(&quill, &quill.manifest(&[&b, &a]))
        .await
        .assert_status(StatusCode::CREATED);
    assert_eq!(scanner.seen().calls, 2);
    assert_eq!(site.storage.state().fetches, 2);
}

#[sqlx::test(migrations = false)]
async fn two_registrations_of_one_manifest_at_once_scan_once_and_agree(pool: PgPool) {
    let scanner = Arc::new(HeldScanner::default());
    let (site, hosted) = site(pool, &scanner, 2).await;
    let quill = site.creator(account(1), 1).await;
    let bytes = object(1, 100);
    site.storage.put(&bytes);
    let manifest = quill.manifest(&[&bytes]);
    let first = register(&site, quill.account, manifest.clone());
    scanner
        .wait_for("the scan", |seen| seen.running.len() == 1)
        .await;
    let second = register(&site, quill.account, manifest);
    wait_for_waiting(&hosted, 1).await;
    scanner.open();
    let mut answers = vec![finish(first).await, finish(second).await];
    answers.sort();
    assert_eq!(answers, vec![StatusCode::OK, StatusCode::CREATED]);
    assert_eq!(scanner.seen().calls, 1);
    assert_eq!(site.storage.state().fetches, 1);
    assert_eq!(site.rows().await, 1);
}

#[sqlx::test(migrations = false)]
async fn a_registration_cut_off_after_some_scans_resumes_where_it_stopped(pool: PgPool) {
    let scanner = Arc::new(HeldScanner::default());
    scanner.open();
    let (site, _) = site(pool, &scanner, 2).await;
    let quill = site.creator(account(1), 1).await;
    let (a, b, c) = (object(1, 100), object(2, 100), object(3, 100));
    for bytes in [&a, &b, &c] {
        site.storage.put(bytes);
    }
    // The provider fails on the third object, after the first two were
    // scanned: the registration ends there.
    site.storage
        .state()
        .unavailable_objects
        .push(ContentId::of(&c));
    let manifest = quill.manifest(&[&a, &b, &c]);
    site.register(&quill, &manifest)
        .await
        .assert_refused(StatusCode::SERVICE_UNAVAILABLE, "unavailable");
    assert_eq!(scanner.seen().calls, 2);
    assert_eq!(kept_verdicts(&site.pool).await, 2);
    assert_eq!(site.rows().await, 0);

    site.storage.state().unavailable_objects.clear();
    site.register(&quill, &manifest)
        .await
        .assert_status(StatusCode::CREATED);
    assert_eq!(
        scanner.seen().calls,
        3,
        "only the third object is scanned again"
    );
    assert_eq!(kept_verdicts(&site.pool).await, 3);
}

#[sqlx::test(migrations = false)]
async fn a_scan_whose_request_went_away_keeps_its_verdict_and_its_slot(pool: PgPool) {
    let scanner = Arc::new(HeldScanner::default());
    let (site, hosted) = site(pool, &scanner, 1).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let (bytes, other) = (object(1, 100), object(2, 100));
    site.storage.put(&bytes);
    site.storage.put(&other);
    let manifest = quill.manifest(&[&bytes]);
    let dropped = register(&site, quill.account, manifest.clone());
    scanner
        .wait_for("the scan", |seen| seen.running.len() == 1)
        .await;
    // The request goes away, as at the request timeout of the binary.
    dropped.abort();
    assert!(dropped.await.is_err_and(|err| err.is_cancelled()));
    // The scan still holds the only slot: another account waits.
    let waiting = register(&site, wren.account, wren.manifest(&[&other]));
    wait_for_waiting(&hosted, 1).await;
    assert_eq!(scanner.seen().running.len(), 1);
    scanner.open();
    assert_eq!(finish(waiting).await, StatusCode::CREATED);
    let deadline = Instant::now() + WAIT_LIMIT;
    while kept_verdicts(&site.pool).await != 2 {
        assert!(
            Instant::now() < deadline,
            "the dropped scan kept no verdict"
        );
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    // The retry finds the verdict and scans nothing.
    site.register_as(quill.account, &manifest)
        .await
        .assert_status(StatusCode::CREATED);
    assert_eq!(scanner.seen().calls, 2);
}

/// A scanner that panics on its first scan and accepts every later one.
#[derive(Default)]
struct PanicsOnce {
    calls: Mutex<usize>,
}

impl Scanner for PanicsOnce {
    fn version(&self) -> &str {
        "test: panics once"
    }

    fn max_input_bytes(&self) -> u64 {
        u64::MAX
    }

    fn scan(&self, _: &[u8], _: ImageType) -> Result<(), Refusal> {
        let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
        *calls += 1;
        if *calls == 1 {
            drop(calls);
            panic!("the test scanner panics on purpose");
        }
        Ok(())
    }
}

#[sqlx::test(migrations = false)]
async fn a_scanner_panic_keeps_no_verdict_and_the_retry_scans_again(pool: PgPool) {
    let scanner = Arc::new(PanicsOnce::default());
    let storage = Arc::new(FakeStorage::new());
    let hosted = HostedMedia::new(
        storage.clone(),
        GrantKey::from_seed(&GRANT_SEED),
        BASE_URL,
        Limits {
            lease_term_secs: TERM,
            ..Limits::default()
        },
    )
    .unwrap_or_else(|err| panic!("{err}"))
    .with_scanner(Arc::clone(&scanner) as Arc<dyn Scanner>, NonZeroUsize::MIN);
    let site = Site::build_with(pool, |media| media, Some(hosted.clone()), storage).await;
    let quill = site.creator(account(1), 1).await;
    let bytes = object(1, 100);
    site.storage.put(&bytes);
    let manifest = quill.manifest(&[&bytes]);
    let reply = site.register(&quill, &manifest).await;
    assert_eq!(reply.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(kept_verdicts(&site.pool).await, 0);
    // The turn and the slot were freed: the retry scans at once.
    site.register(&quill, &manifest)
        .await
        .assert_status(StatusCode::CREATED);
    assert_eq!(
        *scanner.calls.lock().unwrap_or_else(PoisonError::into_inner),
        2
    );
    assert_eq!(hosted.scans.waiting(), 0);
}

/// A scanner that refuses the bytes it was told to with
/// `image_location_metadata`, accepts all others, reads at most 1000
/// bytes, and counts its scans.
#[derive(Default)]
struct Scripted {
    refused: Mutex<Vec<Vec<u8>>>,
    calls: Mutex<usize>,
}

impl Scripted {
    fn refusing(bytes: &[&[u8]]) -> Arc<Self> {
        Arc::new(Self {
            refused: Mutex::new(bytes.iter().map(|b| b.to_vec()).collect()),
            calls: Mutex::new(0),
        })
    }

    fn calls(&self) -> usize {
        *self.calls.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Scanner for Scripted {
    fn version(&self) -> &str {
        "test: scripted"
    }

    fn max_input_bytes(&self) -> u64 {
        1000
    }

    fn scan(&self, bytes: &[u8], _: ImageType) -> Result<(), Refusal> {
        *self.calls.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        let refused = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
        if refused.iter().any(|r| r == bytes) {
            return Err(Refusal::LocationMetadata);
        }
        Ok(())
    }
}

#[sqlx::test(migrations = false)]
async fn a_kept_refusal_of_an_object_that_is_gone_answers_missing(pool: PgPool) {
    let located = object(1, 100);
    let scanner = Scripted::refusing(&[&located]);
    let (site, _) = site_with(pool, Arc::clone(&scanner) as Arc<dyn Scanner>, 1).await;
    let quill = site.creator(account(1), 1).await;
    let id = site.storage.put(&located);
    site.register(&quill, &quill.manifest(&[&located]))
        .await
        .assert_refused_objects(
            StatusCode::UNPROCESSABLE_ENTITY,
            "image_location_metadata",
            &[id],
        );
    // The object goes away. Its verdict stays, but tells nobody anything
    // now: another account that knows the id gets what it gets for an id
    // nobody uploaded.
    site.storage.lose(id);
    let wren = site.creator(account(2), 2).await;
    site.register(&wren, &wren.manifest(&[&located]))
        .await
        .assert_refused_objects(StatusCode::CONFLICT, "objects_missing", &[id]);
    assert_eq!(kept_verdicts(&site.pool).await, 1);
    assert_eq!(scanner.calls(), 1);
}

#[sqlx::test(migrations = false)]
async fn a_kept_acceptance_of_an_object_that_is_gone_answers_missing(pool: PgPool) {
    let scanner = Scripted::refusing(&[]);
    let (site, _) = site_with(pool, Arc::clone(&scanner) as Arc<dyn Scanner>, 1).await;
    let quill = site.creator(account(1), 1).await;
    let bytes = object(1, 100);
    let id = site.storage.put(&bytes);
    site.register(&quill, &quill.manifest(&[&bytes]))
        .await
        .assert_status(StatusCode::CREATED);
    site.storage.lose(id);
    let wren = site.creator(account(2), 2).await;
    site.register(&wren, &wren.manifest(&[&bytes]))
        .await
        .assert_refused_objects(StatusCode::CONFLICT, "objects_missing", &[id]);
    assert_eq!(site.storage.state().fetches, 1, "fetched once, by the first");
    assert_eq!(scanner.calls(), 1);
}

#[sqlx::test(migrations = false)]
async fn an_entry_above_the_input_limit_is_refused_only_if_the_provider_serves_it(pool: PgPool) {
    let scanner = Scripted::refusing(&[]);
    let (site, _) = site_with(pool, Arc::clone(&scanner) as Arc<dyn Scanner>, 1).await;
    let quill = site.creator(account(1), 1).await;
    // One byte above the scanner's limit of 1000.
    let large = object(1, 1001);
    let id = ContentId::of(&large);
    site.register(&quill, &quill.manifest(&[&large]))
        .await
        .assert_refused_objects(StatusCode::CONFLICT, "objects_missing", &[id]);
    site.storage.put(&large);
    site.register(&quill, &quill.manifest(&[&large]))
        .await
        .assert_refused_objects(StatusCode::UNPROCESSABLE_ENTITY, "image_over_limit", &[id]);
    assert_eq!(site.storage.state().fetches, 0, "never fetched");
    assert_eq!(scanner.calls(), 0);
}

#[sqlx::test(migrations = false)]
async fn an_absent_object_is_answered_before_a_refused_one(pool: PgPool) {
    let located = object(1, 100);
    let scanner = Scripted::refusing(&[&located]);
    let (site, _) = site_with(pool, Arc::clone(&scanner) as Arc<dyn Scanner>, 1).await;
    let quill = site.creator(account(1), 1).await;
    let refused = site.storage.put(&located);
    let never = object(2, 100);
    let absent = ContentId::of(&never);
    // A fresh refusal and an absent object: the absent object is
    // answered, and nothing is fetched.
    site.register(&quill, &quill.manifest(&[&located, &never]))
        .await
        .assert_refused_objects(StatusCode::CONFLICT, "objects_missing", &[absent]);
    assert_eq!(scanner.calls(), 0);
    site.register(&quill, &quill.manifest(&[&located]))
        .await
        .assert_refused_objects(
            StatusCode::UNPROCESSABLE_ENTITY,
            "image_location_metadata",
            &[refused],
        );
    // A kept refusal and an absent object: the same.
    site.register(&quill, &quill.manifest(&[&never, &located]))
        .await
        .assert_refused_objects(StatusCode::CONFLICT, "objects_missing", &[absent]);
    // An object that goes away between the provider's answer and its
    // fetch, after a refused one: absent still comes first.
    let going = object(3, 100);
    let gone = site.storage.put(&going);
    site.storage.state().gone_at_fetch.push(gone);
    site.register(&quill, &quill.manifest(&[&located, &going]))
        .await
        .assert_refused_objects(StatusCode::CONFLICT, "objects_missing", &[gone]);
    assert_eq!(scanner.calls(), 1);
}
