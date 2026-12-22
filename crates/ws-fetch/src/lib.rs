//! Guarded HTTPS fetcher for a storage node's address.
//!
//! The hub fetches from an address a stranger chose. This crate makes one
//! HTTPS request under the rules of `docs/decisions/0005-connect-a-node.md`,
//! "Fetcher rules for the hub". The address syntax is
//! [`ws_protocol::check_base_url`] (directory section 9.3); this crate
//! adds: `https` only, a DNS name on port 443, no `localhost`. Every
//! resolved address must be global unicast, the connection goes to a
//! checked address, TLS verifies the name against the system's roots,
//! redirects are not followed, compressed answers are refused, and size
//! and time limits hold.
//!
//! Nothing calls this crate yet. The media module will use it to fetch
//! objects from a connected node and to deliver leases.
//!
//! # What leaves the hub
//!
//! One `GET` or `POST` to the node's address on a new HTTPS connection,
//! with `Accept-Encoding: identity`, `Connection: close` and the
//! caller's headers. The fetcher follows no redirect, reads no
//! `Location`, and closes the connection after the answer.
//!
//! # Allowed methods and headers
//!
//! Methods: `GET` and `POST` only. The hub sends `GET` for the provider
//! description and object downloads, `POST` for lease batches and the
//! upload check at connect time.
//!
//! Caller headers: `Content-Type` (for POST bodies: lease batches and
//! uploads) and `Whitespace-Grant` (for the upload check). The fetcher
//! sets `Host`, `Accept-Encoding`, `Connection` and `Content-Length`
//! itself; the caller may not set them.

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

use std::collections::HashMap;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Limited};
use hyper::body::Body as _;
use hyper::header::{self, HeaderValue};
use hyper::{Method, Request};
use hyper_util::rt::TokioIo;
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::{Instant, timeout};
use tokio_rustls::TlsConnector;

// ---- constants ----

/// 10 seconds for DNS resolution, TCP and TLS together (decision 0005,
/// rule 5).
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// 10 seconds for the response head (decision 0005, rule 5).
const HEAD_TIMEOUT: Duration = Duration::from_secs(10);

/// 30 seconds without a received byte (decision 0005, rule 5).
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);

/// 1 Mbit/s minimum transfer rate (decision 0005, rule 5).
const MIN_RATE_BITS: u64 = 1_000_000;

/// A name that resolves to more than 32 addresses is refused.
const MAX_RESOLVED: usize = 32;

/// How long a request waits for a slot before it is refused.
const SLOT_WAIT: Duration = Duration::from_secs(5);

/// Response head at most 16 KiB.
const MAX_RESPONSE_HEAD: usize = 16 * 1024;

/// At most 64 response headers.
const MAX_RESPONSE_HEADERS: usize = 64;

/// The base seconds that `deadline_for_size` adds for the connect and
/// head budgets. Formula: `CONNECT_TIMEOUT + HEAD_TIMEOUT = 20`.
const CONNECT_HEAD_BASE_SECS: u64 = 20;

/// Headers the caller may set, lower-cased. Everything else is refused.
/// `Content-Type`: for POST bodies (lease batches, uploads).
/// `Whitespace-Grant`: for the upload check at connect time.
const ALLOWED_HEADERS: &[&str] = &["content-type", "whitespace-grant"];

/// Largest request body in bytes: a lease batch, the largest thing the
/// hub sends a node (`ws_protocol::limits::MAX_LEASE_BATCH_LEN`).
const MAX_REQUEST_BODY: usize = ws_protocol::limits::MAX_LEASE_BATCH_LEN;

// ---- address error ----

/// Why a base URL is not usable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressError {
    /// The URL is longer than 2048 bytes.
    Length,
    /// The scheme is not `https`.
    NotHttps,
    /// The host is an IP literal, not a DNS name.
    IpLiteral,
    /// The port is not 443 (stated or implied).
    Port,
    /// The host is not a valid DNS name, or is `localhost`.
    BadName,
    /// The URL does not follow the syntax of directory section 9.3
    /// (user info, query, fragment, bad path, upper-case host, trailing
    /// slash and other violations end here).
    Malformed,
}

impl AddressError {
    /// A stable code for logs and messages.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Length => "address_length",
            Self::NotHttps => "not_https",
            Self::IpLiteral => "ip_literal",
            Self::Port => "port",
            Self::BadName => "bad_name",
            Self::Malformed => "malformed",
        }
    }
}

impl std::fmt::Display for AddressError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for AddressError {}

// ---- checked address ----

/// A checked base URL of a storage node: the syntax of directory
/// section 9.3 (which requires lower case), `https`, a DNS name,
/// port 443. The path, if any, follows the syntax and is kept as given.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CheckedAddress {
    /// The DNS name, lower-cased, without a trailing dot.
    name: String,
    /// The path prefix, without a trailing slash, possibly empty.
    path: String,
}

impl CheckedAddress {
    /// The DNS name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The path prefix, without a trailing slash.
    pub fn path(&self) -> &str {
        &self.path
    }
}

// ---- address check ----

/// Parse and check a base URL. Returns a [`CheckedAddress`] or an
/// [`AddressError`].
///
/// The syntax is `ws_protocol::check_base_url` (directory section 9.3:
/// one spelling per address, lower-case host, no trailing `/`, strict
/// path segments). This function adds what the fetcher needs beyond
/// the syntax: `https` only, a DNS name (no IP literal), port 443
/// only, and no `localhost`.
///
/// `localhost` and names under `.localhost` (RFC 6761) are refused
/// before DNS resolution.
pub fn check_address(url: &str) -> Result<CheckedAddress, AddressError> {
    // The syntax check owns every rule of section 9.3: length, scheme
    // form, host validity, path segments, no user info, no query, no
    // fragment, no trailing slash, lower-case host.
    ws_protocol::check_base_url(url.as_bytes()).map_err(|e| match e {
        ws_protocol::Error::OverLimit => AddressError::Length,
        _ => AddressError::Malformed,
    })?;

    // The syntax passed. Split by hand, without hyper::Uri.
    let after_scheme = url.strip_prefix("https://").ok_or(AddressError::NotHttps)?;

    let (authority, path) = match after_scheme.find('/') {
        Some(pos) => (
            after_scheme.get(..pos).ok_or(AddressError::Malformed)?,
            after_scheme.get(pos..).ok_or(AddressError::Malformed)?,
        ),
        None => (after_scheme, ""),
    };

    // Bracketed IPv6 is refused.
    if authority.starts_with('[') {
        return Err(AddressError::IpLiteral);
    }

    // Split host from port at `:`.
    let (host, port_part) = match authority.rfind(':') {
        Some(pos) => (
            authority.get(..pos).ok_or(AddressError::Malformed)?,
            Some(
                authority
                    .get(pos.saturating_add(1)..)
                    .ok_or(AddressError::Malformed)?,
            ),
        ),
        None => (authority, None),
    };

    // Port must be absent or exactly "443".
    if let Some(port) = port_part
        && port != "443"
    {
        return Err(AddressError::Port);
    }

    // The syntax reads a host whose last label starts with a digit as
    // IPv4; refuse it.
    let last_label = host.rsplit('.').next().unwrap_or(host);
    if last_label
        .as_bytes()
        .first()
        .is_some_and(|b| b.is_ascii_digit())
    {
        return Err(AddressError::IpLiteral);
    }

    // Refuse localhost and *.localhost (RFC 6761).
    if host == "localhost" || host.ends_with(".localhost") {
        return Err(AddressError::BadName);
    }

    Ok(CheckedAddress {
        name: host.to_owned(),
        path: path.to_owned(),
    })
}

