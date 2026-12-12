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
//! - [`StorageHttp::serve`](crate::StorageHttp::serve), or [`serve`] and
//!   [`serve_connection`], do that. Use them.
//! - A host that mounts [`StorageHttp::router`](crate::StorageHttp::router)
//!   in a server of its own, such as `axum::serve`, must do the same: make
//!   a pair with [`ConnectionAbort::new`] for each connection, put the
//!   [`ConnectionAbort`] in every request's extensions, and drop the
//!   connection when [`ConnectionAborted::wait`] ends. Without that, the
//!   router is not conformant to section 8.3, and the write-idle deadline
//!   of downloads, [`Limits::download_write_timeout`], has no effect.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::Request;
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, Semaphore};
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

/// Closes the connection a request came on. [`serve_connection`] puts one
/// in the extensions of every request.
#[derive(Debug, Clone)]
pub struct ConnectionAbort(Arc<Notify>);

impl ConnectionAbort {
    /// A new abort and the wait that ends when it fires, for a host that
    /// runs its own server: see the module documentation.
    pub fn new() -> (Self, ConnectionAborted) {
        let notify = Arc::new(Notify::new());
        (Self(Arc::clone(&notify)), ConnectionAborted(notify))
    }

    /// Closes the connection: in HTTP/1.1, the one way to end an answer
    /// early. Bytes handed to the transport before can still arrive.
    pub fn abort(&self) {
        self.0.notify_one();
    }
}

/// Ends when the [`ConnectionAbort`] of its pair fires. The owner of the
/// connection then drops it.
#[derive(Debug)]
pub struct ConnectionAborted(Arc<Notify>);

impl ConnectionAborted {
    /// Waits until the connection must close. An abort that came before
    /// the wait counts.
    pub async fn wait(self) {
        self.0.notified().await;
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
    let (handle, aborted) = ConnectionAbort::new();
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
        result = connection => {
            if let Err(error) = result {
                tracing::debug!(%error, "connection ended with an error");
            }
        }
        // Dropping the connection closes the transport.
        () = aborted.wait() => {}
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
