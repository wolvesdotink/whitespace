//! Races between steps, ordered by pause points and by waiting until a
//! session blocks on a database lock. No test sleeps.

use super::common::*;
use super::{Hooked, Pause, on_first};
use crate::hooks::HookPoint;
use sqlx::PgPool;
use ws_protocol::{ContentId, ObjectState, UnixTime};
use ws_storage::{CHUNK_LEN, Refusal};

#[sqlx::test(migrations = false)]
async fn two_uploads_of_the_same_bytes_finish_together(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(1, 3000);
    let id = ContentId::of(&bytes);
    let (grant_a, grant_b) = (f.grant(&bytes), f.grant(&bytes));

    // Both pass step 1, then meet at step 2. The first to take the content
    // id lock holds it until the other waits for it.
    let completed = Pause::install(&f.hooks, HookPoint::Completed, 2);
    let locked = Pause::install(&f.hooks, HookPoint::ServableLocked, 1);
    let (pa, pb) = (f.provider.clone(), f.provider.clone());
    let (ba, bb) = (bytes.clone(), bytes.clone());
    let a = tokio::spawn(async move { upload(&pa, &grant_a, &ba).await });
    let b = tokio::spawn(async move { upload(&pb, &grant_b, &bb).await });
    completed.reached(2).await;
    completed.release(2);
    locked.reached(1).await;
    lock_waiters(&f.pool, 1).await;
    locked.release(1);

    let (ra, rb) = (join(a).await.unwrap(), join(b).await.unwrap());
    // Exactly one attached its generation, and both succeeded.
    assert!(ra.attached ^ rb.attached);
    assert_eq!(f.read(id).await.unwrap(), bytes);
    assert_eq!(f.files().objects.len(), 1);
    assert_eq!(f.retain_until(id).await, Some(T0 + 21_600));
}

#[sqlx::test(migrations = false)]
async fn two_uploads_race_for_one_grant_id(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(2, 3000);
    let grant = f.grant(&bytes);

    let locked = Pause::install(&f.hooks, HookPoint::ReserveLocked, 1);
    let (pa, pb) = (f.provider.clone(), f.provider.clone());
    let (ga, gb) = (grant.clone(), grant.clone());
    let a = tokio::spawn(async move { pa.start_upload(&ga, None).await });
    locked.reached(1).await;
    let b = tokio::spawn(async move { pb.start_upload(&gb, None).await });
    // B waits for the grant id lock that A holds.
    lock_waiters(&f.pool, 1).await;
    locked.release(1);

    let mut upload = join(a).await.unwrap();
    assert_eq!(refusal(join(b).await), Refusal::GrantInUse);
    upload.write(&bytes).await.unwrap();
    upload.finish().await.unwrap();
    assert_eq!(f.read(ContentId::of(&bytes)).await.unwrap(), bytes);
}

#[sqlx::test(migrations = false)]
async fn step_two_at_the_deadline_fails(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(3, 3000);
    let id = ContentId::of(&bytes);
    let grant = f.grant(&bytes);
    // Step 1 passes at T0. Before step 2, the clock reaches the deadline.
    let clock = f.clock.clone();
    on_first(&f.hooks, HookPoint::Completed, move || {
        clock.set(t(T0 + GRANT_LIFETIME + 300));
    });
    assert_eq!(code(f.upload(&grant, &bytes).await), "expired");
    // Nothing attached, no retain until, the bytes discarded, and the
    // record stays completed.
    assert_eq!(code(f.read(id).await), "not_found");
    assert_eq!(f.retain_until(id).await, None);
    assert!(f.files().objects.is_empty());
    assert_eq!(f.record_state(&grant).await.as_deref(), Some("completed"));
}

