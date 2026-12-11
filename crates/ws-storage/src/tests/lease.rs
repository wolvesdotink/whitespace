//! Accepting leases, section 10.4, at points only hooks reach.

use sqlx::PgPool;
use ws_protocol::{ContentId, UnixTime};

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
