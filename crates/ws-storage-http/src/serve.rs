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
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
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

/// What a connection's transport, its owner and the requests on it share.
///
/// Every write, flush and shutdown of the transport runs while `gate` is
/// held, and so does every change of the state in it. The gate is held
/// only for those synchronous steps, never across an await. So the abort
/// and a write of the transport happen one after the other, never at the
/// same time, whichever threads run them.
struct Link {
    gate: Mutex<Gate>,
    /// Wakes the owner of the connection when it must close.
    notify: Notify,
    /// Changes each time `Gate::blocked_since` changes, to wake the tasks
    /// that wait on it. Its value means nothing; the gate holds the state.
    progress: watch::Sender<()>,
    /// Runs when a thread finds the gate held and has to wait for it.
    #[cfg(test)]
    contended: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>>,
}

/// The state of a connection that its gate guards.
#[derive(Default)]
struct Gate {
    /// Whether the connection must close. Once set, the transport takes
    /// no more bytes.
    aborted: bool,
    /// Whether the transport is gone.
    closed: bool,
    /// Since when bytes have waited for the transport: set when a write
    /// or flush finds it full, cleared when it takes bytes again. `None`
    /// while nothing waits, such as while the body waits on storage.
    blocked_since: Option<Instant>,
    /// What answers hold until the transport took their last byte.
    held: Vec<Box<dyn Send>>,
}

impl Gate {
    /// Notes that bytes wait for the transport, from now if they did not
    /// wait before. Returns whether that changed anything.
    fn blocked(&mut self) -> bool {
        let first = self.blocked_since.is_none();
        if first {
            self.blocked_since = Some(Instant::now());
        }
        first
    }

    /// Notes that the transport took bytes. Returns whether that changed
    /// anything.
    fn moving(&mut self) -> bool {
        self.blocked_since.take().is_some()
    }

    /// Notes what a write to the transport gave. Returns whether that
    /// changed anything.
    fn wrote(&mut self, written: &Poll<std::io::Result<usize>>) -> bool {
        match written {
            Poll::Pending => self.blocked(),
            Poll::Ready(Ok(n)) if *n > 0 => self.moving(),
            Poll::Ready(_) => false,
        }
    }
}

impl Link {
    fn new() -> Self {
        Self {
            gate: Mutex::default(),
            notify: Notify::new(),
            progress: watch::Sender::new(()),
            #[cfg(test)]
            contended: std::sync::OnceLock::new(),
        }
    }

    /// Takes the gate, waiting while another thread holds it.
    fn lock(&self) -> MutexGuard<'_, Gate> {
        #[cfg(test)]
        match self.gate.try_lock() {
            Ok(gate) => return gate,
            Err(std::sync::TryLockError::Poisoned(poisoned)) => return poisoned.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                if let Some(contended) = self.contended.get() {
                    contended();
                }
            }
        }
        self.gate.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Wakes the tasks that wait on `Gate::blocked_since`, if `changed`.
    fn progressed(&self, changed: bool) {
        if changed {
            self.progress.send_replace(());
        }
    }

    /// Marks the connection aborted, with its gate held.
    fn abort(&self, mut gate: MutexGuard<'_, Gate>) {
        gate.aborted = true;
        drop(gate);
        self.notify.notify_one();
    }

    /// Drops what answers hold, and with `close`, everything they hand
    /// over later too.
    fn release(&self, close: bool) {
        let items = {
            let mut gate = self.lock();
            gate.closed |= close;
            std::mem::take(&mut gate.held)
        };
        drop(items);
    }
}

/// Closes the connection a request came on, and tells a download what the
/// connection's transport took. [`serve_connection`] puts one in the
/// extensions of every request.
///
/// # Invariant
///
/// After [`abort`](Self::abort) returns, no byte reaches the transport.
/// The [`TrackedIo`] of the pair holds a lock shared with the abort for
/// the length of each write, flush and shutdown call it passes to the
/// transport, and refuses them once the abort ran. An abort that comes
/// while such a call runs waits until that call returned. The lock is
/// never held across an await.
#[derive(Clone)]
pub struct ConnectionAbort(Arc<Link>);

