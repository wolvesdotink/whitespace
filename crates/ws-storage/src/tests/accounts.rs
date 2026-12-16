//! The account lock of the reservation step: two reservations of one
//! account in two processes are ordered, so a limit holds across them.

use sqlx::PgPool;
use ws_protocol::{AccountId, ContentId, GrantId};

use super::common::*;
use super::{Hooked, Pause, crash_at, is_crash};
use crate::hooks::HookPoint;
use crate::{
    AccountLimits, AccountUsage, GenerationId, PgStateStore, Reservation, ReserveOutcome,
    StateStore, UploadId,
};

/// A reservation under a grant id whose lock key is `grant`: the grant id
/// locks of two reservations differ, so only the account lock can order
/// them. (Sixteen equal bytes would fold to the same key for every value.)
fn reservation(grant: u8, limits: AccountLimits) -> Reservation {
    let mut id = [0; 16];
    id[0] = grant;
    Reservation {
        grant_id: GrantId::from_bytes(id),
        upload_id: UploadId::random().unwrap(),
        generation: GenerationId::random().unwrap(),
        grant_expires_at: t(T0 + GRANT_LIFETIME),
        account: AccountId::from_bytes([1; 16]),
        content_id: ContentId::of(&[grant]),
        size: 10,
        limits,
    }
}

#[sqlx::test(migrations = false)]
async fn a_second_reservation_of_the_account_waits_and_counts_the_first(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let limits = AccountLimits {
        max_uploads: Some(1),
        max_bytes: None,
    };
    // Two stores on one database stand for two processes.
    let first_store = PgStateStore::new(f.pool.clone()).with_hooks(f.hooks.clone());
    let second_store = PgStateStore::new(f.pool.clone());
    // The first reservation counts the account's uploads, finds none, and
    // stops before it commits.
    let counted = Pause::install(&f.hooks, HookPoint::ReserveLocked, 1);
    let (s, clock) = (first_store.clone(), f.clock.clone());
    let first = tokio::spawn(async move {
        s.reserve(&reservation(1, limits), &|_| true, &clock)
            .await
            .unwrap()
    });
    counted.reached(1).await;
    // The second one must wait for it. Without the account lock it would
    // count no upload either, and both would hold a reservation.
    let (s, clock) = (second_store.clone(), f.clock.clone());
    let second = tokio::spawn(async move {
        s.reserve(&reservation(2, limits), &|_| true, &clock)
            .await
            .unwrap()
    });
    lock_waiters(&f.pool, 1).await;
    counted.release(1);
    assert_eq!(join(first).await, ReserveOutcome::Reserved);
    assert_eq!(join(second).await, ReserveOutcome::Limited);
    let usage = second_store
        .account_usage(AccountId::from_bytes([1; 16]), &f.clock)
        .await
        .unwrap();
    assert_eq!(usage.uploads, 1);
}

#[sqlx::test(migrations = false)]
async fn an_upload_that_attaches_while_the_usage_is_counted_still_counts(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(1, 1000);
    let grant = f.grant_with(GrantSpec::new(&f, &bytes).account([1; 16]));
    let mut upload = f.provider.start_upload(&grant, Some(1000)).await.unwrap();
    upload.write(&bytes).await.unwrap();
    // The upload holds 1000 bytes as pending. A second reservation of
    // 1000 bytes under a limit of 1500 holds the account lock and stops
    // before it reads the clock. It reads the clock and counts the usage
    // in one locked step, so the upload cannot attach between two reads of
    // that count; it can only attach before the count or after the
    // reservation commits.
    let read = Pause::install(&f.hooks, HookPoint::ReserveLocked, 1);
    let limits = AccountLimits {
        max_uploads: None,
        max_bytes: Some(1500),
    };
    let mut second = reservation(2, limits);
    second.size = 1000;
    let (s, clock) = (f.provider.state().clone(), f.clock.clone());
    let second = tokio::spawn(async move { s.reserve(&second, &|_| true, &clock).await.unwrap() });
    read.reached(1).await;
    // The first upload attaches its object and clears its pending bytes
    // meanwhile. Its 1000 bytes count as stored when the count runs.
    upload.finish().await.unwrap();
    read.release(1);
    assert_eq!(join(second).await, ReserveOutcome::Limited);
    let usage = f
        .provider
        .account_usage(AccountId::from_bytes([1; 16]))
        .await
        .unwrap();
    assert_eq!((usage.stored_bytes, usage.pending_bytes), (1000, 0));
}

