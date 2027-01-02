//! One request: resolve, check, connect, send, read, each in its time.

use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, LengthLimitError, Limited};
use hyper::body::{Body, Incoming};
use hyper::client::conn::http1::SendRequest;
use hyper::header::{self, HeaderValue};
use hyper::http::request::Builder;
use hyper::{Method, Request, Response};
use hyper_util::rt::TokioIo;
use rustls::pki_types::ServerName;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::time::{Instant, timeout_at};
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;

use crate::address::CheckedAddress;
use crate::pieces::{Outgoing, Pieces};
use crate::process::{self, Egress};
use crate::ranges::is_global;
use crate::slots::Slots;
use crate::txt;

#[cfg(test)]
mod tests;

// The times are those of decision 0005, rule 5.

/// DNS resolution, TCP and TLS together.
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The response head, after the request body was sent.
const HEAD_TIMEOUT: Duration = Duration::from_secs(10);

/// How long an upload waits for its answer once the last bytes are on their
/// way: what still lies between the two takes a minute at the minimum rate, and
/// the node may write 1 GiB to a slow disk before it answers.
const STORED_TIMEOUT: Duration = Duration::from_secs(180);

/// The longest pause between two received bytes of the body, and between two
/// pieces of an upload that the other side takes.
pub(crate) const IDLE_TIMEOUT: Duration = Duration::from_secs(30);

/// The slowest link a deadline allows for: 1 Mbit/s.
const MIN_RATE_BITS: u64 = 1_000_000;

/// The most addresses one name may resolve to. Each is checked and may be
/// tried, and a real node has a few.
const MAX_RESOLVED: usize = 32;

/// The longest response head. Above the 16 headers and few hundred bytes a
/// provider sends (binding section 8.3), below what hurts the hub.
pub(crate) const MAX_RESPONSE_HEAD: usize = 16 * 1024;

/// The most response headers.
const MAX_RESPONSE_HEADERS: usize = 64;

/// The headers a caller may set: the media type of a `POST` body, and the
/// grant of the upload check at connect time.
const ALLOWED_HEADERS: [&str; 2] = ["content-type", "whitespace-grant"];

/// The largest request body: a lease batch is the largest thing the hub
/// sends a node.
pub(crate) const MAX_REQUEST_BODY: usize = ws_protocol::limits::MAX_LEASE_BATCH_LEN;

/// The largest body of an upload: 1 GiB, the largest file the hub scans.
const MAX_UPLOAD: u64 = 1 << 30;

/// Why the fetcher refused or failed a request.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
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
    /// The answer carries a compressed encoding. Holds its HTTP status.
    #[error("the answer is compressed (status {0})")]
    Encoded(u16),
    /// The body exceeds the caller's size cap. Holds the HTTP status of the
    /// answer, because an error page is often larger than what was asked for.
    #[error("the answer body is too large (status {0})")]
    TooLarge(u16),
    /// No fetch slot was available within the wait time.
    #[error("no fetch slot is available")]
    NoSlot,
    /// The system holds no certificate root.
    #[error("the system holds no certificate root")]
    NoRoots,
    /// TLS cannot be set up.
    #[error("TLS cannot be set up")]
    TlsSetup,
    /// The connection broke or the other side is unreachable.
    #[error("the connection broke or could not be made")]
    Unavailable,
    /// More than 32 addresses were resolved.
    #[error("too many resolved addresses")]
    TooManyAddresses,
    /// The base given to [`HubClient`](crate::HubClient) is not allowed.
    #[error("the hub's address is neither https nor http to a loopback address")]
    HubAddress,
    /// The process of [`Egress::Process`] does not answer.
    #[error("the fetch process does not answer")]
    NoProcess,
    /// The caller gave fewer or more bytes than it said an upload has.
    #[error("the upload is not as long as its caller said")]
    BodyCut,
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
            Self::Encoded(_) => "encoded",
            Self::TooLarge(_) => "too_large",
            Self::NoSlot => "no_slot",
            Self::NoRoots => "no_roots",
            Self::TlsSetup => "tls_setup",
            Self::Unavailable => "unavailable",
            Self::TooManyAddresses => "too_many_addresses",
            Self::HubAddress => "hub_address",
            Self::NoProcess => "no_process",
            Self::BodyCut => "body_cut",
        }
    }
}

