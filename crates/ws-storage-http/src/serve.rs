//! A connection loop for the router, with the per-connection abort that
//! lets a download close its connection at once when its object stops
//! being live (section 8.3 of the binding).
//!
//! A host can mount the router with any server, such as `axum::serve`.
//! The router then still stops a download at its next write, but cannot
//! close the connection of a client that does not read. [`serve`] can.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::Request;
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tower::ServiceExt;

/// Closes the connection a request came on. [`serve`] puts one in the
/// extensions of every request.
#[derive(Debug, Clone)]
pub struct ConnectionAbort(Arc<Notify>);

impl ConnectionAbort {
    /// Closes the connection: in HTTP/1.1, the one way to end an answer
    /// early. Bytes handed to the transport before can still arrive.
    pub fn abort(&self) {
        self.0.notify_one();
    }
}

/// Serves `router` on `listener` over HTTP/1.1 until `shutdown` ends.
///
/// Each connection gets `header_read_timeout` to send its request headers
/// (section 5.6 of the binding asks for at least 30 seconds), and a
/// [`ConnectionAbort`] in the extensions of each of its requests. When
/// `shutdown` ends, the loop stops accepting and returns; connections that
/// run go on until they end.
///
/// # Errors
///
/// Never; an `accept` that fails is logged and the loop goes on.
pub async fn serve(
    listener: TcpListener,
    router: Router,
    header_read_timeout: Duration,
    shutdown: impl Future<Output = ()> + Send,
) {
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
        let abort = Arc::new(Notify::new());
        let handle = ConnectionAbort(Arc::clone(&abort));
        let router = router.clone();
        let service = tower::service_fn(move |mut request: Request<hyper::body::Incoming>| {
            request.extensions_mut().insert(handle.clone());
            router.clone().oneshot(request.map(axum::body::Body::new))
        });
        tokio::spawn(async move {
            let connection = http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(header_read_timeout)
                .serve_connection(TokioIo::new(stream), TowerToHyperService::new(service));
            tokio::select! {
                result = connection => {
                    if let Err(error) = result {
                        tracing::debug!(%error, "connection ended with an error");
                    }
                }
                // Dropping the connection closes the socket.
                () = abort.notified() => {}
            }
        });
    }
}