#[sqlx::test(migrations = false)]
async fn step_two_that_waited_for_the_lock_past_the_deadline_fails(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(4, 3000);
    let id = ContentId::of(&bytes);
    let grant = f.grant(&bytes);

    // A lease holds the content id lock.
    let lease = f.lease(&[id], t(T0 + 50_000));
    let lease_locked = Pause::install(&f.hooks, HookPoint::LeaseLocked, 1);
    let p = f.provider.clone();
    let lease_task = tokio::spawn(async move { p.accept_lease(&lease).await });
    lease_locked.reached(1).await;

    // The upload passes step 1 at T0, before its deadline, then waits for
    // the content id lock in step 2.
    let p = f.provider.clone();
    let b = bytes.clone();
    let upload_task = tokio::spawn(async move { upload(&p, &grant, &b).await });
    lock_waiters(&f.pool, 1).await;

    // While it waits, the deadline passes.
    f.clock.set(t(T0 + GRANT_LIFETIME + 300));
    lease_locked.release(1);
    let ack = join(lease_task).await.unwrap();
    assert_eq!(states(&ack), vec![ObjectState::Absent]);
    // Step 2 reads the clock under the lock and finds the deadline passed.
    assert_eq!(code(join(upload_task).await), "expired");
    assert_eq!(code(f.read(id).await), "not_found");
    // The retain until is the lease's alone: no upload hold started.
    assert_eq!(f.retain_until(id).await, Some(T0 + 50_000));
}

#[sqlx::test(migrations = false)]
async fn a_late_upload_fails_although_another_attached_the_bytes(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(5, 3000);
    let id = ContentId::of(&bytes);
    let mut spec = GrantSpec::new(&f, &bytes);
    spec.fields.expires_at = t(T0 + 100);
    let short = f.grant_with(spec);
    f.put(&bytes).await;

    let clock = f.clock.clone();
    on_first(&f.hooks, HookPoint::Completed, move || {
        clock.set(t(T0 + 400))
    });
    assert_eq!(code(f.upload(&short, &bytes).await), "expired");
    // The other upload's object and hold are untouched.
    assert_eq!(f.read(id).await.unwrap(), bytes);
    assert_eq!(f.retain_until(id).await, Some(T0 + 21_600));
}

#[sqlx::test(migrations = false)]
async fn a_lease_that_waits_for_a_deletion_decision_finds_nothing(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(6, 3000);
    let id = f.put(&bytes).await;
    f.clock.set(t(T0 + 21_600 + 300));

    let decision = Pause::install(&f.hooks, HookPoint::DecisionLocked, 1);
    let p = f.provider.clone();
    let sweep = tokio::spawn(async move { p.sweep().await });
    decision.reached(1).await;
    let lease = f.lease(&[id], UnixTime::NEVER);
    let p = f.provider.clone();
    let lease_task = tokio::spawn(async move { p.accept_lease(&lease).await });
    lock_waiters(&f.pool, 1).await;
    decision.release(1);

    assert_eq!(join(sweep).await.unwrap().objects_deleted, 1);
    let ack = join(lease_task).await.unwrap();
    assert_eq!(states(&ack), vec![ObjectState::Absent]);
    assert!(f.files().objects.is_empty());
    // The lease created a retain until, so the upload the hub asks for
    // next is covered.
    assert_eq!(f.retain_until(id).await, Some(u64::MAX));
    f.put(&bytes).await;
    assert_eq!(
        f.accept(&f.lease(&[id], UnixTime::NEVER)).await.unwrap(),
        vec![ObjectState::Present]
    );
}

