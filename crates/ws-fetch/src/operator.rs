//! Requests to a service that the operator of this process names in its
//! settings, such as a storage bucket.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use http_body_util::Full;
use hyper::client::conn::http1::SendRequest;
use hyper::{Method, Response, header};
use tokio::time::Instant;

use crate::HubClient;
use crate::request::{AbortOnDrop, FetchError, open_http1, read_response, service_request, within};

/// How long a connection without a request is kept. Below the minute after
/// which many proxies and address translators drop one without a word; a
/// request on such a connection would wait for an answer until its time is
/// over.
const MAX_IDLE: Duration = Duration::from_secs(30);

/// The most connections kept without a request. It holds the 32 requests
/// that the storage backend sends at once.
const MAX_KEPT: usize = 32;

/// A connection that waits for its next request.
struct Kept {
    sender: SendRequest<Full<Bytes>>,
    driver: AbortOnDrop,
    since: Instant,
}

/// A client for the service at an address from the operator's settings. It
/// connects to whatever address the name has, also in a private network,
/// because operators run such services beside their own. So its base must
/// never come from a request: [`Fetcher`](crate::Fetcher) is for those.
///
/// It keeps connections: a request takes a free one or opens another.
/// Certificates, limits and times are those of [`HubClient`].
pub struct OperatorClient {
    service: HubClient,
    kept: Mutex<Vec<Kept>>,
}

impl OperatorClient {
    /// A client for the service at `base`, in the syntax of
    /// [`HubClient::new`]: `https`, or `http` to a loopback address. It
    /// reads the system's certificate roots from disk.
    ///
    /// # Errors
    ///
    /// As [`HubClient::new`].
    pub fn new(base: &str) -> Result<Self, FetchError> {
        Ok(Self {
            service: HubClient::new(base)?,
            kept: Mutex::default(),
        })
    }

    /// The `Host` header of every request, which a signature may cover.
    pub fn authority(&self) -> &str {
        &self.service.authority
    }

    /// The path of the base, without a slash at the end.
    pub fn base_path(&self) -> &str {
        &self.service.path
    }

    /// Sends a request for `target`, the whole path with its query as it
    /// goes over the wire, and reads at most `max_body` bytes of the answer.
    /// A redirect is an answer like any other. It sends once: after a
    /// failure the service may have acted on the request or not, and the
    /// next request takes a new connection.
    ///
    /// # Errors
    ///
    /// The [`FetchError`] of the step that failed or of the limit the answer
    /// breaks.
    pub async fn send(
        &self,
        method: Method,
        target: &str,
        headers: &[(&str, &str)],
        body: Bytes,
        max_body: usize,
        deadline: Instant,
    ) -> Result<Response<Bytes>, FetchError> {
        let size = u64::try_from(body.len()).map_err(|_| FetchError::InvalidRequest)?;
        let mut request = service_request(method.clone(), target.to_owned(), headers)?
            .header(header::HOST, self.authority());
        if body.is_empty() && matches!(method, Method::POST | Method::PUT) {
            // hyper states no length for an empty body, and services answer
            // 411 to these without one.
            request = request.header(header::CONTENT_LENGTH, 0);
        }
        let request = request
            .body(Full::new(body))
            .map_err(|_| FetchError::InvalidRequest)?;
        let (mut sender, driver) = self.connection(deadline).await?;
        let sent = sender.send_request(request);
        let answer = read_response(sent, size, max_body, deadline).await;
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        if answer.is_err() {
            // What broke this connection may have broken the others.
            kept.clear();
        } else if kept.len() < MAX_KEPT {
            kept.push(Kept {
                sender,
                driver,
                since: Instant::now(),
            });
        }
        answer
    }

    /// A kept connection that is still open, or a new one.
    async fn connection(
        &self,
        deadline: Instant,
    ) -> Result<(SendRequest<Full<Bytes>>, AbortOnDrop), FetchError> {
        while let Some(mut kept) = self.take() {
            if kept.since.elapsed() >= MAX_IDLE {
                continue;
            }
            let ready = kept.sender.ready();
            let ready = within(ready, deadline, deadline, FetchError::Deadline).await?;
            if ready.is_ok() {
                return Ok((kept.sender, kept.driver));
            }
        }
        open_http1(self.service.connect(deadline).await?).await
    }

    /// The connection used last, so that those a burst opened grow old.
    fn take(&self) -> Option<Kept> {
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        kept.pop()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hyper::Request;
    use hyper::body::Incoming;
    use hyper::server::conn::http1;
    use hyper::service::service_fn;
    use hyper_util::rt::TokioIo;
    use tokio::sync::Barrier;

    use super::*;
    use crate::request::after;

    /// The service answers with the number of the connection. To `/both` it
    /// answers once two requests wait, to `/silent` never, and `/last` ends
    /// its connection.
    #[tokio::test]
    async fn requests_reuse_connections_that_did_not_fail() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/bucket", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let both = Arc::new(Barrier::new(2));
            for number in 1..=9u8 {
                let (tcp, _) = listener.accept().await.unwrap();
                let both = Arc::clone(&both);
                let service = service_fn(move |request: Request<Incoming>| {
                    let both = Arc::clone(&both);
                    async move {
                        let mut response =
                            Response::builder().header("x-number", u16::from(number));
                        match request.uri().path() {
                            "/bucket/both" => {
                                both.wait().await;
                            }
                            "/bucket/silent" => std::future::pending().await,
                            "/bucket/last" => response = response.header("connection", "close"),
                            _ => {}
                        }
                        response.body(Full::new(Bytes::from(vec![number])))
                    }
                });
                let http = http1::Builder::new();
                tokio::spawn(http.serve_connection(TokioIo::new(tcp), service));
            }
        });
        let client = OperatorClient::new(&base).unwrap();
        let get = async |path: &str, secs| {
            let target = format!("{}{path}", client.base_path());
            let deadline = after(Duration::from_secs(secs));
            let sent = client.send(Method::GET, &target, &[], Bytes::new(), 1, deadline);
            sent.await.map(|answer| {
                assert_eq!(answer.headers()["x-number"], answer.body()[0].to_string());
                answer.into_body()[0]
            })
        };
        assert_eq!((get("/a", 30).await, get("/a", 30).await), (Ok(1), Ok(1)));
        let (one, other) = tokio::join!(get("/both", 30), get("/both", 30));
        let mut both = [one.unwrap(), other.unwrap()];
        both.sort_unstable();
        assert_eq!(both, [1, 2]);
        // A failure takes the other connection with it.
        assert_eq!(get("/silent", 1).await, Err(FetchError::Deadline));
        assert_eq!(get("/a", 30).await, Ok(3));
        assert_eq!(get("/last", 30).await, Ok(3));
        assert_eq!(get("/a", 30).await, Ok(4));
    }
}
