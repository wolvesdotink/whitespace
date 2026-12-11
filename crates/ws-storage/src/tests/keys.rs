//! Retired hub grant keys, section 12: the atomic step that accepts a
//! grant or a lease checks the key's cut-off again, under its locks and at
//! its own clock reading.

use sqlx::PgPool;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::{ContentId, UnixTime};
use ws_storage::HubKeys;

use super::common::*;
use super::{Hooked, on_first};
use crate::hooks::HookPoint;

const CUT_OFF: u64 = T0 + 600;

/// A provider for which the fixture's hub key is retired, with the same
/// cut-off for grants and leases.
async fn rotated(f: &Hooked) -> TestProvider {
    let current = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    f.with_keys(HubKeys::new(current.verifying_key().clone()).with_retired(
        f.hub.verifying_key().clone(),
        t(CUT_OFF),
        t(CUT_OFF),
    ))
    .await
}

#[sqlx::test(migrations = false)]
async fn a_grant_that_waits_across_its_key_cut_off_is_refused(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let p = rotated(&f).await;
    let bytes = object(1, 300);
    let grant = f.grant(&bytes);
    f.clock.set(t(CUT_OFF - 1));
    // The grant verifies one second before the cut-off. Before step 4
    // reads the clock under the grant id lock, the clock reaches it.
    let clock = f.clock.clone();
    on_first(&f.hooks, HookPoint::ReserveLocked, move || {
        clock.set(t(CUT_OFF))
    });
    assert_eq!(code(p.start_upload(&grant, None).await), "wrong_signer");
    assert_eq!(f.record_state(&grant).await, None);
    assert_eq!(f.stored_clock().await, CUT_OFF);
}

#[sqlx::test(migrations = false)]
async fn a_lease_that_waits_across_its_key_cut_off_is_refused(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let p = rotated(&f).await;
    let id = ContentId::of(b"waits across the cut-off");
    f.clock.set(t(CUT_OFF - 1));
    let lease = f.lease(&[id], UnixTime::NEVER);
    let clock = f.clock.clone();
    on_first(&f.hooks, HookPoint::LeaseLocked, move || {
        clock.set(t(CUT_OFF))
    });
    assert_eq!(code(p.accept_lease(&lease).await), "wrong_signer");
    assert_eq!(f.retain_until(id).await, None);
    assert_eq!(f.stored_clock().await, CUT_OFF);
}