impl std::fmt::Debug for ConnectionAbort {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectionAbort")
            .field("aborted", &self.0.lock().aborted)
            .finish_non_exhaustive()
    }
}

impl ConnectionAbort {
    /// A new abort for the connection over `io`, the wait that ends when
    /// it fires, and `io` wrapped so that the abort sees what the
    /// transport takes. Serve the connection over the returned
    /// [`TrackedIo`]; see the module documentation.
    pub fn new<I>(io: I) -> (Self, ConnectionAborted, TrackedIo<I>) {
        let link = Arc::new(Link::new());
        let io = TrackedIo {
            io,
            link: Arc::clone(&link),
        };
        (Self(Arc::clone(&link)), ConnectionAborted(link), io)
    }

    /// Closes the connection: in HTTP/1.1, the one way to end an answer
    /// early. When this returns, no write to the transport runs and none
    /// will start: the [`TrackedIo`] refuses every read, write, flush and
    /// shutdown from then on. Bytes handed to the transport before can
    /// still arrive.
    pub fn abort(&self) {
        let gate = self.0.lock();
        self.0.abort(gate);
    }

    /// Closes the connection once bytes have waited `limit` for the
    /// transport, without the transport taking any of them meanwhile, and
    /// then ends. Time in which nothing waits for the transport does not
    /// count, such as while an answer's body waits on storage.
    ///
    /// A timer only says when to look. The decision reads the current
    /// blocked interval with the gate held, the same gate under which the
    /// transport notes its progress, so a deadline that progress made
    /// obsolete never closes the connection.
    pub(crate) async fn abort_when_stalled(&self, limit: Duration) {
        let mut progress = self.0.progress.subscribe();
        loop {
            // Marks the current state seen before reading it, so a change
            // after the read wakes the wait below.
            progress.borrow_and_update();
            let deadline = {
                let gate = self.0.lock();
                match gate.blocked_since {
                    Some(since) if Instant::now() >= since + limit => {
                        self.0.abort(gate);
                        return;
                    }
                    since => since.map(|since| since + limit),
                }
            };
            // The sender lives as long as the link, which `self` holds,
            // so `changed` never fails.
            match deadline {
                None => {
                    let _ = progress.changed().await;
                }
                Some(deadline) => tokio::select! {
                    () = tokio::time::sleep_until(deadline) => {}
                    _ = progress.changed() => {}
                },
            }
        }
    }

    /// Keeps `item` until the transport took every byte that was handed to
    /// the connection before the next flush, or until the connection
    /// closes. A download hands over its slot and its liveness watch when
    /// its body is dropped, which the server does once the last chunk is
    /// in its buffer, before the transport took it.
    pub(crate) fn hold_until_sent(&self, item: Box<dyn Send>) {
        let mut gate = self.0.lock();
        if gate.closed {
            drop(gate);
            drop(item);
        } else {
            gate.held.push(item);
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
        if self.0.lock().aborted {
            return;
        }
        // An abort between the check and here leaves a permit, so the
        // wait still ends.
        self.0.notify.notified().await;
    }
}

/// The transport of a connection, wrapped by [`ConnectionAbort::new`].
///
/// It passes each write, flush and shutdown to the transport while it
/// holds the lock it shares with the [`ConnectionAbort`], and refuses
/// every read, write, flush and shutdown once the connection is aborted.
/// When the server flushes it with nothing left in its own buffer, the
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

fn refused() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::ConnectionAborted,
        "the connection was aborted",
    )
}

impl<I> Drop for TrackedIo<I> {
    fn drop(&mut self) {
        self.link.release(true);
    }
}

impl<I: AsyncRead + Unpin> AsyncRead for TrackedIo<I> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        // A read hands no byte to the transport, so it runs without the
        // gate.
        if this.link.lock().aborted {
            return Poll::Ready(Err(refused()));
        }
        Pin::new(&mut this.io).poll_read(cx, buf)
    }
}