/// The other side's answer, capped and checked.
#[derive(Debug)]
pub struct Answer {
    /// The HTTP status code.
    pub status: u16,
    /// The `Content-Type` header, if present.
    pub content_type: Option<HeaderValue>,
    /// The `Retry-After` header, if present and in whole seconds.
    pub retry_after: Option<Duration>,
    /// The body, at most the caller's cap.
    pub body: Bytes,
}

/// The total deadline for a fetch of `size_bytes`: the connect time, the
/// head's time and the transfer at 1 Mbit/s. 557 seconds for the 64 MiB of
/// the decision's example. `None` if the time does not fit.
pub fn deadline_for_size(size_bytes: u64) -> Option<Duration> {
    transfer_time(size_bytes)?
        .checked_add(CONNECT_TIMEOUT)?
        .checked_add(HEAD_TIMEOUT)
}

/// How long `size_bytes` take at the minimum rate, in whole seconds,
/// rounded up.
fn transfer_time(size_bytes: u64) -> Option<Duration> {
    let bits = size_bytes.checked_mul(8)?;
    Some(Duration::from_secs(bits.div_ceil(MIN_RATE_BITS)))
}

/// The instant `time` from now.
pub(crate) fn after(time: Duration) -> Instant {
    let now = Instant::now();
    now.checked_add(time).unwrap_or(now)
}

/// Runs `step` until `end` or `deadline`, whichever comes first. A step
/// that did not end by then fails: with [`FetchError::Deadline`] if the
/// deadline has passed, with `late` if not.
pub(crate) async fn within<T>(
    step: impl Future<Output = T>,
    end: Instant,
    deadline: Instant,
    late: FetchError,
) -> Result<T, FetchError> {
    let end = end.min(deadline);
    // Checked first: `timeout_at` polls the step before it looks at the
    // time, so steps that are always ready would never end.
    if Instant::now() < end
        && let Ok(done) = timeout_at(end, step).await
    {
        return Ok(done);
    }
    Err(if Instant::now() >= deadline {
        FetchError::Deadline
    } else {
        late
    })
}

/// One request to make, for [`Fetcher::fetch`].
pub struct FetchRequest<'a> {
    /// The checked base URL.
    pub address: &'a CheckedAddress,
    /// `GET` or `POST`.
    pub method: Method,
    /// The path under the base, such as `/v1/objects/{id}`.
    pub path: &'a str,
    /// Only `Content-Type` and `Whitespace-Grant` are allowed.
    pub headers: &'a [(String, String)],
    /// The request body, empty for `GET`, at most a lease batch.
    pub body: Bytes,
    /// The largest answer body in bytes.
    pub max_body: usize,
    /// When the whole fetch must have ended.
    pub total_deadline: Instant,
}

impl FetchRequest<'_> {
    /// The HTTP request, if this asks only for what the hub sends a node.
    fn build(&self) -> Result<Request<Pieces>, FetchError> {
        let method_ok = match self.method {
            Method::GET => self.body.is_empty(),
            Method::POST => self.body.len() <= MAX_REQUEST_BODY,
            _ => false,
        };
        if !method_ok {
            return Err(FetchError::InvalidRequest);
        }
        self.build_with(Pieces::whole(self.body.clone())?)
    }

    /// The same with `body`, whatever its size and the method.
    fn build_with(&self, body: Pieces) -> Result<Request<Pieces>, FetchError> {
        let path_ok = !self.path.is_empty() && ws_protocol::check_path(self.path.as_bytes());
        let headers_ok = self.headers.iter().all(|(name, _)| {
            ALLOWED_HEADERS
                .iter()
                .any(|allowed| name.eq_ignore_ascii_case(allowed))
        });
        if !(path_ok && headers_ok) {
            return Err(FetchError::InvalidRequest);
        }
        let mut builder = Request::builder()
            .method(&self.method)
            .uri(format!("{}{}", self.address.path(), self.path))
            .header(header::HOST, self.address.name())
            .header(header::ACCEPT_ENCODING, "identity")
            .header(header::CONNECTION, "close");
        for (name, value) in self.headers {
            builder = builder.header(name, value);
        }
        // The builder refuses a value with a line break.
        builder.body(body).map_err(|_| FetchError::InvalidRequest)
    }
}

/// The start of a request for `uri` to a service that the hub's own code or
/// the operator of this process names.
pub(crate) fn service_request(
    method: Method,
    uri: String,
    headers: &[(&str, &str)],
) -> Result<Builder, FetchError> {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::ACCEPT_ENCODING, "identity");
    for (name, value) in headers {
        let mut value = HeaderValue::from_str(value).map_err(|_| FetchError::InvalidRequest)?;
        // Left out of what the HTTP stack may log. Over HTTP/2 it goes as a
        // literal that no table keeps, as Apple asks.
        value.set_sensitive(name.eq_ignore_ascii_case("authorization"));
        request = request.header(*name, value);
    }
    Ok(request)
}

