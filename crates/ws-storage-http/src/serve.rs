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
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use tower::ServiceExt;

use crate::Limits;

mod admission;

use admission::{Admission, Admit, DownloadCell, Stage};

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

/// What a connection's transport, its owner and the requests on it share.
///
/// Every write, flush and shutdown of the transport runs while `gate` is
/// held, and so does every change of the state in it but one: the request
/// to end a download, which the end signal's callback makes before it
/// takes the gate, see [`admission`]. The gate is held only for those
/// synchronous steps, never across an await. So the end of a download and
/// a write of the transport happen one after the other, never at the same
/// time, whichever threads run them.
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
    /// Runs when a transport call was admitted, with the gate held, before
    /// the call enters the transport.
    #[cfg(test)]
    granted: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>>,
}

/// What a download holds until the transport took its last byte: its slot
/// and the sender whose drop ends its watcher. It is dropped with the gate
/// free, since its drop may set an end signal whose callback takes the
/// gate.
type Tail = Box<dyn Send>;

/// The state of a connection that its gate guards.
#[derive(Default)]
struct Gate {
    /// Which transport calls may start, see [`admission`].
    admission: Admission<Tail>,
    /// Since when bytes have waited for the transport: set when a write
    /// or flush finds it full, cleared when it takes bytes again. `None`
    /// while nothing waits, such as while the body waits on storage.
    blocked_since: Option<Instant>,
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
            #[cfg(test)]
            granted: std::sync::OnceLock::new(),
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

    /// Wakes the owner of the connection, if the connection was just
    /// aborted. Call it with the gate free.
    fn woken(&self, aborted: bool) {
        if aborted {
            self.notify.notify_one();
        }
    }

