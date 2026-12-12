//! The account export: one bundle with everything the hub holds about an
//! account, to which every module contributes a section.
//!
//! A module that keeps data about accounts implements [`AccountExport`]
//! and returns it from [`Module::account_export`](crate::Module). The
//! registry collects them in registration order, and [`write_bundle`]
//! writes the bundle: a header line, then each module's records, then an
//! end line. A later module plugs in by implementing the trait; no other
//! module changes.
//!
//! The bundle is JSON Lines: one JSON object per line, each ending in a
//! newline. The format is described in `crates/modules/identity/README.md`,
//! next to the route that serves it.
//!
//! # Memory and locks
//!
//! The bundle travels through a bounded channel: [`ExportSink::record`]
//! waits while the channel is full, so a slow reader slows the export down
//! instead of filling memory. A module reads its tables in pages of a
//! bounded size, never one query for all of an account's rows.
//!
//! The caller runs every section in one `REPEATABLE READ`, read-only
//! transaction, so the bundle shows the hub's records as of one moment.
//! Plain reads take no row locks and wait for no writer.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use axum::body::Bytes;
use serde::Serialize;
use serde_json::json;
use sqlx::PgConnection;
use tokio::sync::mpsc;
use ws_protocol::AccountId;

use crate::records::AccountStanding;

/// The future [`AccountExport::export`] returns.
pub type ExportFuture<'a> = Pin<Box<dyn Future<Output = Result<(), ExportError>> + Send + 'a>>;

/// The value of the header's `format` member.
pub const EXPORT_FORMAT: &str = "whitespace-account-export";

/// The bundle format version this crate writes.
pub const EXPORT_VERSION: u32 = 1;

/// Why an export stopped.
#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    /// The database failed.
    #[error("database: {0}")]
    Database(#[from] sqlx::Error),
    /// A record could not be encoded, or the module's records are
    /// inconsistent.
    #[error("{0}")]
    Internal(&'static str),
    /// The reader went away. Nothing more can be delivered.
    #[error("the reader closed the export")]
    Closed,
}

impl From<crate::LookupError> for ExportError {
    fn from(error: crate::LookupError) -> Self {
        match error {
            crate::LookupError::Database(e) => Self::Database(e),
            crate::LookupError::Internal(m) => Self::Internal(m),
        }
    }
}

/// One module's part of the account export.
pub trait AccountExport: Send + Sync + 'static {
    /// The section name, which is the module's name.
    fn section(&self) -> &'static str;

    /// Writes every record the module keeps about `account` to `sink`, on
    /// the caller's connection, inside the caller's read-only transaction.
    ///
    /// Read in pages of a bounded size. Leave out what the module keeps
    /// about other accounts, except where it is part of this account's
    /// data, such as whom the account follows. Where it is, leave out the
    /// other accounts that `standing` reports deleted: their data goes
    /// with them, also before the module's deletion handler has run.
    fn export<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        standing: &'a dyn AccountStanding,
        account: &'a AccountId,
        sink: &'a mut ExportSink,
    ) -> ExportFuture<'a>;
}

/// Where a section writes its records: one JSON line each, into a bounded
/// channel.
#[derive(Debug)]
pub struct ExportSink {
    lines: mpsc::Sender<Bytes>,
    section: &'static str,
    records: u64,
}

impl ExportSink {
    /// A sink whose channel holds at most `capacity` lines, and the
    /// receiving end. `capacity` must be at least 1.
    pub fn channel(capacity: usize) -> (Self, mpsc::Receiver<Bytes>) {
        let (lines, receiver) = mpsc::channel(capacity.max(1));
        (
            Self {
                lines,
                section: "",
                records: 0,
            },
            receiver,
        )
    }

    /// Writes one record of the current section: `{"type": "record",
    /// "section": ..., "kind": ..., "data": ...}`.
    ///
    /// # Errors
    ///
    /// [`ExportError::Internal`] if `data` cannot be encoded,
    /// [`ExportError::Closed`] if the reader went away.
    pub async fn record<T: Serialize + ?Sized>(
        &mut self,
        kind: &str,
        data: &T,
    ) -> Result<(), ExportError> {
        let data =
            serde_json::to_value(data).map_err(|_| ExportError::Internal("unencodable record"))?;
        let line = json!({
            "type": "record",
            "section": self.section,
            "kind": kind,
            "data": data,
        });
        self.send(&line).await?;
        self.records = self.records.saturating_add(1);
        Ok(())
    }

    /// How many records the sink has written.
    pub fn records(&self) -> u64 {
        self.records
    }

    async fn send(&mut self, value: &serde_json::Value) -> Result<(), ExportError> {
        let mut line =
            serde_json::to_vec(value).map_err(|_| ExportError::Internal("unencodable line"))?;
        line.push(b'\n');
        self.lines
            .send(Bytes::from(line))
            .await
            .map_err(|_| ExportError::Closed)
    }
}

/// What the header line says besides the format and the sections.
#[derive(Debug, Clone)]
pub struct ExportHeader {
    /// The exported account, as 32 lowercase hex digits.
    pub account: String,
    /// The hub's audience: the key id of its hub root key, as 64 lowercase
    /// hex digits.
    pub hub: String,
    /// When the export started, by the hub clock, in seconds since the
    /// Unix epoch.
    pub exported_at: u64,
}

/// Writes the whole bundle for `account` to `sink`: the header line, the
/// records of each section in the order of `exports`, and the end line,
/// which carries the number of records. A bundle without its end line is
/// incomplete.
///
/// Each section gets `standing`, to leave out other accounts that were
/// deleted, see [`AccountExport::export`].
///
/// Run it inside one read-only transaction at `REPEATABLE READ`, so every
/// section reads the same snapshot.
///
/// # Errors
///
/// The first error of a section, after which nothing more is written.
pub async fn write_bundle(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    exports: &[Arc<dyn AccountExport>],
    account: &AccountId,
    header: &ExportHeader,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    let sections: Vec<&str> = exports.iter().map(|e| e.section()).collect();
    sink.send(&json!({
        "type": "header",
        "format": EXPORT_FORMAT,
        "version": EXPORT_VERSION,
        "account": header.account,
        "hub": header.hub,
        "exported_at": header.exported_at,
        "sections": sections,
    }))
    .await?;
    for export in exports {
        sink.section = export.section();
        export.export(&mut *conn, standing, account, sink).await?;
    }
    let records = sink.records;
    sink.send(&json!({ "type": "end", "records": records }))
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn records_are_json_lines_and_counted() -> Result<(), ExportError> {
        let (mut sink, mut lines) = ExportSink::channel(4);
        sink.section = "profiles";
        sink.record("profile", &json!({"handle": "a"})).await?;
        assert_eq!(sink.records(), 1);
        let line = lines.recv().await.ok_or(ExportError::Closed)?;
        assert_eq!(line.last(), Some(&b'\n'));
        assert_eq!(line.iter().filter(|&&b| b == b'\n').count(), 1);
        let value: serde_json::Value =
            serde_json::from_slice(&line).map_err(|_| ExportError::Internal("not json"))?;
        assert_eq!(
            value,
            json!({"type": "record", "section": "profiles", "kind": "profile", "data": {"handle": "a"}})
        );
        drop(lines);
        assert!(matches!(
            sink.record("profile", &1).await,
            Err(ExportError::Closed)
        ));
        assert_eq!(sink.records(), 1);
        Ok(())
    }
}
