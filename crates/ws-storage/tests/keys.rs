//! Retired hub grant keys, section 12: a retired key signs grants and
//! leases until its cut-offs by the provider clock, and no longer.

// Every test here uses the filesystem backend, which is Unix only.
#![cfg(unix)]

use crate::common;

use common::*;
use sqlx::PgPool;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::{ContentId, ObjectState, UnixTime};
use ws_storage::{Cutoffs, HubKeys};

/// The cut-off of the retired key for grants.
const GRANTS_UNTIL: u64 = T0 + 600;
/// The cut-off of the retired key for leases.
const LEASES_UNTIL: u64 = T0 + 900;
/// The cut-off of the retired key for delist pages.
const DELIST_PAGES_UNTIL: u64 = T0 + 300;

/// A provider whose current key is new and for which the fixture's hub
/// key, which signs every grant and lease of the fixture, is retired.
async fn rotated(f: &mut Fixture) -> TestProvider {
    let current = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let keys = HubKeys::new(current.verifying_key().clone())
        .with_retired(
            f.hub.verifying_key().clone(),
            t(T0),
            Cutoffs {
                grants: t(GRANTS_UNTIL),
                leases: t(LEASES_UNTIL),
                delist_pages: t(DELIST_PAGES_UNTIL),
            },
        )
        .unwrap();
    f.with_keys(keys).await
}

#[sqlx::test(migrations = false)]
async fn a_retired_key_signs_grants_until_its_cut_off(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let p = rotated(&mut f).await;
    // The grants are issued well before, so only the key decides.
    for (now, expected) in [
        (GRANTS_UNTIL - 1, None),
        (GRANTS_UNTIL, Some("wrong_signer")),
        (GRANTS_UNTIL + 1, Some("wrong_signer")),
    ] {
        f.clock.set(t(T0));
        let bytes = object((now % 251) as u8, 300);
        let grant = f.grant(&bytes);
        f.clock.set(t(now));
        let result = upload(&p, &grant, &bytes).await;
        match expected {
            None => assert!(result.is_ok(), "at {now}: {result:?}"),
            Some(c) => {
                assert_eq!(code(result), c, "at {now}");
                assert_eq!(f.record_state(&grant).await, None);
            }
        }
    }
}

#[sqlx::test(migrations = false)]
async fn a_retired_key_signs_leases_until_its_cut_off(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let p = rotated(&mut f).await;
    for (now, expected) in [
        (LEASES_UNTIL - 1, None),
        (LEASES_UNTIL, Some("wrong_signer")),
        (LEASES_UNTIL + 1, Some("wrong_signer")),
    ] {
        let id = ContentId::of(&now.to_be_bytes());
        f.clock.set(t(now));
        let lease = f.lease(&[id], UnixTime::NEVER);
        let result = p.accept_lease(&lease).await;
        match expected {
            None => {
                assert_eq!(states(&result.unwrap()), vec![ObjectState::Absent]);
                assert_eq!(f.retain_until(id).await, Some(u64::MAX));
            }
            Some(c) => {
                assert_eq!(code(result), c, "at {now}");
                assert_eq!(f.retain_until(id).await, None);
            }
        }
    }
}

/// A provider whose operator gave no cut-off at all for the fixture's hub
/// key, retired at `T0`.
async fn rotated_without_cut_offs(f: &mut Fixture) -> TestProvider {
    let current = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let keys = HubKeys::new(current.verifying_key().clone())
        .with_retired(
            f.hub.verifying_key().clone(),
            t(T0),
            Cutoffs {
                grants: UnixTime::NEVER,
                leases: UnixTime::NEVER,
                delist_pages: UnixTime::NEVER,
            },
        )
        .unwrap();
    f.with_keys(keys).await
}

#[sqlx::test(migrations = false)]
async fn a_grant_of_a_retired_key_is_refused_at_the_bound_whatever_was_configured(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let p = rotated_without_cut_offs(&mut f).await;
    // The grants are issued just before, by the retired key after its
    // retirement, so each passes its own time checks and only the bound
    // of section 12 decides.
    for (now, expected) in [(T0 + 3899, None), (T0 + 3900, Some("wrong_signer"))] {
        f.clock.set(t(now - 10));
        let bytes = object((now % 251) as u8, 300);
        let grant = f.grant(&bytes);
        f.clock.set(t(now));
        let result = upload(&p, &grant, &bytes).await;
        match expected {
            None => assert!(result.is_ok(), "at {now}: {result:?}"),
            Some(c) => {
                assert_eq!(code(result), c, "at {now}");
                assert_eq!(f.record_state(&grant).await, None);
            }
        }
    }
}

#[sqlx::test(migrations = false)]
async fn a_lease_of_a_retired_key_is_refused_at_the_bound_whatever_was_configured(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let p = rotated_without_cut_offs(&mut f).await;
    for (now, expected) in [(T0 + 3899, None), (T0 + 3900, Some("wrong_signer"))] {
        let id = ContentId::of(&now.to_be_bytes());
        f.clock.set(t(now));
        let lease = f.lease(&[id], UnixTime::NEVER);
        let result = p.accept_lease(&lease).await;
        match expected {
            None => assert_eq!(states(&result.unwrap()), vec![ObjectState::Absent]),
            Some(c) => {
                assert_eq!(code(result), c, "at {now}");
                assert_eq!(f.retain_until(id).await, None);
            }
        }
    }
}
