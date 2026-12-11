//! Serving objects, section 11, at points only hooks reach.

use sqlx::PgPool;
use ws_protocol::ContentId;

use super::common::*;
use super::{Hooked, Pause};
use crate::hooks::HookPoint;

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
