//! Crashes between the durable steps of section 10.3, and restart
//! recovery. A crash is simulated by a hook that stops the operation at a
//! point and runs nothing after it; the test then builds a new provider on
//! the same database and directory and runs recovery.

mod common;

use common::*;
use sqlx::PgPool;
use ws_protocol::ContentId;
use ws_storage::Refusal;
use ws_storage::hooks::HookPoint;

/// Uploads `bytes` under `grant` and expects the crash hook to stop it.
async fn crash_upload(f: &Fixture, point: HookPoint, grant: &[u8], bytes: &[u8]) {
    crash_at(&f.hooks, point);
    let result = f.upload(grant, bytes).await;
    assert!(is_crash(&result), "{point:?}: {result:?}");
    f.hooks.clear(point);
}

#[sqlx::test(migrations = false)]
async fn crash_after_reserving(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let bytes = object(1, 3000);
    let grant = f.grant(&bytes);
    crash_upload(&f, HookPoint::Reserved, &grant, &bytes).await;
    assert_eq!(f.record_state(&grant).await.as_deref(), Some("reserved"));

    let report = f.restart_and_recover().await;
    assert_eq!(report.reservations_dropped, 1);
    assert_eq!(f.record_state(&grant).await, None);
    // No object was made servable, so the app retries with the same grant.
    f.upload(&grant, &bytes).await.unwrap();
    assert_eq!(f.read(ContentId::of(&bytes)).await.unwrap(), bytes);
}

#[sqlx::test(migrations = false)]
async fn crash_with_a_temporary_file(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let bytes = object(2, 3000);
    let grant = f.grant(&bytes);
    crash_upload(&f, HookPoint::BytesVerified, &grant, &bytes).await;
    assert_eq!(f.files().staging.len(), 1);
    assert!(f.files().objects.is_empty());

    f.restart_and_recover().await;
    assert_eq!(
        f.files(),
        Files {
            objects: vec![],
            staging: vec![]
        }
    );
    assert_eq!(f.record_state(&grant).await, None);
    f.upload(&grant, &bytes).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn crash_after_the_staged_bytes_are_durable(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let bytes = object(3, 3000);
    let grant = f.grant(&bytes);
    crash_upload(&f, HookPoint::StagedDurable, &grant, &bytes).await;
    assert_eq!(f.files().objects.len(), 1);
    // Durable but not attached: never served.
    assert_eq!(code(f.read(ContentId::of(&bytes)).await), "not_found");

    let report = f.restart_and_recover().await;
    assert_eq!(report.reservations_dropped, 1);
    assert_eq!(
        f.files(),
        Files {
            objects: vec![],
            staging: vec![]
        }
    );
    assert_eq!(code(f.read(ContentId::of(&bytes)).await), "not_found");
    f.upload(&grant, &bytes).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn crash_after_step_one_attaches_on_restart(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let bytes = object(4, 3000);
    let grant = f.grant(&bytes);
    crash_upload(&f, HookPoint::Completed, &grant, &bytes).await;
    assert_eq!(f.record_state(&grant).await.as_deref(), Some("completed"));
    assert_eq!(code(f.read(ContentId::of(&bytes)).await), "not_found");

    // The restart runs a little later, still before the deadline.
    f.clock.set(t(T0 + 600));
    let report = f.restart_and_recover().await;
    assert_eq!(report.records_attached, 1);
    assert_eq!(f.read(ContentId::of(&bytes)).await.unwrap(), bytes);
    // The upload hold starts at the clock of the restart.
    assert_eq!(
        f.retain_until(ContentId::of(&bytes)).await,
        Some(T0 + 600 + 21_600)
    );
    // The record stays completed: the grant lets no second upload pass.
    assert_eq!(
        refusal(f.provider.start_upload(&grant, None).await),
        Refusal::GrantInUse
    );
    // A second restart finds nothing left to do.
    let report = f.restart_and_recover().await;
    assert_eq!(report.records_attached + report.records_discarded, 0);
}

#[sqlx::test(migrations = false)]
async fn crash_after_step_one_with_bytes_that_fail_verification(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let bytes = object(5, 3000);
    let grant = f.grant(&bytes);
    crash_upload(&f, HookPoint::Completed, &grant, &bytes).await;
    // The disk changed the staged bytes while the provider was down.
    let path = f.dir.path().join("objects").join(&f.files().objects[0]);
    let mut stored = std::fs::read(&path).unwrap();
    stored[100] ^= 1;
    std::fs::write(&path, stored).unwrap();

    let report = f.restart_and_recover().await;
    assert_eq!(report.records_discarded, 1);
    assert_eq!(
        f.files(),
        Files {
            objects: vec![],
            staging: vec![]
        }
    );
    assert_eq!(code(f.read(ContentId::of(&bytes)).await), "not_found");
    assert_eq!(f.record_state(&grant).await.as_deref(), Some("completed"));
}

#[sqlx::test(migrations = false)]
async fn crash_after_step_one_with_bytes_that_are_gone(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let bytes = object(6, 3000);
    let grant = f.grant(&bytes);
    crash_upload(&f, HookPoint::Completed, &grant, &bytes).await;
    let path = f.dir.path().join("objects").join(&f.files().objects[0]);
    std::fs::write(&path, &bytes[..2000]).unwrap();

    let report = f.restart_and_recover().await;
    assert_eq!(report.records_discarded, 1);
    assert_eq!(code(f.read(ContentId::of(&bytes)).await), "not_found");
}

#[sqlx::test(migrations = false)]
async fn crash_after_step_one_and_a_restart_after_the_deadline(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let bytes = object(7, 3000);
    let grant = f.grant(&bytes);
    crash_upload(&f, HookPoint::Completed, &grant, &bytes).await;

    // The provider comes back after the grant's validity ended. The old
    // record must not start an upload hold now.
    f.clock.set(t(T0 + GRANT_LIFETIME + 300));
    let report = f.restart_and_recover().await;
    assert_eq!(report.records_discarded, 1);
    assert_eq!(code(f.read(ContentId::of(&bytes)).await), "not_found");
    assert_eq!(f.retain_until(ContentId::of(&bytes)).await, None);
    assert!(f.files().objects.is_empty());
}

#[sqlx::test(migrations = false)]
async fn crash_after_step_two(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let bytes = object(8, 3000);
    let grant = f.grant(&bytes);
    crash_upload(&f, HookPoint::Servable, &grant, &bytes).await;
    // Servable already; the record is still marked for recovery.
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.grant_records WHERE pending")
            .await,
        1
    );
    let report = f.restart_and_recover().await;
    assert_eq!(report.records_attached, 1);
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.grant_records WHERE pending")
            .await,
        0
    );
    assert_eq!(f.read(ContentId::of(&bytes)).await.unwrap(), bytes);
    assert_eq!(f.files().objects.len(), 1);
}

