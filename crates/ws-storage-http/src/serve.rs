//! The connection loop of the router, with the per-connection abort that
//! lets a download close its connection when the provider observes that
//! its object stopped being live (section 8.3 of the binding), or when
//! its client stops taking bytes.
//!
//! # What a host must use to be conformant
//!
//! Section 8.3 asks the adapter to stop admitting transport calls for an
//! active answer once it observes that the object is no longer live, and
//! lets a call admitted before that run to completion. The
//! adapter observes it when the provider sets the download's end signal
//! (see [`ws_storage::Download`]), and stops the connection's writes in
//! the same step: the signal runs a callback that first asks the
//! connection to end the download, which every later admission of a
//! transport call sees, and then closes the connection under the lock
//! that every write to the transport holds. A client that
//! stops reading keeps the server from writing, so the body is not polled
//! and the answer does not end by itself. Only the connection's owner can
//! then end it, by dropping the connection. So the router needs a
//! [`ConnectionAbort`] in the extensions of each request, and a server
//! that drops the connection when it fires.
//!
//! The server also holds chunks of a download in its own buffer, also
//! after it dropped the body, until the transport takes them. Those bytes
//! are not yet handed to the transport, so the download must still be
//! stoppable then. The [`TrackedIo`] that wraps the transport tells the
//! download when the transport took them, and refuses every byte once the
//! connection is aborted. It admits each transport call under the lock it
//! shares with the abort, and the admission reads the request of every
//! active download, so once the provider has signalled that an object
//! ended, no transport call of the connection is admitted while a
//! download of that object is active; see [`ConnectionAbort`].
//!
//! - [`StorageHttp::serve`](crate::StorageHttp::serve), or [`serve`] and
//!   [`serve_connection`], do that. Use them. A host that serves its own
//!   routes on the same connections serves each with
//!   [`serve_connection_until`], which adds a graceful shutdown.
//! - A host that mounts [`StorageHttp::router`](crate::StorageHttp::router)
//!   in a server of its own, such as `axum::serve`, must do the same: call
//!   [`ConnectionAbort::new`] with each connection's transport, serve the
//!   connection over the [`TrackedIo`] it returns, and only over it (no
//!   write, flush or shutdown of the transport may bypass it), put the
//!   [`ConnectionAbort`] in every request's extensions, and drop the
//!   connection when [`ConnectionAborted::wait`] ends, before it polls
//!   the connection again. Its server must flush the transport only once
//!   its own write buffer is empty, as hyper does. Without that, the
//!   router is not conformant to section 8.3, and the write-idle deadline
//!   of downloads, [`Limits::download_write_timeout`], has no effect.

use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::Request;
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use tower::ServiceExt;

use crate::Limits;

mod abort;
mod admission;

pub(crate) use abort::DownloadTicket;
pub use abort::{ConnectionAbort, ConnectionAborted, TrackedIo};

/// The most bytes hyper buffers for a connection, in each direction, and
/// the largest request head, start line included, that [`serve`] reads.
/// It holds a request head with the largest grant header, 7700 bytes,
/// with room to spare; a larger head gets hyper's empty `431` (section 9
/// of the binding). It is below one chunk of a download,
/// [`CHUNK_LEN`](ws_storage::CHUNK_LEN), so a connection whose client
/// stops reading holds at most one chunk beyond what the transport took,
/// and polls the body no more until the transport takes bytes again.
pub const MAX_CONNECTION_BUFFER: usize = 64 * 1024;

/// How many refusals of connections over [`Limits::max_connections`] may
/// run at once. A connection that finds none of them is closed without an
/// answer.
const MAX_REFUSALS: usize = 64;

/// How long a refusal waits for its client to close, after it sent its
/// answer, before it closes the connection itself. Closing at once could
/// reset the connection and lose the answer at the client.
const REFUSAL_LINGER: Duration = Duration::from_secs(5);

/// How long the accept loop waits after a failed accept: long enough that
/// the loop costs no measurable processor time, and short enough that a
/// client does not notice it. The hub's loop waits as long.
const ACCEPT_ERROR_PAUSE: Duration = Duration::from_millis(100);

/// The connection limit of [`serve`], for a host that runs its own accept
/// loop: at most [`Limits::max_connections`] connections at once, and
/// bounded refusals of the ones over it. Clones share the limit.
///
/// [`admit`](Self::admit) takes a connection's permit, or refuses the
/// connection: it answers `503 unavailable` with `Retry-After` and closes
/// it, without reading its request. At most 64 such refusals run at once,
/// each for up to 5 seconds; while they all run, a further connection over
/// the limit is closed without an answer. A connection holds its
/// [`ConnectionPermit`] until it ends; dropping the permit frees its
/// place.
#[derive(Debug, Clone)]
pub struct ConnectionAdmission {
    connections: Arc<Semaphore>,
    refusals: Arc<Semaphore>,
    retry_after: Duration,
}