#[sqlx::test(migrations = false)]
async fn a_deletion_decision_that_waits_for_a_lease_finds_the_end_taken(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(7, 3000);
    let id = f.put(&bytes).await;
    f.clock.set(t(T0 + 21_600 + 300));
    // Not live now, but not decided yet. The lease arrives first, ends the
    // object itself and does not bring it back.
    let lease = f.lease(&[id], t(T0 + 90_000));
    let locked = Pause::install(&f.hooks, HookPoint::LeaseLocked, 1);
    let p = f.provider.clone();
    let lease_task = tokio::spawn(async move { p.accept_lease(&lease).await });
    locked.reached(1).await;
    let p = f.provider.clone();
    let sweep = tokio::spawn(async move { p.sweep().await });
    lock_waiters(&f.pool, 1).await;
    locked.release(1);

    let ack = join(lease_task).await.unwrap();
    assert_eq!(states(&ack), vec![ObjectState::Absent]);
    // The decision finds the new retain until live and nothing attached.
    // The cleanup deletes the generation the lease detached.
    let report = join(sweep).await.unwrap();
    assert_eq!(report.objects_deleted, 0);
    assert_eq!(report.generations_deleted, 1);
    assert_eq!(code(f.read(id).await), "not_found");
    assert!(f.files().objects.is_empty());
    assert_eq!(f.retain_until(id).await, Some(T0 + 90_000));
}

#[sqlx::test(migrations = false)]
async fn an_upload_that_waits_for_a_deletion_decision_attaches_new_bytes(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(8, 3000);
    let id = f.put(&bytes).await;
    let old = f.files().objects;
    f.clock.set(t(T0 + 21_600 + 300));

    let decision = Pause::install(&f.hooks, HookPoint::DecisionLocked, 1);
    let p = f.provider.clone();
    let sweep = tokio::spawn(async move { p.sweep().await });
    decision.reached(1).await;
    let grant = f.grant(&bytes);
    let p = f.provider.clone();
    let b = bytes.clone();
    let upload_task = tokio::spawn(async move { upload(&p, &grant, &b).await });
    lock_waiters(&f.pool, 1).await;
    decision.release(1);

    assert_eq!(join(sweep).await.unwrap().objects_deleted, 1);
    let receipt = join(upload_task).await.unwrap();
    assert!(receipt.attached);
    // The cleanup deleted the old generation by its id and left the new
    // one, although both hold the same content id.
    let now = f.files().objects;
    assert_eq!(now.len(), 1);
    assert_ne!(now, old);
    assert_eq!(f.read(id).await.unwrap(), bytes);
    assert_eq!(f.retain_until(id).await, Some(T0 + 21_600 + 300 + 21_600));
}

#[sqlx::test(migrations = false)]
async fn a_deletion_decision_that_waits_for_an_upload_keeps_the_new_bytes(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(9, 3000);
    let id = f.put(&bytes).await;
    let old = f.files().objects;
    f.clock.set(t(T0 + 21_600 + 300));

    let grant = f.grant(&bytes);
    let locked = Pause::install(&f.hooks, HookPoint::ServableLocked, 1);
    let p = f.provider.clone();
    let b = bytes.clone();
    let upload_task = tokio::spawn(async move { upload(&p, &grant, &b).await });
    locked.reached(1).await;
    let p = f.provider.clone();
    let sweep = tokio::spawn(async move { p.sweep().await });
    lock_waiters(&f.pool, 1).await;
    locked.release(1);

    let receipt = join(upload_task).await.unwrap();
    // Step 2 ended the old object itself and attached the upload's own
    // generation; its upload hold keeps the object.
    assert!(receipt.attached);
    let report = join(sweep).await.unwrap();
    assert_eq!(report.objects_deleted, 0);
    assert_eq!(report.generations_deleted, 1);
    let now = f.files().objects;
    assert_eq!(now.len(), 1);
    assert_ne!(now, old);
    assert_eq!(f.read(id).await.unwrap(), bytes);
}