// ---- range check (rule 2) ----

/// Whether an IP address is global unicast, by exclusion of every
/// special-purpose range of the IANA registries (RFC 6890 and updates).
/// Decision 0005, rule 2 lists each range.
pub fn is_global(addr: IpAddr) -> bool {
    match addr {
        IpAddr::V4(v4) => is_global_v4(v4),
        IpAddr::V6(v6) => is_global_v6(v6),
    }
}

/// Refused IPv4 ranges, with their IANA names.
const REFUSED_V4: &[(&str, Ipv4Addr, u8)] = &[
    ("this network", Ipv4Addr::new(0, 0, 0, 0), 8),
    ("private", Ipv4Addr::new(10, 0, 0, 0), 8),
    ("carrier-grade NAT", Ipv4Addr::new(100, 64, 0, 0), 10),
    ("loopback", Ipv4Addr::new(127, 0, 0, 0), 8),
    ("link-local", Ipv4Addr::new(169, 254, 0, 0), 16),
    ("private", Ipv4Addr::new(172, 16, 0, 0), 12),
    ("IETF protocol", Ipv4Addr::new(192, 0, 0, 0), 24),
    ("documentation", Ipv4Addr::new(192, 0, 2, 0), 24),
    ("6to4 relay anycast", Ipv4Addr::new(192, 88, 99, 0), 24),
    ("private", Ipv4Addr::new(192, 168, 0, 0), 16),
    ("benchmarking", Ipv4Addr::new(198, 18, 0, 0), 15),
    ("documentation", Ipv4Addr::new(198, 51, 100, 0), 24),
    ("documentation", Ipv4Addr::new(203, 0, 113, 0), 24),
    ("multicast", Ipv4Addr::new(224, 0, 0, 0), 4),
    ("reserved", Ipv4Addr::new(240, 0, 0, 0), 4),
    ("broadcast", Ipv4Addr::new(255, 255, 255, 255), 32),
];

fn in_v4_prefix(addr: Ipv4Addr, prefix: Ipv4Addr, len: u8) -> bool {
    if len == 0 {
        return true;
    }
    if len >= 32 {
        return addr == prefix;
    }
    let mask = u32::MAX
        .checked_shl(32u32.saturating_sub(u32::from(len)))
        .unwrap_or(0);
    (u32::from(addr) & mask) == (u32::from(prefix) & mask)
}

fn is_global_v4(addr: Ipv4Addr) -> bool {
    !REFUSED_V4
        .iter()
        .any(|&(_, prefix, len)| in_v4_prefix(addr, prefix, len))
}

fn in_v6_prefix(addr: Ipv6Addr, prefix: Ipv6Addr, len: u8) -> bool {
    if len == 0 {
        return true;
    }
    if len >= 128 {
        return addr == prefix;
    }
    let mask = u128::MAX
        .checked_shl(128u32.saturating_sub(u32::from(len)))
        .unwrap_or(0);
    (u128::from(addr) & mask) == (u128::from(prefix) & mask)
}

/// The only block IANA assigns global unicast addresses from. Everything
/// outside it is refused: loopback, unique local, link-local, multicast,
/// NAT64, the forms that embed an IPv4 address, and what is unassigned.
const GLOBAL_V6: (Ipv6Addr, u8) = (Ipv6Addr::new(0x2000, 0, 0, 0, 0, 0, 0, 0), 3);

/// Refused ranges inside [`GLOBAL_V6`], with their IANA names.
const REFUSED_V6: &[(&str, Ipv6Addr, u8)] = &[
    // Holds Teredo, 2001::/32.
    (
        "IETF protocol",
        Ipv6Addr::new(0x2001, 0, 0, 0, 0, 0, 0, 0),
        23,
    ),
    (
        "documentation",
        Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0),
        32,
    ),
    ("6to4", Ipv6Addr::new(0x2002, 0, 0, 0, 0, 0, 0, 0), 16),
    (
        "documentation",
        Ipv6Addr::new(0x3fff, 0, 0, 0, 0, 0, 0, 0),
        20,
    ),
];

fn is_global_v6(addr: Ipv6Addr) -> bool {
    in_v6_prefix(addr, GLOBAL_V6.0, GLOBAL_V6.1)
        && !REFUSED_V6
            .iter()
            .any(|&(_, prefix, len)| in_v6_prefix(addr, prefix, len))
}

// ---- resolver trait (rule 2) ----

/// Resolves a DNS name to a list of IP addresses.
pub trait Resolver: Send + Sync {
    /// Look up `name` and return the addresses.
    fn resolve(
        &self,
        name: &str,
    ) -> Pin<Box<dyn Future<Output = std::io::Result<Vec<IpAddr>>> + Send + '_>>;
}

/// The system resolver, through [`tokio::net::lookup_host`].
#[derive(Debug, Clone, Copy)]
pub struct SystemResolver;

impl Resolver for SystemResolver {
    fn resolve(
        &self,
        name: &str,
    ) -> Pin<Box<dyn Future<Output = std::io::Result<Vec<IpAddr>>> + Send + '_>> {
        // The final dot makes the name absolute. Without it the system also
        // tries the name under its own search domains, so an address a
        // stranger chose could name a host of the hub's network.
        let addr = format!("{name}.:443");
        Box::pin(async move {
            let addrs: Vec<IpAddr> = tokio::net::lookup_host(addr)
                .await?
                .map(|sa| sa.ip())
                .collect();
            Ok(addrs)
        })
    }
}

// ---- connector trait (for testing that no connection is tried) ----

/// Opens a TCP connection. The real one calls [`TcpStream::connect`];
/// tests substitute a counting stub.
pub(crate) trait Connector: Send + Sync {
    fn connect(
        &self,
        addr: SocketAddr,
    ) -> Pin<Box<dyn Future<Output = std::io::Result<TcpStream>> + Send + '_>>;
}

struct TcpConnector;

impl Connector for TcpConnector {
    fn connect(
        &self,
        addr: SocketAddr,
    ) -> Pin<Box<dyn Future<Output = std::io::Result<TcpStream>> + Send + '_>> {
        Box::pin(TcpStream::connect(addr))
    }
}

// ---- slots (rule 6) ----

#[derive(Debug)]
struct NodeEntry {
    sem: Arc<Semaphore>,
    /// Holders plus waiters. The entry exists while refs > 0.
    refs: usize,
}

