//! [`Hetzner`]: reads which servers and volumes a Hetzner Cloud project
//! has, through `GET /v1/servers` and `GET /v1/volumes` of the Cloud API,
//! and answers them as [`Server`]s and [`Volume`]s; and asks the provider
//! to reboot one server gracefully, through
//! `POST /v1/servers/{id}/actions/reboot`, and answers the [`Action`]; and
//! reads such a reboot again by its action's id, through
//! `GET /v1/actions/{id}`, and answers the [`Reboot`]; and reads what one
//! server was busy with over a day, through `GET /v1/servers/{id}/metrics`,
//! and answers it as [`LoadHour`]s.
//!
//! # What leaves the service
//!
//! One `GET {base}/servers?sort=id:asc&page={n}&per_page=50` or
//! `GET {base}/volumes?sort=id:asc&page={n}&per_page=50` per page,
//! one `POST {base}/servers/{id}/actions/reboot` without a body, one
//! `GET {base}/actions/{id}`, or one `GET {base}/servers/{id}/metrics` with
//! `type=cpu,network`, the day's start and end and a step, on a new
//! connection, with the [`Token`] in the `Authorization` header and nothing
//! else of ours. The client follows no redirect, so the token reaches only
//! the host of the base it was built with. With an `https` base it speaks
//! TLS 1.3 only, checks the certificate against the system's roots, and
//! offers the hybrid key exchange X25519MLKEM768 first. The provider's
//! server picks the group.
//!
//! # What counts as an answer
//!
//! The answer is bytes from strangers. Only a `200` whose body of at most
//! [`MAX_PAGE_LEN`] bytes holds the fields [`Server`] has, with numbers in
//! range, counts as a page, and only a `201` of at most [`MAX_ACTION_LEN`]
//! bytes that names a reboot of the server asked for counts as an action,
//! and only a `200` of at most [`MAX_ACTION_LEN`] bytes that names the
//! action asked for counts as a read of it, and only a `200` of at most
//! [`MAX_METRICS_LEN`] bytes whose samples are numbers in range or gaps
//! counts as a load; unknown fields are ignored and
//! an unknown status becomes [`Status::Unrecognised`] or
//! [`ActionStatus::Unrecognised`]. Everything else is an [`Error`] from a closed
//! set, so nothing the provider wrote reaches an error or a log line. The
//! crate logs nothing.

// Bytes from strangers reach this crate. In code outside tests, no index,
// slice, arithmetic, cast or call in the lists of clippy.toml may panic or
// wrap: use get, checked_*, try_from and iterators. See docs/engineering.md,
// "Types that refuse wrong states".
#![cfg_attr(
    not(test),
    warn(
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::string_slice,
        clippy::disallowed_methods,
        clippy::disallowed_macros
    )
)]

mod metrics;
mod model;
mod wire;

use std::fmt;
use std::num::NonZeroU64;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Empty, Limited};
use hyper::header::{self, HeaderMap, HeaderValue};
use hyper::{Method, Request, Uri};
use hyper_util::rt::TokioIo;
use rustls::pki_types::ServerName;
use time::format_description::well_known::Rfc3339;
use time::{OffsetDateTime, UtcOffset};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;

pub use crate::model::{
    Action, ActionStatus, LoadHour, Location, Reboot, Server, ServerType, Status, Volume,
    VolumeStatus,
};
use crate::wire::{Paged, refusal};

/// The Cloud API that [`Hetzner::new`] asks.
pub const API: &str = "https://api.hetzner.cloud/v1";

/// The largest page body the client reads. The API reference's example of
/// one server, with every documented field, takes 2.8 KB; with prices for
/// six locations and a few labels a server stays under 8 KB, so a full page
/// of 50 servers, the most `per_page` allows, stays under 400 KB.
pub const MAX_PAGE_LEN: usize = 1024 * 1024;

/// The most pages the client asks for: 1000 servers, over a hundred times
/// the largest pools `infra/variables.tf` allows. A provider that answers
/// "next" past it gets [`Error::TooManyPages`].
pub const MAX_PAGES: u32 = 20;

/// The largest action body the client reads. The API reference's example
/// of an action with one resource takes 0.3 KB.
pub const MAX_ACTION_LEN: usize = 64 * 1024;

/// The longest code of a failed action the client hands on. The codes the
/// API reference names, such as `action_failed`, take under 30 bytes.
pub const MAX_CODE_LEN: usize = 64;

