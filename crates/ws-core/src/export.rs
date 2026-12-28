//! The account export: one bundle to which every module that keeps data
//! about accounts contributes a section. The account export combines the
//! records listed in each participating module's export inventory.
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
//! with the hub directory key, without depending on the module that holds
//! it. The directory module implements it with the key it loaded and
//! checked at start, and the binary puts it into the app state.
//!
//! The caller runs every section in one `REPEATABLE READ`, read-only
//! transaction, so the bundle shows the hub's records as of one moment.
//! Plain reads take no row locks. They can still wait on conflicting table
//! locks.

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

use crate::records::{AccountStanding, BlockCheck, ContentCases, LookupError};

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
            // The lookups of an export section, the account standing and
            // the follow graph, sign nothing and have no work limit.
            crate::LookupError::HubKeyUnusable(_) => {
                Self::Internal("a lookup of an export section found a hub key unusable")
            }
            crate::LookupError::Busy => Self::Internal("a lookup of an export section was busy"),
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
    ///
    /// The export tells the account no more than the module's routes do:
    /// what a route leaves out because of a block, the section leaves out
    /// through `blocks`, which is `None` where the app has no block check.
    fn export<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        standing: &'a dyn AccountStanding,
        blocks: Option<&'a dyn BlockCheck>,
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
pub struct ExportSink {
    cases: Option<Arc<dyn ContentCases>>,
    chunks: mpsc::Sender<ExportChunk>,
    chunk_len: usize,
    buffer: Vec<u8>,
    section: &'static str,
    records: u64,
}

impl std::fmt::Debug for ExportSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExportSink")
            .field("section", &self.section)
            .field("records", &self.records)
            .finish_non_exhaustive()
    }
}

impl ExportSink {
    /// A sink whose channel holds at most `capacity` chunks of at most
    /// `chunk_len` bytes each, and the receiving end. Both are at least 1.
    pub fn channel(capacity: usize, chunk_len: usize) -> (Self, mpsc::Receiver<ExportChunk>) {
        let (chunks, receiver) = mpsc::channel(capacity.max(1));
        (
            Self {
                cases: None,
                chunks,
                chunk_len: chunk_len.max(1),
                buffer: Vec::new(),
                section: "",
                records: 0,
            },
            receiver,
        )
    }

    /// The sink with who answers [`told`](Self::told).
    #[must_use]
    pub fn with_cases(mut self, cases: Option<Arc<dyn ContentCases>>) -> Self {
        self.cases = cases;
        self
    }

    /// Whether the bundle may name the case `case_id`, which withholds content of
    /// its account ([`ContentCases::told`]). Not in an app without cases. A
    /// section asks before it writes that a decision removed something.
    ///
    /// # Errors
    ///
    /// Why the lookup failed.
    pub async fn told(
        &self,
        conn: &mut PgConnection,
        case_id: [u8; 16],
    ) -> Result<bool, LookupError> {
        match &self.cases {
            Some(cases) => cases.told(conn, case_id).await,
            None => Ok(false),
        }
    }

