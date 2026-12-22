//! [`Hetzner`]: reads which servers and volumes a Hetzner Cloud project
//! has, through `GET /v1/servers` and `GET /v1/volumes` of the Cloud API,
//! and answers them as [`Server`]s and [`Volume`]s; and asks the provider
//! to reboot one server gracefully, through
//! `POST /v1/servers/{id}/actions/reboot`, and answers the [`Action`]; and
//! reads such a reboot again by its action's id, through
//! `GET /v1/actions/{id}`, and answers the [`Reboot`].
//!
//! # What leaves the service
//!
//! One `GET {base}/servers?sort=id:asc&page={n}&per_page=50` or
//! `GET {base}/volumes?sort=id:asc&page={n}&per_page=50` per page,
//! one `POST {base}/servers/{id}/actions/reboot` without a body, or one
//! `GET {base}/actions/{id}`, on a new connection, with the [`Token`] in the `Authorization` header and nothing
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
//! action asked for counts as a read of it; unknown fields are ignored and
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

use std::collections::BTreeMap;
use std::fmt;
use std::num::NonZeroU64;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use http_body_util::{BodyExt, Empty, Limited};
use hyper::header::{self, HeaderMap, HeaderValue};
use hyper::{Method, Request, Uri};
use hyper_util::rt::TokioIo;
use rustls::pki_types::ServerName;
use serde::Deserialize;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;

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

/// Servers per page: the most the API allows (`per_page`, at most 50).
const PER_PAGE: u32 = 50;

/// The time limit on the TCP connection, and again on the TLS handshake.
/// Both take well under a second to a server in the same region.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The time limit on the whole call, every page included, or on the
/// reboot: an operator waits on a screen for the answer, and gets an error
/// instead.
const CALL_TIMEOUT: Duration = Duration::from_secs(30);

/// Bounds far above any cloud server type Hetzner sells, which has tens of
/// cores and hundreds of GB. A value past one is a broken answer.
const MAX_CORES: u16 = 1024;
const MAX_MEMORY_GB: f64 = 65_536.0;
const MAX_DISK_GB: u32 = 1_000_000;

/// Far above the largest volume the provider sells (10 TB = 10240 GB).
const MAX_VOLUME_SIZE_GB: u32 = 1_000_000;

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
    /// An action names a server the provider does not have (404), or a
    /// read names an action it does not have (404) or one that is not a
    /// reboot of one server.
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
    /// A page is larger than [`MAX_PAGE_LEN`].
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

/// What runs at the provider, as the operators' first view needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct Server {
    /// The provider's id of the server.
    pub id: NonZeroU64,
    /// Its name, unique in the project.
    pub name: String,
    /// What it is doing.
    pub status: Status,
    /// Its type, which says what it has.
    pub server_type: ServerType,
    /// Where it runs.
    pub location: Location,
    /// When it was created.
    pub created: OffsetDateTime,
    /// Its labels. `infra/servers.tf` sets `service` and `role`. Keys and
    /// values are text from strangers, bounded only by [`MAX_PAGE_LEN`]:
    /// the screen that shows them escapes and shortens them.
    pub labels: BTreeMap<String, String>,
}

/// An action the provider accepted. It runs on after the answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Action {
    /// The provider's id of the action.
    pub id: NonZeroU64,
    /// How far it got when the provider answered.
    pub status: ActionStatus,
}

/// A reboot of one server, read again by its action's id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reboot {
    /// The server it reboots.
    pub server: NonZeroU64,
    /// How far it got.
    pub status: ActionStatus,
    /// For an action that ended in [`ActionStatus::Error`], the provider's
    /// fixed code for machines, such as `action_failed`, if it is 1 to
    /// [`MAX_CODE_LEN`] bytes of `a` to `z`, `0` to `9` and `_`. The
    /// provider's message for humans is not read.
    pub error_code: Option<String>,
}

