//! Usage metering against a real Postgres: stored byte-seconds from the
//! provider's accounting, served bytes from downloads, the durable cursor
//! across a restart, and a step that fails or races.

// Every test here uses the filesystem backend, which is Unix only.
#![cfg(unix)]

use crate::common;

use std::sync::{Arc, Mutex};

use common::*;
use sqlx::{PgPool, Postgres, Transaction};
use time::Date;
use ws_core::{UsageKind, day_of};
use ws_protocol::{AccountId, ContentId, UnixTime};
use ws_storage::{Metered, PgStateStore, SinkFuture, StorageError, UsageReport, UsageSink};

/// The account of the fixture's grants and of its default leases.
const UPLOADER: [u8; 16] = [1; 16];
/// A second account that leases the same object.
const SECOND: [u8; 16] = [2; 16];

/// A sink that keeps every report it receives.
#[derive(Default)]
struct Recorder(Mutex<Vec<UsageReport>>);

impl Recorder {
    fn reports(&self) -> Vec<UsageReport> {
        self.0.lock().unwrap().clone()
    }

    fn last(&self) -> UsageReport {
        self.reports().last().cloned().unwrap_or_default()
    }
}

impl UsageSink for Recorder {
    fn record<'a>(
        &'a self,
        _tx: &'a mut Transaction<'static, Postgres>,
        report: &'a UsageReport,
    ) -> SinkFuture<'a> {
        self.0.lock().unwrap().push(report.clone());
        Box::pin(async { Ok(()) })
    }
}

/// A sink that always fails.
struct Failing;

impl UsageSink for Failing {
    fn record<'a>(
        &'a self,
        _tx: &'a mut Transaction<'static, Postgres>,
        _report: &'a UsageReport,
    ) -> SinkFuture<'a> {
        Box::pin(async { Err("the outbox is down".into()) })
    }
}

fn account(bytes: [u8; 16]) -> AccountId {
    AccountId::from_bytes(bytes)
}

fn amount(report: &UsageReport, who: [u8; 16], day: Date, kind: UsageKind) -> u128 {
    report
        .accounts
        .iter()
        .filter(|(a, d, k, _)| *a == account(who) && *d == day && *k == kind)
        .map(|(_, _, _, amount)| *amount)
        .sum()
}

fn platform(report: &UsageReport, day: Date, kind: UsageKind) -> u128 {
    report
        .platform
        .iter()
        .filter(|(d, k, _)| *d == day && *k == kind)
        .map(|(_, _, amount)| *amount)
        .sum()
}

async fn meter(f: &Fixture, sink: &Arc<Recorder>) -> Metered {
    f.provider
        .meter(sink.clone() as Arc<dyn UsageSink>)
        .await
        .unwrap()
}

/// Uploads `bytes` as the uploader and leases them for the second account
/// for a day, so two accounts hold one object.
async fn shared_object(f: &Fixture, bytes: &[u8]) -> ContentId {
    let id = f.put(bytes).await;
    let lease = f.lease_for(
        SECOND,
        f.now(),
        &[id],
        f.now().saturating_add(86_400),
        f.provider_id,
        &f.hub,
    );
    f.accept(&lease).await.unwrap();
    id
}

#[sqlx::test(migrations = false)]
async fn stored_bytes_are_byte_seconds_charged_to_each_holder(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let sink = Arc::new(Recorder::default());
    let bytes = object(1, 3_000);
    shared_object(&f, &bytes).await;

    // The first step stores its reading and charges no time.
    let first = meter(&f, &sink).await;
    assert_eq!(first.interval, None);
    assert_eq!(first.stored_accounts, 2);
    assert!(sink.reports().is_empty(), "nothing to report yet");
    let store = PgStateStore::new(f.pool.clone());
    assert_eq!(store.metering_cursor().await.unwrap(), Some(f.now()));

    f.clock.advance(600);
    let second = meter(&f, &sink).await;
    assert_eq!(second.interval, Some((t(T0), t(T0 + 600))));
    let report = sink.last();
    let day = day_of(t(T0));
    // Each holder pays the whole object, the platform counts it once.
    for who in [UPLOADER, SECOND] {
        assert_eq!(
            amount(&report, who, day, UsageKind::StoredByteSeconds),
            3_000 * 600
        );
    }
    assert_eq!(
        platform(&report, day, UsageKind::StoredByteSeconds),
        3_000 * 600
    );
    assert!(
        report
            .accounts
            .iter()
            .all(|(_, _, kind, _)| *kind == UsageKind::StoredByteSeconds)
    );
}

