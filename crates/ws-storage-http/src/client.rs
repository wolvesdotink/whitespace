//! [`HttpDelistSource`]: the delist endpoint of a hub over plain HTTP/1.1.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Empty, Limited};
use hyper::{Request, StatusCode, Uri, header};
use hyper_util::rt::TokioIo;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use ws_protocol::ProviderId;
use ws_protocol::limits::MAX_ENVELOPE_LEN;

use crate::poller::{DelistSource, FetchError};

/// Asks a hub for delist pages over plain HTTP/1.1, one connection per
/// request.
///
/// No security property rests on the transport: every page carries the
/// hub grant key's signature, and the poller treats every other answer as
/// a failed poll. A host that wants TLS on the way puts a proxy in front,
/// or brings its own [`DelistSource`].
#[derive(Debug, Clone)]
pub struct HttpDelistSource {
    authority: String,
    prefix: String,
    timeout: Duration,
}

impl HttpDelistSource {
    /// A source for the hub at `base`, such as `http://127.0.0.1:8080` or
    /// `http://hub.example/api`, giving each request `timeout`.
    ///
    /// # Errors
    ///
    /// [`crate::ConfigError`] if `base` is not an `http` URL with a host and
    /// no user information, query or fragment.
    pub fn new(base: &str, timeout: Duration) -> Result<Self, crate::ConfigError> {
        let invalid = crate::ConfigError("the hub base is not an http URL with a host");
        let uri: Uri = base.parse().map_err(|_| invalid)?;
        if uri.scheme_str() != Some("http") || uri.query().is_some() {
            return Err(invalid);
        }
        let authority = uri.authority().ok_or(invalid)?;
        if authority.as_str().contains('@') {
            return Err(invalid);
        }
        let authority = if authority.port().is_some() {
            authority.as_str().to_owned()
        } else {
            format!("{}:80", authority.host())
        };
        let prefix = uri.path().trim_end_matches('/').to_owned();
        Ok(Self {
            authority,
            prefix,
            timeout,
        })
    }

    /// One request over the transport that `connect` gives, within this
    /// source's timeout: the timeout covers the connection, the request,
    /// the answer's head and its whole body. [`DelistSource::fetch`] runs
    /// this over a TCP connection to the hub.
    async fn fetch_over<T, F>(
        &self,
        connect: F,
        provider: ProviderId,
        after: u64,
    ) -> Result<Vec<u8>, FetchError>
    where
        T: AsyncRead + AsyncWrite + Unpin + Send + 'static,
        F: Future<Output = std::io::Result<T>>,
    {
        tokio::time::timeout(self.timeout, self.get(connect, provider, after))
            .await
            .unwrap_or_else(|_| Err(FetchError::Transport("timed out".to_owned())))
    }

    async fn get<T, F>(
        &self,
        connect: F,
        provider: ProviderId,
        after: u64,
    ) -> Result<Vec<u8>, FetchError>
    where
        T: AsyncRead + AsyncWrite + Unpin + Send + 'static,
        F: Future<Output = std::io::Result<T>>,
    {
        let transport = |error: &dyn std::fmt::Display| FetchError::Transport(error.to_string());
        let path = format!(
            "{}/storage/v1/providers/{}/delistings?after={after}",
            self.prefix,
            hex(provider.as_bytes())
        );
        let stream = connect.await.map_err(|e| transport(&e))?;
        let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|e| transport(&e))?;
        // The driver ends with this future, whatever ends it: an answer,
        // an error, or a timeout that drops it at an await point.
        let _driver = AbortOnDrop(tokio::spawn(connection));
        let request = Request::get(path)
            .header(header::HOST, self.authority.as_str())
            .header(header::ACCEPT, "application/vnd.whitespace.delist-page")
            .body(Empty::<Bytes>::new())
            .map_err(|e| transport(&e))?;
        let result = async {
            let response = sender
                .send_request(request)
                .await
                .map_err(|e| transport(&e))?;
            let status = response.status();
            if status != StatusCode::OK {
                let retry_after = response
                    .headers()
                    .get(header::RETRY_AFTER)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.parse::<u64>().ok())
                    .map(Duration::from_secs);
                return Err(FetchError::Status {
                    status: status.as_u16(),
                    retry_after,
                });
            }
            match Limited::new(response.into_body(), MAX_ENVELOPE_LEN)
                .collect()
                .await
            {
                Ok(body) => Ok(body.to_bytes().to_vec()),
                Err(error) if error.is::<http_body_util::LengthLimitError>() => {
                    Err(FetchError::TooLarge)
                }
                Err(error) => Err(transport(&error)),
            }
        };
        result.await
    }
}

impl DelistSource for HttpDelistSource {
    fn fetch(
        &self,
        provider: ProviderId,
        after: u64,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, FetchError>> + Send + '_>> {
        Box::pin(self.fetch_over(TcpStream::connect(&self.authority), provider, after))
    }
}