/// The largest metrics body the client reads. The five series of `cpu` and
/// `network` with 289 samples of some 40 bytes each take 60 KB, and with the
/// most samples the API gives, 500, twice that.
pub const MAX_METRICS_LEN: usize = 256 * 1024;

/// The hours [`Hetzner::load`] reads.
pub const LOAD_HOURS: u32 = 24;

/// The seconds between two samples the client asks for: 288 a day, below
/// the 500 the API allows, and twelve an hour.
const LOAD_STEP_SECS: u32 = 300;

/// Servers or volumes per page: the most the API allows (`per_page`, at most 50).
const PER_PAGE: u32 = 50;

/// The time limit on the TCP connection, and again on the TLS handshake.
/// Both take well under a second to a server in the same region.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The time limit on the whole call, every page included, or on the
/// reboot: an operator waits on a screen for the answer, and gets an error
/// instead.
const CALL_TIMEOUT: Duration = Duration::from_secs(30);

/// The API token of a Hetzner Cloud project. It never prints: its `Debug`
/// says `Token(<redacted>)`, and it has no `Display`.
pub struct Token(HeaderValue);

impl Token {
    /// The token `secret`, to send as a bearer token.
    ///
    /// # Errors
    ///
    /// [`SetupError::Token`] if `secret` is empty or holds a character an
    /// HTTP header cannot carry. The error does not hold the token.
    pub fn new(secret: &str) -> Result<Self, SetupError> {
        if secret.is_empty() {
            return Err(SetupError::Token);
        }
        let mut value =
            HeaderValue::try_from(format!("Bearer {secret}")).map_err(|_| SetupError::Token)?;
        // hyper's HPACK encoder would not index it; HTTP/1.1 sends it as is.
        value.set_sensitive(true);
        Ok(Self(value))
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(<redacted>)")
    }
}

/// A setting the client cannot use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SetupError {
    /// The base is not usable.
    #[error(
        "the base is not an https URL with a host and no user, query or fragment, \
         or an http URL to 127.0.0.1 or [::1]"
    )]
    Base,
    /// The token is empty or cannot go in a header.
    #[error("the token is empty or holds a character an HTTP header cannot carry")]
    Token,
    /// The system holds no certificate root the client can read.
    #[error("the system holds no certificate root that can be read")]
    NoRoots,
    /// TLS cannot be set up with the crypto provider.
    #[error("TLS 1.3 cannot be set up")]
    Tls,
}

/// Why the client has no list of servers, or no accepted action. Each is a
/// fixed sentence: no error holds a word of the provider's body or the
/// token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The provider refused the token (401).
    #[error("Hetzner refused the API token")]
    TokenRefused,
    /// The token may not do this (403): read servers, or, for a token
    /// that may only read, act on one.
    #[error("the API token may not do this")]
    Forbidden,
    /// An action or a read of the load names a server the provider does
    /// not have (404), or a read names an action it does not have (404) or
    /// one that is not a reboot of one server.
    #[error("Hetzner has no server or no reboot with this id")]
    NotFound,
    /// The provider takes no action on the server now (409, 412, 423): one
    /// already runs, or the server is protected or unavailable.
    #[error("Hetzner takes no action on the server now")]
    Busy,
    /// The project used up its requests (429).
    #[error("Hetzner's rate limit is reached")]
    RateLimited {
        /// When the provider says its limit is full again
        /// (`RateLimit-Reset`), if it named a time that can be read and
        /// that is at most an hour after the system clock's time.
        reset: Option<OffsetDateTime>,
    },
    /// The provider cannot be reached, broke off, or answered that it is
    /// down or in maintenance (5xx, or 403 with the code `maintenance`).
    #[error("Hetzner cannot be reached or is unavailable")]
    Unavailable,
    /// The connection or the whole call took too long.
    #[error("Hetzner did not answer in time")]
    TimedOut,
    /// The TLS handshake failed or the certificate was refused.
    #[error("no trusted connection to Hetzner could be set up")]
    Tls,
    /// A page is larger than [`MAX_PAGE_LEN`], or another answer than its
    /// bound.
    #[error("a page of Hetzner's answer is too large")]
    TooLarge,
    /// The provider answered "next" past [`MAX_PAGES`].
    #[error("Hetzner's answer has more pages than the client reads")]
    TooManyPages,
    /// The list changed between two pages: a page starts at or below the
    /// last id of the page before, or the count of servers differs from
    /// page to page or from the list. Reading again is the answer. Ids out
    /// of order within one page are [`Error::Malformed`]: one page is one
    /// read, and reading again does not help.
    #[error("the list changed while it was read")]
    Changed,
    /// The answer is not what the API documents, or holds a number out of
    /// range.
    #[error("Hetzner's answer is not what its API documents")]
    Malformed,
    /// Another status, a redirect included.
    #[error("Hetzner answered with the unexpected status {0}")]
    UnexpectedStatus(u16),
}