/// One clock reading decides the reservation. The system time passes the
/// end of the account's only hold while the reservation waits for its
/// locks, and goes back before the reservation reads the clock. The
/// reservation counts the hold at the reading it acts on, so it is
/// refused; a count at the earlier, later sample would admit 1000 bytes
/// over a limit of 1500 next to a hold of 1000 that is live at the stored
/// reading.
#[sqlx::test(migrations = false)]
async fn a_clock_that_goes_back_before_the_reading_cannot_split_the_reservation(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(1, 1000);
    let grant = f.grant_with(GrantSpec::new(&f, &bytes).account([1; 16]));
    f.upload(&grant, &bytes).await.unwrap();
    // The upload hold of the account ends 6 hours after T0.
    let end = T0 + 21_600;
    f.clock.set(t(end + 301));
    let locked = Pause::install(&f.hooks, HookPoint::ReserveLocked, 1);
    let limits = AccountLimits {
        max_uploads: None,
        max_bytes: Some(1500),
    };
    let mut second = reservation(2, limits);
    second.size = 1000;
    second.grant_expires_at = t(end + GRANT_LIFETIME);
    let (s, clock) = (f.provider.state().clone(), f.clock.clone());
    let second = tokio::spawn(async move { s.reserve(&second, &|_| true, &clock).await.unwrap() });
    locked.reached(1).await;
    f.clock.set(t(end));
    locked.release(1);
    assert_eq!(join(second).await, ReserveOutcome::Limited);
    let usage = f
        .provider
        .account_usage(AccountId::from_bytes([1; 16]))
        .await
        .unwrap();
    assert_eq!((usage.stored_bytes, usage.pending_bytes), (1000, 0));
}

#[sqlx::test(migrations = false)]
async fn rows_from_before_the_accounting_count_for_no_account(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    let account = [1; 16];
    let kept = object(1, 1000);
    let kept_grant = f.grant_with(GrantSpec::new(&f, &kept).account(account));
    f.upload(&kept_grant, &kept).await.unwrap();
    // An upload that completed step 1 and not step 2: a pending record.
    let pending = object(2, 2000);
    let pending_grant = f.grant_with(GrantSpec::new(&f, &pending).account(account));
    crash_at(&f.hooks, HookPoint::Completed);
    assert!(is_crash(&f.upload(&pending_grant, &pending).await));
    f.hooks.clear(HookPoint::Completed);

    // The database goes back to the schema before migration 3, as if both
    // rows came from a provider before it, and is upgraded again.
    f.close_provider().await;
    sqlx::raw_sql(
        "DROP TABLE storage.metering; \
         DROP TABLE storage.ended_accounts; DROP TABLE storage.revoked_grants; \
         DROP TABLE storage.provider_owner; DROP TABLE storage.account_holds; \
         DELETE FROM ws_core.schema_migrations \
             WHERE module = 'storage' AND version IN (4, 5, 6, 7, 8); \
         ALTER TABLE storage.grant_records DROP COLUMN account, DROP COLUMN upload_size, \
             DROP COLUMN upload_content_id; \
         ALTER TABLE storage.objects DROP COLUMN account; \
         DELETE FROM ws_core.schema_migrations WHERE module = 'storage' AND version = 3",
    )
    .execute(&f.pool)
    .await
    .unwrap();
    PgStateStore::new(f.pool.clone()).migrate().await.unwrap();
    let report = f.restart_and_recover().await;
    assert_eq!(report.records_attached, 1);

    // Both objects are served, and neither counts for the account: the
    // legacy rows name none, also after recovery attached the pending one.
    assert_eq!(f.read(ContentId::of(&kept)).await.unwrap(), kept);
    assert_eq!(f.read(ContentId::of(&pending)).await.unwrap(), pending);
    let usage = f
        .provider
        .account_usage(AccountId::from_bytes(account))
        .await
        .unwrap();
    assert_eq!(usage, AccountUsage::default());
    // A new upload of the account counts.
    let fresh = object(3, 500);
    f.upload(
        &f.grant_with(GrantSpec::new(&f, &fresh).account(account)),
        &fresh,
    )
    .await
    .unwrap();
    let usage = f
        .provider
        .account_usage(AccountId::from_bytes(account))
        .await
        .unwrap();
    assert_eq!(usage.stored_bytes, 500);
}

