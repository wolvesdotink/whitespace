//! The media section of the account export: the account's storage node, the
//! pictures of its page and those it set for other pages, every manifest the
//! hub accepted for the account, by manifest id, and the attachments of its
//! private messages and their backups that the hub keeps. The format is in
//! the crate README.

use serde_json::json;
use sqlx::PgConnection;
use ws_core::{AccountExport, AccountStanding, BlockCheck, ExportError, ExportFuture, ExportSink};
use ws_protocol::AccountId;

use crate::error::Failure;
use crate::store::{self, ExportRow, attachments, backups, nodes, pictures};
use crate::text;

fn export_error(failure: Failure) -> ExportError {
    match failure {
        Failure::Database(e) => ExportError::Database(e),
        Failure::Internal(what) => ExportError::Internal(what),
        Failure::Refused { .. }
        | Failure::Problem(_)
        | Failure::SignInRequired
        | Failure::Storage(_) => ExportError::Internal("a read of the export failed"),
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

/// The record of an account that connected a node or tried to.
async fn node(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<serde_json::Value>, Failure> {
    let Some((connected_at, attempts, since)) = nodes::attempts(conn, account).await? else {
        return Ok(None);
    };
    let node = nodes::connected(conn, account).await?;
    Ok(Some(json!({
        "provider_id": node.as_ref().map(|node| text::hex(node.provider.as_bytes())),
        "base_url": node.as_ref().map(|node| &node.base_url),
        "last_connected_at": connected_at,
        "attempts": attempts,
        "attempts_since": since,
    })))
}

async fn write(
    conn: &mut PgConnection,
    account: &AccountId,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    if let Some(data) = node(conn, account).await.map_err(export_error)? {
        sink.record("node", &data).await?;
    }
    let pictures = pictures::export(conn, account)
        .await
        .map_err(export_error)?;
    for (page, picture, set_at, ended, removed_by) in pictures {
        let removed = !sink.told_among(conn, removed_by).await?.is_empty();
        // It stays only for a case that they do not know of, or for a moment.
        if ended && !removed {
            continue;
        }
        let data = json!({
            "page": text::hex(&page),
            "content_id": text::hex(&picture),
            "set_at": set_at,
            "ended": ended,
            "removed": removed,
        });
        sink.record("picture", &data).await?;
    }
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
    let mut after = Vec::new();
    while let Some((device, written_at, sealed)) =
        backups::export_next(conn, account, &after).await?
    {
        let data = json!({
            "device_key_id": text::hex(&device),
            "written_at": written_at,
            "index": text::base64(&sealed),
        });
        sink.record("backup", &data).await?;
        after = device;
    }
    let mut after = Vec::new();
    loop {
        let page = attachments::export_page(conn, account, &after).await?;
        for (object, group, size, granted_at, kept_until, ended_at) in &page {
            let id = text::content_id_from_db(object).map_err(export_error)?;
            let mut data = json!({
                "content_id": id.to_text(),
                "size": size,
                "granted_at": granted_at,
                "kept_until": kept_until,
                "ended_at": ended_at,
            });
            let kind = match group {
                Some(group) => {
                    data["group_id"] = text::hex(group).into();
                    "attachment"
                }
                None => "backup_part",
            };
            sink.record(kind, &data).await?;
        }
        match page.last() {
            Some((last, ..))
                if i64::try_from(page.len()).is_ok_and(|n| n == store::EXPORT_PAGE) =>
            {
                after.clone_from(last);
            }
            _ => return Ok(()),
        }
    }
}

/// Writes the account's node, its pictures in the order it set them, then its
/// manifests by manifest id, then the backups of its messages by device, then
/// its attachments and the parts of the backups by content id.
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