/// The request of [`Fetcher::push`].
fn build_push(
    address: &CheckedAddress,
    target: &str,
    headers: &[(&str, &str)],
    body: Bytes,
) -> Result<Request<Pieces>, FetchError> {
    if !target.starts_with('/') {
        return Err(FetchError::InvalidRequest);
    }
    // hyper states no length for an empty body, and servers may answer 411
    // to a `POST` without one.
    let mut builder = Request::post(target)
        .header(header::HOST, address.name())
        .header(header::ACCEPT_ENCODING, "identity")
        .header(header::CONNECTION, "close")
        .header(header::CONTENT_LENGTH, body.len());
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    builder
        .body(Pieces::whole(body)?)
        .map_err(|_| FetchError::InvalidRequest)
}

/// What hyper asks of the error of a body.
type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// A connection as the fetcher uses it.
pub(crate) trait Connection: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Connection for T {}

pub(crate) type IoFuture<'a, T> = Pin<Box<dyn Future<Output = std::io::Result<T>> + Send + 'a>>;

/// What the fetcher asks the system for. Tests replace it; the address and
/// range rules hold for whatever it answers.
pub(crate) trait Network: Send + Sync {
    /// Where the system's resolver takes questions, if it names one.
    fn resolver(&self) -> Option<SocketAddr> {
        None
    }

    /// The addresses of the DNS name `name`.
    fn resolve<'a>(&'a self, name: &'a str) -> IoFuture<'a, Vec<IpAddr>>;

    /// A TCP connection to `addr`.
    fn connect(&self, addr: SocketAddr) -> IoFuture<'_, Box<dyn Connection>>;
}

pub(crate) struct System;

impl Network for System {
    fn resolver(&self) -> Option<SocketAddr> {
        txt::system_resolver()
    }

    fn resolve<'a>(&'a self, name: &'a str) -> IoFuture<'a, Vec<IpAddr>> {
        Box::pin(async move {
            // The final dot makes the name absolute. Without it the system
            // also tries the name under its own search domains, so an
            // address a stranger chose could name a host of the hub's
            // network.
            let found = tokio::net::lookup_host(format!("{name}.:443")).await?;
            Ok(found.map(|addr| addr.ip()).collect())
        })
    }

    fn connect(&self, addr: SocketAddr) -> IoFuture<'_, Box<dyn Connection>> {
        Box::pin(async move { Ok(Box::new(TcpStream::connect(addr).await?) as Box<_>) })
    }
}

/// The guarded fetcher.
pub struct Fetcher {
    way: Way,
    slots: Slots,
}

enum Way {
    Direct(Direct),
    Process(PathBuf),
}

impl Fetcher {
    /// A fetcher with the system's resolver and certificate roots.
    ///
    /// # Errors
    ///
    /// With [`Egress::Own`], [`FetchError::NoRoots`] if the system holds no
    /// certificate root and [`FetchError::TlsSetup`] if TLS 1.3 cannot be
    /// set up. With [`Egress::Process`] each fetch says so.
    pub fn new(slots: Slots, egress: &Egress) -> Result<Self, FetchError> {
        let way = match egress {
            Egress::Own => Way::Direct(Direct::new()?),
            Egress::Process(socket) => Way::Process(socket.clone()),
        };
        Ok(Self { way, slots })
    }

    #[cfg(test)]
    pub(crate) fn with_direct(direct: Direct, slots: Slots) -> Self {
        let way = Way::Direct(direct);
        Self { way, slots }
    }

    /// Sends `req` to the node on a connection of its own and reads the
    /// answer. A redirect is an answer like any other.
    ///
    /// # Errors
    ///
    /// The [`FetchError`] of the first rule that the request, the name's
    /// addresses or the answer break, or of the step that failed.
    pub async fn fetch(&self, req: &FetchRequest<'_>) -> Result<Answer, FetchError> {
        self.send(req.address, req.build()?, req.max_body, req.total_deadline)
            .await
    }