#[sqlx::test(migrations = false)]
async fn crash_before_reporting_success(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let bytes = object(9, 3000);
    let grant = f.grant(&bytes);
    crash_upload(&f, HookPoint::Settled, &grant, &bytes).await;
    let report = f.restart_and_recover().await;
    assert_eq!(report, ws_storage::RecoveryReport::default());
    assert_eq!(f.read(ContentId::of(&bytes)).await.unwrap(), bytes);
}

#[sqlx::test(migrations = false)]
async fn a_crash_inside_a_step_rolls_it_back(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(10, 300);
    let grant = f.grant(&bytes);
    crash_upload(&f, HookPoint::ReserveLocked, &grant, &bytes).await;
    assert_eq!(f.record_state(&grant).await, None);
    crash_upload(&f, HookPoint::CompleteLocked, &grant, &bytes).await;
    assert_eq!(f.record_state(&grant).await.as_deref(), Some("reserved"));
}

#[sqlx::test(migrations = false)]
async fn crash_between_the_deletion_decision_and_the_cleanup(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let id = f.put(&object(11, 3000)).await;
    f.clock.set(t(T0 + 21_600 + 300));
    crash_at(&f.hooks, HookPoint::Decided);
    assert!(is_crash(&f.provider.sweep().await));
    // Decided: no longer served, but the bytes are still there.
    assert_eq!(code(f.read(id).await), "not_found");
    assert_eq!(f.files().objects.len(), 1);
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        1
    );

    let report = f.restart_and_recover().await;
    assert_eq!(report.generations_deleted, 1);
    assert!(f.files().objects.is_empty());
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        0
    );
}

#[sqlx::test(migrations = false)]
async fn restart_decides_objects_that_expired_while_down(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let gone = f.put(&object(12, 100)).await;
    let kept = f.put(&object(13, 100)).await;
    f.accept(&f.lease(&[kept], t(T0 + 100_000))).await.unwrap();
    f.clock.set(t(T0 + 21_600 + 300));
    let report = f.restart_and_recover().await;
    assert_eq!(report.objects_deleted, 1);
    assert_eq!(code(f.read(gone).await), "not_found");
    f.read(kept).await.unwrap();
    assert_eq!(f.files().objects.len(), 1);
}

#[sqlx::test(migrations = false)]
async fn restart_deletes_generations_nothing_names(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let kept = f.put(&object(14, 100)).await;
    let objects = f.dir.path().join("objects");
    let staging = f.dir.path().join("staging");
    std::fs::write(objects.join("00112233445566778899aabbccddeeff"), b"orphan").unwrap();
    std::fs::write(
        staging.join("ffeeddccbbaa99887766554433221100.part"),
        b"orphan",
    )
    .unwrap();
    // A file the provider did not write is left alone.
    std::fs::write(objects.join("README"), b"not ours").unwrap();

    let report = f.restart_and_recover().await;
    assert_eq!(report.generations_deleted, 2);
    let files = f.files();
    assert_eq!(files.objects.len(), 2);
    assert!(files.objects.contains(&"README".to_owned()));
    assert!(files.staging.is_empty());
    f.read(kept).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn record_removal_handles_a_pending_record_first(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(15, 3000);
    let grant = f.grant(&bytes);
    crash_upload(&f, HookPoint::Completed, &grant, &bytes).await;
    // No restart. The sweep reaches the record once its grant expired.
    f.clock.set(t(T0 + GRANT_LIFETIME + 300));
    let report = f.provider.sweep().await.unwrap();
    assert_eq!(report.records_removed, 1);
    assert_eq!(f.record_state(&grant).await, None);
    assert!(f.files().objects.is_empty());
    assert_eq!(code(f.read(ContentId::of(&bytes)).await), "not_found");
}
