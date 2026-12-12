//! The connection loop of the router, with the per-connection abort that
//! lets a download close its connection at once when its object stops
//! being live (section 8.3 of the binding), or when its client stops
//! taking bytes.
//!
//! # What a host must use to be conformant
//!
//! Section 8.3 asks the adapter to stop scheduling writes and reset an
//! active stream once its object stops being live. The router stops a
//! download at its next write by itself. But a client that stops reading
//! keeps the server from writing, so the body is not polled and that
//! write never comes. Only the connection's owner can then end the answer,
//! by dropping the connection. So the router needs a [`ConnectionAbort`]
//! in the extensions of each request, and a server that drops the
//! connection when it fires.
//!
//! The server also holds the last chunk of a download in its own buffer
//! after it dropped the body, until the transport takes it. Those bytes
//! are not yet handed to the transport, so the download must still be
//! stoppable then. The [`TrackedIo`] that wraps the transport tells the
//! download when the transport took them, and refuses every byte once the
//! connection is aborted.
//!
//! - [`StorageHttp::serve`](crate::StorageHttp::serve), or [`serve`] and
//!   [`serve_connection`], do that. Use them.
//! - A host that mounts [`StorageHttp::router`](crate::StorageHttp::router)
//!   in a server of its own, such as `axum::serve`, must do the same: call
//!   [`ConnectionAbort::new`] with each connection's transport, serve the
//!   connection over the [`TrackedIo`] it returns, put the
//!   [`ConnectionAbort`] in every request's extensions, and drop the
//!   connection when [`ConnectionAborted::wait`] ends, before it polls
//!   the connection again. Its server must flush the transport only once
//!   its own write buffer is empty, as hyper does. Without that, the
//!   router is not conformant to section 8.3, and the write-idle deadline
//!   of downloads, [`Limits::download_write_timeout`], has no effect.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::Router;
use axum::extract::Request;
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, Semaphore, watch};
use tokio::time::Instant;
use tower::ServiceExt;

use crate::Limits;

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

/// What a connection's transport and the requests on it share.
struct Link {
    /// Whether the connection must close.
    aborted: AtomicBool,
    /// Wakes the owner of the connection when it must close.
    notify: Notify,
    /// What answers hold until the transport took their last byte.
    held: Mutex<Held>,
    /// Since when bytes have waited for the transport: set when a write
    /// or flush finds it full, cleared when it takes bytes again. `None`
    /// while nothing waits, such as while the body waits on storage.
    blocked: watch::Sender<Option<Instant>>,
}

/// What answers hold until the transport took their last byte, and
/// whether the transport is gone.
#[derive(Default)]
struct Held {
    closed: bool,
    items: Vec<Box<dyn Send>>,
}

impl Link {
    /// Notes that bytes wait for the transport, from now if they did not
    /// wait before.
    fn blocked(&self) {
        self.blocked.send_if_modified(|since| {
            let first = since.is_none();
            if first {
                *since = Some(Instant::now());
            }
            first
        });
    }

    /// Notes that the transport took bytes.
    fn moving(&self) {
        self.blocked
            .send_if_modified(|since| since.take().is_some());
    }

    /// Notes what a write to the transport gave.
    fn wrote(&self, written: &Poll<std::io::Result<usize>>) {
        match written {
            Poll::Pending => self.blocked(),
            Poll::Ready(Ok(n)) if *n > 0 => self.moving(),
            Poll::Ready(_) => {}
        }
    }

    /// Drops what answers hold, and with `close`, everything they hand
    /// over later too.
    fn release(&self, close: bool) {
        let items = {
            let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
            held.closed |= close;
            std::mem::take(&mut held.items)
        };
        drop(items);
    }
}

/// Closes the connection a request came on, and tells a download what the
/// connection's transport took. [`serve_connection`] puts one in the
/// extensions of every request.
#[derive(Clone)]
pub struct ConnectionAbort(Arc<Link>);

impl std::fmt::Debug for ConnectionAbort {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectionAbort")
            .field("aborted", &self.0.aborted.load(Ordering::SeqCst))
            .finish_non_exhaustive()
    }
}

impl ConnectionAbort {
    /// A new abort for the connection over `io`, the wait that ends when
    /// it fires, and `io` wrapped so that the abort sees what the
    /// transport takes. Serve the connection over the returned
    /// [`TrackedIo`]; see the module documentation.
    pub fn new<I>(io: I) -> (Self, ConnectionAborted, TrackedIo<I>) {
        let link = Arc::new(Link {
            aborted: AtomicBool::new(false),
            notify: Notify::new(),
            held: Mutex::default(),
            blocked: watch::Sender::new(None),
        });
        let io = TrackedIo {
            io,
            link: Arc::clone(&link),
        };
        (Self(Arc::clone(&link)), ConnectionAborted(link), io)
    }

