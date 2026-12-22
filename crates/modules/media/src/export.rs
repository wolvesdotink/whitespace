//! The media section of the account export: every manifest the hub
//! accepted for the account, by manifest id. The format is in the crate
//! README.

use serde_json::json;
use sqlx::PgConnection;
use ws_core::{AccountExport, AccountStanding, BlockCheck, ExportError, ExportFuture, ExportSink};
use ws_protocol::AccountId;

use crate::error::Failure;
use crate::store::{self, ExportRow};
use crate::text;

fn export_error(failure: Failure) -> ExportError {
    match failure {
        Failure::Database(e) => ExportError::Database(e),
        Failure::Internal(what) => ExportError::Internal(what),
        Failure::Refused { .. } | Failure::Storage(_) => {
            ExportError::Internal("a read of the export failed")
        }
    }
}

/// The kind and data of one manifest's record.
fn record(row: &ExportRow) -> (&'static str, serde_json::Value) {
    let mut data = json!({
        "manifest_id": row.manifest_id.to_text(),
        "signer_key_id": text::hex(row.signer_key_id.as_bytes()),
        "received_at": row.received_at,
        "expires_at": row.expires_at,
    });
    match (&row.envelope, row.deleted_at) {
        (Some(envelope), _) => {
            data["envelope"] = json!(text::base64(envelope));
            ("manifest", data)
        }
        (None, deleted_at) => {
            data["deleted_at"] = json!(deleted_at);
            ("deleted_manifest", data)
        }
    }
}

async fn write(
    conn: &mut PgConnection,
    account: &AccountId,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    let mut after = None;
    loop {
        let page = store::export_page(conn, account, after.as_ref())
            .await
            .map_err(export_error)?;
        for row in &page {
            let (kind, data) = record(row);
            sink.record(kind, &data).await?;
        }
        match page.last() {
            Some(last) if i64::try_from(page.len()).is_ok_and(|n| n == store::EXPORT_PAGE) => {
                after = Some(last.manifest_id);
            }
            _ => break,
        }
    }
    Ok(())
}

/// Writes every manifest of the account, by manifest id.
pub(crate) struct MediaExport;

impl AccountExport for MediaExport {
    fn section(&self) -> &'static str {
        "media"
    }

    fn export<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        _standing: &'a dyn AccountStanding,
        _blocks: Option<&'a dyn BlockCheck>,
        account: &'a AccountId,
        sink: &'a mut ExportSink,
    ) -> ExportFuture<'a> {
        Box::pin(write(conn, account, sink))
    }
}