impl<I: AsyncWrite + Unpin> AsyncWrite for TrackedIo<I> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let this = self.get_mut();
        let mut gate = this.link.lock();
        if gate.aborted {
            return Poll::Ready(Err(refused()));
        }
        let written = Pin::new(&mut this.io).poll_write(cx, buf);
        let changed = gate.wrote(&written);
        drop(gate);
        this.link.progressed(changed);
        written
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[std::io::IoSlice<'_>],
    ) -> Poll<std::io::Result<usize>> {
        let this = self.get_mut();
        let mut gate = this.link.lock();
        if gate.aborted {
            return Poll::Ready(Err(refused()));
        }
        let written = Pin::new(&mut this.io).poll_write_vectored(cx, bufs);
        let changed = gate.wrote(&written);
        drop(gate);
        this.link.progressed(changed);
        written
    }

    fn is_write_vectored(&self) -> bool {
        self.io.is_write_vectored()
    }

    /// Hyper flushes the transport only once its own write buffer is
    /// empty, so a flush that succeeds means the transport took every
    /// byte of the answers so far.
    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        let mut gate = this.link.lock();
        if gate.aborted {
            return Poll::Ready(Err(refused()));
        }
        let flushed = Pin::new(&mut this.io).poll_flush(cx);
        let (changed, sent) = match flushed {
            Poll::Ready(Ok(())) => (gate.moving(), std::mem::take(&mut gate.held)),
            Poll::Pending => (gate.blocked(), Vec::new()),
            Poll::Ready(Err(_)) => (false, Vec::new()),
        };
        drop(gate);
        this.link.progressed(changed);
        // What the answers held goes without the gate held.
        drop(sent);
        flushed
    }

    /// A shutdown can send bytes too, such as the bytes a TLS stream still
    /// buffers, so it is refused after an abort as well.
    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        let gate = this.link.lock();
        if gate.aborted {
            return Poll::Ready(Err(refused()));
        }
        let shut = Pin::new(&mut this.io).poll_shutdown(cx);
        drop(gate);
        shut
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

    /// What the paused transport and the aborting thread saw, in order.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Seen {
        WriteStarted,
        WriteEnded,
        AbortReturned,
    }

    /// A transport whose first write tells the test that it started, and
    /// then blocks its thread until the test lets it go on.
    struct PausedWrite {
        seen: Arc<Mutex<Vec<Seen>>>,
        started: std::sync::mpsc::Sender<()>,
        go: std::sync::mpsc::Receiver<()>,
        pause: bool,
    }

    impl AsyncWrite for PausedWrite {
        fn poll_write(
            mut self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<std::io::Result<usize>> {
            self.seen.lock().unwrap().push(Seen::WriteStarted);
            if std::mem::take(&mut self.pause) {
                self.started.send(()).unwrap();
                // An error means the test gave up; the write ends then.
                let _ = self.go.recv();
            }
            self.seen.lock().unwrap().push(Seen::WriteEnded);
            Poll::Ready(Ok(buf.len()))
        }

        fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }

        fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    /// The abort starts on one thread while a write is inside the
    /// transport on a worker thread of the runtime. It returns only after
    /// that write returned, and no write starts after it returned.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_abort_waits_for_a_write_in_progress_and_no_write_starts_after_it() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (started, write_started) = std::sync::mpsc::channel();
        let (go, wait) = std::sync::mpsc::channel();
        let transport = PausedWrite {
            seen: Arc::clone(&seen),
            started,
            go: wait,
            pause: true,
        };
        let (abort, _aborted, mut io) = ConnectionAbort::new(transport);
        let (events, event) = std::sync::mpsc::channel::<&str>();
        let contended = std::sync::Mutex::new(events.clone());
        assert!(
            abort
                .0
                .contended
                .set(Box::new(move || {
                    let _ = contended.lock().unwrap().send("contended");
                }))
                .is_ok()
        );
        let (again, write_again) = tokio::sync::oneshot::channel::<()>();
        let writing = tokio::spawn(async move {
            let first = io.write(b"first").await.map_err(|e| e.kind());
            write_again.await.unwrap();
            let second = io.write(b"second").await.map_err(|e| e.kind());
            (first, second)
        });
        let observed = Arc::clone(&seen);
        // The blocking waits run off the runtime's threads.
        tokio::task::spawn_blocking(move || {
            write_started.recv().unwrap();
            let aborting = std::thread::spawn(move || {
                abort.abort();
                observed.lock().unwrap().push(Seen::AbortReturned);
                let _ = events.send("returned");
            });
            assert_eq!(
                event.recv().unwrap(),
                "contended",
                "the abort returned while a write was inside the transport"
            );
            go.send(()).unwrap();
            aborting.join().unwrap();
            while event.recv().unwrap() != "returned" {}
        })
        .await
        .unwrap();
        // A write that starts after the abort returned is refused.
        again.send(()).unwrap();
        let (first, second) = writing.await.unwrap();
        assert_eq!(first, Ok(5));
        assert_eq!(second, Err(std::io::ErrorKind::ConnectionAborted));
        assert_eq!(
            *seen.lock().unwrap(),
            [Seen::WriteStarted, Seen::WriteEnded, Seen::AbortReturned]
        );
    }

    /// A transport that takes every byte while open and none while shut.
    #[derive(Clone, Default)]
    struct Valve(Arc<std::sync::atomic::AtomicBool>);

    impl Valve {
        fn set(&self, open: bool) {
            self.0.store(open, std::sync::atomic::Ordering::SeqCst);
        }
    }

    impl AsyncWrite for Valve {
        fn poll_write(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<std::io::Result<usize>> {
            if self.0.load(std::sync::atomic::Ordering::SeqCst) {
                Poll::Ready(Ok(buf.len()))
            } else {
                Poll::Pending
            }
        }

        fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }

        fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    /// One write of the server, as hyper makes it.
    fn write_once<I: AsyncWrite + Unpin>(io: &mut TrackedIo<I>) -> Poll<std::io::Result<usize>> {
        let mut cx = Context::from_waker(std::task::Waker::noop());
        Pin::new(io).poll_write(&mut cx, b"x")
    }

    /// Polls `future` once.
    async fn poll_once<F: Future + Unpin>(future: &mut F) -> Poll<F::Output> {
        std::future::poll_fn(|cx| Poll::Ready(Pin::new(&mut *future).poll(cx))).await
    }

    const LIMIT: Duration = Duration::from_secs(10);

    /// The transport takes bytes just before the deadline, and the
    /// watcher runs only after it, when both its timer and the news of the
    /// progress are ready. Each round gives its select another chance to
    /// take the timer first.
    #[tokio::test(start_paused = true)]
    async fn progress_just_before_the_write_deadline_keeps_the_connection() {
        for _ in 0..32 {
            let valve = Valve::default();
            let (abort, _aborted, mut io) = ConnectionAbort::new(valve.clone());
            assert!(write_once(&mut io).is_pending());
            let mut stalled = Box::pin(abort.abort_when_stalled(LIMIT));
            assert!(poll_once(&mut stalled).await.is_pending());
            tokio::time::advance(LIMIT - Duration::from_millis(1)).await;
            valve.set(true);
            assert!(write_once(&mut io).is_ready());
            // Nothing waits for the transport now, as while the body
            // waits on storage.
            valve.set(false);
            tokio::time::advance(Duration::from_millis(2)).await;
            assert!(
                poll_once(&mut stalled).await.is_pending(),
                "an obsolete deadline closed the connection"
            );
            assert!(!abort.0.lock().aborted);
            tokio::time::advance(LIMIT * 3).await;
            assert!(poll_once(&mut stalled).await.is_pending());
            assert!(!abort.0.lock().aborted);
        }
    }

    /// Bytes that wait the whole deadline without progress close the
    /// connection, also when the server tries again meanwhile.
    #[tokio::test(start_paused = true)]
    async fn bytes_that_wait_the_whole_write_deadline_close_the_connection() {
        let valve = Valve::default();
        let (abort, aborted, mut io) = ConnectionAbort::new(valve.clone());
        assert!(write_once(&mut io).is_pending());
        let mut stalled = Box::pin(abort.abort_when_stalled(LIMIT));
        assert!(poll_once(&mut stalled).await.is_pending());
        tokio::time::advance(LIMIT - Duration::from_millis(1)).await;
        assert!(write_once(&mut io).is_pending());
        assert!(poll_once(&mut stalled).await.is_pending());
        tokio::time::advance(Duration::from_millis(1)).await;
        assert!(poll_once(&mut stalled).await.is_ready());
        aborted.wait().await;
        valve.set(true);
        assert!(matches!(write_once(&mut io), Poll::Ready(Err(_))));
    }
}
