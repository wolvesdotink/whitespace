//! [`HttpDelistSource`]: the delist endpoint of a hub over HTTP.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use tokio::time::Instant;
use ws_fetch::HubClient;
use ws_protocol::ProviderId;
use ws_protocol::limits::MAX_ENVELOPE_LEN;

use crate::poller::{DelistSource, FetchError};

/// Asks a hub for delist pages, one connection per request: over HTTPS, or
/// over plain HTTP to a loopback address ([`HubClient`]).
///
/// No security property rests on the transport: every page carries the
/// hub grant key's signature, and the poller treats every other answer as
/// a failed poll.
pub struct HttpDelistSource {
    hub: HubClient,
    timeout: Duration,
}

impl HttpDelistSource {
    /// A source for the hub at `base`, such as `https://hub.example` or
    /// `http://127.0.0.1:8080/api`, giving each request `timeout`.
    ///
    /// # Errors
    ///
    /// [`crate::ConfigError`] if [`HubClient::new`] refuses `base`, or if
    /// the system holds no certificate root for an `https` one.
    pub fn new(base: &str, timeout: Duration) -> Result<Self, crate::ConfigError> {
        let hub = HubClient::new(base).map_err(|error| {
            crate::ConfigError(match error {
                ws_fetch::FetchError::NoRoots => "the system holds no certificate root",
                ws_fetch::FetchError::TlsSetup => "TLS cannot be set up",
                _ => "the hub base is neither https nor http to a loopback address",
            })
        })?;
        Ok(Self { hub, timeout })
    }

    async fn page(&self, provider: ProviderId, after: u64) -> Result<Vec<u8>, FetchError> {
        let path = format!(
            "/storage/v1/providers/{}/delistings?after={after}",
            hex(provider.as_bytes())
        );
        let now = Instant::now();
        let deadline = now.checked_add(self.timeout).unwrap_or(now);
        let answer = self.hub.get(&path, MAX_ENVELOPE_LEN, deadline).await;
        let answer = answer.map_err(|error| match error {
            ws_fetch::FetchError::TooLarge(_) => FetchError::TooLarge,
            error => FetchError::Transport(error.to_string()),
        })?;
        if answer.status != 200 {
            return Err(FetchError::Status {
                status: answer.status,
                retry_after: answer.retry_after,
            });
        }
        Ok(answer.body.to_vec())
    }
}

impl DelistSource for HttpDelistSource {
    fn fetch(
        &self,
        provider: ProviderId,
        after: u64,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, FetchError>> + Send + '_>> {
        Box::pin(self.page(provider, after))
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(
        String::with_capacity(bytes.len().saturating_mul(2)),
        |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        },
    )
}