    /// Those of `cases` that the bundle may name, see [`told`](Self::told).
    ///
    /// # Errors
    ///
    /// As [`told`](Self::told), and for an id that is not 16 bytes.
    pub async fn told_among(
        &self,
        conn: &mut PgConnection,
        cases: Vec<Vec<u8>>,
    ) -> Result<Vec<Vec<u8>>, LookupError> {
        crate::records::told_among(self.cases.as_deref(), conn, cases).await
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
        while let Some(tail) = self.buffer.get(self.chunk_len..) {
            let rest = tail.to_vec();
            self.buffer.truncate(self.chunk_len);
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
/// The directory module implements it with the directory key and the
/// certificates it checked at start, so the identity module signs with
/// the same key as the directory's answers without depending on that
/// module. The route calls, for each export and in this order,
/// [`check_configuration`](Self::check_configuration) in the export's own
/// transaction before it takes the account's locks,
/// [`check_usable`](Self::check_usable) at the hub clock reading the
/// header carries, and then [`sign`](Self::sign).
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

    /// Checks that the key and its certificates may sign an export header
    /// dated `at`, the hub clock reading of the export, with
    /// [`check_export_signer`](ws_protocol::identity::check_export_signer).
    /// The route calls it for each export before it answers.
    ///
    /// # Errors
    ///
    /// [`Error::WrongSigner`](ws_protocol::Error::WrongSigner) if the key is
    /// not usable at `at`.
    fn check_usable(&self, at: ws_protocol::UnixTime) -> Result<(), ws_protocol::Error>;

    /// Checks, in the caller's transaction on `conn`, that this process's
    /// hub key configuration is the active one, as
    /// [`HubDirectory::check_configuration`](crate::HubDirectory::check_configuration)
    /// does for the other uses of the directory key, and holds the
    /// configuration row shared until the caller's transaction ends. Call
    /// it before any lock of an account or a device key, and before the
    /// transaction becomes read-only.
    ///
    /// # Errors
    ///
    /// [`LookupError::HubKeyUnusable`](crate::LookupError::HubKeyUnusable)
    /// when another configuration is active, or none was activated, and
    /// [`LookupError::Database`](crate::LookupError::Database) when the
    /// database fails, a serialization failure of the caller's snapshot
    /// included.
    fn check_configuration<'a>(&'a self, conn: &'a mut PgConnection)
    -> crate::LookupFuture<'a, ()>;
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
/// deleted, and `blocks`, to leave out what a block hides from the account,
/// see [`AccountExport::export`].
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
    blocks: Option<&dyn BlockCheck>,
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
        export
            .export(&mut *conn, standing, blocks, account, sink)
            .await?;
    }
    let records = sink.records;
    sink.line(&json!({ "type": "end", "records": records }))
        .await?;
    sink.finish().await
}

/// What [`check_bundle`] found in a complete bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleSummary {
    /// The header line, parsed.
    pub header: serde_json::Value,
    /// How many record lines the bundle holds.
    pub records: u64,
}

/// Why a bundle is not complete.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum BundleError {
    /// The last line has no final newline: the bundle was cut.
    #[error("the bundle ends inside a line")]
    PartialLine,
    /// A line is not a JSON object with a known `type`, or the first line is
    /// not a header of this format and version.
    #[error("a line of the bundle is not what the format allows")]
    Malformed,
    /// The bundle has no end line: the export stopped early.
    #[error("the bundle has no end line")]
    MissingEnd,
    /// The end line counts another number of records than the bundle holds.
    #[error("the end line counts {counted} records, the bundle holds {held}")]
    WrongCount {
        /// The count of the end line.
        counted: u64,
        /// The record lines the bundle holds.
        held: u64,
    },
    /// Lines follow the end line.
    #[error("lines follow the end line")]
    AfterEnd,
}