/// Bounded slots for concurrent fetches. One semaphore bounds the total;
/// a per-node semaphore keyed by the checked host name bounds how many
/// fetches one node can hold. A name is forgotten when its last holder
/// ends.
pub struct Slots {
    total: Arc<Semaphore>,
    per_node: u32,
    total_cap: u32,
    nodes: Arc<std::sync::Mutex<HashMap<String, NodeEntry>>>,
}

/// A slot configuration with a zero capacity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("both total and per_node must be at least 1")]
pub struct SlotError;

impl Slots {
    /// Create slots with `total` concurrent fetches and `per_node` per
    /// node. Both must be at least 1.
    ///
    /// # Errors
    ///
    /// [`SlotError`] if either is 0.
    pub fn new(total: u32, per_node: u32) -> Result<Self, SlotError> {
        if total == 0 || per_node == 0 {
            return Err(SlotError);
        }
        Ok(Self {
            total: Arc::new(Semaphore::new(total as usize)),
            per_node,
            total_cap: total,
            nodes: Arc::new(std::sync::Mutex::new(HashMap::new())),
        })
    }

    /// The total capacity.
    pub fn total(&self) -> u32 {
        self.total_cap
    }

    /// The per-node capacity.
    pub fn per_node(&self) -> u32 {
        self.per_node
    }

    /// Acquire a slot for `name`, waiting at most until `deadline`.
    ///
    /// Invariant: an entry in `self.nodes` exists while any request holds
    /// or waits for its node; at most `per_node` requests for one node
    /// run at once.
    async fn acquire(&self, name: &str, deadline: Instant) -> Result<SlotGuard, FetchError> {
        // One deadline for the whole slot wait, capped by the caller's
        // deadline and by SLOT_WAIT.
        let slot_deadline = {
            let d = Instant::now()
                .checked_add(SLOT_WAIT)
                .ok_or(FetchError::NoSlot)?;
            if d > deadline { deadline } else { d }
        };

        let remaining = slot_deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(FetchError::Deadline);
        }

        // Count a reference before the first await, so the entry lives
        // while any request holds or waits for the node's semaphore.
        let node_ref = {
            let mut map = self.nodes.lock().map_err(|_| FetchError::NoSlot)?;
            let entry = map.entry(name.to_owned()).or_insert_with(|| NodeEntry {
                sem: Arc::new(Semaphore::new(self.per_node as usize)),
                refs: 0,
            });
            entry.refs = entry.refs.saturating_add(1);
            NodeRef {
                name: name.to_owned(),
                sem: Arc::clone(&entry.sem),
                nodes: Arc::clone(&self.nodes),
            }
        };

        // Per-node semaphore.
        let remaining = slot_deadline.saturating_duration_since(Instant::now());
        let node_permit = timeout(remaining, Arc::clone(&node_ref.sem).acquire_owned())
            .await
            .map_err(|_| deadline_or_slot(deadline))?
            .map_err(|_| FetchError::NoSlot)?;

        // Total semaphore.
        let remaining = slot_deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            drop(node_permit);
            return Err(deadline_or_slot(deadline));
        }
        let total_permit = match timeout(remaining, Arc::clone(&self.total).acquire_owned()).await {
            Ok(Ok(p)) => p,
            _ => {
                drop(node_permit);
                return Err(deadline_or_slot(deadline));
            }
        };

        Ok(SlotGuard {
            _total: total_permit,
            _node: node_permit,
            _ref: node_ref,
        })
    }
}

/// Tracks a reference in the per-node map. Decrements on drop and
/// removes the entry when refs reaches zero and the semaphore is the
/// same one (a new entry for the same name is not removed).
#[derive(Debug)]
struct NodeRef {
    name: String,
    sem: Arc<Semaphore>,
    nodes: Arc<std::sync::Mutex<HashMap<String, NodeEntry>>>,
}

impl Drop for NodeRef {
    fn drop(&mut self) {
        if let Ok(mut map) = self.nodes.lock()
            && let Some(entry) = map.get_mut(&self.name)
        {
            entry.refs = entry.refs.saturating_sub(1);
            if entry.refs == 0 && Arc::ptr_eq(&entry.sem, &self.sem) {
                map.remove(&self.name);
            }
        }
    }
}

/// Holds the total and per-node permits and the node reference. When
/// dropped, the permits are released and the reference count is
/// decremented; the per-node entry is removed when the last reference
/// goes away.
#[derive(Debug)]
struct SlotGuard {
    _total: OwnedSemaphorePermit,
    _node: OwnedSemaphorePermit,
    _ref: NodeRef,
}

/// If the caller's deadline passed, return `Deadline`; else `NoSlot`.
fn deadline_or_slot(deadline: Instant) -> FetchError {
    if deadline.saturating_duration_since(Instant::now()).is_zero() {
        FetchError::Deadline
    } else {
        FetchError::NoSlot
    }
}

// ---- error type ----

/// Why the fetcher refused or failed a request.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FetchError {
    /// The caller's request is not allowed (bad method, header or path).
    #[error("the request is not allowed")]
    InvalidRequest,
    /// The name did not resolve.
    #[error("the name did not resolve")]
    NameNotResolved,
    /// At least one resolved address is not global unicast.
    #[error("a resolved address is not global")]
    AddressNotGlobal,
    /// The TCP connection or TLS handshake timed out.
    #[error("the connection timed out")]
    ConnectTimeout,
    /// The TLS handshake failed.
    #[error("the TLS handshake failed")]
    Tls,
    /// The response head did not arrive in time.
    #[error("the response head timed out")]
    HeadTimeout,
    /// No byte arrived for 30 seconds during the body.
    #[error("the connection was idle for too long")]
    IdleTimeout,
    /// The caller's total deadline passed.
    #[error("the total deadline passed")]
    Deadline,
    /// The answer carries a compressed encoding.
    #[error("the answer is compressed")]
    Encoded,
    /// The body exceeds the caller's size cap.
    #[error("the answer body is too large")]
    TooLarge,
    /// No fetch slot was available within the wait time.
    #[error("no fetch slot is available")]
    NoSlot,
    /// The system holds no certificate root.
    #[error("the system holds no certificate root")]
    NoRoots,
    /// TLS cannot be set up.
    #[error("TLS cannot be set up")]
    TlsSetup,
    /// The connection broke or the node is unreachable.
    #[error("the node is unreachable")]
    Unavailable,
    /// More than 32 addresses were resolved.
    #[error("too many resolved addresses")]
    TooManyAddresses,
}

impl FetchError {
    /// A stable code for logs and messages.
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidRequest => "invalid_request",
            Self::NameNotResolved => "name_not_resolved",
            Self::AddressNotGlobal => "address_not_global",
            Self::ConnectTimeout => "connect_timeout",
            Self::Tls => "tls",
            Self::HeadTimeout => "head_timeout",
            Self::IdleTimeout => "idle_timeout",
            Self::Deadline => "deadline",
            Self::Encoded => "encoded",
            Self::TooLarge => "too_large",
            Self::NoSlot => "no_slot",
            Self::NoRoots => "no_roots",
            Self::TlsSetup => "tls_setup",
            Self::Unavailable => "unavailable",
            Self::TooManyAddresses => "too_many_addresses",
        }
    }
}