/// The status of an action, by the API's list, and one for a status this
/// version does not know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionStatus {
    /// `running`.
    Running,
    /// `success`.
    Success,
    /// `error`.
    Error,
    /// A status the API reference did not list when this version was made.
    Unrecognised,
}

/// The status of a server, by the API's list, and one for a status this
/// version does not know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// `running`.
    Running,
    /// `initializing`.
    Initializing,
    /// `starting`.
    Starting,
    /// `stopping`.
    Stopping,
    /// `off`.
    Off,
    /// `deleting`.
    Deleting,
    /// `migrating`.
    Migrating,
    /// `rebuilding`.
    Rebuilding,
    /// `unknown`: the provider does not know.
    Unknown,
    /// A status the API reference did not list when this version was made.
    Unrecognised,
}

/// A server type and what a server of it has.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerType {
    /// Its name, such as `cpx22`.
    pub name: String,
    /// CPU cores.
    pub cores: u16,
    /// Memory in GB, as the API gives it: a number that need not be whole.
    pub memory_gb: f64,
    /// Disk in GB.
    pub disk_gb: u32,
}

/// A location of the provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    /// Its name, such as `fsn1`.
    pub name: String,
    /// Its country, as an ISO 3166-1 alpha-2 code.
    pub country: String,
}

/// A volume of the project, as an operator needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct Volume {
    /// The provider's id of the volume.
    pub id: NonZeroU64,
    /// Its name, unique in the project.
    pub name: String,
    /// What it is doing.
    pub status: VolumeStatus,
    /// Size in GB.
    pub size_gb: u32,
    /// Where it is.
    pub location: Location,
    /// When it was created.
    pub created: OffsetDateTime,
    /// The server it is attached to, if it is attached to one. Read from
    /// `assignee` where the type is `server`. An assignee of another type
    /// is treated as not attached: the volume is attached to a resource
    /// the code does not model. The deprecated `server` field is not read.
    pub server: Option<NonZeroU64>,
    /// Whether the provider refuses to delete it.
    pub protection_delete: bool,
    /// Its labels. `infra/servers.tf` sets `service` and `role` on the
    /// volume it declares.
    pub labels: BTreeMap<String, String>,
}

/// The status of a volume, by the API's list, and one for a status this
/// version does not know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolumeStatus {
    /// `available`.
    Available,
    /// `creating`.
    Creating,
    /// A status the API reference did not list when this version was made.
    Unrecognised,
}