#[sqlx::test(migrations = false)]
async fn an_interval_over_midnight_splits_into_two_days(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let sink = Arc::new(Recorder::default());
    let id = f.put(&object(2, 1_000)).await;
    // A lease keeps it past the upload hold of six hours.
    f.accept(&f.lease(&[id], f.now().saturating_add(2 * 86_400)))
        .await
        .unwrap();
    meter(&f, &sink).await;
    // T0 lies 57,600 seconds before the next UTC midnight.
    let midnight = (T0 / 86_400 + 1) * 86_400;
    f.clock.set(t(midnight + 100));
    meter(&f, &sink).await;
    let report = sink.last();
    let (today, tomorrow) = (day_of(t(T0)), day_of(t(midnight)));
    assert_eq!(
        amount(&report, UPLOADER, today, UsageKind::StoredByteSeconds),
        1_000 * u128::from(midnight - T0)
    );
    assert_eq!(
        amount(&report, UPLOADER, tomorrow, UsageKind::StoredByteSeconds),
        1_000 * 100
    );
}

#[sqlx::test(migrations = false)]
async fn served_bytes_go_to_the_uploader_only_and_never_to_the_reader(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let sink = Arc::new(Recorder::default());
    let bytes = object(3, 700_000);
    let id = shared_object(&f, &bytes).await;
    let alone = f.put(&object(4, 10)).await;
    meter(&f, &sink).await;

    assert_eq!(f.read(id).await.unwrap(), bytes);
    let range = Some(ws_storage::ByteRange {
        start: 0,
        end: 1_000,
    });
    read(&f.provider, id, range).await.unwrap();
    f.read(alone).await.unwrap();
    let metered = meter(&f, &sink).await;
    assert_eq!(metered.served_bytes, 701_010);
    let report = sink.last();
    let day = day_of(t(T0));
    // The uploader holds `alone` alone and is charged for serving it. It
    // shares the other object with the second account, so neither of them
    // learns how often that one is read.
    assert_eq!(amount(&report, UPLOADER, day, UsageKind::ServedBytes), 10);
    assert_eq!(amount(&report, SECOND, day, UsageKind::ServedBytes), 0);
    assert_eq!(platform(&report, day, UsageKind::ServedBytes), 701_010);

    // Counts that were taken do not come again.
    let again = meter(&f, &sink).await;
    assert_eq!(again.served_bytes, 0);
}

#[sqlx::test(migrations = false)]
async fn nothing_counts_before_the_first_step(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let sink = Arc::new(Recorder::default());
    let id = f.put(&object(9, 2_000)).await;
    f.read(id).await.unwrap();
    let first = meter(&f, &sink).await;
    assert_eq!(
        first.served_bytes, 0,
        "a provider that never meters counts nothing"
    );
    f.read(id).await.unwrap();
    assert_eq!(meter(&f, &sink).await.served_bytes, 2_000);
}

#[sqlx::test(migrations = false)]
async fn an_uploader_whose_hold_ended_is_not_charged_for_serving(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let sink = Arc::new(Recorder::default());
    let bytes = object(10, 3_000);
    // The second account's lease keeps the object for a day; the
    // uploader's own hold is the upload hold, which ends first.
    let id = shared_object(&f, &bytes).await;
    f.clock
        .advance(ws_protocol::limits::UPLOAD_HOLD_SECS + ws_protocol::limits::MAX_CLOCK_SKEW_SECS);
    meter(&f, &sink).await;
    assert_eq!(f.read(id).await.unwrap(), bytes);
    meter(&f, &sink).await;
    let report = sink.last();
    let day = day_of(f.now());
    for who in [UPLOADER, SECOND] {
        assert_eq!(amount(&report, who, day, UsageKind::ServedBytes), 0);
    }
    assert_eq!(platform(&report, day, UsageKind::ServedBytes), 3_000);
}

