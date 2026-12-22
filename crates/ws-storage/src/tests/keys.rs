//! Retired hub grant keys, section 12: the atomic step that accepts a
//! grant or a lease checks the key again, under its locks and at its own
//! clock reading, with what the key source says at that moment.

use std::sync::{Arc, Mutex};

use sqlx::PgPool;
use ws_crypto::{SignatureAlgorithm, SigningKey, VerifyingKey};
use ws_protocol::{ContentId, KeyId, StructureType, UnixTime};
use ws_storage::{Cutoffs, FsBackend, HubKeys, KeySource, PgStateStore, Provider};

use super::common::*;
use super::{Hooked, on_first};
use crate::hooks::HookPoint;

const CUT_OFF: u64 = T0 + 600;

/// A provider for which the fixture's hub key is retired, with the same
/// cut-off for grants and leases.
async fn rotated(f: &mut Hooked) -> TestProvider {
    let current = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let keys = HubKeys::new(current.verifying_key().clone())
        .with_retired(
            f.hub.verifying_key().clone(),
            t(T0),
            Cutoffs {
                grants: t(CUT_OFF),
                leases: t(CUT_OFF),
                delist_pages: t(CUT_OFF),
            },
        )
        .unwrap();
    f.with_keys(keys).await
}

#[sqlx::test(migrations = false)]
async fn a_grant_that_waits_across_its_key_cut_off_is_refused(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    let p = rotated(&mut f).await;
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
    let mut f = Hooked::new(pool).await;
    let p = rotated(&mut f).await;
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

/// A key source whose keys a test replaces while requests wait, as a key
/// directory that learns of a rotation would.
#[derive(Clone)]
struct RotatingKeys(Arc<Mutex<HubKeys>>);

impl RotatingKeys {
    fn rotate(&self, keys: HubKeys) {
        *self.0.lock().unwrap() = keys;
    }
}

impl KeySource for RotatingKeys {
    fn hub_grant_key(
        &self,
        signer: &KeyId,
        structure: StructureType,
        now: UnixTime,
    ) -> Option<VerifyingKey> {
        self.0.lock().unwrap().hub_grant_key(signer, structure, now)
    }
}

/// A provider with the fixture's hooks whose key source starts with the
/// fixture's hub key as the current key.
async fn rotating(
    f: &mut Hooked,
) -> (
    Provider<FsBackend, PgStateStore, RotatingKeys, ws_storage::ManualClock>,
    RotatingKeys,
) {
    f.close_provider().await;
    let keys = RotatingKeys(Arc::new(Mutex::new(HubKeys::new(
        f.hub.verifying_key().clone(),
    ))));
    let p = Provider::with_hooks(
        f.provider_id,
        f.backend.clone(),
        PgStateStore::new(f.pool.clone()).with_hooks(f.hooks.clone()),
        keys.clone(),
        f.clock.clone(),
        f.hooks.clone(),
    )
    .unwrap();
    p.recover().await.unwrap();
    (p, keys)
}

/// Keys after a rotation away from the fixture's hub key, which stays
/// retired until `until` for grants and leases.
fn rotated_keys(f: &Hooked, until: u64) -> HubKeys {
    let current = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    HubKeys::new(current.verifying_key().clone())
        .with_retired(
            f.hub.verifying_key().clone(),
            // Retired 900 seconds before, so no bound of section 12 lies
            // before `until`.
            t(until - 900),
            Cutoffs {
                grants: t(until),
                leases: t(until),
                delist_pages: t(until),
            },
        )
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn a_grant_whose_key_is_retired_while_it_waits_is_refused(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    let (p, keys) = rotating(&mut f).await;
    let bytes = object(2, 300);
    let grant = f.grant(&bytes);
    // The grant verifies with the current key. Before step 4 reads the
    // clock under the grant id lock, the key source learns that the key
    // was rotated and that its cut-off for grants is now.
    let retired = rotated_keys(&f, T0);
    on_first(&f.hooks, HookPoint::ReserveLocked, move || {
        keys.rotate(retired.clone())
    });
    assert_eq!(code(p.start_upload(&grant, None).await), "wrong_signer");
    assert_eq!(f.record_state(&grant).await, None);
}

#[sqlx::test(migrations = false)]
async fn a_grant_whose_key_is_retired_with_time_left_is_accepted(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    let (p, keys) = rotating(&mut f).await;
    let bytes = object(3, 300);
    let grant = f.grant(&bytes);
    let retired = rotated_keys(&f, T0 + 600);
    on_first(&f.hooks, HookPoint::ReserveLocked, move || {
        keys.rotate(retired.clone())
    });
    let mut upload = p.start_upload(&grant, None).await.unwrap();
    upload.write(&bytes).await.unwrap();
    upload.finish().await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn a_lease_whose_key_is_retired_while_it_waits_is_refused(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    let (p, keys) = rotating(&mut f).await;
    let id = ContentId::of(b"rotated while it waits");
    let lease = f.lease(&[id], UnixTime::NEVER);
    let retired = rotated_keys(&f, T0);
    on_first(&f.hooks, HookPoint::LeaseLocked, move || {
        keys.rotate(retired.clone())
    });
    assert_eq!(code(p.accept_lease(&lease).await), "wrong_signer");
    assert_eq!(f.retain_until(id).await, None);
}