/// The stored form of a time, as the state store writes it.
fn stored_time(secs: u64) -> i64 {
    i64::from_ne_bytes((secs ^ (1 << 63)).to_ne_bytes())
}

/// A lease of another account that keeps `id` for two days, so the object
/// outlives the uploader's upload hold.
async fn keep_for_another_account(f: &Hooked, id: ContentId) {
    let lease = f.lease_for(
        [5; 16],
        f.now(),
        &[id],
        t(T0 + 2 * 86_400),
        f.provider_id,
        &f.hub,
    );
    f.provider.accept_lease(&lease).await.unwrap();
}

/// Holds that passed are removed by the sweep in batches, so the table
/// does not grow with every lease that ever ended. More content ids than
/// one batch holds need more than one batch.
#[sqlx::test(migrations = false)]
async fn the_sweep_removes_holds_that_passed_in_batches(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let count = crate::provider::BATCH as usize + 44;
    let ids: Vec<Vec<u8>> = (0..count)
        .map(|i| ContentId::of(&i.to_be_bytes()).to_bytes().to_vec())
        .collect();
    // Absent objects that a later lease keeps, each with one hold that
    // passed and, for the first, one that has not.
    sqlx::query(
        "INSERT INTO storage.objects (content_id, retain_until) \
         SELECT id, $2 FROM unnest($1::bytea[]) AS id",
    )
    .bind(&ids)
    .bind(stored_time(T0 + 86_400))
    .execute(&f.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO storage.account_holds (content_id, account, retain_until, size) \
         SELECT id, $2, $3, 10 FROM unnest($1::bytea[]) AS id",
    )
    .bind(&ids)
    .bind(vec![1u8; 16])
    .bind(stored_time(T0 + 100))
    .execute(&f.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO storage.account_holds (content_id, account, retain_until, size) \
         VALUES ($1, $2, $3, 10)",
    )
    .bind(&ids[0])
    .bind(vec![2u8; 16])
    .bind(stored_time(T0 + 86_400))
    .execute(&f.pool)
    .await
    .unwrap();

    // At the hold end plus the clock skew, every first hold has passed.
    f.clock.set(t(T0 + 100 + 300));
    let report = f.provider.sweep().await.unwrap();
    assert_eq!(report.holds_reclaimed, count as u64);
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.account_holds")
            .await,
        1
    );
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.objects").await,
        count as i64
    );
}

/// A lease that raises a hold after the sweep listed it as passed keeps
/// it: the removal takes the content id lock and checks the retain until
/// again.
#[sqlx::test(migrations = false)]
async fn a_hold_raised_after_the_sweep_listed_it_stays(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let id = f.put(&object(1, 100)).await;
    keep_for_another_account(&f, id).await;
    // The upload hold of the uploader passes at its end plus the skew.
    let hold_end = T0 + 21_600 + 300;
    f.clock.set(t(hold_end));
    let listed = Pause::install(&f.hooks, HookPoint::HoldsListed, 1);
    let p = f.provider.clone();
    let sweep = tokio::spawn(async move { p.sweep().await.unwrap() });
    listed.reached(1).await;
    // The same account leases the object again before the removal runs.
    // Its hold is one row, raised in place.
    let lease = f.lease(&[id], t(hold_end + 86_400));
    f.provider.accept_lease(&lease).await.unwrap();
    listed.release(1);
    let report = join(sweep).await;
    assert_eq!(report.holds_reclaimed, 0);
    let usage = f
        .provider
        .account_usage(AccountId::from_bytes([1; 16]))
        .await
        .unwrap();
    assert_eq!(usage.stored_bytes, 100);
}