// ---- the answer ----

/// The node's answer, capped and checked.
#[derive(Debug)]
pub struct Answer {
    /// The HTTP status code.
    pub status: u16,
    /// The `Content-Type` header, if present.
    pub content_type: Option<HeaderValue>,
    /// The body, at most the caller's cap.
    pub body: Bytes,
}

// ---- deadline helper ----

/// The total deadline for a fetch of `size_bytes` at the minimum rate
/// of 1 Mbit/s, with checked arithmetic.
///
/// Formula: `ceil(size_bytes * 8 / 1_000_000) + 20`, where 20 seconds
/// covers the connect budget (10 s) and head budget (10 s). A zero-byte
/// fetch gets 20 seconds.
///
/// Decision 0005 worked example: 64 MiB at 1 Mbit/s =
/// 64 * 1024 * 1024 * 8 / 1_000_000 = 537.0 seconds, plus 20 = 557 s.
pub fn deadline_for_size(size_bytes: u64) -> Option<Duration> {
    transfer_time(size_bytes)?.checked_add(Duration::from_secs(CONNECT_HEAD_BASE_SECS))
}

/// How long `size_bytes` take at the minimum rate, in whole seconds,
/// rounded up.
fn transfer_time(size_bytes: u64) -> Option<Duration> {
    let bits = size_bytes.checked_mul(8)?;
    Some(Duration::from_secs(bits.div_ceil(MIN_RATE_BITS)))
}

// ---- the fetcher ----

/// One request to make. Bundles the arguments of [`Fetcher::fetch`].
pub struct FetchRequest<'a> {
    /// The checked base URL.
    pub address: &'a CheckedAddress,
    /// `GET` or `POST`.
    pub method: Method,
    /// The path under the base, such as `/v1/objects/{id}`.
    pub path: &'a str,
    /// Extra headers. Only `Content-Type` and `Whitespace-Grant` are
    /// allowed.
    pub headers: &'a [(String, String)],
    /// The request body (empty for `GET`).
    pub body: Bytes,
    /// The largest answer body in bytes.
    pub max_body: usize,
    /// The absolute deadline for the whole fetch.
    pub total_deadline: Instant,
}

/// The guarded fetcher. Build with [`Fetcher::new`], then call
/// [`Fetcher::fetch`].
pub struct Fetcher {
    tls: TlsConnector,
    resolver: Box<dyn Resolver>,
    connector: Box<dyn Connector>,
    slots: Slots,
}

impl Fetcher {
    /// A fetcher with the system resolver and the system's TLS roots.
    ///
    /// # Errors
    ///
    /// [`FetchError::NoRoots`] if the system holds no certificate root.
    /// [`FetchError::TlsSetup`] if TLS 1.3 cannot be set up.
    pub fn new(slots: Slots) -> Result<Self, FetchError> {
        Self::with_resolver(Box::new(SystemResolver), slots)
    }

    /// A fetcher with a custom resolver.
    pub fn with_resolver(resolver: Box<dyn Resolver>, slots: Slots) -> Result<Self, FetchError> {
        Ok(Self {
            tls: build_tls_connector()?,
            resolver,
            connector: Box::new(TcpConnector),
            slots,
        })
    }

    #[cfg(test)]
    fn with_resolver_and_connector(
        resolver: Box<dyn Resolver>,
        tcp_connector: Box<dyn Connector>,
        slots: Slots,
    ) -> Result<Self, FetchError> {
        Ok(Self {
            tls: build_tls_connector()?,
            resolver,
            connector: tcp_connector,
            slots,
        })
    }

    /// Fetch from the node at the request's address.
    ///
    /// The fetcher validates the request, acquires a slot, resolves the
    /// name, checks every address (up to 32; more is a refusal), then
    /// tries the checked addresses in order inside one connect deadline.
    /// All addresses passed the range rule before the first connection,
    /// so trying several is safe.
    pub async fn fetch(&self, req: &FetchRequest<'_>) -> Result<Answer, FetchError> {
        // Validate the request before a slot is taken or a connection
        // is tried. Every check here is cheap and deterministic.

        // Method: GET or POST only.
        if req.method != Method::GET && req.method != Method::POST {
            return Err(FetchError::InvalidRequest);
        }
        // GET with a body is refused.
        if req.method == Method::GET && !req.body.is_empty() {
            return Err(FetchError::InvalidRequest);
        }
        // Body cap: at most a lease batch.
        if req.body.len() > MAX_REQUEST_BODY {
            return Err(FetchError::InvalidRequest);
        }
        // Path: the same segment rules as check_base_url, non-empty.
        if req.path.is_empty() || !ws_protocol::check_path(req.path.as_bytes()) {
            return Err(FetchError::InvalidRequest);
        }
        // Headers: closed allowlist, and every value must be a valid
        // header value (no line breaks).
        for (name, value) in req.headers {
            let lower = name.to_ascii_lowercase();
            if !ALLOWED_HEADERS.contains(&lower.as_str()) {
                return Err(FetchError::InvalidRequest);
            }
            if HeaderValue::from_str(value).is_err() {
                return Err(FetchError::InvalidRequest);
            }
        }

        let _guard = self
            .slots
            .acquire(&req.address.name, req.total_deadline)
            .await?;

        // One connect deadline for resolve, TCP and TLS together.
        let connect_deadline = {
            let d = Instant::now()
                .checked_add(CONNECT_TIMEOUT)
                .ok_or(FetchError::ConnectTimeout)?;
            if d > req.total_deadline {
                req.total_deadline
            } else {
                d
            }
        };

        let remaining = connect_deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(deadline_or_connect(req.total_deadline));
        }

        let addrs = timeout(remaining, self.resolver.resolve(&req.address.name))
            .await
            .map_err(|_| deadline_or_connect(req.total_deadline))?
            .map_err(|_| FetchError::NameNotResolved)?;

        if addrs.is_empty() {
            return Err(FetchError::NameNotResolved);
        }
        if addrs.len() > MAX_RESOLVED {
            return Err(FetchError::TooManyAddresses);
        }

        // Check every address before any connection.
        for addr in &addrs {
            if !is_global(*addr) {
                return Err(FetchError::AddressNotGlobal);
            }
        }

        // Build socket addresses with port 443.
        let targets: Vec<SocketAddr> = addrs.iter().map(|ip| SocketAddr::new(*ip, 443)).collect();

        // Try addresses in order inside the connect deadline.
        let tcp = self
            .try_connect(&targets, connect_deadline, req.total_deadline)
            .await?;