#[sqlx::test(migrations = false)]
async fn a_read_racing_a_deletion_returns_no_byte_after_it(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(10, 2 * CHUNK_LEN);
    let id = f.put(&bytes).await;

    // The read has the first chunk from disk and has not checked yet.
    let chunk = Pause::install(&f.hooks, HookPoint::ChunkRead, 1);
    let p = f.provider.clone();
    let reader = tokio::spawn(async move {
        let mut download = p.open(id, None).await?;
        download.next_chunk().await
    });
    chunk.reached(1).await;
    // The object ends and is deleted, bytes and all.
    f.clock.set(t(T0 + 21_600 + 300));
    let report = f.provider.sweep().await.unwrap();
    assert_eq!(report.objects_deleted, 1);
    assert!(f.files().objects.is_empty());
    chunk.release(1);
    // The chunk read before the decision is not handed out.
    assert_eq!(code(join(reader).await), "not_found");
    assert_eq!(code(f.read(id).await), "not_found");
}

#[sqlx::test(migrations = false)]
async fn a_read_that_opened_before_a_deletion_stops(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(11, 3 * CHUNK_LEN);
    let id = f.put(&bytes).await;
    let mut download = f.provider.open(id, None).await.unwrap();
    assert_eq!(
        download.next_chunk().await.unwrap().unwrap(),
        bytes[..CHUNK_LEN]
    );
    f.clock.set(t(T0 + 21_600 + 300));
    f.provider.sweep().await.unwrap();
    assert_eq!(code(download.next_chunk().await), "not_found");
}

#[sqlx::test(migrations = false)]
async fn step_two_that_waits_for_a_delisting_attaches_nothing(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(30, 3000);
    let id = ContentId::of(&bytes);
    let grant = f.grant(&bytes);
    // The upload passed the delist check before the first byte and step 1.
    let completed = Pause::install(&f.hooks, HookPoint::Completed, 1);
    let p = f.provider.clone();
    let up = tokio::spawn(async move { upload(&p, &grant, &bytes).await });
    completed.reached(1).await;

    // A delisting takes the content id lock.
    let locked = Pause::install(&f.hooks, HookPoint::DelistLocked, 1);
    let p = f.provider.clone();
    let delist = tokio::spawn(async move { p.delist(id).await });
    locked.reached(1).await;
    // Step 2 waits for that lock.
    completed.release(1);
    lock_waiters(&f.pool, 1).await;
    locked.release(1);
    join(delist).await.unwrap();

    assert_eq!(refusal(join(up).await), Refusal::Delisted);
    assert_eq!(code(f.read(id).await), "not_found");
    assert_eq!(f.retain_until(id).await, None);
    assert_eq!(
        f.sql_count(
            "SELECT count(*) FROM storage.grant_records WHERE state = 'completed' AND NOT pending"
        )
        .await,
        1
    );
    f.provider.sweep().await.unwrap();
    assert_eq!(
        f.files(),
        Files {
            objects: vec![],
            staging: vec![]
        }
    );
}

#[sqlx::test(migrations = false)]
async fn a_delisting_that_waits_for_step_two_detaches_what_it_attached(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(31, 3000);
    let id = ContentId::of(&bytes);
    let grant = f.grant(&bytes);
    let locked = Pause::install(&f.hooks, HookPoint::ServableLocked, 1);
    let p = f.provider.clone();
    let up = tokio::spawn(async move { upload(&p, &grant, &bytes).await });
    locked.reached(1).await;

    let p = f.provider.clone();
    let delist = tokio::spawn(async move { p.delist(id).await });
    lock_waiters(&f.pool, 1).await;
    locked.release(1);
    // Step 2 came first and succeeds. The delisting then detaches it.
    assert!(join(up).await.unwrap().attached);
    join(delist).await.unwrap();

    assert_eq!(code(f.read(id).await), "not_found");
    assert_eq!(f.retain_until(id).await, None);
    assert!(f.files().objects.is_empty());
}

