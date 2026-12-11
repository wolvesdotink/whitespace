//! Serving objects, section 11, at points only hooks reach.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use sqlx::PgPool;
use ws_protocol::ContentId;

use super::common::*;
use super::{Hooked, Pause};
use crate::hooks::{HookAction, HookPoint};

#[sqlx::test(migrations = false)]
async fn staged_bytes_are_never_served(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(3, 100);
    let id = ContentId::of(&bytes);
    let mut upload = f
        .provider
        .start_upload(&f.grant(&bytes), None)
        .await
        .unwrap();
    upload.write(&bytes).await.unwrap();
    assert_eq!(code(f.read(id).await), "not_found");

    // Not after step 1 either: only step 2 attaches.
    let p = f.provider.clone();
    let pause = Pause::install(&f.hooks, HookPoint::Completed, 1);
    let finish = tokio::spawn(async move { upload.finish().await });
    pause.reached(1).await;
    assert_eq!(code(read(&p, id, None).await), "not_found");
    pause.release(1);
    join(finish).await.unwrap();
    assert_eq!(f.read(id).await.unwrap(), bytes);
}

#[sqlx::test(migrations = false)]
async fn a_download_never_combines_a_stale_stored_clock_with_a_clock_set_back(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(4, 100);
    let id = f.put(&bytes).await;
    // The object is live until the provider clock reaches this.
    let end = T0 + 21_600 + 300;
    f.clock.set(t(end - 10));
    // Between the download's two observations of the clock, another step
    // stores a reading at the end, and then the system time goes back.
    let fired = Arc::new(AtomicBool::new(false));
    let (pool, clock) = (f.pool.clone(), f.clock.clone());
    f.hooks.set(HookPoint::ClockSampled, move || {
        let first = !fired.swap(true, Ordering::SeqCst);
        let (pool, clock) = (pool.clone(), clock.clone());
        async move {
            if first {
                sqlx::query("UPDATE storage.provider_clock SET value = $1")
                    .bind(i64::from_ne_bytes((end ^ (1 << 63)).to_ne_bytes()))
                    .execute(&pool)
                    .await
                    .unwrap();
                clock.set(t(end - 100));
            }
            HookAction::Continue
        }
    });
    // The stored end is durable before the download reads the stored
    // value, so opening the object must not serve it. The per-chunk check
    // of a download would stop it later; this checks the open itself.
    assert_eq!(code(f.provider.open(id, None).await), "not_found");
    assert_eq!(f.stored_clock().await, end);
    assert_eq!(code(f.read(id).await), "not_found");
}