    /// Sends `body` to the node in a `POST` as it comes, so that no more than
    /// a few pieces of it are in memory at once, and reads the answer. Of `req`
    /// everything but the method and the body counts. A node that takes nothing
    /// for 30 seconds is given up. One that answers before it took everything
    /// ends the upload.
    ///
    /// # Errors
    ///
    /// As [`fetch`](Self::fetch), and [`FetchError::BodyCut`].
    pub async fn upload(&self, req: &FetchRequest<'_>, body: Pieces) -> Result<Answer, FetchError> {
        if body.left() > MAX_UPLOAD {
            return Err(FetchError::InvalidRequest);
        }
        let mut request = req.build_with(body)?;
        *request.method_mut() = Method::POST;
        self.send(req.address, request, req.max_body, req.total_deadline)
            .await
    }

    /// Sends a `POST` with `body` to `target` at the push service `address`,
    /// under the same rules, and reads the answer. `target` is
    /// the path and query of the endpoint as the service gave it: RFC 8030
    /// leaves its form to the service, so the path syntax of a node does
    /// not hold for it.
    ///
    /// # Errors
    ///
    /// As [`fetch`](Self::fetch).
    pub async fn push(
        &self,
        address: &CheckedAddress,
        target: &str,
        headers: &[(&str, &str)],
        body: Bytes,
        max_body: usize,
        total_deadline: Instant,
    ) -> Result<Answer, FetchError> {
        let request = build_push(address, target, headers, body)?;
        self.send(address, request, max_body, total_deadline).await
    }

    /// Whether `value` is a TXT record of the name `label` under that of
    /// `address`, spaces around it aside. It takes a slot as a fetch does,
    /// and 10 seconds at most.
    ///
    /// # Errors
    ///
    /// [`FetchError::Unavailable`] if the system's resolver has no answer,
    /// [`FetchError::NoSlot`], [`FetchError::Deadline`] and, with
    /// [`Egress::Process`], [`FetchError::NoProcess`].
    pub async fn has_txt(
        &self,
        address: &CheckedAddress,
        label: &str,
        value: &str,
    ) -> Result<bool, FetchError> {
        let deadline = after(CONNECT_TIMEOUT);
        let _slot = self.slots.acquire(address.name(), deadline).await?;
        let name = format!("{label}.{}", address.name());
        match &self.way {
            Way::Direct(direct) => direct.has_txt(&name, value, deadline).await,
            Way::Process(socket) => process::ask_txt(socket, name, value, deadline).await,
        }
    }

    async fn send(
        &self,
        address: &CheckedAddress,
        request: Request<Pieces>,
        max_body: usize,
        deadline: Instant,
    ) -> Result<Answer, FetchError> {
        let _slot = self.slots.acquire(address.name(), deadline).await?;
        match &self.way {
            Way::Direct(direct) => direct.send(address, request, max_body, deadline).await,
            Way::Process(socket) => {
                process::ask(socket, address, request, max_body, deadline).await
            }
        }
    }
}

/// Fetches from this process, without the slots.
pub(crate) struct Direct {
    tls: TlsConnector,
    network: Box<dyn Network>,
}

impl Direct {
    pub(crate) fn new() -> Result<Self, FetchError> {
        Ok(Self::on(Box::new(System), build_tls_connector()?))
    }

    pub(crate) fn on(network: Box<dyn Network>, tls: TlsConnector) -> Self {
        Self { tls, network }
    }

    pub(crate) async fn send(
        &self,
        address: &CheckedAddress,
        request: Request<Pieces>,
        max_body: usize,
        deadline: Instant,
    ) -> Result<Answer, FetchError> {
        let stream = self.connect(address.name(), deadline).await?;
        send_pieces(stream, request, max_body, deadline).await
    }

    pub(crate) async fn has_txt(
        &self,
        name: &str,
        value: &str,
        deadline: Instant,
    ) -> Result<bool, FetchError> {
        let asked = txt::ask(&*self.network, name, value);
        within(asked, deadline, deadline, FetchError::Deadline)
            .await?
            .map_err(|_| FetchError::Unavailable)
    }

    /// Resolves `name`, checks every address, and only then connects to
    /// one of them.
    async fn connect(
        &self,
        name: &str,
        deadline: Instant,
    ) -> Result<TlsStream<Box<dyn Connection>>, FetchError> {
        let end = after(CONNECT_TIMEOUT);
        let late = FetchError::ConnectTimeout;
        let addrs = within(self.network.resolve(name), end, deadline, late.clone())
            .await?
            .map_err(|_| FetchError::NameNotResolved)?;
        if addrs.is_empty() {
            return Err(FetchError::NameNotResolved);
        }
        if addrs.len() > MAX_RESOLVED {
            return Err(FetchError::TooManyAddresses);
        }
        if !addrs.iter().copied().all(is_global) {
            return Err(FetchError::AddressNotGlobal);
        }
        let addrs: Vec<_> = addrs.iter().map(|ip| SocketAddr::new(*ip, 443)).collect();
        let tcp = connect_first(&*self.network, &addrs, end.min(deadline), deadline).await?;
        handshake(&self.tls, name, tcp, end, deadline).await
    }
}