/// Reads the servers and volumes of one project and the load of a server,
/// reboots a server, and reads a reboot again.
pub struct Hetzner {
    /// The host to connect to, an IPv6 address without brackets.
    host: String,
    port: u16,
    /// The `Host` header: the base's authority.
    authority: String,
    /// The base's path, without a trailing slash.
    prefix: String,
    token: Token,
    /// `None` only for a loopback `http` base.
    tls: Option<(TlsConnector, ServerName<'static>)>,
}

impl Hetzner {
    /// A client for the Cloud API at [`API`].
    ///
    /// # Errors
    ///
    /// [`SetupError::NoRoots`] or [`SetupError::Tls`], as for
    /// [`Hetzner::with_base`].
    pub fn new(token: Token) -> Result<Self, SetupError> {
        Self::with_base(API, token)
    }

    /// A client for the API at `base`: an `https` URL, or an `http` URL to
    /// 127.0.0.1 or `[::1]`, for tests. The token travels in clear only
    /// where it never leaves the machine; a name such as `localhost` could
    /// resolve elsewhere, so it needs `https`.
    ///
    /// # Errors
    ///
    /// [`SetupError::Base`] if `base` is neither, or names a user, a query,
    /// a fragment or a port that cannot be read. For an `https` base,
    /// [`SetupError::NoRoots`] if the system holds no certificate root, and
    /// [`SetupError::Tls`] if the crypto provider cannot set up TLS 1.3.
    pub fn with_base(base: &str, token: Token) -> Result<Self, SetupError> {
        let uri: Uri = base.parse().map_err(|_| SetupError::Base)?;
        let authority = uri.authority().ok_or(SetupError::Base)?;
        let host = authority.host();
        // `Uri` drops a fragment without a word, and gives no port for one
        // it cannot read.
        let unread_port = authority.port().is_none() && authority.as_str() != host;
        if uri.query().is_some()
            || base.contains('#')
            || authority.as_str().contains('@')
            || unread_port
        {
            return Err(SetupError::Base);
        }
        let bare_host = host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_owned();
        let (tls, default_port) = match uri.scheme_str() {
            Some("https") => {
                let name = ServerName::try_from(bare_host.clone()).map_err(|_| SetupError::Base)?;
                (Some((connector()?, name)), 443)
            }
            Some("http") if matches!(host, "127.0.0.1" | "[::1]") => (None, 80),
            _ => return Err(SetupError::Base),
        };
        Ok(Self {
            host: bare_host,
            port: authority.port_u16().unwrap_or(default_port),
            authority: authority.as_str().to_owned(),
            prefix: uri.path().trim_end_matches('/').to_owned(),
            token,
            tls,
        })
    }

    /// The servers of the project, by rising id, page by page.
    ///
    /// The API keeps no snapshot between pages, so the client checks that
    /// the pages fit together: ids rise strictly from page to page, and
    /// every page that gives `total_entries` gives the same number, which
    /// is the length of the list. A list that fails either check is
    /// [`Error::Changed`], and the caller may read again.
    ///
    /// What still slips through, with more than one page: a server deleted
    /// and another created between the reads of two pages leave the total
    /// as it was, and a server can be missing from the list. The API also
    /// allows a page to give no `total_entries`; such a page checks
    /// nothing, so a server deleted before the first page that gives the
    /// total can be missing too. The API offers no way to close either. A
    /// project that fits on one page is read in one answer and is not
    /// affected.
    ///
    /// # Errors
    ///
    /// An [`Error`] if any page fails or the pages do not fit together; no
    /// part of a list is returned.
    pub async fn servers(&self) -> Result<Vec<Server>, Error> {
        self.paged("servers", wire::parse_servers_page, |s| s.id)
            .await
    }