/// Uploads under a grant whose reserved record the sweep removes while
/// the upload is held at `point`.
async fn upload_while_the_sweep_removes_the_record(point: HookPoint, pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(32, 3000);
    let grant = f.grant(&bytes);
    let pause = Pause::install(&f.hooks, point, 1);
    let p = f.provider.clone();
    let g = grant.clone();
    let up = tokio::spawn(async move { upload(&p, &g, &bytes).await });
    pause.reached(1).await;

    f.clock.set(t(T0 + GRANT_LIFETIME + 300));
    let report = f.provider.sweep().await.unwrap();
    assert_eq!(report.records_removed, 1);
    pause.release(1);

    assert_eq!(refusal(join(up).await), Refusal::ReservationLost);
    assert_eq!(f.record_state(&grant).await, None);
    assert_eq!(
        f.files(),
        Files {
            objects: vec![],
            staging: vec![]
        }
    );
}

#[sqlx::test(migrations = false)]
async fn the_sweep_removes_a_reservation_before_its_bytes_are_durable(pool: PgPool) {
    upload_while_the_sweep_removes_the_record(HookPoint::BytesVerified, pool).await;
}

#[sqlx::test(migrations = false)]
async fn the_sweep_removes_a_reservation_before_step_one(pool: PgPool) {
    upload_while_the_sweep_removes_the_record(HookPoint::StagedDurable, pool).await;
}

#[sqlx::test(migrations = false)]
async fn recovery_by_another_process_fails_a_running_upload_cleanly(pool: PgPool) {
    // The crate requires recovery to run while no upload runs. If it runs
    // anyway, the upload fails with `reservation_lost` and leaks no file.
    let f = Hooked::new(pool).await;
    let bytes = object(33, 3000);
    let grant = f.grant(&bytes);
    let pause = Pause::install(&f.hooks, HookPoint::BytesVerified, 1);
    let p = f.provider.clone();
    let g = grant.clone();
    let up = tokio::spawn(async move { upload(&p, &g, &bytes).await });
    pause.reached(1).await;

    let report = f.restart().await.recover().await.unwrap();
    assert_eq!(report.reservations_dropped, 1);
    pause.release(1);

    assert_eq!(refusal(join(up).await), Refusal::ReservationLost);
    assert_eq!(f.record_state(&grant).await, None);
    assert_eq!(
        f.files(),
        Files {
            objects: vec![],
            staging: vec![]
        }
    );
}

/// Takes the provider clock row lock in a transaction of the test's own,
/// as a step of another process would while it acts on a reading.
async fn hold_clock_row(pool: &PgPool) -> sqlx::Transaction<'static, sqlx::Postgres> {
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SELECT value FROM storage.provider_clock FOR UPDATE")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx
}

#[sqlx::test(migrations = false)]
async fn step_two_that_waited_for_the_clock_row_past_the_deadline_fails(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(40, 3000);
    let id = ContentId::of(&bytes);
    let grant = f.grant(&bytes);
    let deadline = T0 + GRANT_LIFETIME + 300;

    let completed = Pause::install(&f.hooks, HookPoint::Completed, 1);
    let p = f.provider.clone();
    let up = tokio::spawn(async move { upload(&p, &grant, &bytes).await });
    completed.reached(1).await;
    // One second before the deadline, and ahead of the stored clock, so a
    // step that sampled now would have a new reading to store.
    f.clock.set(t(deadline - 1));
    let holder = hold_clock_row(&f.pool).await;
    completed.release(1);
    // Step 2 holds the content id lock and waits for the clock row.
    lock_waiters(&f.pool, 1).await;
    f.clock.set(t(deadline));
    holder.rollback().await.unwrap();

    assert_eq!(code(join(up).await), "expired");
    assert_eq!(f.retain_until(id).await, None);
    assert_eq!(code(f.read(id).await), "not_found");
    assert_eq!(f.stored_clock().await, deadline);
}