/// A connection's place under [`ConnectionAdmission`]. Dropping it frees
/// the place.
#[derive(Debug)]
pub struct ConnectionPermit {
    _permit: tokio::sync::OwnedSemaphorePermit,
}

impl ConnectionAdmission {
    /// The admission of [`Limits::max_connections`] connections, refused
    /// with [`Limits::retry_after`].
    pub fn new(limits: &Limits) -> Self {
        Self {
            connections: Arc::new(Semaphore::new(limits.max_connections)),
            refusals: Arc::new(Semaphore::new(MAX_REFUSALS)),
            retry_after: limits.retry_after,
        }
    }

    /// The permit of `stream`, if a place is free. Otherwise refuses the
    /// connection in a task of its own, or closes it at once while 64
    /// refusals run, and returns `None`.
    pub fn admit(&self, stream: TcpStream) -> Option<(TcpStream, ConnectionPermit)> {
        match Arc::clone(&self.connections).try_acquire_owned() {
            Ok(permit) => Some((stream, ConnectionPermit { _permit: permit })),
            Err(_) => {
                if let Ok(permit) = Arc::clone(&self.refusals).try_acquire_owned() {
                    let retry_after = self.retry_after;
                    tokio::spawn(async move {
                        refuse(stream, retry_after).await;
                        drop(permit);
                    });
                }
                None
            }
        }
    }

    /// How many connections may still be admitted now.
    pub fn available(&self) -> usize {
        self.connections.available_permits()
    }
}

/// Serves `router` on `listener` over HTTP/1.1 until `shutdown` ends, with
/// the limits of `limits` that belong to connections.
///
/// - At most [`Limits::max_connections`] connections at once, by
///   [`ConnectionAdmission`]. One more gets `503 unavailable` with
///   `Retry-After` and is closed, without its request being read. At most
///   64 such refusals run at once, each for up to 5 seconds; while they
///   all run, a further connection over the limit is closed without an
///   answer.
/// - Each connection gets [`Limits::header_read_timeout`] to send its
///   request headers (section 5.6 of the binding asks for at least 30
///   seconds), and a [`ConnectionAbort`], see [`serve_connection`].
///
/// When `shutdown` ends, the loop stops accepting and returns; connections
/// that run go on until they end.
///
/// # Errors
///
/// Never; an `accept` that fails is logged and the loop goes on.
pub async fn serve(
    listener: TcpListener,
    router: Router,
    limits: Limits,
    shutdown: impl Future<Output = ()> + Send,
) {
    accept_until(
        listener,
        router,
        limits,
        shutdown,
        &CancellationToken::new(),
    )
    .await;
}

/// Like [`serve`], and once `shutdown` ends, closes the listener, shuts
/// every connection down as [`serve_connection_until`] does, and waits at
/// most `drain_timeout` for them. A request in progress gets its answer; a
/// connection that waits for its next request closes at once. Connections
/// still running when the deadline passes are abandoned.
pub async fn serve_draining(
    listener: TcpListener,
    router: Router,
    limits: Limits,
    shutdown: impl Future<Output = ()> + Send,
    drain_timeout: Duration,
) {
    let draining = CancellationToken::new();
    let connections = accept_until(listener, router, limits, shutdown, &draining).await;
    draining.cancel();
    connections.close();
    if tokio::time::timeout(drain_timeout, connections.wait())
        .await
        .is_err()
    {
        tracing::warn!(
            timeout_secs = drain_timeout.as_secs(),
            "drain deadline elapsed with connections still in flight",
        );
    }
}

/// The accept loop of [`serve`] and [`serve_draining`]: admits connections
/// until `shutdown` ends and closes the listener. Returns the connections
/// that still run; each shuts down gracefully once `draining` is cancelled.
async fn accept_until(
    listener: TcpListener,
    router: Router,
    limits: Limits,
    shutdown: impl Future<Output = ()> + Send,
    draining: &CancellationToken,
) -> TaskTracker {
    let admission = ConnectionAdmission::new(&limits);
    let connections = TaskTracker::new();
    let mut shutdown = std::pin::pin!(shutdown);
    loop {
        let (stream, _) = tokio::select! {
            accepted = accept(|| listener.accept()) => accepted,
            () = &mut shutdown => return connections,
        };
        if let Some((stream, permit)) = admission.admit(stream) {
            let router = router.clone();
            let draining = draining.clone().cancelled_owned();
            connections.spawn(async move {
                serve_connection_until(stream, router, limits.header_read_timeout, draining).await;
                drop(permit);
            });
        }
    }
}