#[sqlx::test(migrations = false)]
async fn a_deleted_uploader_is_not_charged_and_nobody_else_is(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let sink = Arc::new(Recorder::default());
    let bytes = object(11, 3_000);
    let grant = f.grant(&bytes);
    let id = f.upload(&grant, &bytes).await.unwrap().content_id;
    let lease = f.lease_for(
        SECOND,
        f.now(),
        &[id],
        f.now().saturating_add(86_400),
        f.provider_id,
        &f.hub,
    );
    f.accept(&lease).await.unwrap();
    meter(&f, &sink).await;
    let grants = [(grant_id_of(&grant), f.now().saturating_add(GRANT_LIFETIME))];
    ws_storage::end_account(&f.pool, account(UPLOADER), &grants)
        .await
        .unwrap();
    assert_eq!(f.read(id).await.unwrap(), bytes);
    meter(&f, &sink).await;
    let report = sink.last();
    let day = day_of(t(T0));
    for who in [UPLOADER, SECOND] {
        assert_eq!(amount(&report, who, day, UsageKind::ServedBytes), 0);
    }
    assert_eq!(platform(&report, day, UsageKind::ServedBytes), 3_000);
}

#[sqlx::test(migrations = false)]
async fn the_first_uploader_sees_no_reads_of_a_copy_another_account_holds(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let sink = Arc::new(Recorder::default());
    let bytes = object(12, 3_000);
    let id = f.put(&bytes).await;
    // The second upload of the same bytes is discarded as a copy; the
    // provider keeps serving the first. The second account keeps the
    // bytes for a day.
    let copy = f.grant_with(GrantSpec::new(&f, &bytes).account(SECOND));
    f.upload(&copy, &bytes).await.unwrap();
    let lease = f.lease_for(
        SECOND,
        f.now(),
        &[id],
        f.now().saturating_add(86_400),
        f.provider_id,
        &f.hub,
    );
    f.accept(&lease).await.unwrap();
    meter(&f, &sink).await;
    let served = |report: &UsageReport, who| {
        report
            .accounts
            .iter()
            .filter(|(a, _, k, _)| *a == account(who) && *k == UsageKind::ServedBytes)
            .map(|(_, _, _, amount)| *amount)
            .sum::<u128>()
    };
    let platform_served = |report: &UsageReport| {
        report
            .platform
            .iter()
            .filter(|(_, k, _)| *k == UsageKind::ServedBytes)
            .map(|(_, _, amount)| *amount)
            .sum::<u128>()
    };

    // Reads of the bytes, which may be reads of the second account's post:
    // the first uploader sees none of them.
    f.read(id).await.unwrap();
    meter(&f, &sink).await;
    let report = sink.last();
    assert_eq!(served(&report, UPLOADER), 0);
    assert_eq!(served(&report, SECOND), 0);
    assert_eq!(platform_served(&report), 3_000);

    // Its own hold ends, then it names the object in a new manifest: the
    // second account still holds the bytes, so it sees nothing again.
    f.clock
        .advance(ws_protocol::limits::UPLOAD_HOLD_SECS + ws_protocol::limits::MAX_CLOCK_SKEW_SECS);
    meter(&f, &sink).await;
    f.accept(&f.lease(&[id], f.now().saturating_add(86_400)))
        .await
        .unwrap();
    meter(&f, &sink).await;
    f.read(id).await.unwrap();
    f.clock.advance(60);
    meter(&f, &sink).await;
    let report = sink.last();
    assert_eq!(served(&report, UPLOADER), 0);
    assert_eq!(platform_served(&report), 3_000);
    assert!(
        sink.reports()
            .iter()
            .all(|report| served(report, UPLOADER) == 0 && served(report, SECOND) == 0),
        "no account was ever charged for serving the shared bytes"
    );
}