/// Aborts a task when dropped. A dropped [`tokio::task::JoinHandle`]
/// detaches its task instead.
struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(
        String::with_capacity(bytes.len().saturating_mul(2)),
        |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_driver_guard_aborts_its_task() {
        let (held, released) = tokio::sync::oneshot::channel::<()>();
        let guard = AbortOnDrop(tokio::spawn(async move {
            let _held = held;
            std::future::pending::<()>().await;
        }));
        drop(guard);
        // The task's sender goes with the aborted task.
        let ended = tokio::time::timeout(Duration::from_secs(30), released).await;
        assert!(matches!(ended, Ok(Err(_))), "the task outlived its guard");
    }

    /// The hub's end of an in-memory connection: reads the request, then
    /// sends `partial` and keeps the connection open. Returns once the
    /// source closed its end, with the time it took after the partial
    /// answer was sent.
    async fn hub(mut socket: tokio::io::DuplexStream, partial: &[u8]) -> Duration {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut request = Vec::new();
        while !request.windows(4).any(|w| w == b"\r\n\r\n") {
            let mut chunk = [0u8; 1024];
            let n = socket.read(&mut chunk).await.unwrap();
            assert!(n > 0, "the source closed before its request");
            request.extend_from_slice(&chunk[..n]);
        }
        socket.write_all(partial).await.unwrap();
        let sent = tokio::time::Instant::now();
        let mut chunk = [0u8; 64];
        while let Ok(n) = socket.read(&mut chunk).await
            && n > 0
        {}
        sent.elapsed()
    }

    /// An in-memory transport that notes when the source has read every
    /// byte the hub sent and waits for more.
    struct Watched {
        inner: tokio::io::DuplexStream,
        read: usize,
        expected: usize,
        waiting: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }

    impl AsyncRead for Watched {
        fn poll_read(
            mut self: Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
            buf: &mut tokio::io::ReadBuf<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            let before = buf.filled().len();
            let polled = Pin::new(&mut self.inner).poll_read(cx, buf);
            self.read += buf.filled().len() - before;
            if polled.is_pending() && self.read >= self.expected {
                self.waiting
                    .store(true, std::sync::atomic::Ordering::SeqCst);
            }
            polled
        }
    }

    impl AsyncWrite for Watched {
        fn poll_write(
            mut self: Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
            buf: &[u8],
        ) -> std::task::Poll<std::io::Result<usize>> {
            Pin::new(&mut self.inner).poll_write(cx, buf)
        }

        fn poll_flush(
            mut self: Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            Pin::new(&mut self.inner).poll_flush(cx)
        }

        fn poll_shutdown(
            mut self: Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            Pin::new(&mut self.inner).poll_shutdown(cx)
        }
    }

    /// The hub sends the answer's head and a part of its body, then
    /// nothing. On paused time, the deadline can fire only once every
    /// task waits, that is once the source has read the head and the part
    /// and waits for more of the body. The deadline then ends the fetch,
    /// and the source closes its connection. A source without a deadline
    /// for the body fails the outer bound instead of hanging.
    #[tokio::test(start_paused = true)]
    async fn the_deadline_covers_the_body_after_the_head_arrived() {
        let timeout = Duration::from_millis(100);
        let partial = b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nab";
        let source = HttpDelistSource::new("http://hub.example", timeout).unwrap();
        let (client, server) = tokio::io::duplex(1 << 16);
        let waiting = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let transport = Watched {
            inner: client,
            read: 0,
            expected: partial.len(),
            waiting: std::sync::Arc::clone(&waiting),
        };
        let hub = tokio::spawn(hub(server, partial));
        let started = tokio::time::Instant::now();
        let result = tokio::time::timeout(
            timeout * 10,
            source.fetch_over(
                std::future::ready(Ok(transport)),
                ProviderId::from_bytes([7; 32]),
                0,
            ),
        )
        .await
        .expect("no deadline ended the fetch once the head arrived");
        assert_eq!(result, Err(FetchError::Transport("timed out".to_owned())));
        // The source had read the head and the part of the body, and
        // waited for the rest, before the deadline fired.
        assert!(waiting.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(started.elapsed(), timeout);
        // Its connection closed with the fetch.
        let after_partial = tokio::time::timeout(timeout * 10, hub)
            .await
            .expect("the connection outlived its request")
            .unwrap();
        assert!(after_partial <= timeout);
    }

    #[test]
    fn bases() {
        let source =
            HttpDelistSource::new("http://127.0.0.1:8080/", Duration::from_secs(1)).unwrap();
        assert_eq!(source.authority, "127.0.0.1:8080");
        assert_eq!(source.prefix, "");
        let source =
            HttpDelistSource::new("http://hub.example/api/", Duration::from_secs(1)).unwrap();
        assert_eq!(source.authority, "hub.example:80");
        assert_eq!(source.prefix, "/api");
        for base in [
            "https://hub.example",
            "hub.example",
            "http://someone@hub.example",
            "http://h/?q",
        ] {
            assert!(
                HttpDelistSource::new(base, Duration::from_secs(1)).is_err(),
                "{base}"
            );
        }
    }
}
