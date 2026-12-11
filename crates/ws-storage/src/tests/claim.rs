//! One provider per backend: a provider claims its backend until its
//! last clone is gone, including the clones that tasks of its operations
//! hold after their callers went away.

use sqlx::PgPool;
use ws_protocol::ContentId;
use ws_storage::{HubKeys, PgStateStore, Provider, StorageBackend, StorageError};

use super::common::*;
use super::{Hooked, Pause};
use crate::hooks::HookPoint;

/// A provider without hooks on a clone of the fixture's backend, as a
/// second provider in the same process would build it.
fn second(f: &Hooked) -> Result<TestProvider, StorageError> {
    Provider::new(
        f.provider_id,
        f.backend.clone(),
        PgStateStore::new(f.pool.clone()),
        HubKeys::new(f.hub.verifying_key().clone()),
        f.clock.clone(),
    )
}

#[sqlx::test(migrations = false)]
async fn a_second_provider_is_refused_while_the_first_runs_an_upload(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    let bytes = object(33, 3000);
    let grant = f.grant(&bytes);
    let pause = Pause::install(&f.hooks, HookPoint::BytesVerified, 1);
    let p = f.provider.clone();
    let (g, b) = (grant.clone(), bytes.clone());
    let up = tokio::spawn(async move { upload(&p, &g, &b).await });
    pause.reached(1).await;

    // Its recovery would delete the reservation and the staged file of the
    // running upload. It does not start, on a clone of the backend or on a
    // clone of that clone.
    assert!(matches!(second(&f), Err(StorageError::BackendClaimed)));
    let clone = f.backend.clone().clone();
    assert!(matches!(clone.claim(), Err(StorageError::BackendClaimed)));

    // The upload goes on undisturbed.
    pause.release(1);
    join(up).await.unwrap();
    assert_eq!(f.read(ContentId::of(&bytes)).await.unwrap(), bytes);

    // Once the first provider is gone, a restart takes the backend.
    f.close_provider().await;
    let p = second(&f).unwrap();
    p.recover().await.unwrap();
    assert_eq!(read(&p, ContentId::of(&bytes), None).await.unwrap(), bytes);
}

#[sqlx::test(migrations = false)]
async fn a_task_of_a_dropped_provider_keeps_the_backend_until_it_ends(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    let bytes = object(34, 3000);
    let grant = f.grant(&bytes);
    // The staging step of an upload is held inside the task of
    // `start_upload`.
    let staging = Pause::install(&f.hooks, HookPoint::StagingLocked, 1);
    let p = f.take_provider();
    let (p2, g) = (p.clone(), grant.clone());
    let caller = tokio::spawn(async move { p2.start_upload(&g, None).await.map(drop) });
    staging.reached(1).await;

    // The caller goes away, and the test drops its last handle. Only the
    // task of the staging step still holds a clone of the provider.
    caller.abort();
    assert!(caller.await.unwrap_err().is_cancelled());
    let mut closed = Box::pin(p.close());
    assert!(
        tokio::time::timeout(std::time::Duration::ZERO, &mut closed)
            .await
            .is_err(),
        "the provider was gone while its task ran"
    );
    assert!(matches!(second(&f), Err(StorageError::BackendClaimed)));

    // The task ends: it stages, finds its caller gone and releases the
    // reservation. Then the provider is gone and a new one starts.
    staging.release(1);
    tokio::time::timeout(WAIT_LIMIT, closed)
        .await
        .expect("the provider stayed after its task ended");
    let p = second(&f).unwrap();
    assert_eq!(p.recover().await.unwrap().reservations_dropped, 0);
    assert_eq!(f.record_state(&grant).await, None);
    assert_eq!(
        f.files(),
        Files {
            objects: vec![],
            staging: vec![]
        }
    );
    upload(&p, &grant, &bytes).await.unwrap();
}