        let name = ServerName::try_from(req.address.name.clone()).map_err(|_| FetchError::Tls)?;
        let remaining = connect_deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(deadline_or_connect(req.total_deadline));
        }
        let stream = timeout(remaining, self.tls.connect(name, tcp))
            .await
            .map_err(|_| deadline_or_connect(req.total_deadline))?
            .map_err(|_| FetchError::Tls)?;

        let full_path = if req.address.path.is_empty() {
            req.path.to_owned()
        } else {
            format!("{}{}", req.address.path, req.path)
        };

        send_over(
            stream,
            SendArgs {
                host: &req.address.name,
                method: req.method.clone(),
                path: &full_path,
                headers: req.headers,
                body: req.body.clone(),
                max_body: req.max_body,
                total_deadline: req.total_deadline,
            },
        )
        .await
    }

    /// Try TCP connections to `targets` in order inside `connect_deadline`.
    async fn try_connect(
        &self,
        targets: &[SocketAddr],
        connect_deadline: Instant,
        total_deadline: Instant,
    ) -> Result<TcpStream, FetchError> {
        let mut last_err = FetchError::ConnectTimeout;
        for (target, left) in targets.iter().zip((1..=targets.len()).rev()) {
            let remaining = connect_deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(deadline_or_connect(total_deadline));
            }
            // An equal share for each address left, so one that never
            // answers leaves time for the next.
            let share = u32::try_from(left)
                .ok()
                .and_then(|left| remaining.checked_div(left))
                .unwrap_or(remaining);
            match timeout(share, self.connector.connect(*target)).await {
                Ok(Ok(stream)) => return Ok(stream),
                Ok(Err(_)) => last_err = FetchError::Unavailable,
                Err(_) => last_err = deadline_or_connect(total_deadline),
            }
        }
        Err(last_err)
    }
}

/// If the total deadline passed, return `Deadline`; else `ConnectTimeout`.
fn deadline_or_connect(total_deadline: Instant) -> FetchError {
    if total_deadline
        .saturating_duration_since(Instant::now())
        .is_zero()
    {
        FetchError::Deadline
    } else {
        FetchError::ConnectTimeout
    }
}

/// Arguments for [`send_over`].
struct SendArgs<'a> {
    host: &'a str,
    method: Method,
    path: &'a str,
    headers: &'a [(String, String)],
    body: Bytes,
    max_body: usize,
    total_deadline: Instant,
}

/// The core request logic, generic over any stream. Tests drive this
/// with an in-memory duplex.
async fn send_over<S>(stream: S, args: SendArgs<'_>) -> Result<Answer, FetchError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let SendArgs {
        host,
        method,
        path,
        headers,
        body,
        max_body,
        total_deadline,
    } = args;
    let (mut sender, connection) = hyper::client::conn::http1::Builder::new()
        .max_buf_size(MAX_RESPONSE_HEAD)
        .max_headers(MAX_RESPONSE_HEADERS)
        .handshake(TokioIo::new(stream))
        .await
        .map_err(|_| FetchError::Unavailable)?;
    let _driver = AbortOnDrop(tokio::spawn(connection));

    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, host)
        .header(header::ACCEPT_ENCODING, "identity")
        .header(header::CONNECTION, "close");
    for (name, value) in headers {
        builder = builder.header(name.as_str(), value.as_str());
    }
    let body_len = body.len() as u64;
    if body_len > 0 {
        builder = builder.header(header::CONTENT_LENGTH, body_len);
    }
    let request = builder
        .body(http_body_util::Full::new(body).map_err(|never| match never {}))
        .map_err(|_| FetchError::InvalidRequest)?;

    let remaining = total_deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(FetchError::Deadline);
    }
    // The answer starts after the node read the request, so the head's time
    // starts after the time the body takes at the minimum rate.
    let head_limit = transfer_time(body_len)
        .and_then(|sending| sending.checked_add(HEAD_TIMEOUT))
        .map_or(remaining, |limit| remaining.min(limit));
    let response = timeout(head_limit, sender.send_request(request))
        .await
        .map_err(|_| {
            if total_deadline
                .saturating_duration_since(Instant::now())
                .is_zero()
            {
                FetchError::Deadline
            } else {
                FetchError::HeadTimeout
            }
        })?
        .map_err(|_| FetchError::Unavailable)?;

    let status = response.status().as_u16();

    // Every Content-Encoding value must be "identity".
    for value in response.headers().get_all(header::CONTENT_ENCODING) {
        let trimmed = trim_ascii(value.as_bytes());
        if !trimmed.eq_ignore_ascii_case(b"identity") {
            return Err(FetchError::Encoded);
        }
    }
    // Every Transfer-Encoding token must be "chunked".
    for value in response.headers().get_all(header::TRANSFER_ENCODING) {
        for token in value.as_bytes().split(|&b| b == b',') {
            let trimmed = trim_ascii(token);
            if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case(b"chunked") {
                return Err(FetchError::Encoded);
            }
        }
    }

    let content_type = response.headers().get(header::CONTENT_TYPE).cloned();

    // The declared length refuses a body over the cap before it is read,
    // and sizes the buffer once, so that a large body is not copied while
    // the buffer grows. Without one the least length is 0.
    let body = response.into_body();
    let declared = usize::try_from(body.size_hint().lower()).unwrap_or(usize::MAX);
    if declared > max_body {
        return Err(FetchError::TooLarge);
    }
    let mut collected = Vec::with_capacity(declared);
    let mut limited = Limited::new(body, max_body);

    loop {
        let remaining = total_deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(FetchError::Deadline);
        }
        let frame_limit = remaining.min(IDLE_TIMEOUT);
        let frame = timeout(frame_limit, limited.frame()).await;
        match frame {
            Err(_) => {
                if total_deadline
                    .saturating_duration_since(Instant::now())
                    .is_zero()
                {
                    return Err(FetchError::Deadline);
                }
                return Err(FetchError::IdleTimeout);
            }
            Ok(None) => break,
            Ok(Some(result)) => {
                let frame = result.map_err(|e| {
                    if e.is::<http_body_util::LengthLimitError>() {
                        FetchError::TooLarge
                    } else {
                        FetchError::Unavailable
                    }
                })?;
                if let Some(data) = frame.data_ref() {
                    collected.extend_from_slice(data);
                }
            }
        }
    }

    Ok(Answer {
        status,
        content_type,
        body: Bytes::from(collected),
    })
}

fn trim_ascii(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
        .map_or(start, |p| p.checked_add(1).unwrap_or(bytes.len()));
    bytes.get(start..end).unwrap_or_default()
}

/// TLS 1.3 with aws-lc-rs, against the system's roots.
fn build_tls_connector() -> Result<TlsConnector, FetchError> {
    let mut roots = rustls::RootCertStore::empty();
    let (added, _) =
        roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    if added == 0 {
        return Err(FetchError::NoRoots);
    }
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_protocol_versions(&[&rustls::version::TLS13])
    .map_err(|_| FetchError::TlsSetup)?
    .with_root_certificates(roots)
    .with_no_client_auth();
    Ok(TlsConnector::from(Arc::new(config)))
}

struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- test helpers ----

    struct FakeResolver {
        addrs: Vec<IpAddr>,
    }

    impl Resolver for FakeResolver {
        fn resolve(
            &self,
            _name: &str,
        ) -> Pin<Box<dyn Future<Output = std::io::Result<Vec<IpAddr>>> + Send + '_>> {
            let addrs = self.addrs.clone();
            Box::pin(async move { Ok(addrs) })
        }
    }

    struct EmptyResolver;

    impl Resolver for EmptyResolver {
        fn resolve(
            &self,
            _name: &str,
        ) -> Pin<Box<dyn Future<Output = std::io::Result<Vec<IpAddr>>> + Send + '_>> {
            Box::pin(async { Ok(vec![]) })
        }
    }

    struct FailResolver;

    impl Resolver for FailResolver {
        fn resolve(
            &self,
            _name: &str,
        ) -> Pin<Box<dyn Future<Output = std::io::Result<Vec<IpAddr>>> + Send + '_>> {
            Box::pin(async { Err(std::io::Error::other("resolve failed")) })
        }
    }

    struct CountingConnector {
        count: std::sync::atomic::AtomicU32,
    }

    impl CountingConnector {
        fn new() -> Self {
            Self {
                count: std::sync::atomic::AtomicU32::new(0),
            }
        }
        fn count(&self) -> u32 {
            self.count.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    impl Connector for CountingConnector {
        fn connect(
            &self,
            _addr: SocketAddr,
        ) -> Pin<Box<dyn Future<Output = std::io::Result<TcpStream>> + Send + '_>> {
            self.count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Box::pin(async {
                Err(std::io::Error::new(
                    std::io::ErrorKind::ConnectionRefused,
                    "refused",
                ))
            })
        }
    }

    struct CountingConnectorWrap(Arc<CountingConnector>);

    impl Connector for CountingConnectorWrap {
        fn connect(
            &self,
            addr: SocketAddr,
        ) -> Pin<Box<dyn Future<Output = std::io::Result<TcpStream>> + Send + '_>> {
            self.0.connect(addr)
        }
    }

    fn test_address() -> CheckedAddress {
        check_address("https://node.example.com").unwrap()
    }

    fn global_ip() -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))
    }

    fn private_ip() -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1))
    }

    fn test_req(address: &CheckedAddress) -> FetchRequest<'_> {
        FetchRequest {
            address,
            method: Method::GET,
            path: "/provider",
            headers: &[],
            body: Bytes::new(),
            max_body: 8192,
            total_deadline: Instant::now() + Duration::from_secs(60),
        }
    }

    fn make_fetcher(resolver: Box<dyn Resolver>, connector: Arc<CountingConnector>) -> Fetcher {
        Fetcher::with_resolver_and_connector(
            resolver,
            Box::new(CountingConnectorWrap(connector)),
            Slots::new(4, 2).unwrap(),
        )
        .unwrap()
    }

    // ---- resolver / connector tests ----

    #[tokio::test(start_paused = true)]
    async fn private_address_refused_before_connect() {
        let connector = Arc::new(CountingConnector::new());
        let fetcher = make_fetcher(
            Box::new(FakeResolver {
                addrs: vec![private_ip()],
            }),
            Arc::clone(&connector),
        );
        let addr = test_address();
        let result = fetcher.fetch(&test_req(&addr)).await;
        assert_eq!(result.unwrap_err(), FetchError::AddressNotGlobal);
        assert_eq!(connector.count(), 0, "a connection was attempted");
    }

    #[tokio::test(start_paused = true)]
    async fn mixed_global_and_private_refused() {
        let connector = Arc::new(CountingConnector::new());
        let fetcher = make_fetcher(
            Box::new(FakeResolver {
                addrs: vec![global_ip(), private_ip()],
            }),
            Arc::clone(&connector),
        );
        let addr = test_address();
        let result = fetcher.fetch(&test_req(&addr)).await;
        assert_eq!(result.unwrap_err(), FetchError::AddressNotGlobal);
        assert_eq!(connector.count(), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn empty_resolution_refused() {
        let connector = Arc::new(CountingConnector::new());
        let fetcher = make_fetcher(Box::new(EmptyResolver), Arc::clone(&connector));
        let addr = test_address();
        let result = fetcher.fetch(&test_req(&addr)).await;
        assert_eq!(result.unwrap_err(), FetchError::NameNotResolved);
        assert_eq!(connector.count(), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn ipv4_mapped_loopback_refused() {
        let connector = Arc::new(CountingConnector::new());
        let fetcher = make_fetcher(
            Box::new(FakeResolver {
                addrs: vec![IpAddr::V6(Ipv6Addr::new(0, 0, 0, 0, 0, 0xffff, 0x7f00, 1))],
            }),
            Arc::clone(&connector),
        );
        let addr = test_address();
        let result = fetcher.fetch(&test_req(&addr)).await;
        assert_eq!(result.unwrap_err(), FetchError::AddressNotGlobal);
        assert_eq!(connector.count(), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn resolution_failure_reported() {
        let connector = Arc::new(CountingConnector::new());
        let fetcher = make_fetcher(Box::new(FailResolver), Arc::clone(&connector));
        let addr = test_address();
        let result = fetcher.fetch(&test_req(&addr)).await;
        assert_eq!(result.unwrap_err(), FetchError::NameNotResolved);
        assert_eq!(connector.count(), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn more_than_32_addresses_refused() {
        let connector = Arc::new(CountingConnector::new());
        let addrs: Vec<IpAddr> = (1u8..=33)
            .map(|i| IpAddr::V4(Ipv4Addr::new(93, 184, 216, i)))
            .collect();
        let fetcher = make_fetcher(Box::new(FakeResolver { addrs }), Arc::clone(&connector));
        let addr = test_address();
        let result = fetcher.fetch(&test_req(&addr)).await;
        assert_eq!(result.unwrap_err(), FetchError::TooManyAddresses);
        assert_eq!(connector.count(), 0);
    }

    // ---- per-node slot enforcement ----

    #[tokio::test(start_paused = true)]
    async fn per_node_slot_enforced() {
        let slots = Slots::new(4, 1).unwrap();
        let name = "node.example.com";
        let dl = Instant::now() + Duration::from_secs(60);
        let g1 = slots.acquire(name, dl).await.unwrap();
        // A long deadline gives NoSlot after SLOT_WAIT.
        assert_eq!(
            slots.acquire(name, dl).await.unwrap_err(),
            FetchError::NoSlot
        );
        // A short deadline gives Deadline.
        let short = Instant::now() + Duration::from_secs(1);
        assert_eq!(
            slots.acquire(name, short).await.unwrap_err(),
            FetchError::Deadline
        );
        // A different node works.
        drop(slots.acquire("other.example.com", dl).await.unwrap());
        // After dropping, the same node works again.
        drop(g1);
        let _g3 = slots.acquire(name, dl).await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn total_slot_enforced() {
        let slots = Slots::new(2, 2).unwrap();
        let dl = Instant::now() + Duration::from_secs(60);
        let _g1 = slots.acquire("a.example.com", dl).await.unwrap();
        let _g2 = slots.acquire("b.example.com", dl).await.unwrap();
        assert_eq!(
            slots.acquire("c.example.com", dl).await.unwrap_err(),
            FetchError::NoSlot
        );
        let short = Instant::now() + Duration::from_secs(1);
        assert_eq!(
            slots.acquire("d.example.com", short).await.unwrap_err(),
            FetchError::Deadline
        );
    }

    #[tokio::test(start_paused = true)]
    async fn per_node_slot_serializes_concurrent_requests() {
        use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
        let slots = Arc::new(Slots::new(4, 1).unwrap());
        let dl = Instant::now() + Duration::from_secs(60);
        let held = Arc::new(AtomicU32::new(0));

        let g1 = slots.acquire("n.example.com", dl).await.unwrap();
        let (s2, h2c) = (Arc::clone(&slots), Arc::clone(&held));
        let t2 = tokio::spawn(async move {
            let g = s2.acquire("n.example.com", dl).await.unwrap();
            h2c.fetch_add(1, SeqCst);
            tokio::time::sleep(Duration::from_millis(100)).await;
            h2c.fetch_sub(1, SeqCst);
            drop(g);
        });
        tokio::time::sleep(Duration::from_millis(1)).await;
        drop(g1);
        // Task 3 arrives after task 1 drops.
        let (s3, h3c) = (Arc::clone(&slots), Arc::clone(&held));
        let t3 = tokio::spawn(async move {
            let g = s3.acquire("n.example.com", dl).await.unwrap();
            assert_eq!(h3c.load(SeqCst), 0, "two requests ran at once");
            drop(g);
        });
        t2.await.unwrap();
        t3.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn slot_map_empty_after_timeout_and_drop() {
        let slots = Slots::new(4, 1).unwrap();
        let dl = Instant::now() + Duration::from_secs(60);
        let g = slots.acquire("n.example.com", dl).await.unwrap();
        let _ = slots
            .acquire("n.example.com", Instant::now() + Duration::from_secs(1))
            .await;
        drop(slots.acquire("n.example.com", dl));
        drop(g);
        assert!(slots.nodes.lock().unwrap().is_empty(), "leaked entries");
    }

    // ---- send_over tests ----

    async fn serve(mut socket: tokio::io::DuplexStream, response: Vec<u8>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut buf = Vec::new();
        while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
            let mut chunk = [0u8; 1024];
            let n = socket.read(&mut chunk).await.unwrap();
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
        }
        socket.write_all(&response).await.unwrap();
        socket.shutdown().await.unwrap();
    }

    fn get_args(path: &str, max_body: usize, deadline: Instant) -> SendArgs<'_> {
        SendArgs {
            host: "node.example.com",
            method: Method::GET,
            path,
            headers: &[],
            body: Bytes::new(),
            max_body,
            total_deadline: deadline,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_200_with_a_small_body_is_returned() {
        let (client, server) = tokio::io::duplex(1 << 16);
        let body = b"hello";
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            std::str::from_utf8(body).unwrap()
        );
        tokio::spawn(serve(server, response.into_bytes()));
        let deadline = Instant::now() + Duration::from_secs(60);
        let answer = send_over(client, get_args("/provider", 8192, deadline))
            .await
            .unwrap();
        assert_eq!(answer.status, 200);
        assert_eq!(answer.body.as_ref(), b"hello");
    }

    #[tokio::test(start_paused = true)]
    async fn a_declared_length_over_the_cap_is_refused_before_the_body() {
        let (client, server) = tokio::io::duplex(1 << 16);
        let response = b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n".to_vec();
        tokio::spawn(serve(server, response));
        let deadline = Instant::now() + Duration::from_secs(60);
        let result = send_over(client, get_args("/v1/objects/abc", 50, deadline)).await;
        assert_eq!(result.unwrap_err(), FetchError::TooLarge);
    }

    #[tokio::test(start_paused = true)]
    async fn compressed_answer_refused() {
        let (client, server) = tokio::io::duplex(1 << 16);
        let response =
            b"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: 2\r\n\r\nab".to_vec();
        tokio::spawn(serve(server, response));
        let deadline = Instant::now() + Duration::from_secs(60);
        let result = send_over(client, get_args("/provider", 8192, deadline)).await;
        assert_eq!(result.unwrap_err(), FetchError::Encoded);
    }

    #[tokio::test(start_paused = true)]
    async fn identity_encoding_accepted() {
        let (client, server) = tokio::io::duplex(1 << 16);
        let response =
            b"HTTP/1.1 200 OK\r\nContent-Encoding: identity\r\nContent-Length: 2\r\n\r\nok"
                .to_vec();
        tokio::spawn(serve(server, response));
        let deadline = Instant::now() + Duration::from_secs(60);
        let answer = send_over(client, get_args("/provider", 8192, deadline))
            .await
            .unwrap();
        assert_eq!(answer.status, 200);
        assert_eq!(answer.body.as_ref(), b"ok");
    }

    #[tokio::test(start_paused = true)]
    async fn duplicate_content_encoding_refused() {
        let (client, server) = tokio::io::duplex(1 << 16);
        let response = b"HTTP/1.1 200 OK\r\n\
            Content-Encoding: identity\r\n\
            Content-Encoding: gzip\r\n\
            Content-Length: 2\r\n\r\nab"
            .to_vec();
        tokio::spawn(serve(server, response));
        let deadline = Instant::now() + Duration::from_secs(60);
        let result = send_over(client, get_args("/provider", 8192, deadline)).await;
        assert_eq!(result.unwrap_err(), FetchError::Encoded);
    }

    #[tokio::test(start_paused = true)]
    async fn transfer_encoding_gzip_chunked_refused() {
        let (client, server) = tokio::io::duplex(1 << 16);
        let response = b"HTTP/1.1 200 OK\r\n\
            Transfer-Encoding: gzip, chunked\r\n\r\n\
            5\r\nhello\r\n0\r\n\r\n"
            .to_vec();
        tokio::spawn(serve(server, response));
        let deadline = Instant::now() + Duration::from_secs(60);
        let result = send_over(client, get_args("/provider", 8192, deadline)).await;
        assert_eq!(result.unwrap_err(), FetchError::Encoded);
    }

    #[tokio::test(start_paused = true)]
    async fn chunked_body_over_cap_refused() {
        let (client, server) = tokio::io::duplex(1 << 16);
        let chunk = "x".repeat(100);
        let response = format!(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n\
             64\r\n{chunk}\r\n0\r\n\r\n"
        );
        tokio::spawn(serve(server, response.into_bytes()));
        let deadline = Instant::now() + Duration::from_secs(60);
        let result = send_over(client, get_args("/v1/objects/abc", 50, deadline)).await;
        assert_eq!(result.unwrap_err(), FetchError::TooLarge);
    }

    #[tokio::test(start_paused = true)]
    async fn a_3xx_is_returned_not_followed() {
        let (client, server) = tokio::io::duplex(1 << 16);
        let response =
            b"HTTP/1.1 302 Found\r\nLocation: https://evil.com\r\nContent-Length: 0\r\n\r\n"
                .to_vec();
        tokio::spawn(serve(server, response));
        let deadline = Instant::now() + Duration::from_secs(60);
        let answer = send_over(client, get_args("/provider", 8192, deadline))
            .await
            .unwrap();
        assert_eq!(answer.status, 302);
    }

    #[tokio::test(start_paused = true)]
    async fn head_timeout_fires() {
        let (client, _server) = tokio::io::duplex(1 << 16);
        let deadline = Instant::now() + Duration::from_secs(60);
        let result = send_over(client, get_args("/provider", 8192, deadline)).await;
        assert_eq!(result.unwrap_err(), FetchError::HeadTimeout);
    }

    /// The largest lease batch at 1 Mbit/s takes 70 seconds to send. The
    /// head's 10 seconds do not run meanwhile.
    #[tokio::test(start_paused = true)]
    async fn a_large_body_at_the_minimum_rate_gets_its_answer() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        const PER_SECOND: usize = 125_000;
        let (client, mut server) = tokio::io::duplex(1 << 16);
        tokio::spawn(async move {
            let mut read = 0;
            while read < MAX_REQUEST_BODY {
                let mut second = vec![0u8; PER_SECOND.min(MAX_REQUEST_BODY - read)];
                // check-allow(test-clock): paused clock simulates a slow link
                tokio::time::sleep(Duration::from_secs(1)).await;
                read += server.read_exact(&mut second).await.unwrap();
            }
            server
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                .await
                .unwrap();
            let _ = server.read_to_end(&mut Vec::new()).await;
        });
        let mut args = get_args("/v1/leases", 0, Instant::now() + Duration::from_secs(120));
        args.method = Method::POST;
        args.body = Bytes::from(vec![0u8; MAX_REQUEST_BODY]);
        assert_eq!(send_over(client, args).await.unwrap().status, 200);
    }

    #[tokio::test(start_paused = true)]
    async fn idle_timeout_fires_during_body() {
        let (client, server) = tokio::io::duplex(1 << 16);
        tokio::spawn(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let mut buf = [0u8; 1024];
            let mut socket = server;
            loop {
                let n = socket.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\npartial")
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_secs(120)).await;
        });
        let deadline = Instant::now() + Duration::from_secs(120);
        let result = send_over(client, get_args("/v1/objects/abc", 8192, deadline)).await;
        assert_eq!(result.unwrap_err(), FetchError::IdleTimeout);
    }

    #[tokio::test(start_paused = true)]
    async fn total_deadline_fires() {
        let (client, server) = tokio::io::duplex(1 << 16);
        tokio::spawn(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let mut buf = [0u8; 1024];
            let mut socket = server;
            loop {
                let n = socket.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 10000\r\n\r\n")
                .await
                .unwrap();
            for _ in 0..100 {
                tokio::time::sleep(Duration::from_secs(10)).await;
                let _ = socket.write_all(b"x").await;
            }
        });
        let deadline = Instant::now() + Duration::from_secs(15);
        let result = send_over(client, get_args("/v1/objects/abc", 100_000, deadline)).await;
        assert_eq!(result.unwrap_err(), FetchError::Deadline);
    }

    // ---- request validation (R3) ----

    #[tokio::test(start_paused = true)]
    async fn invalid_requests_refused_before_resolve() {
        let connector = Arc::new(CountingConnector::new());
        let fetcher = make_fetcher(Box::new(FailResolver), Arc::clone(&connector));
        let addr = test_address();
        let inv = FetchError::InvalidRequest;
        for path in ["/../secret", "/provider?x=1", "/%2E%2E/secret"] {
            let mut r = test_req(&addr);
            r.path = path;
            assert_eq!(fetcher.fetch(&r).await.unwrap_err(), inv, "{path}");
        }
        let bad_hdr = vec![("Content-Type".to_owned(), "a\r\nEvil: 1".to_owned())];
        let mut r = test_req(&addr);
        r.headers = &bad_hdr;
        assert_eq!(fetcher.fetch(&r).await.unwrap_err(), inv, "header value");
        let mut r = test_req(&addr);
        r.body = Bytes::from_static(b"body on get");
        assert_eq!(fetcher.fetch(&r).await.unwrap_err(), inv, "GET body");
        let mut r = test_req(&addr);
        r.method = Method::DELETE;
        assert_eq!(fetcher.fetch(&r).await.unwrap_err(), inv, "DELETE");
        let cl = vec![("Content-Length".to_owned(), "0".to_owned())];
        let mut r = test_req(&addr);
        r.method = Method::POST;
        r.headers = &cl;
        assert_eq!(fetcher.fetch(&r).await.unwrap_err(), inv, "Content-Length");
        assert_eq!(connector.count(), 0, "a connection was attempted");
    }

    // ---- fallback and connect timeout (R6) ----

    #[tokio::test(start_paused = true)]
    async fn second_address_tried_after_first_refuses() {
        let c = Arc::new(CountingConnector::new());
        let addrs = vec![global_ip(), IpAddr::V4(Ipv4Addr::new(93, 184, 216, 2))];
        let f = make_fetcher(Box::new(FakeResolver { addrs }), Arc::clone(&c));
        let a = test_address();
        let _ = f.fetch(&test_req(&a)).await;
        assert_eq!(c.count(), 2, "did not try the second address");
    }

    /// Hangs on the first address and refuses every other.
    struct FirstHangs(Arc<CountingConnector>);

    impl Connector for FirstHangs {
        fn connect(
            &self,
            addr: SocketAddr,
        ) -> Pin<Box<dyn Future<Output = std::io::Result<TcpStream>> + Send + '_>> {
            let refused = self.0.connect(addr);
            if self.0.count() == 1 {
                Box::pin(std::future::pending())
            } else {
                refused
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_address_that_never_answers_leaves_time_for_the_next() {
        let count = Arc::new(CountingConnector::new());
        let f = Fetcher::with_resolver_and_connector(
            Box::new(FakeResolver {
                addrs: vec![global_ip(), global_ip()],
            }),
            Box::new(FirstHangs(Arc::clone(&count))),
            Slots::new(4, 2).unwrap(),
        )
        .unwrap();
        let a = test_address();
        assert_eq!(
            f.fetch(&test_req(&a)).await.unwrap_err(),
            FetchError::Unavailable
        );
        assert_eq!(count.count(), 2, "did not try the second address");
    }

    struct HangConnector;

    impl Connector for HangConnector {
        fn connect(
            &self,
            _addr: SocketAddr,
        ) -> Pin<Box<dyn Future<Output = std::io::Result<TcpStream>> + Send + '_>> {
            Box::pin(async {
                // check-allow(test-clock): paused clock simulates a hanging connection
                tokio::time::sleep(Duration::from_secs(600)).await;
                unreachable!()
            })
        }
    }

    #[tokio::test(start_paused = true)]
    async fn connect_timeout_reported() {
        let r = Box::new(FakeResolver {
            addrs: vec![global_ip()],
        });
        let f = Fetcher::with_resolver_and_connector(
            r,
            Box::new(HangConnector),
            Slots::new(4, 2).unwrap(),
        )
        .unwrap();
        let a = test_address();
        assert_eq!(
            f.fetch(&test_req(&a)).await.unwrap_err(),
            FetchError::ConnectTimeout
        );
    }
}