#[sqlx::test(migrations = false)]
async fn another_hold_at_any_moment_of_an_interval_switches_the_charge_off(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let sink = Arc::new(Recorder::default());
    let bytes = object(15, 2_000);
    let id = f.put(&bytes).await;
    f.accept(&f.lease(&[id], f.now().saturating_add(2 * 86_400)))
        .await
        .unwrap();
    // The second account holds the bytes for 1,000 seconds plus the skew.
    let lease = f.lease_for(
        SECOND,
        f.now(),
        &[id],
        f.now().saturating_add(1_000),
        f.provider_id,
        &f.hub,
    );
    f.accept(&lease).await.unwrap();
    meter(&f, &sink).await;

    // The second hold ends inside this interval, and its row is still
    // there at the step: the interval's reads go to the platform only.
    f.clock.advance(2_000);
    f.read(id).await.unwrap();
    meter(&f, &sink).await;
    let day = day_of(f.now());
    let report = sink.last();
    assert_eq!(amount(&report, UPLOADER, day, UsageKind::ServedBytes), 0);
    assert_eq!(platform(&report, day, UsageKind::ServedBytes), 2_000);

    // The next interval has no other holder: the sole uploader is charged.
    f.read(id).await.unwrap();
    f.clock.advance(60);
    meter(&f, &sink).await;
    let report = sink.last();
    assert_eq!(
        amount(&report, UPLOADER, day, UsageKind::ServedBytes),
        2_000
    );
    assert_eq!(amount(&report, SECOND, day, UsageKind::ServedBytes), 0);
}

#[sqlx::test(migrations = false)]
async fn after_a_downtime_holds_are_charged_up_to_their_end_and_renewals_from_the_restart(
    pool: PgPool,
) {
    let mut f = Fixture::new(pool).await;
    let sink = Arc::new(Recorder::default());
    let size: u128 = 2_000;
    let bytes = object(13, 2_000);
    let id = f.put(&bytes).await;
    // The uploader keeps the object for 30 days. The second account's
    // lease ends after one day, while the hub is down.
    f.accept(&f.lease(&[id], f.now().saturating_add(30 * 86_400)))
        .await
        .unwrap();
    let lease = f.lease_for(
        SECOND,
        f.now(),
        &[id],
        f.now().saturating_add(86_400),
        f.provider_id,
        &f.hub,
    );
    f.accept(&lease).await.unwrap();
    meter(&f, &sink).await;

    // Ten days down. The hub's start runs a step before it renews leases.
    let gap = 10 * 86_400;
    f.clock.advance(gap);
    f.restart_and_recover().await;
    let first = meter(&f, &sink).await;
    assert_eq!(first.interval, Some((t(T0), t(T0 + gap))));
    let report = sink.last();
    let total = |report: &UsageReport, who| -> u128 {
        report
            .accounts
            .iter()
            .filter(|(a, _, k, _)| *a == account(who) && *k == UsageKind::StoredByteSeconds)
            .map(|(_, _, _, amount)| *amount)
            .sum()
    };
    let skew = u128::from(ws_protocol::limits::MAX_CLOCK_SKEW_SECS);
    assert_eq!(total(&report, UPLOADER), size * u128::from(gap));
    // Exactly up to the end of its lease, not the whole gap.
    assert_eq!(total(&report, SECOND), size * (86_400 + skew));
    // The ended hold's days: its time on the first day and the second.
    let midnight = (T0 / 86_400 + 1) * 86_400;
    assert_eq!(
        amount(&report, SECOND, day_of(t(T0)), UsageKind::StoredByteSeconds),
        size * u128::from(midnight - T0)
    );
    assert_eq!(
        amount(
            &report,
            SECOND,
            day_of(t(midnight)),
            UsageKind::StoredByteSeconds
        ),
        size * (86_400 + skew - u128::from(midnight - T0))
    );
    let platform_stored: u128 = report
        .platform
        .iter()
        .filter(|(_, k, _)| *k == UsageKind::StoredByteSeconds)
        .map(|(_, _, amount)| *amount)
        .sum();
    assert_eq!(platform_stored, size * u128::from(gap), "the object once");

    // The renewal after the step is charged from then on only.
    let renewal = f.lease_for(
        SECOND,
        f.now(),
        &[id],
        f.now().saturating_add(86_400),
        f.provider_id,
        &f.hub,
    );
    f.accept(&renewal).await.unwrap();
    f.clock.advance(600);
    meter(&f, &sink).await;
    let report = sink.last();
    assert_eq!(total(&report, SECOND), size * 600);
    assert_eq!(total(&report, UPLOADER), size * 600);
}