#[sqlx::test(migrations = false)]
async fn a_reservation_that_waited_for_the_clock_row_past_the_deadline_is_refused(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(41, 3000);
    let grant = f.grant(&bytes);
    let deadline = T0 + GRANT_LIFETIME + 300;

    let verified = Pause::install(&f.hooks, HookPoint::GrantVerified, 1);
    let p = f.provider.clone();
    let g = grant.clone();
    let start = tokio::spawn(async move { p.start_upload(&g, None).await });
    verified.reached(1).await;
    f.clock.set(t(deadline - 1));
    let holder = hold_clock_row(&f.pool).await;
    verified.release(1);
    // Step 4 holds the grant id lock and waits for the clock row.
    lock_waiters(&f.pool, 1).await;
    f.clock.set(t(deadline));
    holder.rollback().await.unwrap();

    assert_eq!(code(join(start).await), "expired");
    assert_eq!(f.record_state(&grant).await, None);
    assert_eq!(f.stored_clock().await, deadline);
}

#[sqlx::test(migrations = false)]
async fn a_lease_that_waited_for_the_clock_row_past_its_end_is_refused(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let id = ContentId::of(b"waits for the clock row");
    let retain_until = T0 + 1000;
    let lease = f.lease(&[id], t(retain_until));

    let verified = Pause::install(&f.hooks, HookPoint::LeaseVerified, 1);
    let p = f.provider.clone();
    let accept = tokio::spawn(async move { p.accept_lease(&lease).await });
    verified.reached(1).await;
    f.clock.set(t(retain_until + 299));
    let holder = hold_clock_row(&f.pool).await;
    verified.release(1);
    // The atomic step holds the content id lock and waits for the clock
    // row.
    lock_waiters(&f.pool, 1).await;
    f.clock.set(t(retain_until + 300));
    holder.rollback().await.unwrap();

    assert_eq!(code(join(accept).await), "expired");
    assert_eq!(f.retain_until(id).await, None);
}

#[sqlx::test(migrations = false)]
async fn step_four_refuses_a_held_grant_id_before_it_reads_the_clock(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(42, 300);
    let grant = f.grant(&bytes);
    // A first upload holds the reservation.
    let held = f.provider.start_upload(&grant, None).await.unwrap();

    // A second upload of the same grant verifies before the deadline.
    // Before step 4, the clock reaches the deadline. The record exists, so
    // step 4 refuses with grant_in_use and does not read the clock.
    let deadline = T0 + GRANT_LIFETIME + 300;
    let clock = f.clock.clone();
    on_first(&f.hooks, HookPoint::GrantVerified, move || {
        clock.set(t(deadline))
    });
    let before = f.stored_clock().await;
    assert_eq!(
        refusal(f.provider.start_upload(&grant, None).await),
        Refusal::GrantInUse
    );
    assert_eq!(f.stored_clock().await, before);
    assert_eq!(f.record_state(&grant).await.as_deref(), Some("reserved"));
    // Once the record is gone, the same grant is refused as expired.
    held.abort().await;
    assert_eq!(code(f.provider.start_upload(&grant, None).await), "expired");
}

#[sqlx::test(migrations = false)]
async fn a_removal_before_the_staged_file_exists_leaves_no_file(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(43, 300);
    let grant = f.grant(&bytes);
    // The upload reserved the grant id and has not created its file yet.
    let reserved = Pause::install(&f.hooks, HookPoint::Reserved, 1);
    let p = f.provider.clone();
    let g = grant.clone();
    // An upload that starts is lost by its transport without a drop.
    let start = tokio::spawn(async move { p.start_upload(&g, None).await.map(std::mem::forget) });
    reserved.reached(1).await;

    // The sweep removes the record and runs its cleanup, before there is
    // a file to delete.
    f.clock.set(t(T0 + GRANT_LIFETIME + 300));
    let report = f.provider.sweep().await.unwrap();
    assert_eq!(report.records_removed, 1);
    reserved.release(1);

    // The upload finds its record gone under the grant id lock and creates
    // no file.
    assert_eq!(refusal(join(start).await), Refusal::ReservationLost);
    assert_eq!(
        f.files(),
        Files {
            objects: vec![],
            staging: vec![]
        }
    );
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        0
    );
}

