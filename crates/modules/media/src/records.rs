//! [`ManifestRecords`] for other modules: the receipts of the manifests
//! the hub accepted.

use sqlx::PgConnection;
use ws_core::{LookupError, LookupFuture, ManifestReceipt, ManifestRecords};
use ws_protocol::ContentId;

use crate::error::Failure;
use crate::store;

/// The media module's [`ManifestRecords`]. The binary puts it into the
/// [`ws_core::AppState`] with
/// [`with_manifest_records`](ws_core::AppState::with_manifest_records).
///
/// [`lock_manifest`](ManifestRecords::lock_manifest) takes the advisory
/// lock of the manifest id shared: a registration and a deletion take it
/// exclusively, a renewal shared. The store's module docs give the order
/// of every lock.
#[derive(Debug, Clone, Copy, Default)]
pub struct MediaRecords;

fn lookup(failure: Failure) -> LookupError {
    match failure {
        Failure::Database(err) => LookupError::Database(err),
        Failure::Internal(what) => LookupError::Internal(what),
        Failure::Refused { .. } | Failure::Storage(_) => {
            LookupError::Internal("a manifest lookup was refused")
        }
    }
}

impl ManifestRecords for MediaRecords {
    fn lock_manifest<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<ManifestReceipt>> {
        Box::pin(async move { store::lock_receipt(conn, manifest_id).await.map_err(lookup) })
    }

    fn manifest<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<ManifestReceipt>> {
        Box::pin(async move { store::receipt(conn, manifest_id).await.map_err(lookup) })
    }
}