/// The first of `addrs` that takes a connection. Each gets an equal share
/// of the time left until `end`, so one that never answers leaves time for
/// the next.
pub(crate) async fn connect_first(
    network: &dyn Network,
    addrs: &[SocketAddr],
    end: Instant,
    deadline: Instant,
) -> Result<Box<dyn Connection>, FetchError> {
    let mut failed = FetchError::ConnectTimeout;
    for (addr, left) in addrs.iter().zip((1..=addrs.len()).rev()) {
        let time = end.saturating_duration_since(Instant::now());
        let share = u32::try_from(left)
            .ok()
            .and_then(|left| time.checked_div(left))
            .unwrap_or(time);
        let tcp = network.connect(*addr);
        match within(tcp, after(share), deadline, FetchError::ConnectTimeout).await {
            Ok(Ok(stream)) => return Ok(stream),
            Ok(Err(_)) => failed = FetchError::Unavailable,
            Err(late) => failed = late,
        }
    }
    Err(failed)
}

/// TLS over `tcp` with a server that has a certificate for `name`, until
/// `end` or `deadline`.
pub(crate) async fn handshake(
    tls: &TlsConnector,
    name: &str,
    tcp: Box<dyn Connection>,
    end: Instant,
    deadline: Instant,
) -> Result<TlsStream<Box<dyn Connection>>, FetchError> {
    let server = ServerName::try_from(name.to_owned()).map_err(|_| FetchError::Tls)?;
    let shaken = tls.connect(server, tcp);
    within(shaken, end, deadline, FetchError::ConnectTimeout)
        .await?
        .map_err(|_| FetchError::Tls)
}

/// Sends `request` over a connected stream, its body as the pieces come, and
/// reads the answer, which may come before the body has ended.
async fn send_pieces(
    stream: impl AsyncRead + AsyncWrite + Unpin + Send + 'static,
    request: Request<Pieces>,
    max_body: usize,
    deadline: Instant,
) -> Result<Answer, FetchError> {
    let (head, mut pieces) = request.into_parts();
    let (body, to_node) = Outgoing::new(pieces.left());
    let request = Request::from_parts(head, body);
    let mut answer = std::pin::pin!(send_over(stream, request, max_body, deadline));
    let hand_over = async move {
        while let Some(piece) = pieces.next().await? {
            let taken = to_node.send(piece);
            match within(
                taken,
                after(IDLE_TIMEOUT),
                deadline,
                FetchError::IdleTimeout,
            )
            .await?
            {
                Ok(()) => {}
                // The connection ended, and the answer says how.
                Err(_) => return Ok(()),
            }
        }
        Ok(())
    };
    tokio::select! {
        biased;
        answer = &mut answer => return answer,
        handed = hand_over => handed?,
    }
    let end = after(STORED_TIMEOUT);
    within(answer, end, deadline, FetchError::HeadTimeout).await?
}

/// Sends `request` over a connected stream and reads the answer.
pub(crate) async fn send_over<B>(
    stream: impl AsyncRead + AsyncWrite + Unpin + Send + 'static,
    request: Request<B>,
    max_body: usize,
    deadline: Instant,
) -> Result<Answer, FetchError>
where
    B: Body<Data = Bytes, Error: Into<BoxError>> + Send + 'static,
{
    let (mut sender, _driver) = open_http1(stream).await?;
    let size = request.body().size_hint().lower();
    let sent = sender.send_request(request);
    read_answer(sent, size, max_body, deadline).await
}

/// HTTP/1.1 over a connected stream. The connection ends with the second
/// value.
pub(crate) async fn open_http1<B>(
    stream: impl AsyncRead + AsyncWrite + Unpin + Send + 'static,
) -> Result<(SendRequest<B>, AbortOnDrop), FetchError>
where
    B: Body<Data = Bytes, Error: Into<BoxError>> + Send + 'static,
{
    let (sender, connection) = hyper::client::conn::http1::Builder::new()
        .max_buf_size(MAX_RESPONSE_HEAD)
        .max_headers(MAX_RESPONSE_HEADERS)
        .handshake(TokioIo::new(stream))
        .await
        .map_err(|_| FetchError::Unavailable)?;
    let driver = tokio::spawn(async move {
        // The request on the connection reports how it ended.
        let _ = connection.await;
    });
    Ok((sender, AbortOnDrop(driver)))
}