/// No files and nothing listed for deletion.
async fn nothing_left(f: &Hooked) {
    assert_eq!(
        f.files(),
        Files {
            objects: vec![],
            staging: vec![]
        }
    );
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        0
    );
}

#[sqlx::test(migrations = false)]
async fn a_start_dropped_before_a_removal_leaves_no_file(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(44, 300);
    let grant = f.grant(&bytes);
    let reserved = Pause::install(&f.hooks, HookPoint::Reserved, 1);
    let ended = Pause::install(&f.hooks, HookPoint::SetupEnded, 1);
    let p = f.provider.clone();
    let g = grant.clone();
    let start = tokio::spawn(async move { p.start_upload(&g, None).await.map(drop) });
    reserved.reached(1).await;

    // The caller goes away while the upload's task is held between the
    // reservation and the creation of its file.
    start.abort();
    assert!(start.await.unwrap_err().is_cancelled());
    // Record removal takes the record, lists its generation, deletes the
    // absent file and forgets the generation.
    f.clock.set(t(T0 + GRANT_LIFETIME + 300));
    let report = f.provider.sweep().await.unwrap();
    assert_eq!(report.records_removed, 1);
    nothing_left(&f).await;

    // The task goes on. It finds the record gone and creates nothing.
    reserved.release(1);
    ended.reached(1).await;
    ended.release(1);
    assert_eq!(f.record_state(&grant).await, None);
    nothing_left(&f).await;
}

#[sqlx::test(migrations = false)]
async fn staging_that_waits_for_a_removal_creates_nothing(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(45, 300);
    let grant = f.grant(&bytes);
    let reserved = Pause::install(&f.hooks, HookPoint::Reserved, 1);
    let p = f.provider.clone();
    let g = grant.clone();
    let start = tokio::spawn(async move { p.start_upload(&g, None).await.map(drop) });
    reserved.reached(1).await;

    // Record removal holds the grant id lock.
    f.clock.set(t(T0 + GRANT_LIFETIME + 300));
    let removal = Pause::install(&f.hooks, HookPoint::RemovalLocked, 1);
    let p = f.provider.clone();
    let sweep = tokio::spawn(async move { p.sweep().await });
    removal.reached(1).await;
    // The staging step waits for that lock.
    reserved.release(1);
    lock_waiters(&f.pool, 1).await;
    removal.release(1);

    assert_eq!(join(sweep).await.unwrap().records_removed, 1);
    // The reservation check fails, so no file is created.
    assert_eq!(refusal(join(start).await), Refusal::ReservationLost);
    assert_eq!(f.record_state(&grant).await, None);
    nothing_left(&f).await;
}

#[sqlx::test(migrations = false)]
async fn a_removal_that_waits_for_staging_deletes_the_new_file(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(46, 3000);
    let grant = f.grant(&bytes);
    // The staging step holds the grant id lock and found its record.
    let staging = Pause::install(&f.hooks, HookPoint::StagingLocked, 1);
    let p = f.provider.clone();
    let g = grant.clone();
    let start = tokio::spawn(async move { p.start_upload(&g, None).await });
    staging.reached(1).await;

    // Record removal waits for that lock.
    f.clock.set(t(T0 + GRANT_LIFETIME + 300));
    let p = f.provider.clone();
    let sweep = tokio::spawn(async move { p.sweep().await });
    lock_waiters(&f.pool, 1).await;
    staging.release(1);

    // The file exists before the removal goes on, so the removal lists a
    // generation whose file it then deletes.
    let mut upload = join(start).await.unwrap();
    let report = join(sweep).await.unwrap();
    assert_eq!(report.records_removed, 1);
    assert_eq!(report.generations_deleted, 1);
    nothing_left(&f).await;
    // The upload's file is gone with its record.
    upload.write(&bytes).await.unwrap();
    assert_eq!(refusal(upload.finish().await), Refusal::ReservationLost);
    nothing_left(&f).await;
}