    /// The volumes of the project, by rising id, page by page.
    ///
    /// The pages are checked as for [`Hetzner::servers`], with the same gaps.
    ///
    /// # Errors
    ///
    /// An [`Error`] if any page fails or the pages do not fit together; no
    /// part of a list is returned.
    pub async fn volumes(&self) -> Result<Vec<Volume>, Error> {
        self.paged("volumes", wire::parse_volumes_page, |v| v.id)
            .await
    }

    /// The whole `list`, with the checks [`Hetzner::servers`] describes.
    async fn paged<T>(
        &self,
        list: &str,
        parse: fn(&[u8], u32) -> Result<Paged<T>, Error>,
        id_of: fn(&T) -> NonZeroU64,
    ) -> Result<Vec<T>, Error> {
        in_time(async {
            let mut items: Vec<T> = Vec::new();
            let mut total = None;
            let mut page = 1;
            loop {
                let path = format!(
                    "{}/{list}?sort=id:asc&page={page}&per_page={PER_PAGE}",
                    self.prefix
                );
                let (status, headers, body) = self.call(Method::GET, &path, MAX_PAGE_LEN).await?;
                let found = match status {
                    200 => parse(&body, page)?,
                    other => return Err(refusal(other, &headers, &body)),
                };
                for item in found.items {
                    if items.last().is_some_and(|last| id_of(&item) <= id_of(last)) {
                        return Err(Error::Changed);
                    }
                    items.push(item);
                }
                if let Some(count) = found.total {
                    if total.is_some_and(|t| t != count) {
                        return Err(Error::Changed);
                    }
                    total = Some(count);
                }
                match found.next {
                    None if total.is_some_and(|t| u64::try_from(items.len()) != Ok(t)) => {
                        return Err(Error::Changed);
                    }
                    None => return Ok(items),
                    Some(_) if page >= MAX_PAGES => return Err(Error::TooManyPages),
                    Some(next) => page = next,
                }
            }
        })
        .await
    }

    /// Asks the provider to reboot `server` gracefully: an ACPI request
    /// that the server's operating system must act on. The answer comes
    /// once the provider accepted the action, which runs on after it.
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] and [`Error::Busy`] for the provider's refusals
    /// of the server, the other [`Error`]s as for [`Hetzner::servers`]. A
    /// failure after the request left, such as [`Error::TimedOut`] or
    /// [`Error::Malformed`], does not show that the provider did not
    /// accept it.
    pub async fn reboot(&self, server: NonZeroU64) -> Result<Action, Error> {
        let path = format!("{}/servers/{server}/actions/reboot", self.prefix);
        in_time(async {
            let (status, headers, body) = self.call(Method::POST, &path, MAX_ACTION_LEN).await?;
            match status {
                201 => wire::parse_action(&body, server),
                404 => Err(Error::NotFound),
                409 | 412 | 423 => Err(Error::Busy),
                other => Err(refusal(other, &headers, &body)),
            }
        })
        .await
    }