#[sqlx::test(migrations = false)]
async fn a_hold_that_ends_inside_an_interval_is_charged_up_to_its_end(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let sink = Arc::new(Recorder::default());
    let id = f.put(&object(14, 1_000)).await;
    f.accept(&f.lease(&[id], f.now().saturating_add(1_000)))
        .await
        .unwrap();
    let hold = ws_protocol::limits::UPLOAD_HOLD_SECS.max(1_000);
    meter(&f, &sink).await;
    f.clock.advance(hold + 5_000);
    meter(&f, &sink).await;
    let report = sink.last();
    let charged: u128 = report
        .accounts
        .iter()
        .map(|(_, _, _, amount)| *amount)
        .sum();
    let end = hold + ws_protocol::limits::MAX_CLOCK_SKEW_SECS;
    assert_eq!(charged, 1_000 * u128::from(end));
}

#[sqlx::test(migrations = false)]
async fn an_unmetered_read_serves_nobody(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let sink = Arc::new(Recorder::default());
    let bytes = object(6, 3_000);
    let id = f.put(&bytes).await;
    meter(&f, &sink).await;
    let mut download = f.provider.open(id, None).await.unwrap().unmetered();
    let mut read = Vec::new();
    while let Some(chunk) = download.next_chunk().await.unwrap() {
        read.extend(chunk);
    }
    assert_eq!(read, bytes);
    let metered = meter(&f, &sink).await;
    assert_eq!(metered.served_bytes, 0);
    assert_eq!(
        platform(&sink.last(), day_of(t(T0)), UsageKind::ServedBytes),
        0
    );
}

#[sqlx::test(migrations = false)]
async fn bytes_served_of_an_object_no_hold_keeps_count_for_the_platform_only(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let sink = Arc::new(Recorder::default());
    let bytes = object(5, 2_000);
    let id = f.put(&bytes).await;
    meter(&f, &sink).await;
    // The read hands out the bytes; then the upload hold passes before the
    // step that charges them.
    f.read(id).await.unwrap();
    f.clock.advance(ws_protocol::limits::UPLOAD_HOLD_SECS + 400);
    meter(&f, &sink).await;
    let report = sink.last();
    assert_eq!(
        platform(&report, day_of(t(T0)), UsageKind::ServedBytes),
        2_000
    );
    assert!(
        report
            .accounts
            .iter()
            .all(|(_, _, kind, _)| *kind != UsageKind::ServedBytes),
        "{report:?}"
    );
}

#[sqlx::test(migrations = false)]
async fn a_restart_loses_no_stored_time_and_at_most_the_served_counts(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let sink = Arc::new(Recorder::default());
    let id = f.put(&object(6, 4_000)).await;
    meter(&f, &sink).await;
    // Bytes served and not yet metered when the process ends.
    f.read(id).await.unwrap();
    f.clock.advance(300);
    f.restart_and_recover().await;
    f.clock.advance(900);

    let metered = meter(&f, &sink).await;
    // The whole time since the last step before the restart, once.
    assert_eq!(metered.interval, Some((t(T0), t(T0 + 1_200))));
    assert_eq!(
        metered.served_bytes, 0,
        "the counts in memory died with the process"
    );
    let report = sink.last();
    assert_eq!(
        amount(
            &report,
            UPLOADER,
            day_of(t(T0)),
            UsageKind::StoredByteSeconds
        ),
        4_000 * 1_200
    );
    let stored: u128 = sink
        .reports()
        .iter()
        .map(|r| amount(r, UPLOADER, day_of(t(T0)), UsageKind::StoredByteSeconds))
        .sum();
    assert_eq!(
        stored,
        4_000 * 1_200,
        "no second over a restart is charged twice"
    );
}

