//! Times at the top of the `u64` range, sections 10.3, 10.4 and 13: the
//! sweep finds every finite time that has passed, the largest value means
//! no end only for a lease, and a grant that expires at the largest value
//! ends there.

// Every test here uses the filesystem backend, which is Unix only.
#![cfg(unix)]

use crate::common;

use std::collections::BTreeSet;

use common::*;
use sqlx::PgPool;
use ws_protocol::{ContentId, GrantId, UnixTime};
use ws_storage::rules::{is_live, record_removable};
use ws_storage::{PgStateStore, StateStore};

const MAX: u64 = u64::MAX;

/// Times around both edges of the range and the clock skew.
const TIMES: &[u64] = &[
    0,
    1,
    299,
    300,
    301,
    T0,
    MAX - 302,
    MAX - 301,
    MAX - 300,
    MAX - 299,
    MAX - 2,
    MAX - 1,
    MAX,
];

fn encode(secs: u64) -> i64 {
    i64::from_ne_bytes((secs ^ (1 << 63)).to_ne_bytes())
}

fn content_id(i: usize) -> ContentId {
    ContentId::of(&i.to_be_bytes())
}

fn grant_id(i: usize) -> GrantId {
    let mut bytes = [0u8; 16];
    bytes[8..].copy_from_slice(&(i as u64).to_be_bytes());
    GrantId::from_bytes(bytes)
}

#[sqlx::test(migrations = false)]
async fn candidate_scans_return_every_eligible_time(pool: PgPool) {
    let store = PgStateStore::new(pool.clone());
    store.migrate().await.unwrap();
    for (i, &secs) in TIMES.iter().enumerate() {
        sqlx::query("INSERT INTO storage.objects (content_id, retain_until) VALUES ($1, $2)")
            .bind(content_id(i).to_bytes().to_vec())
            .bind(encode(secs))
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO storage.grant_records \
             (grant_id, state, grant_expires_at, upload_id, generation) \
             VALUES ($1, 'reserved', $2, $3, $3)",
        )
        .bind(grant_id(i).as_bytes().to_vec())
        .bind(encode(secs))
        .bind(vec![i as u8; 16])
        .execute(&pool)
        .await
        .unwrap();
    }

    for &clock in TIMES {
        let clock = t(clock);
        let limit = TIMES.len() as u32 + 1;
        let objects: BTreeSet<ContentId> = store
            .deletion_candidates(clock, None, limit)
            .await
            .unwrap()
            .ended
            .into_iter()
            .collect();
        let expected: BTreeSet<ContentId> = (0..TIMES.len())
            .filter(|&i| !is_live(t(TIMES[i]), clock))
            .map(content_id)
            .collect();
        assert_eq!(objects, expected, "objects at clock {clock:?}");

        let records: BTreeSet<GrantId> = store
            .removable_records(clock, limit)
            .await
            .unwrap()
            .into_iter()
            .collect();
        let expected: BTreeSet<GrantId> = (0..TIMES.len())
            .filter(|&i| record_removable(t(TIMES[i]), clock))
            .map(grant_id)
            .collect();
        assert_eq!(records, expected, "records at clock {clock:?}");
    }
    // The cases the old bound missed: at the largest clock value, every
    // finite retain until has ended and every grant has expired, also the
    // grant that expires at the largest value.
    let at_max = store
        .deletion_candidates(UnixTime::NEVER, None, 100)
        .await
        .unwrap()
        .ended;
    assert!(at_max.contains(&content_id(TIMES.len() - 2)));
    assert!(!at_max.contains(&content_id(TIMES.len() - 1)));
    let at_max = store.removable_records(UnixTime::NEVER, 100).await.unwrap();
    assert_eq!(at_max.len(), TIMES.len());
}

#[sqlx::test(migrations = false)]
async fn the_sweep_ends_finite_times_at_the_largest_clock_value(pool: PgPool) {
    let f = Fixture::new(pool).await;
    // A lease without end and a finite retain until one second before it.
    let kept = ContentId::of(b"kept without end");
    let ended = ContentId::of(b"ends at the top");
    f.accept(&f.lease(&[kept], UnixTime::NEVER)).await.unwrap();
    f.accept(&f.lease(&[ended], t(MAX - 1))).await.unwrap();

    f.clock.set(UnixTime::NEVER);
    let report = f.provider.sweep().await.unwrap();
    assert_eq!(report.retain_untils_removed, 1);
    assert_eq!(f.retain_until(ended).await, None);
    assert_eq!(f.retain_until(kept).await, Some(MAX));
}

/// A grant that expires at the largest value, issued 100 seconds before.
fn grant_at_the_top(f: &Fixture, bytes: &[u8]) -> Vec<u8> {
    let mut spec = GrantSpec::new(f, bytes);
    spec.fields.issued_at = t(MAX - 100);
    spec.fields.expires_at = UnixTime::NEVER;
    f.grant_with(spec)
}

#[sqlx::test(migrations = false)]
async fn a_grant_that_expires_at_the_largest_value_ends_there(pool: PgPool) {
    let f = Fixture::new(pool).await;
    f.clock.set(t(MAX - 200));
    let first = object(1, 500);
    let first_id = f
        .upload(&grant_at_the_top(&f, &first), &first)
        .await
        .unwrap()
        .content_id;
    // The upload hold saturates below the no-end value, so it ends.
    assert_eq!(f.retain_until(first_id).await, Some(MAX - 1));

    // One second before the largest value, the grant is still valid.
    f.clock.set(t(MAX - 1));
    let second = object(2, 500);
    let second_id = f
        .upload(&grant_at_the_top(&f, &second), &second)
        .await
        .unwrap()
        .content_id;
    assert_eq!(f.read(first_id).await.unwrap(), first);
    assert_eq!(f.retain_until(second_id).await, Some(MAX - 1));

    // At the largest value it has expired, like any grant whose expires
    // at plus the skew, saturated, the clock has reached.
    f.clock.set(UnixTime::NEVER);
    let third = object(3, 500);
    assert_eq!(
        code(
            f.provider
                .start_upload(&grant_at_the_top(&f, &third), None)
                .await
        ),
        "expired"
    );
    // The objects of both uploads end, and both records go.
    let report = f.provider.sweep().await.unwrap();
    assert_eq!(report.objects_deleted, 2);
    assert_eq!(report.records_removed, 2);
    assert_eq!(code(f.read(first_id).await), "not_found");
    assert_eq!(
        f.files(),
        Files {
            objects: vec![],
            staging: vec![]
        }
    );
}
