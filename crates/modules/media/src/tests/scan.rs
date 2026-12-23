//! The bounds of scanning and the convergence of registrations that scan,
//! with a scanner that counts its calls and holds each until the test lets
//! it go. Each scan waits on a blocking thread; one that ran on the
//! runtime's only thread would stop the test, and the held scanner panics
//! after [`WAIT_LIMIT`] instead of waiting for ever.

use std::num::NonZeroUsize;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::http::{StatusCode, header};
use sqlx::PgPool;
use ws_core::{ImageHints, ManifestRecords, Migration, Module, ObjectHints};
use ws_imaging::{
    DeriveError, DisplayHints, ImageType, MediaProcessor, Preview, Refusal, RustProcessor,
};
use ws_protocol::{AccountId, ContentId, MediaType, ObjectRole};

use super::common::{
    BASE_URL, Creator, FakeStorage, GRANT_SEED, Item, START, Site, TERM, WAIT_LIMIT, account,
    images, object, test_hints, test_shown,
};
use crate::scan::Verdict;
use crate::store::{VerdictKey, keep_verdict, kept_verdict};
use crate::{GrantKey, HostedMedia, ImageScanner, Limits, Media, Scanner};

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

    fn scan(&self, bytes: &[u8], _: ImageType) -> Result<(DisplayHints, Preview), DeriveError> {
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
        Ok(test_shown(b""))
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

/// Waits until `check` holds, for at most [`WAIT_LIMIT`].
async fn wait_until(what: &str, check: impl Fn() -> bool) {
    let deadline = Instant::now() + WAIT_LIMIT;
    while !check() {
        assert!(Instant::now() < deadline, "never: {what}");
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

/// Waits until `count` scans wait for a slot.
async fn wait_for_slot_waiters(hosted: &HostedMedia, count: usize) {
    wait_until(&format!("{count} scans wait for a slot"), || {
        hosted.scans.waiting_for_slot() == count
    })
    .await;
}

/// Waits until `count` registrations wait for their account's turn.
async fn wait_for_turn_waiters(hosted: &HostedMedia, count: usize) {
    wait_until(&format!("{count} registrations wait for a turn"), || {
        hosted.scans.waiting_for_turn() == count
    })
    .await;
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
    wait_for_slot_waiters(&hosted, 2).await;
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
    wait_for_turn_waiters(&hosted, 1).await;
    // Another account takes the free slot.
    let three = register(&site, wren.account, wren.manifest(&[&other]));
    scanner
        .wait_for("two scans", |seen| seen.running.len() == 2)
        .await;
    assert_eq!(scanner.seen().running, vec![first, other]);
    assert_eq!(hosted.scans.waiting_for_turn(), 1);
    assert_eq!(hosted.scans.waiting_for_slot(), 0);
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
    wait_for_turn_waiters(&hosted, 1).await;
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
    wait_for_slot_waiters(&hosted, 1).await;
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

/// How the failing scan of [`FailsOnce`] ends.
#[derive(Clone, Copy)]
enum FirstScan {
    /// It panics.
    Panics,
    /// It reports a defect of the scanner, which is no verdict.
    Defect,
    /// It fails to derive the hints, which is no verdict either.
    NoHints,
}

/// A scanner of which one scan, the one numbered `fails_at` from 1, fails
/// without a verdict as `first` says, and which accepts every other one.
struct FailsOnce {
    first: FirstScan,
    fails_at: usize,
    calls: Mutex<usize>,
}

impl Scanner for FailsOnce {
    fn version(&self) -> &str {
        "test: fails once"
    }

    fn max_input_bytes(&self) -> u64 {
        u64::MAX
    }

    fn scan(&self, _: &[u8], _: ImageType) -> Result<(DisplayHints, Preview), DeriveError> {
        let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
        *calls += 1;
        if *calls != self.fails_at {
            return Ok(test_shown(b""));
        }
        drop(calls);
        match self.first {
            FirstScan::Panics => panic!("the test scanner panics on purpose"),
            FirstScan::Defect => Err(DeriveError::Refused(Refusal::Defect(
                "the test scanner reports a defect",
            ))),
            FirstScan::NoHints => Err(DeriveError::Preview(
                "the test scanner derives no hints".to_owned(),
            )),
        }
    }
}

/// A scan that ends without a verdict answers 500, keeps nothing and frees
/// the gate, and the retry scans again.
async fn a_scan_without_a_verdict_keeps_nothing(pool: PgPool, first: FirstScan) {
    let scanner = Arc::new(FailsOnce {
        first,
        fails_at: 1,
        calls: Mutex::new(0),
    });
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
    assert_eq!(hosted.scans.waiting_for_turn(), 0);
    assert_eq!(hosted.scans.waiting_for_slot(), 0);
    assert_eq!(hosted.scans.tasks(), 0);
    assert_eq!(hosted.scans.free_slots(), 1);
    assert_eq!(hosted.scans.accounts(), 0);
}

#[sqlx::test(migrations = false)]
async fn a_scanner_panic_keeps_no_verdict_and_the_retry_scans_again(pool: PgPool) {
    a_scan_without_a_verdict_keeps_nothing(pool, FirstScan::Panics).await;
}

#[sqlx::test(migrations = false)]
async fn a_scanner_defect_keeps_no_verdict_and_the_retry_scans_again(pool: PgPool) {
    a_scan_without_a_verdict_keeps_nothing(pool, FirstScan::Defect).await;
}

#[sqlx::test(migrations = false)]
async fn a_scan_that_derives_no_hints_keeps_no_verdict_and_the_retry_scans_again(pool: PgPool) {
    a_scan_without_a_verdict_keeps_nothing(pool, FirstScan::NoHints).await;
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

    fn scan(&self, bytes: &[u8], _: ImageType) -> Result<(DisplayHints, Preview), DeriveError> {
        *self.calls.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        let refused = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
        if refused.iter().any(|r| r == bytes) {
            return Err(DeriveError::Refused(Refusal::LocationMetadata));
        }
        Ok(test_shown(b""))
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
    assert_eq!(
        site.storage.state().fetches,
        1,
        "fetched once, by the first"
    );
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
async fn an_object_served_with_another_size_is_refused_unfetched(pool: PgPool) {
    let scanner = Scripted::refusing(&[]);
    let (site, _) = site_with(pool, Arc::clone(&scanner) as Arc<dyn Scanner>, 1).await;
    let quill = site.creator(account(1), 1).await;
    // The provider serves 90 bytes under the id of an entry of 100.
    let named = object(1, 100);
    let id = ContentId::of(&named);
    site.storage.put_as(id, &object(2, 90));
    site.register(&quill, &quill.manifest(&[&named]))
        .await
        .assert_refused_objects(StatusCode::UNPROCESSABLE_ENTITY, "size_mismatch", &[id]);
    assert_eq!(site.storage.state().fetches, 0, "never fetched");
    // The same for an entry above the scanner's limit of 1000: the other
    // size is answered, not the limit.
    let large = object(3, 1001);
    let large_id = ContentId::of(&large);
    site.storage.put_as(large_id, &object(4, 90));
    site.register(&quill, &quill.manifest(&[&large]))
        .await
        .assert_refused_objects(
            StatusCode::UNPROCESSABLE_ENTITY,
            "size_mismatch",
            &[large_id],
        );
    // A provider that serves more bytes than the entry names, after an
    // object it serves as named: the manifest is refused before the first
    // object is fetched or scanned.
    let good = object(5, 100);
    site.storage.put(&good);
    let longer = object(6, 100);
    let longer_id = ContentId::of(&longer);
    site.storage.put_as(longer_id, &object(7, 110));
    site.register(&quill, &quill.manifest(&[&good, &longer]))
        .await
        .assert_refused_objects(
            StatusCode::UNPROCESSABLE_ENTITY,
            "size_mismatch",
            &[longer_id],
        );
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

/// Waits until the hub keeps `count` verdicts.
async fn wait_for_verdicts(pool: &PgPool, count: i64) {
    let deadline = Instant::now() + WAIT_LIMIT;
    while kept_verdicts(pool).await != count {
        assert!(
            Instant::now() < deadline,
            "the hub never kept {count} verdicts"
        );
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

/// Checks that the gate holds nothing: no task, no wait, every slot free
/// and no account in its map.
fn assert_gate_is_free(hosted: &HostedMedia, slots: usize) {
    let gate = &hosted.scans;
    assert_eq!(
        (
            gate.tasks(),
            gate.waiting_for_turn(),
            gate.waiting_for_slot(),
            gate.free_slots(),
            gate.accounts()
        ),
        (0, 0, 0, slots, 0),
        "tasks, turn waits, slot waits, free slots, accounts"
    );
}

#[sqlx::test(migrations = false)]
async fn a_scan_whose_request_ended_while_it_waited_for_a_slot_keeps_its_verdict(pool: PgPool) {
    let scanner = Arc::new(HeldScanner::default());
    let (site, hosted) = site(pool, &scanner, 1).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let (first, second) = (object(1, 100), object(2, 100));
    site.storage.put(&first);
    site.storage.put(&second);
    let holding = register(&site, wren.account, wren.manifest(&[&first]));
    scanner
        .wait_for("the first scan", |seen| seen.running.len() == 1)
        .await;
    let manifest = quill.manifest(&[&second]);
    let dropped = register(&site, quill.account, manifest.clone());
    wait_for_slot_waiters(&hosted, 1).await;
    // The task that waits for a slot has fetched nothing, and no request
    // or task holds a connection of the pool: the pool returns them a
    // moment after their last use.
    assert_eq!(site.storage.state().fetches, 1);
    wait_until("every connection is idle", || {
        usize::try_from(site.pool.size()).is_ok_and(|size| site.pool.num_idle() == size)
    })
    .await;
    assert_eq!(hosted.scans.waiting_for_slot(), 1);
    // Both requests end, as at the request timeout of the binary.
    for task in [dropped, holding] {
        task.abort();
        assert!(task.await.is_err_and(|err| err.is_cancelled()));
    }
    assert_eq!(hosted.scans.tasks(), 2, "the tasks outlive their requests");
    scanner.open();
    wait_for_verdicts(&site.pool, 2).await;
    wait_until("the tasks end", || hosted.scans.tasks() == 0).await;
    assert_gate_is_free(&hosted, 1);
    // The retry finds the verdict and scans nothing.
    site.register_as(quill.account, &manifest)
        .await
        .assert_status(StatusCode::CREATED);
    assert_eq!(scanner.seen().calls, 2);
    assert_eq!(site.storage.state().fetches, 2);
}

#[sqlx::test(migrations = false)]
async fn thirty_registrations_of_one_account_run_one_scan_task(pool: PgPool) {
    let scanner = Arc::new(HeldScanner::default());
    let (site, hosted) = site(pool, &scanner, 2).await;
    let quill = site.creator(account(1), 1).await;
    let mut tasks = Vec::new();
    for len in 100..130 {
        let bytes = object(1, len);
        site.storage.put(&bytes);
        tasks.push(register(&site, quill.account, quill.manifest(&[&bytes])));
    }
    scanner
        .wait_for("the first scan", |seen| seen.running.len() == 1)
        .await;
    wait_for_turn_waiters(&hosted, 29).await;
    // One task, though a slot is free: the others wait in their requests.
    assert_eq!(hosted.scans.tasks(), 1);
    assert_eq!(hosted.scans.waiting_for_slot(), 0);
    assert_eq!(hosted.scans.free_slots(), 1);
    scanner.open();
    for task in tasks {
        assert_eq!(finish(task).await, StatusCode::CREATED);
    }
    let seen = scanner.seen();
    assert_eq!((seen.calls, seen.most), (30, 1));
    drop(seen);
    assert_gate_is_free(&hosted, 2);
}

#[sqlx::test(migrations = false)]
async fn a_failed_fetch_and_an_object_gone_while_waiting_free_the_gate(pool: PgPool) {
    let scanner = Arc::new(HeldScanner::default());
    let (site, hosted) = site(pool, &scanner, 1).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let (first, second, third) = (object(1, 100), object(2, 100), object(3, 100));
    for bytes in [&first, &second, &third] {
        site.storage.put(bytes);
    }
    // The provider fails the fetch.
    site.storage
        .state()
        .unavailable_objects
        .push(ContentId::of(&third));
    site.register(&quill, &quill.manifest(&[&third]))
        .await
        .assert_refused(StatusCode::SERVICE_UNAVAILABLE, "unavailable");
    assert_gate_is_free(&hosted, 1);
    // The object goes away while its scan waits for a slot.
    let holding = register(&site, wren.account, wren.manifest(&[&first]));
    scanner
        .wait_for("the first scan", |seen| seen.running.len() == 1)
        .await;
    let going = register(&site, quill.account, quill.manifest(&[&second]));
    wait_for_slot_waiters(&hosted, 1).await;
    site.storage.lose(ContentId::of(&second));
    scanner.open();
    assert_eq!(finish(holding).await, StatusCode::CREATED);
    assert_eq!(finish(going).await, StatusCode::CONFLICT);
    assert_eq!(kept_verdicts(&site.pool).await, 1, "nothing kept for it");
    assert_gate_is_free(&hosted, 1);
}

/// A scanner whose version the table of verdicts refuses, so that
/// keeping a verdict fails.
struct UnkeepableVersion(String);

impl Scanner for UnkeepableVersion {
    fn version(&self) -> &str {
        &self.0
    }

    fn max_input_bytes(&self) -> u64 {
        u64::MAX
    }

    fn scan(&self, _: &[u8], _: ImageType) -> Result<(DisplayHints, Preview), DeriveError> {
        Ok(test_shown(b""))
    }
}

#[sqlx::test(migrations = false)]
async fn a_failed_write_of_the_verdict_frees_the_gate(pool: PgPool) {
    // The table holds versions of at most 1024 bytes.
    let scanner = Arc::new(UnkeepableVersion("v".repeat(1025)));
    let (site, hosted) = site_with(pool, scanner, 1).await;
    let quill = site.creator(account(1), 1).await;
    let bytes = object(1, 100);
    site.storage.put(&bytes);
    let reply = site.register(&quill, &quill.manifest(&[&bytes])).await;
    assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(kept_verdicts(&site.pool).await, 0);
    assert_gate_is_free(&hosted, 1);
}

#[sqlx::test(migrations = false)]
async fn a_closed_pool_frees_the_gate(pool: PgPool) {
    let scanner = Arc::new(HeldScanner::default());
    let (site, hosted) = site(pool, &scanner, 1).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let (first, second) = (object(1, 100), object(2, 100));
    site.storage.put(&first);
    site.storage.put(&second);
    let holding = register(&site, wren.account, wren.manifest(&[&first]));
    scanner
        .wait_for("the first scan", |seen| seen.running.len() == 1)
        .await;
    let waiting = register(&site, quill.account, quill.manifest(&[&second]));
    wait_for_slot_waiters(&hosted, 1).await;
    // The pool closes while one scan runs and one waits for a slot: both
    // fail to keep their verdict.
    site.pool.close().await;
    scanner.open();
    assert_eq!(finish(holding).await, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(finish(waiting).await, StatusCode::SERVICE_UNAVAILABLE);
    assert_gate_is_free(&hosted, 1);
}

/// What [`StepScanner`] counts.
#[derive(Default)]
struct Steps {
    /// Scans that run now.
    running: usize,
    /// Scans the test let end and that have not ended yet.
    allowed: usize,
    /// Scans that ended.
    done: usize,
    /// Whether scans end without being let.
    open: bool,
}

/// A scanner that accepts every object and ends its scans one at a time,
/// when the test lets one end: a step stands for the time of one scan.
#[derive(Default)]
struct StepScanner {
    steps: Mutex<Steps>,
    changed: Condvar,
}

impl StepScanner {
    fn steps(&self) -> std::sync::MutexGuard<'_, Steps> {
        self.steps.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Lets one scan end and waits until it has.
    async fn step(&self) {
        let done = {
            let mut steps = self.steps();
            steps.allowed += 1;
            steps.done
        };
        self.changed.notify_all();
        wait_until("a scan ends", || self.steps().done > done).await;
    }

    fn open(&self) {
        self.steps().open = true;
        self.changed.notify_all();
    }
}

impl Scanner for StepScanner {
    fn version(&self) -> &str {
        "test: steps"
    }

    fn max_input_bytes(&self) -> u64 {
        u64::MAX
    }

    fn scan(&self, _: &[u8], _: ImageType) -> Result<(DisplayHints, Preview), DeriveError> {
        let mut steps = self.steps();
        steps.running += 1;
        let (mut steps, timeout) = self
            .changed
            .wait_timeout_while(steps, WAIT_LIMIT, |steps| !steps.open && steps.allowed == 0)
            .unwrap_or_else(PoisonError::into_inner);
        assert!(!timeout.timed_out(), "a scan was never let end");
        if !steps.open {
            steps.allowed -= 1;
        }
        steps.running -= 1;
        steps.done += 1;
        Ok(test_shown(b""))
    }
}

/// Other accounts that each keep one scan in line at the hub's one slot.
const OTHERS: usize = 6;
/// The objects of the registration that must get through.
const OBJECTS: usize = 4;
/// The scans that end while one request of that registration waits,
/// before it is dropped: the request timeout, in scans.
const PATIENCE: usize = 4;

#[sqlx::test(migrations = false)]
async fn a_registration_behind_many_accounts_completes_after_a_bounded_number_of_retries(
    pool: PgPool,
) {
    let scanner = Arc::new(StepScanner::default());
    let (site, hosted) = site_with(pool, Arc::clone(&scanner) as Arc<dyn Scanner>, 1).await;
    // Each other account registers a manifest of many objects, so that it
    // always has its next scan in line.
    let mut others = Vec::new();
    for seed in 1..=OTHERS {
        let seed = u8::try_from(seed).unwrap_or(0);
        let other = site.creator(account(seed), seed).await;
        let bytes: Vec<Vec<u8>> = (0..64).map(|i| object(seed, 200 + i)).collect();
        for object in &bytes {
            site.storage.put(object);
        }
        let objects: Vec<&[u8]> = bytes.iter().map(Vec::as_slice).collect();
        others.push(register(&site, other.account, other.manifest(&objects)));
    }
    let quill = site.creator(account(100), 100).await;
    let bytes: Vec<Vec<u8>> = (0..OBJECTS).map(|i| object(100, 100 + i)).collect();
    for object in &bytes {
        site.storage.put(object);
    }
    let objects: Vec<&[u8]> = bytes.iter().map(Vec::as_slice).collect();
    let manifest = quill.manifest(&objects);
    // Every scan of the others and of this registration waits in line at
    // the one slot, or runs there.
    let in_line = |finished: bool| {
        let running = scanner.steps().running;
        let waiting = hosted.scans.waiting_for_slot();
        running == 1 && (waiting == OTHERS || (finished && waiting == OTHERS - 1))
    };
    wait_until("the others are in line", || {
        scanner.steps().running == 1 && hosted.scans.waiting_for_slot() == OTHERS - 1
    })
    .await;

    // Each object waits for at most the others' scans ahead of it and its
    // own, so OBJECTS * (OTHERS + 1) steps scan them all.
    let bound = (OBJECTS * (OTHERS + 1)).div_ceil(PATIENCE) + 1;
    let mut attempts = 1;
    let mut request = register(&site, quill.account, manifest.clone());
    let mut waited = 0;
    while !request.is_finished() {
        assert!(
            attempts <= 3 * bound,
            "the registration never completed in {attempts} attempts"
        );
        if waited == PATIENCE {
            request.abort();
            let _ = request.await;
            attempts += 1;
            request = register(&site, quill.account, manifest.clone());
            waited = 0;
        }
        scanner.step().await;
        waited += 1;
        wait_until("the line settles", || in_line(request.is_finished())).await;
    }
    assert_eq!(finish(request).await, StatusCode::CREATED);
    assert!(
        attempts <= bound,
        "{attempts} attempts, more than the bound of {bound}"
    );
    scanner.open();
    for task in others {
        task.abort();
    }
}

/// A scanner that accepts everything under the version it is given, and
/// counts its scans.
struct Versioned {
    version: &'static str,
    calls: Mutex<usize>,
}

impl Versioned {
    fn new(version: &'static str) -> Arc<Self> {
        Arc::new(Self::new_inner(version))
    }

    fn new_inner(version: &'static str) -> Self {
        Self {
            version,
            calls: Mutex::new(0),
        }
    }

    fn calls(&self) -> usize {
        *self.calls.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Scanner for Versioned {
    fn version(&self) -> &str {
        self.version
    }

    fn max_input_bytes(&self) -> u64 {
        u64::MAX
    }

    fn scan(&self, _: &[u8], _: ImageType) -> Result<(DisplayHints, Preview), DeriveError> {
        *self.calls.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        Ok(test_shown(b""))
    }
}

#[sqlx::test(migrations = false)]
async fn a_scanner_of_another_version_scans_again_and_keeps_its_own_verdict(pool: PgPool) {
    let old = Versioned::new("test: version 1");
    let (site, _) = site_with(pool.clone(), Arc::clone(&old) as Arc<dyn Scanner>, 1).await;
    let quill = site.creator(account(1), 1).await;
    let bytes = object(1, 100);
    site.storage.put(&bytes);
    site.register(&quill, &quill.manifest(&[&bytes]))
        .await
        .assert_status(StatusCode::CREATED);
    // The hub restarts with another scanner, on the same database.
    let new = Versioned::new("test: version 2");
    let (site, _) = site_with(pool, Arc::clone(&new) as Arc<dyn Scanner>, 1).await;
    let wren = site.creator(account(2), 2).await;
    site.storage.put(&bytes);
    site.register(&wren, &wren.manifest(&[&bytes]))
        .await
        .assert_status(StatusCode::CREATED);
    assert_eq!((old.calls(), new.calls()), (1, 1));
    let versions: Vec<String> =
        sqlx::query_scalar("SELECT scanner FROM media.scanned_objects ORDER BY scanner")
            .fetch_all(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(versions, ["test: version 1", "test: version 2"]);
}

/// The verdicts of [`ImageScanner`] on small images made here, one for
/// each verdict the hub can meet. A change of `ws-imaging` that changes
/// one of them must raise `SCANNER_REVISION`.
#[test]
fn the_image_scanner_gives_the_pinned_verdicts() {
    let mut cut = images::png(3);
    cut.truncate(cut.len() / 2);
    let mut trailing = images::png(4);
    trailing.extend_from_slice(b"more");
    let table: Vec<(&str, Vec<u8>, ImageType, &str)> = vec![
        (
            "a baseline JPEG",
            images::jpeg(1),
            ImageType::Jpeg,
            "accepted",
        ),
        ("a small PNG", images::png(1), ImageType::Png, "accepted"),
        (
            "a PNG declared as JPEG",
            images::png(5),
            ImageType::Jpeg,
            "image_type_mismatch",
        ),
        (
            "bytes that are no image",
            b"not an image at all".to_vec(),
            ImageType::Png,
            "image_type_mismatch",
        ),
        (
            "a PNG one pixel too wide",
            images::png_too_wide(),
            ImageType::Png,
            "image_over_limit",
        ),
        (
            "an animated PNG",
            images::apng(),
            ImageType::Png,
            "image_over_limit",
        ),
        (
            "an animated PNG of one frame",
            images::apng_of_one_frame(),
            ImageType::Png,
            "image_over_limit",
        ),
        ("a PNG cut in half", cut, ImageType::Png, "image_truncated"),
        (
            "a PNG with bytes after it",
            trailing,
            ImageType::Png,
            "image_trailing_data",
        ),
        (
            "a progressive JPEG",
            images::PROGRESSIVE_JPEG.to_vec(),
            ImageType::Jpeg,
            "image_malformed",
        ),
        (
            "a PNG with orientation 6",
            images::png_with_orientation(6),
            ImageType::Png,
            "image_unsupported_orientation",
        ),
        (
            "a JPEG with a GPS latitude",
            images::jpeg_with_location(),
            ImageType::Jpeg,
            "image_location_metadata",
        ),
        (
            "a PNG that names its author",
            images::png_with_author(),
            ImageType::Png,
            "image_personal_metadata",
        ),
    ];
    let scanner = ImageScanner::new();
    for (name, bytes, declared, pinned) in &table {
        let verdict = Verdict::of(&scanner.scan(bytes, *declared))
            .unwrap_or_else(|detail| panic!("the scanner met a defect on {name}: {detail}"));
        assert_eq!(
            verdict.as_str(),
            *pinned,
            "the verdict on {name} changed. Raise SCANNER_REVISION in src/scan.rs, so that \
             the hub does not reuse verdicts the old scanner kept, and then pin the new verdict here"
        );
    }
    // Every verdict the hub keeps is in the table.
    let mut covered: Vec<&str> = table.iter().map(|(_, _, _, pinned)| *pinned).collect();
    covered.sort_unstable();
    covered.dedup();
    let mut kept: Vec<&str> = std::iter::once("accepted")
        .chain(crate::Code::IMAGE.iter().map(|code| code.as_str()))
        .collect();
    kept.sort_unstable();
    assert_eq!(covered, kept);
}

/// Every verdict the code can give is one the table of verdicts holds and
/// reads back: a verdict the table refused would answer 500 and decode a
/// hostile file again on every try.
#[sqlx::test(migrations = false)]
async fn the_table_keeps_every_verdict(pool: PgPool) {
    let (site, _) = site_with(pool, Arc::new(Versioned::new_inner("test: table")), 1).await;
    let verdicts = std::iter::once(Verdict::Accepted)
        .chain(crate::Code::IMAGE.into_iter().map(Verdict::Refused));
    for (seed, verdict) in (1..).zip(verdicts) {
        let key = VerdictKey {
            id: ContentId::of(&object(seed, 100)),
            size: 100,
            media_type: 1,
            scanner: "test: table".to_owned(),
        };
        let hints = (verdict == Verdict::Accepted).then(test_hints);
        keep_verdict(&site.pool, &key, verdict, hints.as_ref())
            .await
            .unwrap_or_else(|err| panic!("{verdict:?}: {err:?}"));
        let kept = kept_verdict(&site.pool, &key)
            .await
            .unwrap_or_else(|err| panic!("{verdict:?}: {err:?}"));
        assert_eq!(kept, Some(verdict));
    }
    assert_eq!(kept_verdicts(&site.pool).await, 9);
}

/// The hints of the objects of `manifest_ids`, as the posts module reads
/// them.
async fn hints_of(pool: &PgPool, manifest_ids: &[ContentId]) -> Vec<ObjectHints> {
    let mut conn = pool.acquire().await.unwrap_or_else(|err| panic!("{err}"));
    crate::MediaRecords
        .image_hints(&mut conn, manifest_ids)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
}

/// What `ws-imaging` derives for `bytes` with the hub's limits.
fn derived(bytes: &[u8], declared: ImageType) -> ImageHints {
    let hints = RustProcessor::new(ws_imaging::Limits::DEFAULT)
        .derive(bytes, declared)
        .unwrap_or_else(|err| panic!("{err}"))
        .hints;
    ImageHints {
        width: hints.width,
        height: hints.height,
        blurhash: hints.blurhash,
        dominant_colour: hints.dominant_colour,
        luminance: hints.luminance,
    }
}

/// A manifest of a PNG and of a JPEG whose EXIF orientation turns it, and
/// the two images with their types.
fn two_images(quill: &Creator) -> (Vec<u8>, [(Vec<u8>, ImageType); 2]) {
    let png = images::png(1);
    let turned = images::jpeg_with_orientation(6);
    let items = [
        Item {
            media_type: MediaType::Png,
            ..Item::of(&png)
        },
        Item::of(&turned),
    ];
    let envelope = quill.manifest_with(&items, START, None);
    (envelope, [(png, ImageType::Png), (turned, ImageType::Jpeg)])
}

/// The hints of an accepted image are what `ws-imaging` derives, with the
/// size as shown after the orientation, and read back by manifest.
#[sqlx::test(migrations = false)]
async fn the_hints_of_each_accepted_image_are_kept_and_read_back(pool: PgPool) {
    let (site, _) = site_with(pool, Arc::new(ImageScanner::new()), 1).await;
    let quill = site.creator(account(1), 1).await;
    let (envelope, images) = two_images(&quill);
    for (bytes, _) in &images {
        site.storage.put(bytes);
    }
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    let id = ContentId::of(&envelope);

    let hints = hints_of(&site.pool, &[id, ContentId::of(b"none")]).await;
    let expected: Vec<ObjectHints> = images
        .iter()
        .map(|(bytes, declared)| ObjectHints {
            manifest_id: id,
            content_id: ContentId::of(bytes),
            hints: derived(bytes, *declared),
        })
        .collect();
    assert_eq!(hints, expected);
    // The JPEG is 16 by 12 pixels and turned a quarter.
    assert_eq!((hints[1].hints.width, hints[1].hints.height), (12, 16));
}

/// A post names originals only, so a preview's hints are kept with its
/// verdict but not read for the manifest.
#[sqlx::test(migrations = false)]
async fn only_the_hints_of_originals_are_read(pool: PgPool) {
    let (site, _) = site_with(pool, Arc::new(ImageScanner::new()), 1).await;
    let quill = site.creator(account(1), 1).await;
    let original = images::png(1);
    let preview = images::jpeg(1);
    let items = [
        Item {
            media_type: MediaType::Png,
            ..Item::of(&original)
        },
        Item {
            role: ObjectRole::Preview,
            ..Item::of(&preview)
        },
    ];
    let envelope = quill.manifest_with(&items, START, None);
    site.storage.put(&original);
    site.storage.put(&preview);
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    let id = ContentId::of(&envelope);
    let hints = hints_of(&site.pool, &[id]).await;
    assert_eq!(
        hints,
        [ObjectHints {
            manifest_id: id,
            content_id: ContentId::of(&original),
            hints: derived(&original, ImageType::Png),
        }]
    );
}

/// The posts module locks a manifest shared: two publications naming it
/// hold the lock at once, while a deletion waits for both.
#[sqlx::test(migrations = false)]
async fn the_lock_posts_take_on_a_manifest_is_shared(pool: PgPool) {
    let (site, _) = site_with(pool, Arc::new(ImageScanner::new()), 1).await;
    let id = ContentId::of(b"a manifest");
    let mut first = site
        .pool
        .begin()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    crate::MediaRecords
        .lock_manifest(&mut first, &id)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let mut second = site
        .pool
        .begin()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    // An exclusive lock would make this wait, and fail at the timeout.
    sqlx::query("SET LOCAL lock_timeout = '10s'")
        .execute(&mut *second)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    crate::MediaRecords
        .lock_manifest(&mut second, &id)
        .await
        .unwrap_or_else(|err| panic!("the second shared lock waited: {err}"));
    // The deletion's exclusive lock does not get it while they hold it.
    let mut deletion = site
        .pool
        .begin()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let taken: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock($1, $2)")
        .bind(crate::store::MANIFEST_LOCK_CLASS)
        .bind(crate::store::manifest_lock_key(&id))
        .fetch_one(&mut *deletion)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert!(!taken);
    for tx in [first, second, deletion] {
        tx.rollback().await.unwrap_or_else(|err| panic!("{err}"));
    }
}

/// Verdicts kept before migration 4 hold no hints. The migration removes
/// them, and a registration of the same bytes scans again and keeps the
/// hints.
#[sqlx::test(migrations = false)]
async fn verdicts_kept_before_the_hints_are_removed_and_scanned_again(pool: PgPool) {
    let earlier: Vec<Migration> = Media::new()
        .migrations()
        .into_iter()
        .filter(|m| m.version() < 4)
        .collect();
    ws_core::migrate_core_through(&pool, i64::MAX)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    ws_core::migrate(&pool, "media", &earlier)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let jpeg = images::jpeg(1);
    for (scanner, verdict) in [
        ("ws-imaging r1 earlier", "accepted"),
        ("ws-imaging r1 earlier", "image_location_metadata"),
        // What `main` kept between the two changes: revision 2, no hints.
        ("ws-imaging r2 earlier", "accepted"),
    ] {
        sqlx::query(
            "INSERT INTO media.scanned_objects (content_id, size, media_type, scanner, verdict)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(&ContentId::of(&jpeg).to_bytes()[..])
        .bind(i64::try_from(jpeg.len()).unwrap_or(0) + i64::from(verdict != "accepted"))
        .bind(i32::from(MediaType::Jpeg.code()))
        .bind(scanner)
        .bind(verdict)
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    }

    let (site, _) = site_with(pool, Arc::new(ImageScanner::new()), 1).await;
    assert_eq!(kept_verdicts(&site.pool).await, 0);
    let quill = site.creator(account(1), 1).await;
    site.storage.put(&jpeg);
    let envelope = quill.manifest(&[&jpeg]);
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    let hints = hints_of(&site.pool, &[ContentId::of(&envelope)]).await;
    assert_eq!(hints.len(), 1);
    assert_eq!(hints[0].hints, derived(&jpeg, ImageType::Jpeg));
}

/// A manifest the hub accepted before it kept hints gets them when its
/// creator registers it again: the retry scans its objects and answers
/// with the first receipt. A manifest whose objects have hints is not
/// fetched again.
#[sqlx::test(migrations = false)]
async fn registering_a_manifest_without_hints_again_scans_its_objects(pool: PgPool) {
    let (site, _) = site_with(pool, Arc::new(ImageScanner::new()), 1).await;
    let quill = site.creator(account(1), 1).await;
    let (envelope, images) = two_images(&quill);
    for (bytes, _) in &images {
        site.storage.put(bytes);
    }
    let first = site.register(&quill, &envelope).await;
    first.assert_status(StatusCode::CREATED);
    let id = ContentId::of(&envelope);
    let kept = hints_of(&site.pool, &[id]).await;
    // The state migration 4 leaves.
    sqlx::query("DELETE FROM media.scanned_objects")
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(hints_of(&site.pool, &[id]).await, []);
    let fetches = site.storage.state().fetches;

    let again = site.register(&quill, &envelope).await;
    again.assert_status(StatusCode::OK);
    assert_eq!(again.body["received_at"], first.body["received_at"]);
    assert_eq!(hints_of(&site.pool, &[id]).await, kept);
    assert_eq!(site.storage.state().fetches, fetches + 2);

    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::OK);
    assert_eq!(site.storage.state().fetches, fetches + 2);
}

/// An accepted manifest stays accepted when the scan for its hints finds
/// an object gone: the registration answers with the first receipt, as
/// every retry does, and not with the refusal of a first registration.
#[sqlx::test(migrations = false)]
async fn registering_again_answers_the_first_receipt_when_an_object_is_gone(pool: PgPool) {
    let (site, _) = site_with(pool, Arc::new(ImageScanner::new()), 1).await;
    let quill = site.creator(account(1), 1).await;
    let (envelope, images) = two_images(&quill);
    let ids: Vec<ContentId> = images
        .iter()
        .map(|(bytes, _)| site.storage.put(bytes))
        .collect();
    let first = site.register(&quill, &envelope).await;
    first.assert_status(StatusCode::CREATED);
    // The state migration 4 leaves, and the provider lost an object since.
    sqlx::query("DELETE FROM media.scanned_objects")
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    site.storage.lose(ids[0]);

    for _ in 0..2 {
        let again = site.register(&quill, &envelope).await;
        again.assert_status(StatusCode::OK);
        assert_eq!(again.body["received_at"], first.body["received_at"]);
    }
    // Nothing is scanned while an object is absent, so no hints are kept.
    assert_eq!(hints_of(&site.pool, &[ContentId::of(&envelope)]).await, []);
}

/// A scan for the hints that could not run is no finding about the
/// objects: a provider that is not ready goes back to the caller as on a
/// first registration, and the next registration gets the hints.
#[sqlx::test(migrations = false)]
async fn registering_again_answers_unavailable_while_the_provider_is_not_ready(pool: PgPool) {
    let (site, _) = site_with(pool, Arc::new(ImageScanner::new()), 1).await;
    let quill = site.creator(account(1), 1).await;
    let (envelope, images) = two_images(&quill);
    for (bytes, _) in &images {
        site.storage.put(bytes);
    }
    let first = site.register(&quill, &envelope).await;
    first.assert_status(StatusCode::CREATED);
    let id = ContentId::of(&envelope);
    let kept = hints_of(&site.pool, &[id]).await;
    sqlx::query("DELETE FROM media.scanned_objects")
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    site.storage.state().unavailable = true;
    let reply = site.register(&quill, &envelope).await;
    reply.assert_refused(StatusCode::SERVICE_UNAVAILABLE, "unavailable");
    assert!(reply.headers.contains_key(header::RETRY_AFTER));
    assert_eq!(hints_of(&site.pool, &[id]).await, []);

    site.storage.state().unavailable = false;
    let again = site.register(&quill, &envelope).await;
    again.assert_status(StatusCode::OK);
    assert_eq!(again.body["received_at"], first.body["received_at"]);
    assert_eq!(hints_of(&site.pool, &[id]).await, kept);
}

/// A scanner panic during the scan for the hints answers 500, as on a
/// first registration, and the next registration scans again.
#[sqlx::test(migrations = false)]
async fn registering_again_answers_a_scanner_panic_as_an_internal_error(pool: PgPool) {
    let scanner = Arc::new(FailsOnce {
        first: FirstScan::Panics,
        fails_at: 2,
        calls: Mutex::new(0),
    });
    let (site, _) = site_with(pool, Arc::clone(&scanner) as Arc<dyn Scanner>, 1).await;
    let quill = site.creator(account(1), 1).await;
    let bytes = object(1, 100);
    site.storage.put(&bytes);
    let envelope = quill.manifest(&[&bytes]);
    let first = site.register(&quill, &envelope).await;
    first.assert_status(StatusCode::CREATED);
    sqlx::query("DELETE FROM media.scanned_objects")
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    let reply = site.register(&quill, &envelope).await;
    assert_eq!(reply.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(kept_verdicts(&site.pool).await, 0);

    let again = site.register(&quill, &envelope).await;
    again.assert_status(StatusCode::OK);
    assert_eq!(again.body["received_at"], first.body["received_at"]);
    let hints = hints_of(&site.pool, &[ContentId::of(&envelope)]).await;
    assert_eq!(hints.len(), 1);
}

/// The same when the provider now serves an object with another size or
/// with other bytes: a finding about the object, which changes no answer.
#[sqlx::test(migrations = false)]
async fn registering_again_answers_the_first_receipt_when_an_object_changed(pool: PgPool) {
    let scanner = Scripted::refusing(&[]);
    let (site, _) = site_with(pool, Arc::clone(&scanner) as Arc<dyn Scanner>, 1).await;
    let quill = site.creator(account(1), 1).await;
    for (seed, served) in [(1, object(11, 90)), (2, object(12, 100))] {
        let named = object(seed, 100);
        let id = site.storage.put(&named);
        let envelope = quill.manifest(&[&named]);
        let first = site.register(&quill, &envelope).await;
        first.assert_status(StatusCode::CREATED);
        sqlx::query("DELETE FROM media.scanned_objects")
            .execute(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        site.storage.put_as(id, &served);

        let again = site.register(&quill, &envelope).await;
        again.assert_status(StatusCode::OK);
        assert_eq!(again.body["received_at"], first.body["received_at"]);
        assert_eq!(hints_of(&site.pool, &[ContentId::of(&envelope)]).await, []);
    }
}

/// The same when the scanner now refuses an object it once accepted: the
/// refusal is kept as a verdict, the other object gets its hints, and the
/// manifest stays accepted.
#[sqlx::test(migrations = false)]
async fn registering_again_answers_the_first_receipt_when_the_scan_refuses(pool: PgPool) {
    let scanner = Scripted::refusing(&[]);
    let (site, _) = site_with(pool, Arc::clone(&scanner) as Arc<dyn Scanner>, 1).await;
    let quill = site.creator(account(1), 1).await;
    let (stays, refused) = (object(1, 100), object(2, 100));
    let stays_id = site.storage.put(&stays);
    site.storage.put(&refused);
    let envelope = quill.manifest(&[&stays, &refused]);
    let first = site.register(&quill, &envelope).await;
    first.assert_status(StatusCode::CREATED);
    sqlx::query("DELETE FROM media.scanned_objects")
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    scanner
        .refused
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(refused.clone());
    let calls = scanner.calls();

    let again = site.register(&quill, &envelope).await;
    again.assert_status(StatusCode::OK);
    assert_eq!(again.body["received_at"], first.body["received_at"]);
    assert_eq!(scanner.calls(), calls + 2);
    let kept = hints_of(&site.pool, &[ContentId::of(&envelope)]).await;
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].content_id, stays_id);

    // The refusal is a kept verdict: the next registration scans nothing.
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::OK);
    assert_eq!(scanner.calls(), calls + 2);
}

/// The receipts of several manifests come back in one read, and an
/// unknown id is left out.
#[sqlx::test(migrations = false)]
async fn receipts_are_read_for_several_manifests_at_once(pool: PgPool) {
    let (site, _) = site_with(pool, Arc::new(ImageScanner::new()), 1).await;
    let quill = site.creator(account(1), 1).await;
    let (first, second) = (images::jpeg(1), images::jpeg(2));
    site.storage.put(&first);
    site.storage.put(&second);
    let a = quill.manifest(&[&first]);
    let b = quill.manifest(&[&second]);
    for envelope in [&a, &b] {
        site.register(&quill, envelope)
            .await
            .assert_status(StatusCode::CREATED);
    }
    let mut conn = site
        .pool
        .acquire()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let ids = [ContentId::of(&a), ContentId::of(b"none"), ContentId::of(&b)];
    let mut found: Vec<ContentId> = crate::MediaRecords
        .manifests(&mut conn, &ids)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .into_iter()
        .map(|(id, receipt)| {
            assert_eq!(receipt.account, quill.account);
            assert!(receipt.envelope.is_some());
            id
        })
        .collect();
    found.sort_unstable();
    let mut expected = vec![ContentId::of(&a), ContentId::of(&b)];
    expected.sort_unstable();
    assert_eq!(found, expected);
}