    /// Closes the connection: in HTTP/1.1, the one way to end an answer
    /// early. From this call on, the [`TrackedIo`] refuses every read and
    /// write, so no byte reaches the transport after it, whichever task
    /// runs first. Bytes handed to the transport before can still arrive.
    pub fn abort(&self) {
        self.0.aborted.store(true, Ordering::SeqCst);
        self.0.notify.notify_one();
    }

    /// Keeps `item` until the transport took every byte that was handed to
    /// the connection before the next flush, or until the connection
    /// closes. A download hands over its slot and its liveness watch when
    /// its body is dropped, which the server does once the last chunk is
    /// in its buffer, before the transport took it.
    /// Ends once bytes have waited `limit` for the transport, without the
    /// transport taking any of them meanwhile. Time in which nothing
    /// waits for the transport does not count, such as while an answer's
    /// body waits on storage.
    pub(crate) async fn write_stalled(&self, limit: Duration) {
        let mut blocked = self.0.blocked.subscribe();
        loop {
            let since = *blocked.borrow_and_update();
            // The sender lives as long as the link, which `self` holds,
            // so `changed` never fails.
            match since {
                None => {
                    let _ = blocked.changed().await;
                }
                Some(since) => tokio::select! {
                    () = tokio::time::sleep_until(since + limit) => return,
                    _ = blocked.changed() => {}
                },
            }
        }
    }

    pub(crate) fn hold_until_sent(&self, item: Box<dyn Send>) {
        let mut held = self.0.held.lock().unwrap_or_else(PoisonError::into_inner);
        if held.closed {
            drop(held);
            drop(item);
        } else {
            held.items.push(item);
        }
    }
}

/// Ends when the [`ConnectionAbort`] of its pair fires. The owner of the
/// connection then drops it.
pub struct ConnectionAborted(Arc<Link>);

impl std::fmt::Debug for ConnectionAborted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectionAborted").finish_non_exhaustive()
    }
}

impl ConnectionAborted {
    /// Waits until the connection must close. An abort that came before
    /// the wait counts.
    pub async fn wait(self) {
        if self.0.aborted.load(Ordering::SeqCst) {
            return;
        }
        self.0.notify.notified().await;
    }
}

/// The transport of a connection, wrapped by [`ConnectionAbort::new`].
///
/// It refuses every read and write once the connection is aborted. When
/// the server flushes it with nothing left in its own buffer, the
/// transport has taken every byte the server had, and it lets go of what
/// answers held until then. When it is dropped, it lets go of everything.
/// It also notes since when bytes have waited for the transport, which
/// is what the write-idle deadline of downloads measures.
pub struct TrackedIo<I> {
    io: I,
    link: Arc<Link>,
}

impl<I> std::fmt::Debug for TrackedIo<I> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrackedIo").finish_non_exhaustive()
    }
}

impl<I> TrackedIo<I> {
    fn refused(&self) -> Option<std::io::Error> {
        self.link.aborted.load(Ordering::SeqCst).then(|| {
            std::io::Error::new(
                std::io::ErrorKind::ConnectionAborted,
                "the connection was aborted",
            )
        })
    }
}

impl<I> Drop for TrackedIo<I> {
    fn drop(&mut self) {
        self.link.release(true);
    }
}

impl<I: AsyncRead + Unpin> AsyncRead for TrackedIo<I> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        if let Some(error) = self.refused() {
            return Poll::Ready(Err(error));
        }
        Pin::new(&mut self.io).poll_read(cx, buf)
    }
}

impl<I: AsyncWrite + Unpin> AsyncWrite for TrackedIo<I> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        if let Some(error) = self.refused() {
            return Poll::Ready(Err(error));
        }
        let written = Pin::new(&mut self.io).poll_write(cx, buf);
        self.link.wrote(&written);
        written
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[std::io::IoSlice<'_>],
    ) -> Poll<std::io::Result<usize>> {
        if let Some(error) = self.refused() {
            return Poll::Ready(Err(error));
        }
        let written = Pin::new(&mut self.io).poll_write_vectored(cx, bufs);
        self.link.wrote(&written);
        written
    }

    fn is_write_vectored(&self) -> bool {
        self.io.is_write_vectored()
    }

    /// Hyper flushes the transport only once its own write buffer is
    /// empty, so a flush that succeeds means the transport took every
    /// byte of the answers so far.
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        if let Some(error) = self.refused() {
            return Poll::Ready(Err(error));
        }
        let flushed = Pin::new(&mut self.io).poll_flush(cx);
        match flushed {
            Poll::Ready(Ok(())) => {
                self.link.moving();
                self.link.release(false);
            }
            Poll::Pending => self.link.blocked(),
            Poll::Ready(Err(_)) => {}
        }
        flushed
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}