    /// Asks whether a transport call may start, with the gate held. On a
    /// refusal it frees the gate, wakes the owner if the refusal aborted
    /// the connection, and drops what the ended downloads held.
    fn admitted<'a>(
        &'a self,
        mut gate: MutexGuard<'a, Gate>,
    ) -> Result<MutexGuard<'a, Gate>, std::io::Error> {
        match gate.admission.admit() {
            (Admit::Granted, _) => {
                #[cfg(test)]
                if let Some(granted) = self.granted.get() {
                    granted();
                }
                Ok(gate)
            }
            (admit, tails) => {
                drop(gate);
                self.woken(admit == Admit::Aborted);
                drop(tails);
                Err(refused())
            }
        }
    }

    /// Notes that the transport is gone: every download whose body ended
    /// completed.
    fn close(&self) {
        let sent = self.lock().admission.closed();
        drop(sent);
    }

    /// The end signal's callback: ends the download, and closes the
    /// connection for it if it is still active. Returns whether the
    /// connection was closed for this signal.
    ///
    /// The request comes first, before the callback waits for anything,
    /// so that from then on every admission refuses; then the callback
    /// waits for the gate, which an admitted call holds until it returned.
    fn end_download(&self, cell: &Arc<DownloadCell>) -> bool {
        cell.request_end();
        let (settled, tail) = self.lock().admission.settle(cell);
        self.woken(settled.aborted);
        drop(tail);
        settled.ended
    }

    /// Closes the connection for a download once bytes have waited `limit`
    /// for the transport, without the transport taking any of them
    /// meanwhile, and then ends. Ends too once the download is no longer
    /// active. Time in which nothing waits for the transport does not
    /// count, such as while an answer's body waits on storage.
    ///
    /// A timer only says when to look. The decision reads the current
    /// blocked interval with the gate held, the same gate under which the
    /// transport notes its progress, so a deadline that progress made
    /// obsolete never closes the connection.
    async fn abort_when_stalled(&self, cell: &Arc<DownloadCell>, limit: Duration) {
        let mut progress = self.progress.subscribe();
        loop {
            // Marks the current state seen before reading it, so a change
            // after the read wakes the wait below.
            progress.borrow_and_update();
            let deadline = {
                let mut gate = self.lock();
                if cell.stage() != Stage::Active {
                    return;
                }
                match gate.blocked_since {
                    Some(since)
                        if since
                            .checked_add(limit)
                            .is_some_and(|end| Instant::now() >= end) =>
                    {
                        let (aborted, tail) = gate.admission.stalled(cell);
                        drop(gate);
                        self.woken(aborted);
                        drop(tail);
                        return;
                    }
                    since => since.and_then(|since| since.checked_add(limit)),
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
}

/// Closes the connection a request came on, and tells a download what the
/// connection's transport took. [`serve_connection`] puts one in the
/// extensions of every request.
///
/// # Invariant
///
/// Once the provider has signalled that the object of an active download
/// on this connection ended, no transport call of the connection is
/// admitted. "Signalled" means that the download's end signal was set
/// (see [`ws_storage::Download`]), and the provider says when it does
/// that. A transport call is a write, a vectored write, a flush or a
/// shutdown, the calls that can hand bytes to the transport.
///
/// The argument, which the state machine in `serve/admission.rs` holds in
/// one place:
///
/// 1. The signal runs a callback inside the setter. The callback first
///    stores a request to end the download, a sequentially consistent
///    store into the download's cell. It waits for nothing before that.
/// 2. The [`TrackedIo`] admits each transport call under the connection's
///    lock, and holds the lock until the call returned. To admit, it loads
///    the request of every active download, sequentially consistently. If
///    one is set, it refuses, marks that download ended for its signal and
///    aborts the connection.
/// 3. The callback then takes the lock, so it waits until a call admitted
///    before the request returned, and moves the download from active to
///    ended, if it is still active, and aborts the connection.
///
/// The store of 1 and the loads of 2 fall into one total order. An
/// admission whose load comes after the store refuses. One whose load
/// comes before it was admitted before the signal, and the setter returns
/// only after its call returned. The provider reports the signal as set,
/// through [`ws_storage::Download::has_ended`] or its `ended` future,
/// only after the callback returned, so no one can see the signal set and
/// then see a call admitted. Bytes whose transport call was admitted
/// before can still go out. The lock is never held across an await.
///
/// A download is active from the moment the router starts to watch it
/// until the transport took the last byte of its answer, or the
/// connection closed after its body ended. A completed download is no
/// longer among the active ones, so admission never reads its request,
/// and its signal leaves the connection and the requests after it alone.
/// The same holds for [`abort`](Self::abort): after it returns, no byte
/// reaches the transport.
///
/// The lock of a download's end signal is taken before the connection's
/// lock, in the callback, and never the other way round: nothing that
/// holds the connection's lock calls into the provider, and what a
/// download holds is dropped only once the connection's lock is free.
#[derive(Clone)]
pub struct ConnectionAbort(Arc<Link>);

impl std::fmt::Debug for ConnectionAbort {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectionAbort")
            .field("aborted", &self.0.lock().admission.is_aborted())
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
        let aborted = self.0.lock().admission.abort();
        self.0.woken(aborted);
    }

    /// Watches a download on this connection until the transport took
    /// its last byte or the connection closed, and returns the download's
    /// ticket, which its body keeps.
    ///
    /// `register` receives a callback and must register it on the
    /// download's end signal, which runs it synchronously when the signal
    /// is set, or at once if it is set already. The callback first asks
    /// the connection to end the download, which every later admission of
    /// a transport call sees, then takes the connection's lock to close
    /// the connection, if the download is still active, and then runs
    /// `on_ended` if the connection was closed for this signal.
    /// `ended` drives the download's own checks and ends only after the
    /// signal was set; a task of its own polls it while the download is
    /// active, and closes the connection when bytes have waited
    /// `write_timeout` for the transport. The abort for an ended object
    /// does not wait for that task.
    ///
    /// The ticket hands `hold` to the connection when it is dropped,
    /// which the body does when it hands over its last chunk, before the
    /// server buffers that chunk. The connection drops `hold` once the
    /// transport took every byte or closed, exactly once, and then the
    /// download is completed: the next flush of the transport that finds
    /// the server's buffer empty completes it. Completion and an abort are
    /// decided under the lock, so once a download completed, nothing
    /// closes the connection for it.
    pub(crate) fn watch_download(
        &self,
        register: impl FnOnce(Box<dyn FnOnce() + Send>),
        ended: impl Future<Output = ()> + Send + 'static,
        write_timeout: Duration,
        hold: Box<dyn Send>,
        on_ended: impl FnOnce() + Send + 'static,
    ) -> DownloadTicket {
        let (done, sent) = tokio::sync::oneshot::channel::<()>();
        let cell = self.0.lock().admission.watch();
        let link = Arc::clone(&self.0);
        let watched = Arc::clone(&cell);
        tokio::spawn(async move {
            tokio::select! {
                biased;
                // The signal's callback closed the connection already.
                () = ended => {}
                _ = sent => {}
                () = link.abort_when_stalled(&watched, write_timeout) => {}
            }
        });
        let link = Arc::clone(&self.0);
        let signalled = Arc::clone(&cell);
        register(Box::new(move || {
            if link.end_download(&signalled) {
                on_ended();
            }
        }));
        DownloadTicket {
            link: Arc::clone(&self.0),
            cell,
            tail: Some(Box::new((done, hold))),
        }
    }
}

/// A download's claim on its connection, from
/// [`ConnectionAbort::watch_download`].
pub(crate) struct DownloadTicket {
    link: Arc<Link>,
    cell: Arc<DownloadCell>,
    tail: Option<Tail>,
}

#[cfg(test)]
impl DownloadTicket {
    /// Ends the download as its end signal would. Returns whether that
    /// closed the connection.
    fn abort(&self) -> bool {
        self.link.end_download(&self.cell)
    }
}

impl Drop for DownloadTicket {
    fn drop(&mut self) {
        let Some(tail) = self.tail.take() else {
            return;
        };
        let tail = self.link.lock().admission.ticket_dropped(&self.cell, tail);
        drop(tail);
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
        if self.0.lock().admission.is_aborted() {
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
/// holds the lock it shares with the [`ConnectionAbort`], and only after
/// it admitted the call under that lock, see the invariant there. It
/// refuses every read, write, flush and shutdown once the connection is
/// aborted.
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
        self.link.close();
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
        if this.link.lock().admission.is_aborted() {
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
        let mut gate = match this.link.admitted(this.link.lock()) {
            Ok(gate) => gate,
            Err(error) => return Poll::Ready(Err(error)),
        };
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
        let mut gate = match this.link.admitted(this.link.lock()) {
            Ok(gate) => gate,
            Err(error) => return Poll::Ready(Err(error)),
        };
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
        let mut gate = match this.link.admitted(this.link.lock()) {
            Ok(gate) => gate,
            Err(error) => return Poll::Ready(Err(error)),
        };
        let flushed = Pin::new(&mut this.io).poll_flush(cx);
        let (changed, sent) = match flushed {
            Poll::Ready(Ok(())) => (gate.moving(), gate.admission.flushed()),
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
        let gate = match this.link.admitted(this.link.lock()) {
            Ok(gate) => gate,
            Err(error) => return Poll::Ready(Err(error)),
        };
        let shut = Pin::new(&mut this.io).poll_shutdown(cx);
        drop(gate);
        shut
    }
}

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
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    /// A graceful shutdown lets the request in progress answer, then
    /// closes the connection instead of reading another request.
    #[tokio::test]
    async fn a_graceful_shutdown_answers_the_request_in_progress_then_closes() {
        let entered = Arc::new(Notify::new());
        let answer = Arc::new(Notify::new());
        let router = {
            let (entered, answer) = (Arc::clone(&entered), Arc::clone(&answer));
            Router::new().route(
                "/slow",
                axum::routing::get(move || {
                    let (entered, answer) = (Arc::clone(&entered), Arc::clone(&answer));
                    async move {
                        entered.notify_one();
                        answer.notified().await;
                        "done"
                    }
                }),
            )
        };
        let (mut peer, io) = tokio::io::duplex(64 * 1024);
        let stop = Arc::new(Notify::new());
        let server = tokio::spawn({
            let stop = Arc::clone(&stop);
            async move {
                serve_connection_until(io, router, Duration::from_secs(30), async move {
                    stop.notified().await;
                })
                .await;
            }
        });
        peer.write_all(b"GET /slow HTTP/1.1\r\nhost: x\r\n\r\n")
            .await
            .unwrap();
        entered.notified().await;
        stop.notify_one();
        answer.notify_one();
        let mut got = Vec::new();
        // Without the shutdown the connection would wait for the next
        // request and never end.
        tokio::time::timeout(Duration::from_secs(30), peer.read_to_end(&mut got))
            .await
            .expect("the connection did not close")
            .unwrap();
        let text = String::from_utf8_lossy(&got);
        assert!(text.starts_with("HTTP/1.1 200 OK"), "{text}");
        assert!(text.ends_with("done"), "{text}");
        server.await.unwrap();
    }

    /// While the process is out of file descriptors every accept fails at
    /// once. The loop tries ten times a second then, not as fast as it can.
    #[tokio::test(start_paused = true)]
    async fn a_failing_accept_does_not_spin() {
        let start = Instant::now();
        let mut failures = 10;
        accept(|| {
            failures -= 1;
            std::future::ready(if failures >= 0 {
                Err(std::io::Error::other("too many open files"))
            } else {
                Ok(())
            })
        })
        .await;
        assert_eq!(start.elapsed(), 10 * ACCEPT_ERROR_PAUSE);
    }

    /// A drain closes a connection that waits for its next request, so the
    /// loop returns long before its timeout.
    #[tokio::test]
    async fn a_drain_closes_a_connection_that_waits_for_its_next_request() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let router = Router::new().route("/ok", axum::routing::get(|| async { "ok" }));
        let stop = Arc::new(Notify::new());
        // Only the drain may close the connection: the time a connection
        // gets for its next request's headers is as long as the drain's.
        let limits = Limits {
            header_read_timeout: Duration::from_secs(3600),
            ..Limits::default()
        };
        let server = tokio::spawn({
            let stop = Arc::clone(&stop);
            let shutdown = async move { stop.notified().await };
            serve_draining(
                listener,
                router,
                limits,
                shutdown,
                Duration::from_secs(3600),
            )
        });
        let client = tokio::net::TcpStream::connect(address).await.unwrap();
        let mut client = tokio::io::BufReader::new(client);
        client
            .write_all(b"GET /ok HTTP/1.1\r\nhost: x\r\n\r\n")
            .await
            .unwrap();
        let (status, body) = read_answer(&mut client, false).await;
        assert_eq!(
            (status.as_str(), body.as_slice()),
            ("HTTP/1.1 200 OK", &b"ok"[..])
        );
        stop.notify_one();
        // Without the signal to each connection, this one would stay open
        // for the whole drain timeout and take further requests.
        tokio::time::timeout(Duration::from_secs(30), server)
            .await
            .expect("the drain waited for an idle connection")
            .unwrap();
        assert_eq!(client.read(&mut [0u8; 1]).await.unwrap(), 0);
    }

    /// The host's layers see the peer of the connection in every request.
    #[tokio::test]
    async fn serve_connection_from_puts_the_peer_into_each_request() {
        let router = Router::new().route(
            "/peer",
            axum::routing::get(
                |axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<SocketAddr>| async move {
                    peer.to_string()
                },
            ),
        );
        let (mut client, io) = tokio::io::duplex(64 * 1024);
        let peer: SocketAddr = "198.51.100.7:40000".parse().unwrap();
        let server = tokio::spawn(serve_connection_from(
            io,
            peer,
            router,
            Duration::from_secs(30),
            std::future::pending(),
        ));
        client
            .write_all(b"GET /peer HTTP/1.1\r\nhost: x\r\n\r\nGET /peer HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut got = Vec::new();
        tokio::time::timeout(Duration::from_secs(30), client.read_to_end(&mut got))
            .await
            .expect("the connection did not close")
            .unwrap();
        let text = String::from_utf8_lossy(&got);
        // Both requests of the connection carry it.
        assert_eq!(text.matches("HTTP/1.1 200 OK").count(), 2, "{text}");
        assert_eq!(text.matches("198.51.100.7:40000").count(), 2, "{text}");
        server.await.unwrap();
    }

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

    /// A ticket of a download whose object never ends, and the receiver
    /// that ends when the connection drops what the download held.
    fn ticket(abort: &ConnectionAbort) -> (DownloadTicket, tokio::sync::oneshot::Receiver<()>) {
        let (held, released) = tokio::sync::oneshot::channel::<()>();
        let ticket = abort.watch_download(
            |_| {},
            std::future::pending(),
            Duration::from_secs(3600),
            Box::new(held),
            || {},
        );
        (ticket, released)
    }

    type Callback = Box<dyn FnOnce() + Send>;

    /// A stand-in for the end signal of a download, with the contract of
    /// `ws_storage::Download::on_end`: setting it runs every registered
    /// callback before `set` returns, and a callback registered after it
    /// was set runs at once.
    #[derive(Clone, Default)]
    struct Signal(Arc<Mutex<(bool, Vec<Callback>)>>);

    impl Signal {
        fn register(&self) -> impl FnOnce(Callback) + use<> {
            let signal = self.clone();
            move |callback| {
                let mut state = signal.0.lock().unwrap();
                if state.0 {
                    drop(state);
                    callback();
                } else {
                    state.1.push(callback);
                }
            }
        }

        fn set(&self) {
            let mut state = self.0.lock().unwrap();
            state.0 = true;
            for callback in std::mem::take(&mut state.1) {
                callback();
            }
        }
    }

    /// A runtime that is never driven. A task spawned while it is entered
    /// is never polled, so a watcher spawned there never runs.
    fn never_driven() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    /// Counts how often the connection was closed for an ended object.
    #[derive(Clone, Default)]
    struct Resets(Arc<std::sync::atomic::AtomicUsize>);

    impl Resets {
        fn note(&self) -> impl FnOnce() + Send + 'static + use<> {
            let resets = Arc::clone(&self.0);
            move || {
                resets.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        }

        fn get(&self) -> usize {
            self.0.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    /// Watches a download whose end signal is `signal`, with its watcher
    /// on `idle`, where it never runs. Only the signal's callback can
    /// close the connection then.
    fn watched_with_idle_watcher(
        abort: &ConnectionAbort,
        signal: &Signal,
        idle: &tokio::runtime::Runtime,
        resets: &Resets,
    ) -> DownloadTicket {
        let _entered = idle.enter();
        abort.watch_download(
            signal.register(),
            std::future::pending(),
            Duration::from_secs(3600),
            Box::new(()),
            resets.note(),
        )
    }

    fn is_released(released: &mut tokio::sync::oneshot::Receiver<()>) -> bool {
        released.try_recv() == Err(tokio::sync::oneshot::error::TryRecvError::Closed)
    }

    #[tokio::test]
    async fn what_a_download_holds_goes_at_a_flush_or_when_the_transport_closes() {
        let (_peer, io) = tokio::io::duplex(1024);
        let (abort, _aborted, mut io) = ConnectionAbort::new(io);
        let (download, mut released) = ticket(&abort);
        drop(download);
        assert!(!is_released(&mut released));
        io.flush().await.unwrap();
        assert!(is_released(&mut released));

        let (download, mut released) = ticket(&abort);
        drop(download);
        drop(io);
        assert!(is_released(&mut released));
        // After the transport closed, nothing is held any more.
        let (download, mut released) = ticket(&abort);
        drop(download);
        assert!(is_released(&mut released));
    }

    /// Completion and abort of a download: the first wins, the other does
    /// nothing.
    #[tokio::test]
    async fn a_completed_download_closes_nothing_and_an_aborted_one_stays_aborted() {
        let (_peer, io) = tokio::io::duplex(1024);
        let (abort, _aborted, mut io) = ConnectionAbort::new(io);
        let (download, _released) = ticket(&abort);
        let cell = Arc::clone(&download.cell);
        drop(download);
        io.flush().await.unwrap();
        assert!(!abort.0.end_download(&cell));
        assert!(!abort.0.lock().admission.is_aborted());
        io.write_all(b"next").await.unwrap();

        let (download, _released) = ticket(&abort);
        assert!(download.abort());
        let cell = Arc::clone(&download.cell);
        // A stall after the end changes nothing.
        let (aborted, tail) = abort.0.lock().admission.stalled(&cell);
        assert!(!aborted && tail.is_none());
        drop(download);
        assert!(io.flush().await.is_err());
        drop(io);
        assert_eq!(cell.stage(), Stage::EndedBySignal);
    }

    /// Sets the object's end signal when it is dropped: its object ends
    /// the moment the connection lets go of what the download held, that
    /// is right after the download completed.
    struct EndsWhenDropped(Signal, Option<tokio::sync::mpsc::UnboundedSender<()>>);

    impl Drop for EndsWhenDropped {
        fn drop(&mut self) {
            self.0.set();
            if let Some(ended) = self.1.take() {
                let _ = ended.send(());
            }
        }
    }

    /// Reads one answer from `client`, with its body unless it answers a
    /// `HEAD`. Returns the status line and the body.
    async fn read_answer<R: tokio::io::AsyncBufRead + Unpin>(
        client: &mut R,
        head: bool,
    ) -> (String, Vec<u8>) {
        use tokio::io::AsyncBufReadExt;
        let mut status = String::new();
        assert!(
            client.read_line(&mut status).await.unwrap() > 0,
            "the connection closed"
        );
        let mut len = 0;
        loop {
            let mut line = String::new();
            assert!(client.read_line(&mut line).await.unwrap() > 0);
            if line == "\r\n" {
                break;
            }
            if let Some((name, value)) = line.split_once(':')
                && name.eq_ignore_ascii_case("content-length")
            {
                len = value.trim().parse().unwrap();
            }
        }
        let mut body = vec![0u8; if head { 0 } else { len }];
        client.read_exact(&mut body).await.unwrap();
        (status.trim_end().to_owned(), body)
    }

    /// The download completes, and its object's end signal is set right
    /// after, by the drop of what the download held: the signal finds the
    /// download completed and closes nothing. The pipelined request after
    /// the download is answered, and the connection stays open for one
    /// more.
    #[tokio::test]
    async fn an_object_that_ends_right_after_its_download_completed_leaves_the_connection_open() {
        use axum::response::IntoResponse;

        let resets = Resets::default();
        let (observed, mut end_observed) = tokio::sync::mpsc::unbounded_channel::<()>();
        let download = {
            let resets = resets.clone();
            move |request: Request| async move {
                let abort = request.extensions().get::<ConnectionAbort>().unwrap();
                let signal = Signal::default();
                let ticket = abort.watch_download(
                    signal.register(),
                    std::future::pending(),
                    Duration::from_secs(3600),
                    Box::new(EndsWhenDropped(signal.clone(), Some(observed))),
                    resets.note(),
                );
                // One chunk, then the end, which drops the ticket.
                let body = futures_util::stream::unfold(Some(ticket), |ticket| async move {
                    ticket.map(|ticket| {
                        drop(ticket);
                        (
                            Ok::<_, std::io::Error>(bytes::Bytes::from_static(b"object")),
                            None,
                        )
                    })
                });
                (
                    [(axum::http::header::CONTENT_LENGTH, "6")],
                    axum::body::Body::from_stream(body),
                )
                    .into_response()
            }
        };
        let router = Router::new()
            .route("/download", axum::routing::get(download))
            .route("/other", axum::routing::get(|| async { "other" }));
        let (client, server) = tokio::io::duplex(1 << 16);
        tokio::spawn(serve_connection(server, router, Duration::from_secs(3600)));
        let mut client = tokio::io::BufReader::new(client);
        client
            .get_mut()
            .write_all(
                b"GET /download HTTP/1.1\r\nHost: provider\r\n\r\n\
                  HEAD /other HTTP/1.1\r\nHost: provider\r\n\r\n",
            )
            .await
            .unwrap();
        let (status, body) = read_answer(&mut client, false).await;
        assert_eq!(
            (status.as_str(), body.as_slice()),
            ("HTTP/1.1 200 OK", &b"object"[..])
        );
        let (status, _) = read_answer(&mut client, true).await;
        assert_eq!(status, "HTTP/1.1 200 OK");
        // The signal was set, and its callback has returned.
        end_observed.recv().await.unwrap();
        client
            .get_mut()
            .write_all(b"GET /other HTTP/1.1\r\nHost: provider\r\n\r\n")
            .await
            .unwrap();
        let (status, body) = read_answer(&mut client, false).await;
        assert_eq!(
            (status.as_str(), body.as_slice()),
            ("HTTP/1.1 200 OK", &b"other"[..])
        );
        assert_eq!(resets.get(), 0);
    }

    /// What the paused transport and the aborting thread saw, in order.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Seen {
        WriteStarted,
        WriteEnded,
        AbortReturned,
        SignalReturned,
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

    /// The end signal of a download is set on one thread while a write
    /// of its connection is inside the transport on a worker thread of the
    /// runtime. The download's watcher is on a runtime that never runs, so
    /// only the signal's own callback can close the connection. The
    /// setter returns only after that write returned, and no write starts
    /// after it returned.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_signal_waits_for_a_write_in_progress_and_no_write_starts_after_it() {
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
        let signal = Signal::default();
        let idle = never_driven();
        let resets = Resets::default();
        let ticket = watched_with_idle_watcher(&abort, &signal, &idle, &resets);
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
            let setting = std::thread::spawn(move || {
                signal.set();
                observed.lock().unwrap().push(Seen::SignalReturned);
                let _ = events.send("returned");
            });
            assert_eq!(
                event.recv().unwrap(),
                "contended",
                "the signal returned while a write was inside the transport"
            );
            go.send(()).unwrap();
            setting.join().unwrap();
            while event.recv().unwrap() != "returned" {}
        })
        .await
        .unwrap();
        // A write that starts after the setter returned is refused.
        again.send(()).unwrap();
        let (first, second) = writing.await.unwrap();
        assert_eq!(first, Ok(5));
        assert_eq!(second, Err(std::io::ErrorKind::ConnectionAborted));
        assert_eq!(
            *seen.lock().unwrap(),
            [Seen::WriteStarted, Seen::WriteEnded, Seen::SignalReturned]
        );
        assert_eq!(resets.get(), 1);
        drop(ticket);
        idle.shutdown_background();
    }

    /// A write passed admission and has not entered the transport when the
    /// end signal is set. The request to end comes after the admission, so
    /// the call runs to completion, as section 8.3 of the binding allows:
    /// admission is the cut-off, not the entry into the transport. The
    /// setter waits for that call, and the next call is refused.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_call_admitted_before_the_request_runs_and_the_next_is_refused() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (started, _write_started) = std::sync::mpsc::channel();
        let (_go, wait) = std::sync::mpsc::channel();
        let transport = PausedWrite {
            seen: Arc::clone(&seen),
            started,
            go: wait,
            pause: false,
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
        // The first admission tells the test and waits with the gate held,
        // before the call enters the transport.
        let (admitted, was_admitted) = std::sync::mpsc::channel::<()>();
        let (enter, may_enter) = std::sync::mpsc::channel::<()>();
        let pause = std::sync::Mutex::new(Some((admitted, may_enter)));
        assert!(
            abort
                .0
                .granted
                .set(Box::new(move || {
                    let paused = pause.lock().unwrap().take();
                    if let Some((admitted, may_enter)) = paused {
                        admitted.send(()).unwrap();
                        // An error means the test gave up; the call goes on.
                        let _ = may_enter.recv();
                    }
                }))
                .is_ok()
        );
        let signal = Signal::default();
        let idle = never_driven();
        let resets = Resets::default();
        let ticket = watched_with_idle_watcher(&abort, &signal, &idle, &resets);
        let (again, write_again) = tokio::sync::oneshot::channel::<()>();
        let writing = tokio::spawn(async move {
            let first = io.write(b"first").await.map_err(|e| e.kind());
            write_again.await.unwrap();
            let second = io.write(b"second").await.map_err(|e| e.kind());
            (first, second)
        });
        let observed = Arc::clone(&seen);
        let before_entry = Arc::clone(&seen);
        // The blocking waits run off the runtime's threads.
        tokio::task::spawn_blocking(move || {
            was_admitted.recv().unwrap();
            let setting = std::thread::spawn(move || {
                signal.set();
                observed.lock().unwrap().push(Seen::SignalReturned);
                let _ = events.send("returned");
            });
            // The setter stored its request and waits for the gate.
            assert_eq!(
                event.recv().unwrap(),
                "contended",
                "the signal returned while an admitted call had not returned"
            );
            assert!(
                before_entry.lock().unwrap().is_empty(),
                "the call entered the transport before the test let it"
            );
            enter.send(()).unwrap();
            setting.join().unwrap();
            while event.recv().unwrap() != "returned" {}
        })
        .await
        .unwrap();
        again.send(()).unwrap();
        let (first, second) = writing.await.unwrap();
        assert_eq!(first, Ok(5));
        assert_eq!(second, Err(std::io::ErrorKind::ConnectionAborted));
        assert_eq!(
            *seen.lock().unwrap(),
            [Seen::WriteStarted, Seen::WriteEnded, Seen::SignalReturned]
        );
        assert_eq!(resets.get(), 1);
        drop(ticket);
        idle.shutdown_background();
    }

    /// A transport whose first write tells the test that it started,
    /// blocks its thread until the test lets it go on, and then takes only
    /// two bytes. It records every byte it takes, and counts flushes.
    struct PartialWrite {
        taken: Arc<Mutex<Vec<u8>>>,
        flushes: Arc<std::sync::atomic::AtomicUsize>,
        started: std::sync::mpsc::Sender<()>,
        go: std::sync::mpsc::Receiver<()>,
        pause: bool,
    }

    impl AsyncWrite for PartialWrite {
        fn poll_write(
            mut self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<std::io::Result<usize>> {
            let mut len = buf.len();
            if std::mem::take(&mut self.pause) {
                self.started.send(()).unwrap();
                // An error means the test gave up; the write ends then.
                let _ = self.go.recv();
                len = len.min(2);
            }
            self.taken.lock().unwrap().extend_from_slice(&buf[..len]);
            Poll::Ready(Ok(len))
        }

        fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            self.flushes
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Poll::Ready(Ok(()))
        }

        fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    /// The schedule of S28: a write is inside the transport with the gate
    /// held, the end signal is set on another thread and its setter
    /// blocks on the gate, the write returns having taken part of its
    /// bytes, and the server tries again, with a flush first if
    /// `flush_between`, while the setter still waits. The setter is held
    /// in the hook that runs when it finds the gate taken, so the server's
    /// next call takes the gate before it. That call must be refused, and
    /// no byte of it may reach the transport.
    async fn the_call_after_a_partial_write_is_refused_while_the_setter_waits(flush_between: bool) {
        let taken = Arc::new(Mutex::new(Vec::new()));
        let flushes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (started, write_started) = std::sync::mpsc::channel();
        let (go, wait) = std::sync::mpsc::channel();
        let transport = PartialWrite {
            taken: Arc::clone(&taken),
            flushes: Arc::clone(&flushes),
            started,
            go: wait,
            pause: true,
        };
        let (abort, _aborted, mut io) = ConnectionAbort::new(transport);
        let (events, event) = std::sync::mpsc::channel::<&str>();
        let (setter_go, setter_wait) = std::sync::mpsc::channel::<()>();
        let contended = std::sync::Mutex::new((events.clone(), setter_wait));
        assert!(
            abort
                .0
                .contended
                .set(Box::new(move || {
                    let hold = contended.lock().unwrap();
                    let _ = hold.0.send("contended");
                    // Holds the setter until the test lets it take the
                    // gate.
                    let _ = hold.1.recv();
                }))
                .is_ok()
        );
        let signal = Signal::default();
        let idle = never_driven();
        let resets = Resets::default();
        let ticket = watched_with_idle_watcher(&abort, &signal, &idle, &resets);
        let (first_returned, first) = tokio::sync::oneshot::channel();
        let (next, try_next) = tokio::sync::oneshot::channel::<()>();
        let writing = tokio::spawn(async move {
            first_returned
                .send(io.write(b"first").await.map_err(|e| e.kind()))
                .unwrap();
            try_next.await.unwrap();
            let flushed = if flush_between {
                Some(io.flush().await.map_err(|e| e.kind()))
            } else {
                None
            };
            let second = io.write(b"rst").await.map_err(|e| e.kind());
            (flushed, second, io)
        });
        // The blocking waits run off the runtime's threads.
        let (setting, event) = tokio::task::spawn_blocking(move || {
            write_started.recv().unwrap();
            let setting = std::thread::spawn(move || {
                signal.set();
                let _ = events.send("returned");
            });
            assert_eq!(
                event.recv().unwrap(),
                "contended",
                "the setter returned while a write was inside the transport"
            );
            // The setter has made its request and waits for the gate. The
            // write goes on and takes two bytes.
            go.send(()).unwrap();
            (setting, event)
        })
        .await
        .unwrap();
        assert_eq!(first.await.unwrap(), Ok(2));
        // The server tries again while the setter still waits.
        next.send(()).unwrap();
        let (flushed, second, io) = writing.await.unwrap();
        if flush_between {
            assert_eq!(flushed, Some(Err(std::io::ErrorKind::ConnectionAborted)));
        }
        assert_eq!(second, Err(std::io::ErrorKind::ConnectionAborted));
        assert_eq!(*taken.lock().unwrap(), b"fi");
        assert_eq!(flushes.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert_eq!(
            event.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Empty),
            "the setter returned before the test let it take the gate"
        );
        // The setter takes the gate now, and returns.
        setter_go.send(()).unwrap();
        tokio::task::spawn_blocking(move || {
            setting.join().unwrap();
            assert_eq!(event.recv().unwrap(), "returned");
        })
        .await
        .unwrap();
        assert_eq!(resets.get(), 1);
        assert_eq!(ticket.cell.stage(), Stage::EndedBySignal);
        assert!(abort.0.lock().admission.is_aborted());
        drop(io);
        drop(ticket);
        idle.shutdown_background();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_write_after_a_partial_write_is_refused_while_the_setter_waits() {
        the_call_after_a_partial_write_is_refused_while_the_setter_waits(false).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_flush_after_a_partial_write_is_refused_while_the_setter_waits() {
        the_call_after_a_partial_write_is_refused_while_the_setter_waits(true).await;
    }

    /// The end signal is set between two writes, with the watcher on a
    /// runtime that never runs: the next write is refused.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_signal_between_two_writes_refuses_the_next_one() {
        let (mut peer, io) = tokio::io::duplex(1024);
        let (abort, aborted, mut io) = ConnectionAbort::new(io);
        let signal = Signal::default();
        let idle = never_driven();
        let resets = Resets::default();
        let ticket = watched_with_idle_watcher(&abort, &signal, &idle, &resets);
        io.write_all(b"first").await.unwrap();
        signal.set();
        let error = io.write(b"second").await.unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::ConnectionAborted);
        assert_eq!(resets.get(), 1);
        assert_eq!(ticket.cell.stage(), Stage::EndedBySignal);
        aborted.wait().await;
        drop(io);
        let mut got = Vec::new();
        peer.read_to_end(&mut got).await.unwrap();
        assert_eq!(got, b"first");
        drop(ticket);
        idle.shutdown_background();
    }

    /// A download watched after its end signal was set closes the
    /// connection at once, in the registration, with the watcher on a
    /// runtime that never runs.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_download_whose_signal_was_set_before_it_was_watched_aborts_at_once() {
        let (_peer, io) = tokio::io::duplex(1024);
        let (abort, aborted, mut io) = ConnectionAbort::new(io);
        let signal = Signal::default();
        signal.set();
        let idle = never_driven();
        let resets = Resets::default();
        let ticket = watched_with_idle_watcher(&abort, &signal, &idle, &resets);
        assert!(abort.0.lock().admission.is_aborted());
        assert_eq!(ticket.cell.stage(), Stage::EndedBySignal);
        assert_eq!(resets.get(), 1);
        let error = io.write(b"x").await.unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::ConnectionAborted);
        aborted.wait().await;
        drop(ticket);
        idle.shutdown_background();
    }

    /// A completed download's signal closes nothing, also with no task
    /// between the completion and the signal.
    #[tokio::test]
    async fn a_signal_after_completion_closes_nothing() {
        let (_peer, io) = tokio::io::duplex(1024);
        let (abort, _aborted, mut io) = ConnectionAbort::new(io);
        let signal = Signal::default();
        let idle = never_driven();
        let resets = Resets::default();
        let ticket = watched_with_idle_watcher(&abort, &signal, &idle, &resets);
        let cell = Arc::clone(&ticket.cell);
        drop(ticket);
        io.flush().await.unwrap();
        signal.set();
        assert_eq!(cell.stage(), Stage::Completed);
        assert!(!abort.0.lock().admission.is_aborted());
        assert_eq!(resets.get(), 0);
        io.write_all(b"next").await.unwrap();
        idle.shutdown_background();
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
            let cell = abort.0.lock().admission.watch();
            let mut stalled = Box::pin(abort.0.abort_when_stalled(&cell, LIMIT));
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
            assert!(!abort.0.lock().admission.is_aborted());
            tokio::time::advance(LIMIT * 3).await;
            assert!(poll_once(&mut stalled).await.is_pending());
            assert!(!abort.0.lock().admission.is_aborted());
        }
    }

    /// Bytes that wait the whole deadline without progress close the
    /// connection, also when the server tries again meanwhile.
    #[tokio::test(start_paused = true)]
    async fn bytes_that_wait_the_whole_write_deadline_close_the_connection() {
        let valve = Valve::default();
        let (abort, aborted, mut io) = ConnectionAbort::new(valve.clone());
        assert!(write_once(&mut io).is_pending());
        let cell = abort.0.lock().admission.watch();
        let mut stalled = Box::pin(abort.0.abort_when_stalled(&cell, LIMIT));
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