/// A lease that waits for the content id lock while the removal holds it
/// raises the hold after the removal, so it records a new hold that the
/// account pays for.
#[sqlx::test(migrations = false)]
async fn a_lease_that_waits_for_the_removal_records_a_new_hold(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let id = f.put(&object(1, 100)).await;
    keep_for_another_account(&f, id).await;
    let hold_end = T0 + 21_600 + 300;
    f.clock.set(t(hold_end));
    let locked = Pause::install(&f.hooks, HookPoint::HoldsLocked, 1);
    let p = f.provider.clone();
    let sweep = tokio::spawn(async move { p.sweep().await.unwrap() });
    locked.reached(1).await;
    let lease = f.lease(&[id], t(hold_end + 86_400));
    let p = f.provider.clone();
    let accept = tokio::spawn(async move { p.accept_lease(&lease).await.unwrap() });
    lock_waiters(&f.pool, 1).await;
    locked.release(1);
    assert_eq!(join(sweep).await.holds_reclaimed, 1);
    join(accept).await;
    let usage = f
        .provider
        .account_usage(AccountId::from_bytes([1; 16]))
        .await
        .unwrap();
    assert_eq!(usage.stored_bytes, 100);
}

/// A full account whose reservation waits for the account lock while the
/// grant stops being valid: the provider clock passes the deadline, or
/// the signer's cutoff, between the envelope check and the locked reading.
/// The reservation refuses the grant as invalid, not as over the quota,
/// and stores the reading it refused on (section 10.3 step 4).
/// The signer may sign grants until `cutoff`.
async fn validity_before_quota(pool: PgPool, cutoff: u64, later: u64, expected: ReserveOutcome) {
    let f = Hooked::new(pool).await;
    let limits = AccountLimits {
        max_uploads: None,
        max_bytes: Some(15),
    };
    let store = f.provider.state().clone();
    // The account is full: a reservation of 10 bytes under a limit of 15.
    assert_eq!(
        store
            .reserve(&reservation(1, limits), &|_| true, &f.clock)
            .await
            .unwrap(),
        ReserveOutcome::Reserved
    );
    let locked = Pause::install(&f.hooks, HookPoint::AccountLocked, 1);
    let (s, clock) = (store.clone(), f.clock.clone());
    let second = tokio::spawn(async move {
        let eligible = move |now: ws_protocol::UnixTime| now < t(cutoff);
        s.reserve(&reservation(2, limits), &eligible, &clock)
            .await
            .unwrap()
    });
    locked.reached(1).await;
    f.clock.set(t(later));
    locked.release(1);
    let outcome = tokio::time::timeout(WAIT_LIMIT, join(second))
        .await
        .expect("the reservation ended");
    assert_eq!(outcome, expected);
    assert_eq!(f.stored_clock().await, later);
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.grant_records")
            .await,
        1
    );
}

#[sqlx::test(migrations = false)]
async fn a_signer_cutoff_passed_under_the_lock_is_refused_before_the_quota(pool: PgPool) {
    validity_before_quota(pool, T0 + 50, T0 + 100, ReserveOutcome::KeyRetired).await;
}

/// The signer check comes first, so this test keeps the signer eligible
/// past the deadline.
#[sqlx::test(migrations = false)]
async fn a_deadline_passed_under_the_lock_is_refused_before_the_quota(pool: PgPool) {
    let deadline = crate::rules::completion_deadline(t(T0 + GRANT_LIFETIME)).as_secs();
    validity_before_quota(
        pool,
        T0 + 10 * GRANT_LIFETIME,
        deadline,
        ReserveOutcome::Expired,
    )
    .await;
}