#[sqlx::test(migrations = false)]
async fn a_failed_step_commits_nothing_and_keeps_the_served_counts(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let sink = Arc::new(Recorder::default());
    let id = f.put(&object(7, 5_000)).await;
    meter(&f, &sink).await;
    f.read(id).await.unwrap();
    f.clock.advance(60);
    let failed = f.provider.meter(Arc::new(Failing)).await;
    assert!(
        matches!(failed, Err(StorageError::Metering(_))),
        "{failed:?}"
    );
    let store = PgStateStore::new(f.pool.clone());
    assert_eq!(store.metering_cursor().await.unwrap(), Some(t(T0)));

    f.clock.advance(60);
    let metered = meter(&f, &sink).await;
    assert_eq!(metered.interval, Some((t(T0), t(T0 + 120))));
    assert_eq!(metered.served_bytes, 5_000);
}

/// A sink that runs a whole metering step of its own on another
/// connection while the outer step is inside its transaction.
struct Interloper {
    store: PgStateStore,
    now: UnixTime,
}

impl UsageSink for Interloper {
    fn record<'a>(
        &'a self,
        _tx: &'a mut Transaction<'static, Postgres>,
        _report: &'a UsageReport,
    ) -> SinkFuture<'a> {
        Box::pin(async move {
            let inner = Recorder::default();
            self.store
                .meter(
                    self.now,
                    &Default::default(),
                    &inner,
                    ws_storage::DEFAULT_METER_READ_TIMEOUT,
                )
                .await
                .map_err(|err| err.to_string())?;
            Ok(())
        })
    }
}

#[sqlx::test(migrations = false)]
async fn two_steps_at_once_charge_the_time_once(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let sink = Arc::new(Recorder::default());
    f.put(&object(8, 100)).await;
    meter(&f, &sink).await;
    f.clock.advance(300);
    let store = PgStateStore::new(f.pool.clone());
    // The fixture's provider has no claim, so a second store in shared
    // mode works on the same state.
    let interloper = Interloper {
        store: store.clone(),
        now: f.now(),
    };
    let raced = store
        .meter(
            f.now(),
            &Default::default(),
            &interloper,
            ws_storage::DEFAULT_METER_READ_TIMEOUT,
        )
        .await;
    assert!(
        matches!(raced, Err(StorageError::MeteringRaced)),
        "{raced:?}"
    );
    // The interloper's step committed and moved the cursor; the outer one
    // committed nothing.
    assert_eq!(store.metering_cursor().await.unwrap(), Some(t(T0 + 300)));
}

#[sqlx::test(migrations = false)]
async fn a_read_of_the_holds_past_its_limit_commits_nothing(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let sink = Arc::new(Recorder::default());
    f.put(&object(16, 100)).await;
    meter(&f, &sink).await;
    f.clock.advance(60);
    // Another transaction keeps the holds from being read.
    let mut blocker = f.pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE storage.account_holds IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *blocker)
        .await
        .unwrap();
    let store = PgStateStore::new(f.pool.clone());
    let failed = store
        .meter(
            f.now(),
            &Default::default(),
            sink.as_ref(),
            std::time::Duration::from_millis(200),
        )
        .await;
    assert!(
        matches!(
            failed,
            Err(StorageError::MeteringTimedOut(
                ws_storage::MeteringPart::Read
            ))
        ),
        "{failed:?}"
    );
    blocker.rollback().await.unwrap();
    assert_eq!(store.metering_cursor().await.unwrap(), Some(t(T0)));
    assert!(sink.reports().is_empty());

    // The next step charges the whole time.
    let metered = meter(&f, &sink).await;
    assert_eq!(metered.interval, Some((t(T0), t(T0 + 60))));
    assert_eq!(
        amount(
            &sink.last(),
            UPLOADER,
            day_of(t(T0)),
            UsageKind::StoredByteSeconds
        ),
        100 * 60
    );
}
