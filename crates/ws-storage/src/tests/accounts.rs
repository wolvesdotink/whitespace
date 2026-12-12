//! The account lock of the reservation step: two reservations of one
//! account in two processes are ordered, so a limit holds across them.

use sqlx::PgPool;
use ws_protocol::{AccountId, GrantId};

use super::common::*;
use super::{Hooked, Pause};
use crate::hooks::HookPoint;
use crate::{
    AccountLimits, GenerationId, PgStateStore, Reservation, ReserveOutcome, StateStore, UploadId,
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
        .account_usage(AccountId::from_bytes([1; 16]))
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
    // 1000 bytes under a limit of 1500 counts the account's usage and
    // stops after reading it.
    let read = Pause::install(&f.hooks, HookPoint::UsageRead, 1);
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
    // meanwhile. Its 1000 bytes count either as pending or as stored,
    // whatever moment the count saw.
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