/// Checks that `bundle`, the plaintext of an opened export, is complete: a
/// header line of this format and version, record lines, and an end line
/// whose count matches, each line ended by a newline, and nothing after the
/// end line. A device runs it after it opened the sealed export, before it
/// trusts that it holds every record.
///
/// # Errors
///
/// The first [`BundleError`] found, in the order of the lines.
pub fn check_bundle(bundle: &[u8]) -> Result<BundleSummary, BundleError> {
    if bundle.last().is_some_and(|&b| b != b'\n') {
        return Err(BundleError::PartialLine);
    }
    let mut lines = bundle
        .strip_suffix(b"\n")
        .map(|body| body.split(|&b| b == b'\n'))
        .into_iter()
        .flatten();
    let parse = |line: &[u8]| -> Result<serde_json::Value, BundleError> {
        let value: serde_json::Value =
            serde_json::from_slice(line).map_err(|_| BundleError::Malformed)?;
        if value.is_object() {
            Ok(value)
        } else {
            Err(BundleError::Malformed)
        }
    };
    let header = parse(lines.next().ok_or(BundleError::MissingEnd)?)?;
    if header.get("type").and_then(serde_json::Value::as_str) != Some("header")
        || header.get("format").and_then(serde_json::Value::as_str) != Some(EXPORT_FORMAT)
        || header.get("version").and_then(serde_json::Value::as_u64)
            != Some(u64::from(EXPORT_VERSION))
    {
        return Err(BundleError::Malformed);
    }
    let mut held = 0u64;
    for line in lines.by_ref() {
        let value = parse(line)?;
        match value.get("type").and_then(serde_json::Value::as_str) {
            Some("record") => held = held.saturating_add(1),
            Some("end") => {
                let counted = value
                    .get("records")
                    .and_then(serde_json::Value::as_u64)
                    .ok_or(BundleError::Malformed)?;
                if lines.next().is_some() {
                    return Err(BundleError::AfterEnd);
                }
                if counted != held {
                    return Err(BundleError::WrongCount { counted, held });
                }
                return Ok(BundleSummary {
                    header,
                    records: held,
                });
            }
            _ => return Err(BundleError::Malformed),
        }
    }
    Err(BundleError::MissingEnd)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundle(records: u64, counted: u64) -> Vec<u8> {
        let mut text = format!(
            "{}\n",
            json!({"type": "header", "format": EXPORT_FORMAT, "version": EXPORT_VERSION})
        );
        for i in 0..records {
            text.push_str(&format!(
                "{}\n",
                json!({"type": "record", "section": "s", "kind": "k", "data": {"i": i}})
            ));
        }
        text.push_str(&format!("{}\n", json!({"type": "end", "records": counted})));
        text.into_bytes()
    }

    #[test]
    fn a_complete_bundle_passes() {
        let summary = check_bundle(&bundle(3, 3));
        assert_eq!(summary.map(|s| s.records), Ok(3));
        assert_eq!(check_bundle(&bundle(0, 0)).map(|s| s.records), Ok(0));
    }

    #[test]
    fn an_incomplete_bundle_is_refused() {
        let full = bundle(3, 3);
        // Missing end: cut after the last record line.
        let end_at = full[..full.len() - 1]
            .iter()
            .rposition(|&b| b == b'\n')
            .map_or(0, |i| i + 1);
        assert_eq!(check_bundle(&full[..end_at]), Err(BundleError::MissingEnd));
        assert_eq!(check_bundle(b""), Err(BundleError::MissingEnd));
        // Partial line.
        assert_eq!(
            check_bundle(&full[..full.len() - 3]),
            Err(BundleError::PartialLine)
        );
        // Wrong count.
        assert_eq!(
            check_bundle(&bundle(3, 2)),
            Err(BundleError::WrongCount {
                counted: 2,
                held: 3
            })
        );
        // Lines after the end.
        let mut after = full.clone();
        after.extend_from_slice(&full);
        assert_eq!(check_bundle(&after), Err(BundleError::AfterEnd));
        // Not this format.
        assert_eq!(
            check_bundle(b"{\"type\":\"record\"}\n"),
            Err(BundleError::Malformed)
        );
    }

    #[tokio::test]
    async fn records_are_json_lines_in_bounded_chunks_and_counted() -> Result<(), ExportError> {
        let (mut sink, mut chunks) = ExportSink::channel(16, 10);
        sink.section = "profiles";
        sink.record("profile", &json!({"handle": "a"})).await?;
        assert_eq!(sink.records(), 1);
        sink.finish().await?;
        let mut bytes = Vec::new();
        let mut lasts = Vec::new();
        let mut sizes = Vec::new();
        while let Ok(chunk) = chunks.try_recv() {
            sizes.push(chunk.bytes.len());
            bytes.extend_from_slice(&chunk.bytes);
            lasts.push(chunk.last);
        }
        // Every chunk but the last is full.
        let (last_size, full) = sizes
            .split_last()
            .ok_or(ExportError::Internal("no chunk"))?;
        assert!(full.iter().all(|&size| size == 10), "{sizes:?}");
        assert!(*last_size <= 10);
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