/// The answer to a request, as [`read_response`] reads it.
pub(crate) async fn read_answer(
    sent: impl Future<Output = hyper::Result<Response<Incoming>>>,
    size: u64,
    max_body: usize,
    deadline: Instant,
) -> Result<Answer, FetchError> {
    let response = read_response(sent, size, max_body, deadline).await?;
    let headers = response.headers();
    let retry_after = headers.get(header::RETRY_AFTER);
    Ok(Answer {
        status: response.status().as_u16(),
        retry_after: retry_after
            .and_then(|value| value.to_str().ok()?.parse().ok())
            .map(Duration::from_secs),
        content_type: headers.get(header::CONTENT_TYPE).cloned(),
        body: response.into_body(),
    })
}

/// Waits for the response to a request with a body of `size` bytes, which
/// `sent` sends, and reads it under the times and limits of every answer.
pub(crate) async fn read_response(
    sent: impl Future<Output = hyper::Result<Response<Incoming>>>,
    size: u64,
    max_body: usize,
    deadline: Instant,
) -> Result<Response<Bytes>, FetchError> {
    // The answer starts after the node read the request, so the head's time
    // starts after the time the body takes at the minimum rate.
    let end = transfer_time(size)
        .and_then(|sending| sending.checked_add(HEAD_TIMEOUT))
        .map_or(deadline, after);
    let response = within(sent, end, deadline, FetchError::HeadTimeout)
        .await?
        .map_err(|_| FetchError::Unavailable)?;

    let (head, body) = response.into_parts();
    // Only the HTTP/1.1 connection counts them itself.
    if head.headers.len() > MAX_RESPONSE_HEADERS {
        return Err(FetchError::Unavailable);
    }
    let only = |name, allowed: &[u8]| {
        head.headers
            .get_all(name)
            .iter()
            .flat_map(|value| value.as_bytes().split(|&b| b == b','))
            .all(|coding| coding.trim_ascii().eq_ignore_ascii_case(allowed))
    };
    if !only(header::CONTENT_ENCODING, b"identity") || !only(header::TRANSFER_ENCODING, b"chunked")
    {
        return Err(FetchError::Encoded(head.status.as_u16()));
    }

    // The declared length refuses a body over the cap before it is read. It
    // never sizes the buffer (binding section 8.6), which grows with the
    // bytes that arrived. Without one the least length is 0.
    let too_large = FetchError::TooLarge(head.status.as_u16());
    let declared = usize::try_from(body.size_hint().lower()).unwrap_or(usize::MAX);
    if declared > max_body {
        return Err(too_large);
    }
    let mut collected = Vec::new();
    let mut limited = Limited::new(body, max_body);
    while let Some(frame) = within(
        limited.frame(),
        after(IDLE_TIMEOUT),
        deadline,
        FetchError::IdleTimeout,
    )
    .await?
    {
        let frame = frame.map_err(|e| {
            if e.is::<LengthLimitError>() {
                too_large.clone()
            } else {
                FetchError::Unavailable
            }
        })?;
        if let Some(data) = frame.data_ref() {
            collected.extend_from_slice(data);
        }
    }
    Ok(Response::from_parts(head, Bytes::from(collected)))
}

/// TLS 1.3 with aws-lc-rs, against the system's roots.
pub(crate) fn build_tls_connector() -> Result<TlsConnector, FetchError> {
    let config = tls_config(system_roots()?, &[&rustls::version::TLS13])?;
    Ok(TlsConnector::from(Arc::new(config)))
}

/// The certificate roots of the system.
pub(crate) fn system_roots() -> Result<rustls::RootCertStore, FetchError> {
    let mut roots = rustls::RootCertStore::empty();
    let (added, _) =
        roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    if added == 0 {
        return Err(FetchError::NoRoots);
    }
    Ok(roots)
}

/// TLS of the given versions with aws-lc-rs, against `roots`.
pub(crate) fn tls_config(
    roots: rustls::RootCertStore,
    versions: &[&'static rustls::SupportedProtocolVersion],
) -> Result<rustls::ClientConfig, FetchError> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    Ok(rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(versions)
        .map_err(|_| FetchError::TlsSetup)?
        .with_root_certificates(roots)
        .with_no_client_auth())
}

/// A task that ends when this is dropped.
pub(crate) struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}
