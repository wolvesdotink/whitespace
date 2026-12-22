//! The abort of a connection and the transport that obeys it. The module
//! documentation of [`serve`](super) states what they guarantee.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::{Notify, watch};
use tokio::time::Instant;

use super::admission::{Admission, Admit, DownloadCell, Stage};

/// What a connection's transport, its owner and the requests on it share.
///
/// Every write, flush and shutdown of the transport runs while `gate` is
/// held, and so does every change of the state in it but one: the request
/// to end a download, which the end signal's callback makes before it
/// takes the gate, see [`admission`](super::admission). The gate is held only for those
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
    /// Which transport calls may start, see [`admission`](super::admission).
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
/// connection's transport took. [`serve_connection`](super::serve_connection) puts one in the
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

#[cfg(test)]
mod tests;