    /// How the reboot with the action id `action` stands now. An action
    /// that is not a graceful reboot of exactly one server, the command
    /// `reboot_server` with one resource of the type `server`, is
    /// [`Error::NotFound`], as one the provider does not have: the provider
    /// answers any action of the project by its id.
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] as above, the other [`Error`]s as for
    /// [`Hetzner::servers`]. An answer that names another action is
    /// [`Error::Malformed`].
    pub async fn read_reboot(&self, action: NonZeroU64) -> Result<Reboot, Error> {
        let path = format!("{}/actions/{action}", self.prefix);
        in_time(async {
            let (status, headers, body) = self.call(Method::GET, &path, MAX_ACTION_LEN).await?;
            match status {
                200 => wire::parse_reboot(&body, action),
                404 => Err(Error::NotFound),
                other => Err(refusal(other, &headers, &body)),
            }
        })
        .await
    }

    /// The load of `server` in the [`LOAD_HOURS`] hours from `from` on, by
    /// rising time: the hours for which the provider has both the processor
    /// and the traffic, each over at least half of the hour. An hour without
    /// is left out and is no zero, so a server without numbers gives an
    /// empty list. A sample counts for the hour that holds its time.
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] for a server the provider does not have, the
    /// other [`Error`]s as for [`Hetzner::servers`]. A sample that is no
    /// number, negative or beyond any server is [`Error::Malformed`].
    pub async fn load(
        &self,
        server: NonZeroU64,
        from: OffsetDateTime,
    ) -> Result<Vec<LoadHour>, Error> {
        let rfc3339 = |at: OffsetDateTime| at.format(&Rfc3339).map_err(|_| Error::Malformed);
        let from = from.to_offset(UtcOffset::UTC);
        let until = from
            .checked_add(time::Duration::hours(i64::from(LOAD_HOURS)))
            .ok_or(Error::Malformed)?;
        let path = format!(
            "{}/servers/{server}/metrics?type=cpu,network&start={}&end={}&step={LOAD_STEP_SECS}",
            self.prefix,
            rfc3339(from)?,
            rfc3339(until)?,
        );
        in_time(async {
            let (status, headers, body) = self.call(Method::GET, &path, MAX_METRICS_LEN).await?;
            match status {
                200 => metrics::parse_load(&body, from),
                404 => Err(Error::NotFound),
                other => Err(refusal(other, &headers, &body)),
            }
        })
        .await
    }

    /// One request on a new connection: the status, the headers and the
    /// body, read up to `limit` bytes.
    async fn call(
        &self,
        method: Method,
        path: &str,
        limit: usize,
    ) -> Result<(u16, HeaderMap, Bytes), Error> {
        let tcp = timeout(
            CONNECT_TIMEOUT,
            TcpStream::connect((self.host.as_str(), self.port)),
        )
        .await
        .map_err(|_| Error::TimedOut)?
        .map_err(|_| Error::Unavailable)?;
        match &self.tls {
            None => self.send(tcp, method, path, limit).await,
            Some((connector, name)) => {
                let stream = timeout(CONNECT_TIMEOUT, connector.connect(name.clone(), tcp))
                    .await
                    .map_err(|_| Error::TimedOut)?
                    .map_err(|_| Error::Tls)?;
                self.send(stream, method, path, limit).await
            }
        }
    }

    /// One request over `stream`.
    async fn send<S>(
        &self,
        stream: S,
        method: Method,
        path: &str,
        limit: usize,
    ) -> Result<(u16, HeaderMap, Bytes), Error>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|_| Error::Unavailable)?;
        // The driver ends with this future, whatever ends it.
        let _driver = AbortOnDrop(tokio::spawn(connection));
        let mut request = Request::builder()
            .method(method.clone())
            .uri(path)
            .header(header::HOST, self.authority.as_str())
            .header(header::ACCEPT, "application/json")
            .header(header::USER_AGENT, "ws-hetzner")
            .header(header::AUTHORIZATION, self.token.0.clone());
        if method == Method::POST {
            request = request.header(header::CONTENT_LENGTH, "0");
        }
        let request = request
            .body(Empty::<Bytes>::new())
            .map_err(|_| Error::Malformed)?;
        let response = sender
            .send_request(request)
            .await
            .map_err(|_| Error::Unavailable)?;
        let status = response.status().as_u16();
        let (parts, body) = response.into_parts();
        let body = Limited::new(body, limit)
            .collect()
            .await
            .map_err(|e| {
                if e.is::<http_body_util::LengthLimitError>() {
                    Error::TooLarge
                } else {
                    Error::Unavailable
                }
            })?
            .to_bytes();
        Ok((status, parts.headers, body))
    }
}

impl fmt::Debug for Hetzner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Hetzner")
            .field("authority", &self.authority)
            .field("prefix", &self.prefix)
            .field("token", &self.token)
            .field("tls", &self.tls.is_some())
            .finish()
    }
}

/// The outcome of `call`, or [`Error::TimedOut`] after [`CALL_TIMEOUT`].
async fn in_time<T>(call: impl Future<Output = Result<T, Error>>) -> Result<T, Error> {
    timeout(CALL_TIMEOUT, call)
        .await
        .unwrap_or(Err(Error::TimedOut))
}

/// TLS 1.3 with aws-lc-rs, against the system's roots. rustls's
/// `prefer-post-quantum` feature puts X25519MLKEM768 first.
fn connector() -> Result<TlsConnector, SetupError> {
    let mut roots = rustls::RootCertStore::empty();
    let (added, _unreadable) =
        roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    if added == 0 {
        return Err(SetupError::NoRoots);
    }
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_protocol_versions(&[&rustls::version::TLS13])
    .map_err(|_| SetupError::Tls)?
    .with_root_certificates(roots)
    .with_no_client_auth();
    Ok(TlsConnector::from(Arc::new(config)))
}

/// Aborts a task when dropped. A dropped [`tokio::task::JoinHandle`]
/// detaches its task instead.
struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}
