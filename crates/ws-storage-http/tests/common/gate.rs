//! An in-memory transport for `ws_storage_http::serve_connection` whose
//! writes the test gates: the server may write a budget of bytes, and
//! every write after that is pending. The transport tells the test when a
//! write found the gate closed and when the server dropped the transport.
//! So a test knows that the server is blocked in a write, and not waiting
//! on storage or the scheduler, without watching counters or sockets.

use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncWrite, DuplexStream, ReadBuf};
use tokio::sync::watch;

use super::WAIT_LIMIT;

/// What the server end and the test share.
struct State {
    /// Bytes the server may still write.
    budget: AtomicUsize,
    /// Bytes the server wrote.
    written: AtomicUsize,
    /// How many writes found the gate closed.
    pending: watch::Sender<usize>,
    /// Whether the server dropped its end.
    dropped: watch::Sender<bool>,
}

/// The server's end of the transport.
pub struct GatedIo {
    inner: DuplexStream,
    state: Arc<State>,
}

/// The test's view of the gate.
#[derive(Clone)]
pub struct Gate(Arc<State>);

/// A transport whose server end may write `budget` bytes. Returns the
/// client's end, the server's end and the gate.
pub fn gated(budget: usize) -> (DuplexStream, GatedIo, Gate) {
    // Room for every byte the budget allows, so that only the gate makes
    // a write pending.
    let (client, server) = tokio::io::duplex(budget + (1 << 20));
    let state = Arc::new(State {
        budget: AtomicUsize::new(budget),
        written: AtomicUsize::new(0),
        pending: watch::Sender::new(0),
        dropped: watch::Sender::new(false),
    });
    let io = GatedIo {
        inner: server,
        state: Arc::clone(&state),
    };
    (client, io, Gate(state))
}

impl Gate {
    /// Waits until a write of the server found the gate closed.
    pub async fn write_pending(&self) {
        let mut pending = self.0.pending.subscribe();
        tokio::time::timeout(WAIT_LIMIT, pending.wait_for(|n| *n > 0))
            .await
            .expect("no write found the gate closed")
            .unwrap();
    }

    /// Waits until the server dropped its end.
    pub async fn dropped(&self) {
        let mut dropped = self.0.dropped.subscribe();
        tokio::time::timeout(WAIT_LIMIT, dropped.wait_for(|d| *d))
            .await
            .expect("the server kept the connection")
            .unwrap();
    }

    /// Whether the server dropped its end.
    pub fn is_dropped(&self) -> bool {
        *self.0.dropped.borrow()
    }

    /// The bytes the server wrote.
    pub fn written(&self) -> usize {
        self.0.written.load(Ordering::SeqCst)
    }
}

impl AsyncRead for GatedIo {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for GatedIo {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let budget = self.state.budget.load(Ordering::SeqCst);
        if budget == 0 {
            self.state.pending.send_modify(|n| *n += 1);
            return Poll::Pending;
        }
        let len = buf.len().min(budget);
        match Pin::new(&mut self.inner).poll_write(cx, &buf[..len]) {
            Poll::Ready(Ok(n)) => {
                self.state.budget.fetch_sub(n, Ordering::SeqCst);
                self.state.written.fetch_add(n, Ordering::SeqCst);
                Poll::Ready(Ok(n))
            }
            other => other,
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

impl Drop for GatedIo {
    fn drop(&mut self) {
        self.state.dropped.send_replace(true);
    }
}