/// Reads the servers and volumes of one project, reboots a server, and
/// reads a reboot again.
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
        let prefix = &self.prefix;
        self.paged(
            |page| format!("{prefix}/servers?sort=id:asc&page={page}&per_page={PER_PAGE}"),
            parse_servers_page,
            |s| s.id,
        )
        .await
    }

    /// The volumes of the project, by rising id, page by page.
    ///
    /// The paging care is the same as for [`Hetzner::servers`]: ids rise
    /// across pages, the total stays the same, and a list that fails
    /// either check is [`Error::Changed`].
    ///
    /// # Errors
    ///
    /// An [`Error`] if any page fails or the pages do not fit together; no
    /// part of a list is returned.
    pub async fn volumes(&self) -> Result<Vec<Volume>, Error> {
        let prefix = &self.prefix;
        self.paged(
            |page| format!("{prefix}/volumes?sort=id:asc&page={page}&per_page={PER_PAGE}"),
            parse_volumes_page,
            |v| v.id,
        )
        .await
    }

    /// Pages through one list, checking that ids rise across pages and
    /// that every page that gives `total_entries` gives the same number.
    /// Both [`Hetzner::servers`] and [`Hetzner::volumes`] go through here.
    async fn paged<T>(
        &self,
        make_path: impl Fn(u32) -> String,
        parse: impl Fn(&[u8], u32) -> Result<Paged<T>, Error>,
        id_of: impl Fn(&T) -> NonZeroU64,
    ) -> Result<Vec<T>, Error> {
        let pages = async {
            let mut items: Vec<T> = Vec::new();
            let mut total = None;
            let mut page = 1;
            loop {
                let path = make_path(page);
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
        };
        timeout(CALL_TIMEOUT, pages)
            .await
            .unwrap_or(Err(Error::TimedOut))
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
        let call = async {
            let (status, headers, body) = self.call(Method::POST, &path, MAX_ACTION_LEN).await?;
            match status {
                201 => parse_action(&body, server),
                404 => Err(Error::NotFound),
                409 | 412 | 423 => Err(Error::Busy),
                other => Err(refusal(other, &headers, &body)),
            }
        };
        timeout(CALL_TIMEOUT, call)
            .await
            .unwrap_or(Err(Error::TimedOut))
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
        let call = async {
            let (status, headers, body) = self.call(Method::GET, &path, MAX_ACTION_LEN).await?;
            match status {
                200 => parse_reboot(&body, action),
                404 => Err(Error::NotFound),
                other => Err(refusal(other, &headers, &body)),
            }
        };
        timeout(CALL_TIMEOUT, call)
            .await
            .unwrap_or(Err(Error::TimedOut))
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

/// Pagination, shared by every paged list of the API.
///
/// Where the reference requires a member and lets it be null, as here and in
/// [`WireVolume`], `deserialize_with` refuses an answer without it: serde
/// alone would read a missing member as null.
#[derive(Deserialize)]
struct Meta {
    pagination: Pagination,
}

#[derive(Deserialize)]
struct Pagination {
    page: u32,
    #[serde(deserialize_with = "Option::deserialize")]
    next_page: Option<u32>,
    total_entries: Option<u64>,
}

/// A page of items, read and checked on its own.
struct Paged<T> {
    items: Vec<T>,
    /// The number of the next page, if any.
    next: Option<u32>,
    /// `total_entries`, if the provider gave it.
    total: Option<u64>,
}

/// The fields of a servers page; serde ignores the others.
#[derive(Deserialize)]
struct ServersPage {
    servers: Vec<WireServer>,
    meta: Meta,
}

#[derive(Deserialize)]
struct WireServer {
    id: NonZeroU64,
    name: String,
    status: String,
    created: String,
    server_type: WireType,
    location: WireLocation,
    labels: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct WireType {
    name: String,
    // The API documents these as numbers, not integers.
    cores: serde_json::Number,
    memory: f64,
    disk: serde_json::Number,
}

#[derive(Deserialize)]
struct WireLocation {
    name: String,
    country: String,
}

/// Checks pagination fields and within-page id ordering, shared by every
/// paged list. The next page must be the one after, so a provider cannot
/// send the client back or keep it on one page.
fn checked_page<T>(
    meta: Meta,
    items: Option<Vec<T>>,
    page: u32,
    id_of: impl Fn(&T) -> NonZeroU64,
) -> Result<Paged<T>, Error> {
    let items = items.ok_or(Error::Malformed)?;
    let after = page.checked_add(1);
    if meta.pagination.page != page || meta.pagination.next_page.is_some_and(|n| Some(n) != after) {
        return Err(Error::Malformed);
    }
    if items
        .iter()
        .zip(items.iter().skip(1))
        .any(|(a, b)| id_of(b) <= id_of(a))
    {
        return Err(Error::Malformed);
    }
    Ok(Paged {
        items,
        next: meta.pagination.next_page,
        total: meta.pagination.total_entries,
    })
}

fn parse_servers_page(body: &[u8], page: u32) -> Result<Paged<Server>, Error> {
    let parsed: ServersPage = serde_json::from_slice(body).map_err(|_| Error::Malformed)?;
    let items = parsed
        .servers
        .into_iter()
        .map(server)
        .collect::<Option<Vec<_>>>();
    checked_page(parsed.meta, items, page, |s| s.id)
}

/// A server of ours from the wire, if its numbers and time are in range.
fn server(wire: WireServer) -> Option<Server> {
    let cores = wire.server_type.cores.as_u64()?;
    let cores = u16::try_from(cores)
        .ok()
        .filter(|c| (1..=MAX_CORES).contains(c))?;
    let disk_gb = u32::try_from(wire.server_type.disk.as_u64()?)
        .ok()
        .filter(|d| (1..=MAX_DISK_GB).contains(d))?;
    let memory_gb = wire.server_type.memory;
    if !(f64::MIN_POSITIVE..=MAX_MEMORY_GB).contains(&memory_gb) {
        return None;
    }
    Some(Server {
        id: wire.id,
        name: wire.name,
        status: status(&wire.status),
        server_type: ServerType {
            name: wire.server_type.name,
            cores,
            memory_gb,
            disk_gb,
        },
        location: Location {
            name: wire.location.name,
            country: wire.location.country,
        },
        created: OffsetDateTime::parse(&wire.created, &Rfc3339).ok()?,
        labels: wire.labels,
    })
}

/// The fields of a volumes page; serde ignores the others.
#[derive(Deserialize)]
struct VolumesPage {
    volumes: Vec<WireVolume>,
    meta: Meta,
}

#[derive(Deserialize)]
struct WireVolume {
    id: NonZeroU64,
    name: String,
    status: String,
    size: serde_json::Number,
    created: String,
    location: WireLocation,
    #[serde(deserialize_with = "Option::deserialize")]
    assignee: Option<WireAssignee>,
    protection: WireProtection,
    labels: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct WireAssignee {
    id: u64,
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
struct WireProtection {
    delete: bool,
}

fn parse_volumes_page(body: &[u8], page: u32) -> Result<Paged<Volume>, Error> {
    let parsed: VolumesPage = serde_json::from_slice(body).map_err(|_| Error::Malformed)?;
    let items = parsed
        .volumes
        .into_iter()
        .map(volume)
        .collect::<Option<Vec<_>>>();
    checked_page(parsed.meta, items, page, |v| v.id)
}

/// A volume from the wire, if its numbers and time are in range.
fn volume(wire: WireVolume) -> Option<Volume> {
    let size_gb = u32::try_from(wire.size.as_u64()?)
        .ok()
        .filter(|s| (1..=MAX_VOLUME_SIZE_GB).contains(s))?;
    let server = match wire.assignee {
        Some(ref a) if a.kind == "server" => Some(NonZeroU64::new(a.id)?),
        _ => None,
    };
    Some(Volume {
        id: wire.id,
        name: wire.name,
        status: volume_status(&wire.status),
        size_gb,
        location: Location {
            name: wire.location.name,
            country: wire.location.country,
        },
        created: OffsetDateTime::parse(&wire.created, &Rfc3339).ok()?,
        server,
        protection_delete: wire.protection.delete,
        labels: wire.labels,
    })
}

fn volume_status(wire: &str) -> VolumeStatus {
    match wire {
        "available" => VolumeStatus::Available,
        "creating" => VolumeStatus::Creating,
        _ => VolumeStatus::Unrecognised,
    }
}

fn status(wire: &str) -> Status {
    match wire {
        "running" => Status::Running,
        "initializing" => Status::Initializing,
        "starting" => Status::Starting,
        "stopping" => Status::Stopping,
        "off" => Status::Off,
        "deleting" => Status::Deleting,
        "migrating" => Status::Migrating,
        "rebuilding" => Status::Rebuilding,
        "unknown" => Status::Unknown,
        _ => Status::Unrecognised,
    }
}

/// The error of a status that every call maps alike.
fn refusal(status: u16, headers: &HeaderMap, body: &[u8]) -> Error {
    match status {
        401 => Error::TokenRefused,
        403 if in_maintenance(body) => Error::Unavailable,
        403 => Error::Forbidden,
        429 => Error::RateLimited {
            reset: rate_limit_reset(headers),
        },
        500 | 502 | 503 | 504 => Error::Unavailable,
        other => Error::UnexpectedStatus(other),
    }
}

/// The fields of an action's answer the client reads.
#[derive(Deserialize)]
struct WireAnswer {
    action: WireAction,
}

#[derive(Deserialize)]
struct WireAction {
    id: NonZeroU64,
    command: String,
    status: String,
    resources: Vec<WireResource>,
    error: Option<WireActionError>,
}

#[derive(Deserialize)]
struct WireActionError {
    code: String,
}

#[derive(Deserialize)]
struct WireResource {
    id: u64,
    #[serde(rename = "type")]
    kind: String,
}

/// The action of a `201`, if it is a reboot of `server`.
fn parse_action(body: &[u8], server: NonZeroU64) -> Result<Action, Error> {
    let answer: WireAnswer = serde_json::from_slice(body).map_err(|_| Error::Malformed)?;
    let action = answer.action;
    let names_server = action
        .resources
        .iter()
        .any(|r| r.kind == "server" && r.id == server.get());
    if action.command != "reboot_server" || !names_server {
        return Err(Error::Malformed);
    }
    Ok(Action {
        id: action.id,
        status: action_status(&action.status),
    })
}

/// The reboot of a `200` to a read of `id`. Not a reboot of one server is
/// [`Error::NotFound`].
fn parse_reboot(body: &[u8], id: NonZeroU64) -> Result<Reboot, Error> {
    let answer: WireAnswer = serde_json::from_slice(body).map_err(|_| Error::Malformed)?;
    let action = answer.action;
    if action.id != id {
        return Err(Error::Malformed);
    }
    let server = match action.resources.as_slice() {
        [only] if only.kind == "server" && action.command == "reboot_server" => {
            NonZeroU64::new(only.id).ok_or(Error::Malformed)?
        }
        _ => return Err(Error::NotFound),
    };
    let status = action_status(&action.status);
    let error_code = action.error.map(|e| e.code).filter(|code| {
        status == ActionStatus::Error
            && (1..=MAX_CODE_LEN).contains(&code.len())
            && code
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    });
    Ok(Reboot {
        server,
        status,
        error_code,
    })
}

fn action_status(wire: &str) -> ActionStatus {
    match wire {
        "running" => ActionStatus::Running,
        "success" => ActionStatus::Success,
        "error" => ActionStatus::Error,
        _ => ActionStatus::Unrecognised,
    }
}

/// Whether an error body is `{"error": {"code": "maintenance", ...}}`.
fn in_maintenance(body: &[u8]) -> bool {
    #[derive(Deserialize)]
    struct Body {
        error: Code,
    }
    #[derive(Deserialize)]
    struct Code {
        code: String,
    }
    serde_json::from_slice::<Body>(body).is_ok_and(|b| b.error.code == "maintenance")
}

/// The furthest ahead, in seconds, a reset time the client hands on may
/// lie. The API's budget is a number of requests per hour that refills
/// evenly, so it is full again within an hour; a later time is not one a
/// screen should show.
const MAX_RESET_AHEAD: i64 = 3600;

/// The time `RateLimit-Reset` names, a UNIX time in seconds, if it is at
/// most [`MAX_RESET_AHEAD`] after the system clock's time.
fn rate_limit_reset(headers: &HeaderMap) -> Option<OffsetDateTime> {
    let seconds: i64 = headers
        .get("ratelimit-reset")?
        .to_str()
        .ok()?
        .parse()
        .ok()?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    if seconds > i64::try_from(now).ok()?.checked_add(MAX_RESET_AHEAD)? {
        return None;
    }
    OffsetDateTime::from_unix_timestamp(seconds).ok()
}

/// Aborts a task when dropped. A dropped [`tokio::task::JoinHandle`]
/// detaches its task instead.
struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}
