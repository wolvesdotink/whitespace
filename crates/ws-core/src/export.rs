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
//! The bundle travels through a bounded channel in chunks of a bounded
//! size, which the route seals one by one (section 10.9 of
//! `docs/protocol/identity.md`): [`ExportSink::record`] waits while the
//! channel is full, so a slow reader slows the export down instead of
//! filling memory. Only the last chunk of a bundle that was written to its
//! end carries [`ExportChunk::last`], so a reader can tell a complete
//! bundle from one that stopped. A module reads its tables in pages of a
//! bounded size, never one query for all of an account's rows.
//!
//! # Signing
//!
//! [`ExportHeaderSigner`] is how the route gets the export header signed
//! with a hub key, without knowing where the key comes from. The binary
//! that builds the app state provides it.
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
use ws_protocol::identity::{ExportHeader, SignedExportHeader};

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

/// One piece of the bundle, as [`ExportSink`] sends it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportChunk {
    /// The bytes: whole lines or parts of lines, at most the chunk length
    /// the sink was made with.
    pub bytes: Bytes,
    /// Whether this is the last chunk of a bundle written to its end. A
    /// reader that sees the channel close without such a chunk got an
    /// incomplete bundle.
    pub last: bool,
}

/// Where a section writes its records: one JSON line each, gathered into
/// chunks of a bounded length and sent into a bounded channel.
#[derive(Debug)]
pub struct ExportSink {
    chunks: mpsc::Sender<ExportChunk>,
    chunk_len: usize,
    buffer: Vec<u8>,
    section: &'static str,
    records: u64,
}

impl ExportSink {
    /// A sink whose channel holds at most `capacity` chunks of at most
    /// `chunk_len` bytes each, and the receiving end. Both are at least 1.
    pub fn channel(capacity: usize, chunk_len: usize) -> (Self, mpsc::Receiver<ExportChunk>) {
        let (chunks, receiver) = mpsc::channel(capacity.max(1));
        (
            Self {
                chunks,
                chunk_len: chunk_len.max(1),
                buffer: Vec::new(),
                section: "",
                records: 0,
            },
            receiver,
        )
    }

    /// A future that completes once the receiving end is gone, for a
    /// writer that must stop at once when nobody reads any more, also while
    /// it waits for something other than the channel.
    pub fn closed(&self) -> impl Future<Output = ()> + Send + 'static {
        let chunks = self.chunks.clone();
        async move { chunks.closed().await }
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
        self.line(&line).await?;
        self.records = self.records.saturating_add(1);
        Ok(())
    }

    /// How many records the sink has written.
    pub fn records(&self) -> u64 {
        self.records
    }

    /// Adds one line and sends every full chunk.
    async fn line(&mut self, value: &serde_json::Value) -> Result<(), ExportError> {
        serde_json::to_writer(&mut self.buffer, value)
            .map_err(|_| ExportError::Internal("unencodable line"))?;
        self.buffer.push(b'\n');
        while self.buffer.len() >= self.chunk_len {
            let rest = self.buffer.split_off(self.chunk_len);
            let full = std::mem::replace(&mut self.buffer, rest);
            self.send(full, false).await?;
        }
        Ok(())
    }

    /// Sends what is left as the last chunk, which may be empty.
    async fn finish(&mut self) -> Result<(), ExportError> {
        let rest = std::mem::take(&mut self.buffer);
        self.send(rest, true).await
    }

    async fn send(&mut self, bytes: Vec<u8>, last: bool) -> Result<(), ExportError> {
        self.chunks
            .send(ExportChunk {
                bytes: Bytes::from(bytes),
                last,
            })
            .await
            .map_err(|_| ExportError::Closed)
    }
}

/// Signs the header of a sealed export with a hub key that the device can
/// authenticate without TLS, and names the hub key certificates that let it
/// do so. Section 10.9 of `docs/protocol/identity.md`: the key is the hub
/// directory key.
///
/// The binary that builds the app state implements it, so the source of
/// the key can change without touching the identity module.
pub trait ExportHeaderSigner: Send + Sync + 'static {
    /// Signs `header`.
    ///
    /// # Errors
    ///
    /// The protocol error of signing, such as
    /// [`Error::Signing`](ws_protocol::Error::Signing) if the random source
    /// fails.
    fn sign(&self, header: &ExportHeader) -> Result<SignedExportHeader, ws_protocol::Error>;

    /// The hub key certificate envelopes of the signing key, structure type
    /// 48, which the export carries so the device can add them to its
    /// keyring.
    fn certificates(&self) -> Vec<Vec<u8>>;
}

/// What the header line of the bundle says besides the format and the
/// sections.
#[derive(Debug, Clone)]
pub struct BundleHeader {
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
/// which carries the number of records, in the chunk marked last. A bundle
/// without its end line, or whose channel closed without a last chunk, is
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
    header: &BundleHeader,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    let sections: Vec<&str> = exports.iter().map(|e| e.section()).collect();
    sink.line(&json!({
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
    sink.line(&json!({ "type": "end", "records": records }))
        .await?;
    sink.finish().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn records_are_json_lines_in_bounded_chunks_and_counted() -> Result<(), ExportError> {
        let (mut sink, mut chunks) = ExportSink::channel(16, 10);
        sink.section = "profiles";
        sink.record("profile", &json!({"handle": "a"})).await?;
        assert_eq!(sink.records(), 1);
        sink.finish().await?;
        let mut bytes = Vec::new();
        let mut lasts = Vec::new();
        while let Ok(chunk) = chunks.try_recv() {
            assert!(chunk.bytes.len() <= 10);
            bytes.extend_from_slice(&chunk.bytes);
            lasts.push(chunk.last);
        }
        assert_eq!(lasts.last(), Some(&true));
        assert!(lasts[..lasts.len() - 1].iter().all(|last| !last));
        assert_eq!(bytes.last(), Some(&b'\n'));
        assert_eq!(bytes.iter().filter(|&&b| b == b'\n').count(), 1);
        let value: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|_| ExportError::Internal("not json"))?;
        assert_eq!(
            value,
            json!({"type": "record", "section": "profiles", "kind": "profile", "data": {"handle": "a"}})
        );
        drop(chunks);
        sink.closed().await;
        assert!(matches!(
            sink.record("profile", &"long enough to fill a chunk").await,
            Err(ExportError::Closed)
        ));
        Ok(())
    }
}
