//! Step 2 of section 10.3 decides whether an object is already attached
//! under the content id lock, by the attached generation's file. A file
//! that goes away or is cut short after every check before step 2, and
//! before step 2 takes the lock, never makes the step keep a dead
//! generation and discard the verified replacement.

use std::path::PathBuf;
use std::time::Duration;

use sqlx::PgPool;
use ws_protocol::ContentId;

use super::common::*;
use super::{Hooked, crash_at, is_crash, on_first};
use crate::GenerationId;
use crate::hooks::HookPoint;

/// Every operation of these tests ends well within this.
const LIMIT: Duration = Duration::from_secs(20);

/// The generation attached to `id`, if any.
async fn attached(f: &Hooked, id: ContentId) -> Option<GenerationId> {
    let bytes: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT generation FROM storage.objects WHERE content_id = $1")
            .bind(id.to_bytes().to_vec())
            .fetch_optional(&f.pool)
            .await
            .unwrap()
            .flatten();
    bytes.map(|b| GenerationId::from_slice(&b).unwrap())
}

/// Stores `bytes`, and returns the content id, the attached generation
/// and the path of its file.
async fn stored(f: &Hooked, bytes: &[u8]) -> (ContentId, GenerationId, PathBuf) {
    let id = f.put(bytes).await;
    let generation = attached(f, id).await.unwrap();
    let path = f.dir.path().join("objects").join(generation.to_text());
    assert!(path.exists());
    (id, generation, path)
}

enum Loss {
    Removed,
    Truncated,
}

impl Loss {
    fn apply(&self, path: &PathBuf) {
        match self {
            Self::Removed => std::fs::remove_file(path).unwrap(),
            Self::Truncated => {
                let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
                let len = file.metadata().unwrap().len();
                file.set_len(len - 1).unwrap();
            }
        }
    }
}

/// A second upload of stored bytes. The old file is lost after the upload
/// verified its own copy and before step 2 locks the object. Step 2 must
/// attach the new copy and report it attached.
async fn replaced_after_the_checks(pool: PgPool, loss: Loss) {
    let f = Hooked::new(pool).await;
    let bytes = object(41, 3000);
    let (id, old, path) = stored(&f, &bytes).await;
    on_first(&f.hooks, HookPoint::Attaching, move || loss.apply(&path));
    let receipt = tokio::time::timeout(LIMIT, f.upload(&f.grant(&bytes), &bytes))
        .await
        .expect("the upload ended")
        .unwrap();
    assert!(receipt.attached, "the replacement was not attached");
    let new = attached(&f, id).await.unwrap();
    assert_ne!(new, old);
    assert_eq!(f.read(id).await.unwrap(), bytes);
    // The dead generation is listed or already deleted, never attached.
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.objects WHERE generation IS NOT NULL")
            .await,
        1
    );
}

#[sqlx::test(migrations = false)]
async fn a_file_removed_before_step_two_is_replaced(pool: PgPool) {
    replaced_after_the_checks(pool, Loss::Removed).await;
}

#[sqlx::test(migrations = false)]
async fn a_file_cut_short_before_step_two_is_replaced(pool: PgPool) {
    replaced_after_the_checks(pool, Loss::Truncated).await;
}

/// The same through restart recovery: an upload of stored bytes stops
/// after step 1, and the old file is lost after recovery verified the
/// staged copy and before its step 2 locks the object.
#[sqlx::test(migrations = false)]
async fn recovery_replaces_a_file_lost_before_its_step_two(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    let bytes = object(42, 3000);
    let (id, old, path) = stored(&f, &bytes).await;
    crash_at(&f.hooks, HookPoint::Completed);
    assert!(is_crash(&f.upload(&f.grant(&bytes), &bytes).await));
    f.hooks.clear(HookPoint::Completed);
    on_first(&f.hooks, HookPoint::Attaching, move || {
        Loss::Removed.apply(&path);
    });
    // The fixture's own recovery keeps the hooks.
    let report = tokio::time::timeout(LIMIT, f.f.restart_and_recover())
        .await
        .expect("recovery ended");
    assert_eq!(report.records_attached, 1);
    let new = attached(&f, id).await.unwrap();
    assert_ne!(new, old);
    assert_eq!(f.read(id).await.unwrap(), bytes);
}