/// The next connection `next` accepts. A listener stays ready while the
/// process is out of file descriptors, so a failed accept waits
/// [`ACCEPT_ERROR_PAUSE`] before the next try.
async fn accept<T, F>(mut next: impl FnMut() -> F) -> T
where
    F: Future<Output = std::io::Result<T>>,
{
    loop {
        match next().await {
            Ok(accepted) => return accepted,
            Err(error) => {
                tracing::warn!(%error, "accept failed");
                tokio::time::sleep(ACCEPT_ERROR_PAUSE).await;
            }
        }
    }
}

/// Serves `router` on one connection over HTTP/1.1, until the connection
/// ends or a request aborts it.
///
/// The connection gets `header_read_timeout` to send each request's
/// headers, and a [`ConnectionAbort`] in the extensions of each of its
/// requests. When a download fires it, this drops the connection, which
/// closes the transport, also while a write to it is pending.
pub async fn serve_connection<I>(io: I, router: Router, header_read_timeout: Duration)
where
    I: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    serve_connection_until(io, router, header_read_timeout, std::future::pending()).await;
}

/// Like [`serve_connection`], and once `shutdown` ends, shuts the
/// connection down gracefully: the request in progress, if any, gets its
/// answer, and the connection takes no further request. An abort still
/// drops the connection at once, also during the graceful shutdown.
///
/// A host that serves other routes next to the router, such as the hub,
/// serves every connection with this, so that the router's requests get
/// their [`ConnectionAbort`] and the host keeps its graceful shutdown.
pub async fn serve_connection_until<I>(
    io: I,
    router: Router,
    header_read_timeout: Duration,
    shutdown: impl Future<Output = ()> + Send,
) where
    I: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    serve_peer_until(io, None, router, header_read_timeout, shutdown).await;
}

/// Like [`serve_connection_until`], and puts the address of the peer into
/// each request as axum's [`ConnectInfo`](axum::extract::ConnectInfo), so
/// that a layer of the host can tell clients apart, such as the hub's rate
/// limit.
pub async fn serve_connection_from<I>(
    io: I,
    peer: SocketAddr,
    router: Router,
    header_read_timeout: Duration,
    shutdown: impl Future<Output = ()> + Send,
) where
    I: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    serve_peer_until(io, Some(peer), router, header_read_timeout, shutdown).await;
}

async fn serve_peer_until<I>(
    io: I,
    peer: Option<SocketAddr>,
    router: Router,
    header_read_timeout: Duration,
    shutdown: impl Future<Output = ()> + Send,
) where
    I: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (handle, aborted, io) = ConnectionAbort::new(io);
    let service = tower::service_fn(move |mut request: Request<hyper::body::Incoming>| {
        request.extensions_mut().insert(handle.clone());
        if let Some(peer) = peer {
            request
                .extensions_mut()
                .insert(axum::extract::ConnectInfo(peer));
        }
        router.clone().oneshot(request.map(axum::body::Body::new))
    });
    let connection = http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(header_read_timeout)
        .max_buf_size(MAX_CONNECTION_BUFFER)
        .max_header_size(MAX_CONNECTION_BUFFER)
        .serve_connection(TokioIo::new(io), TowerToHyperService::new(service));
    let mut connection = std::pin::pin!(connection);
    let mut shutdown = std::pin::pin!(shutdown);
    let mut aborted = std::pin::pin!(aborted.wait());
    let mut shutting_down = false;
    loop {
        tokio::select! {
            // An abort that fired wins over another poll of the connection.
            // Dropping the connection closes the transport.
            biased;
            () = &mut aborted => return,
            result = connection.as_mut() => {
                if let Err(error) = result {
                    tracing::debug!(%error, "connection ended with an error");
                }
                return;
            }
            () = &mut shutdown, if !shutting_down => {
                shutting_down = true;
                connection.as_mut().graceful_shutdown();
            }
        }
    }
}

/// Answers a connection over the limit with `503 unavailable` and
/// `Retry-After`, then waits a little for the client to close.
async fn refuse(mut stream: TcpStream, retry_after: Duration) {
    let body = serde_json::to_vec(
        &ws_core::Problem::new(axum::http::StatusCode::SERVICE_UNAVAILABLE)
            .with_code("unavailable"),
    )
    .unwrap_or_default();
    let head = format!(
        "HTTP/1.1 503 Service Unavailable\r\nContent-Type: {}\r\nContent-Length: {}\r\n\
         Retry-After: {}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n",
        ws_core::PROBLEM_JSON,
        body.len(),
        retry_after.as_secs().max(1)
    );
    let answered = async {
        stream.write_all(head.as_bytes()).await?;
        stream.write_all(&body).await?;
        stream.shutdown().await?;
        let mut discard = [0u8; 4096];
        while stream.read(&mut discard).await? > 0 {}
        Ok::<_, std::io::Error>(())
    };
    let _ = tokio::time::timeout(REFUSAL_LINGER, answered).await;
}

#[cfg(test)]
mod tests;
