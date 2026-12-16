//! Accepting leases, section 10.4, at points only hooks reach.

use sqlx::PgPool;
use ws_protocol::{ContentId, ObjectState, UnixTime};

use super::common::*;
use super::{Hooked, on_first};
use crate::hooks::HookPoint;

#[sqlx::test(migrations = false)]
async fn checks_three_and_four_run_again_under_the_locks(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let id = ContentId::of(b"not held");
    let lease = f.lease(&[id], t(T0 + 1000));
    // The lease verifies at T0. Before its atomic step reads the clock,
    // the system time passes the retain until plus the skew.
    let clock = f.clock.clone();
    on_first(&f.hooks, HookPoint::LeaseLocked, move || {
        clock.set(t(T0 + 1300))
    });
    assert_eq!(code(f.provider.accept_lease(&lease).await), "expired");
    // Nothing changed, not even the retain until it would have created.
    assert_eq!(f.retain_until(id).await, None);
    // The refusal acted on a clock reading, which is stored.
    assert_eq!(f.stored_clock().await, T0 + 1300);
}

#[sqlx::test(migrations = false)]
async fn the_delivery_window_is_checked_again_under_the_locks(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let id = f.put(&object(6, 100)).await;
    let lease = f.lease(&[id], UnixTime::NEVER);
    let clock = f.clock.clone();
    on_first(&f.hooks, HookPoint::LeaseLocked, move || {
        clock.set(t(T0 + 3900))
    });
    assert_eq!(code(f.provider.accept_lease(&lease).await), "expired");
    assert_eq!(f.retain_until(id).await, Some(T0 + 21_600));
}

/// A conditional lease returns the decision its atomic step committed.
/// The file goes away after that step commits and before the lease
/// returns: the lease still reports every object present, and the hub's
/// holds match what it reports. The next lease and the next download find
/// the loss.
#[sqlx::test(migrations = false)]
async fn a_conditional_lease_reports_its_committed_decision(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let id = f.put(&object(7, 100)).await;
    let path = f.dir.path().join("objects").join(&f.files().objects[0]);
    on_first(&f.hooks, HookPoint::LeaseApplied, move || {
        std::fs::remove_file(&path).unwrap();
    });
    let lease = f.lease(&[id], t(T0 + 86_400));
    match f.provider.accept_lease_if_present(&lease).await.unwrap() {
        crate::Conditional::Applied(ack) => {
            assert_eq!(states(&ack), vec![ObjectState::Present]);
        }
        other @ crate::Conditional::NotApplied { .. } => panic!("not applied: {other:?}"),
    }
    assert_eq!(f.retain_until(id).await, Some(T0 + 86_400));
    f.hooks.clear(HookPoint::LeaseApplied);
    assert_eq!(
        f.accept(&f.lease(&[id], t(T0 + 86_400))).await.unwrap(),
        vec![ObjectState::Absent]
    );
    assert!(f.read(id).await.is_err());
}

/// An ordinary lease still checks the files after its atomic step: a file
/// cut short after the step commits is detached and reported absent.
#[sqlx::test(migrations = false)]
async fn an_ordinary_lease_reports_a_file_cut_short_after_its_step(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let id = f.put(&object(8, 100)).await;
    let path = f.dir.path().join("objects").join(&f.files().objects[0]);
    on_first(&f.hooks, HookPoint::LeaseApplied, move || {
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_len(99).unwrap();
    });
    assert_eq!(
        f.accept(&f.lease(&[id], t(T0 + 86_400))).await.unwrap(),
        vec![ObjectState::Absent]
    );
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.objects WHERE generation IS NOT NULL")
            .await,
        0
    );
}
