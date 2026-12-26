//! Property tests over random sequences of operations against the real
//! stores.
//!
//! - No read ever returns bytes whose BLAKE3 content id differs from the
//!   id they are served under, or a range that differs from those bytes.
//! - No lease and no upload moves a retain until earlier.

// Every test here uses the filesystem backend, which is Unix only.
#![cfg(unix)]

use crate::common;

use std::sync::atomic::{AtomicU8, Ordering};

use common::*;
use proptest::prelude::*;
use proptest::test_runner::{Config, TestCaseError, TestRunner};
use sqlx::PgPool;
use ws_protocol::{ContentId, UnixTime};
use ws_storage::{ByteRange, SystemClock};

#[derive(Debug, Clone)]
enum Op {
    /// Upload object `obj`, or other bytes of the same size under its grant.
    Upload {
        obj: usize,
        wrong_bytes: bool,
    },
    /// A lease for object `obj`, ending `ends_in` seconds from now, or never.
    Lease {
        obj: usize,
        ends_in: Option<u64>,
    },
    Advance(u64),
    GoBack(u64),
    Sweep,
    Read {
        obj: usize,
    },
    ReadRange {
        obj: usize,
        start: usize,
        len: usize,
    },
    Delist {
        obj: usize,
    },
    Restart,
}

fn op() -> impl Strategy<Value = Op> {
    let obj = 0usize..3;
    prop_oneof![
        4 => (obj.clone(), any::<bool>()).prop_map(|(obj, wrong_bytes)| Op::Upload { obj, wrong_bytes }),
        3 => (obj.clone(), proptest::option::weighted(0.8, 1u64..60_000)).prop_map(|(obj, ends_in)| Op::Lease { obj, ends_in }),
        3 => (0u64..30_000).prop_map(Op::Advance),
        1 => (0u64..30_000).prop_map(Op::GoBack),
        2 => Just(Op::Sweep),
        4 => obj.clone().prop_map(|obj| Op::Read { obj }),
        2 => (obj.clone(), 0usize..3000, 1usize..3000).prop_map(|(obj, start, len)| Op::ReadRange { obj, start, len }),
        1 => obj.prop_map(|obj| Op::Delist { obj }),
        1 => Just(Op::Restart),
    ]
}

#[sqlx::test(migrations = false)]
async fn reads_match_their_content_id_and_retain_until_never_decreases(pool: PgPool) {
    let f = std::sync::Mutex::new(Fixture::new(pool).await);
    let runtime = tokio::runtime::Handle::current();
    // Each case gets objects no earlier case used.
    let generation = AtomicU8::new(0);
    tokio::task::spawn_blocking(move || {
        let mut runner = TestRunner::new(Config {
            cases: 16,
            failure_persistence: None,
            ..Config::default()
        });
        runner
            .run(&proptest::collection::vec(op(), 1..24), |ops| {
                let seed = generation.fetch_add(1, Ordering::SeqCst);
                runtime.block_on(run_case(&mut f.lock().unwrap(), seed, ops))
            })
            .unwrap();
    })
    .await
    .unwrap();
}

async fn run_case(f: &mut Fixture, seed: u8, ops: Vec<Op>) -> Result<(), TestCaseError> {
    let objects: Vec<Vec<u8>> = (0..3u8)
        .map(|i| {
            object(
                seed.wrapping_mul(7).wrapping_add(i * 50),
                1000 + 700 * usize::from(i),
            )
        })
        .collect();
    let ids: Vec<ContentId> = objects.iter().map(|b| ContentId::of(b)).collect();
    // Start each case with the system time at the provider clock.
    f.clock.set(t(f.stored_clock().await));
    let mut provider = f.restart().await;
    provider.recover().await.unwrap();

    for op in ops {
        let watched = match &op {
            Op::Upload { obj, .. } | Op::Lease { obj, .. } => Some(ids[*obj]),
            _ => None,
        };
        let before = match watched {
            Some(id) => f.retain_until(id).await,
            None => None,
        };
        match op {
            Op::Upload { obj, wrong_bytes } => {
                let grant = f.grant(&objects[obj]);
                let bytes = if wrong_bytes {
                    let mut other = objects[obj].clone();
                    other[0] ^= 0xff;
                    other
                } else {
                    objects[obj].clone()
                };
                let result = upload(&provider, &grant, &bytes).await;
                if wrong_bytes {
                    // Never accepted. Refused for the bytes, or earlier
                    // because the grant expired by the provider clock or
                    // the object is delisted.
                    let code = code(result);
                    prop_assert!(
                        ["hash_mismatch", "expired", "delisted"].contains(&code),
                        "{code}"
                    );
                }
            }
            Op::Lease { obj, ends_in } => {
                let now = f.clock.now();
                let until = ends_in.map_or(UnixTime::NEVER, |s| now.saturating_add(s));
                let _ = provider.accept_lease(&f.lease(&[ids[obj]], until)).await;
            }
            Op::Advance(secs) => f.clock.advance(secs),
            Op::GoBack(secs) => {
                let now = f.clock.now().as_secs();
                f.clock.set(t(now.saturating_sub(secs)));
            }
            Op::Sweep => {
                provider.sweep().await.unwrap();
            }
            Op::Read { obj } => {
                if let Ok(bytes) = read(&provider, ids[obj], None).await {
                    prop_assert_eq!(ContentId::of(&bytes), ids[obj]);
                }
            }
            Op::ReadRange { obj, start, len } => {
                let range = ByteRange {
                    start: start as u64,
                    end: (start + len) as u64,
                };
                if let Ok(bytes) = read(&provider, ids[obj], Some(range)).await {
                    prop_assert_eq!(&bytes[..], &objects[obj][start..start + len]);
                }
            }
            Op::Delist { obj } => provider.delist(ids[obj]).await.unwrap(),
            Op::Restart => {
                // The fixture closes its provider, which waits for this
                // clone too.
                drop(provider);
                provider = f.restart().await;
                provider.recover().await.unwrap();
            }
        }
        if let (Some(id), Some(before)) = (watched, before) {
            let after = f.retain_until(id).await;
            prop_assert!(
                after.is_some_and(|after| after >= before),
                "{before} then {after:?}"
            );
        }
    }
    // Whatever happened, every object still served is exactly its bytes.
    for (id, bytes) in ids.iter().zip(&objects) {
        if let Ok(read_back) = read(&provider, *id, None).await {
            prop_assert_eq!(&read_back, bytes);
        }
    }
    Ok(())
}