/// Serves `router` on `listener` over HTTP/1.1 until `shutdown` ends, with
/// the limits of `limits` that belong to connections.
///
/// - At most [`Limits::max_connections`] connections at once. One more
///   gets `503 unavailable` with `Retry-After` and is closed, without its
///   request being read. At most 64 such refusals run at once, each for
///   up to 5 seconds; while they all run, a further connection over the
///   limit is closed without an answer.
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
    let header_read_timeout = limits.header_read_timeout;
    let retry_after = limits.retry_after;
    let connections = Arc::new(Semaphore::new(limits.max_connections));
    let refusals = Arc::new(Semaphore::new(MAX_REFUSALS));
    let mut shutdown = std::pin::pin!(shutdown);
    loop {
        let (stream, _) = tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok(accepted) => accepted,
                Err(error) => {
                    tracing::warn!(%error, "accept failed");
                    continue;
                }
            },
            () = &mut shutdown => return,
        };
        match Arc::clone(&connections).try_acquire_owned() {
            Ok(permit) => {
                let router = router.clone();
                tokio::spawn(async move {
                    serve_connection(stream, router, header_read_timeout).await;
                    drop(permit);
                });
            }
            Err(_) => {
                if let Ok(permit) = Arc::clone(&refusals).try_acquire_owned() {
                    tokio::spawn(async move {
                        refuse(stream, retry_after).await;
                        drop(permit);
                    });
                }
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
    let (handle, aborted, io) = ConnectionAbort::new(io);
    let service = tower::service_fn(move |mut request: Request<hyper::body::Incoming>| {
        request.extensions_mut().insert(handle.clone());
        router.clone().oneshot(request.map(axum::body::Body::new))
    });
    let connection = http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(header_read_timeout)
        .max_buf_size(MAX_CONNECTION_BUFFER)
        .max_header_size(MAX_CONNECTION_BUFFER)
        .serve_connection(TokioIo::new(io), TowerToHyperService::new(service));
    tokio::select! {
        // An abort that fired wins over another poll of the connection.
        // Dropping the connection closes the transport.
        biased;
        () = aborted.wait() => {}
        result = connection => {
            if let Err(error) = result {
                tracing::debug!(%error, "connection ended with an error");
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
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    #[tokio::test]
    async fn an_abort_refuses_every_byte_after_it() {
        let (mut peer, io) = tokio::io::duplex(1024);
        let (abort, aborted, mut io) = ConnectionAbort::new(io);
        io.write_all(b"before").await.unwrap();
        abort.abort();
        // The wait ends for an abort that came before it.
        aborted.wait().await;
        let error = io.write_all(b"after").await.unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::ConnectionAborted);
        assert!(io.flush().await.is_err());
        assert!(io.read(&mut [0u8; 8]).await.is_err());
        drop(io);
        let mut got = Vec::new();
        peer.read_to_end(&mut got).await.unwrap();
        assert_eq!(got, b"before");
    }

    #[tokio::test]
    async fn what_an_answer_holds_goes_at_a_flush_or_when_the_transport_closes() {
        let (_peer, io) = tokio::io::duplex(1024);
        let (abort, _aborted, mut io) = ConnectionAbort::new(io);
        let (held, mut released) = tokio::sync::oneshot::channel::<()>();
        abort.hold_until_sent(Box::new(held));
        assert!(released.try_recv().is_err());
        io.flush().await.unwrap();
        assert!(
            released
                .try_recv()
                .is_err_and(|e| e == tokio::sync::oneshot::error::TryRecvError::Closed)
        );

        let (held, mut released) = tokio::sync::oneshot::channel::<()>();
        abort.hold_until_sent(Box::new(held));
        drop(io);
        assert!(
            released
                .try_recv()
                .is_err_and(|e| e == tokio::sync::oneshot::error::TryRecvError::Closed)
        );
        // After the transport closed, nothing is held any more.
        let (held, mut released) = tokio::sync::oneshot::channel::<()>();
        abort.hold_until_sent(Box::new(held));
        assert!(
            released
                .try_recv()
                .is_err_and(|e| e == tokio::sync::oneshot::error::TryRecvError::Closed)
        );
    }
}
