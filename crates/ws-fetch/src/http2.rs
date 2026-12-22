//! `POST` requests over HTTP/2 to a service whose address the hub's own
//! code names, such as Apple's push service.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bytes::Bytes;
use http_body_util::Full;
use hyper::Request;
use hyper::client::conn::http2::{Builder, SendRequest};
use hyper::header::{self, HeaderValue};
use hyper_util::rt::{TokioExecutor, TokioIo};
use rustls::RootCertStore;
use tokio::sync::Mutex;
use tokio::time::Instant;
use tokio_rustls::TlsConnector;

use crate::HubClient;
use crate::request::{
    Answer, FetchError, MAX_RESPONSE_HEAD, read_answer, system_roots, tls_config, within,
};

/// A connection, and whether a request on it failed. A connection that died
/// silently looks open until the system gives it up.
type Opened = (SendRequest<Full<Bytes>>, Arc<AtomicBool>);

/// A client that sends every request on one connection, which it opens for
/// the first and again after it broke. Apple asks for that.
///
/// It takes TLS 1.2 too, because Apple states no more than "TLS 1.2 or
/// later". Like [`HubClient`] it connects to whatever address the name has,
/// so its base must never come from a request.
pub struct Http2Client {
    base: String,
    roots: Arc<dyn Fn() -> Result<RootCertStore, FetchError> + Send + Sync>,
    connection: Mutex<Option<Opened>>,
}

impl Http2Client {
    /// A client for the service at `base`, in the syntax of
    /// [`HubClient::new`]. It reads and opens nothing before the first
    /// request, which fails with [`FetchError::HubAddress`] for a bad base.
    pub fn new(base: &str) -> Self {
        Self {
            base: base.to_owned(),
            roots: Arc::new(system_roots),
            connection: Mutex::new(None),
        }
    }

    /// Sends a `POST` of `body` to `path` and reads at most `max_body` bytes
    /// of the answer. A redirect is an answer like any other.
    ///
    /// # Errors
    ///
    /// The [`FetchError`] of the step that failed or of the limit the answer
    /// breaks.
    pub async fn post(
        &self,
        path: &str,
        headers: &[(&str, &str)],
        body: Bytes,
        max_body: usize,
        deadline: Instant,
    ) -> Result<Answer, FetchError> {
        let size = u64::try_from(body.len()).map_err(|_| FetchError::InvalidRequest)?;
        let mut request = Request::post(format!("{}{path}", self.base))
            .header(header::ACCEPT_ENCODING, "identity");
        for (name, value) in headers {
            let mut value = HeaderValue::from_str(value).map_err(|_| FetchError::InvalidRequest)?;
            // Sent as a literal that no table keeps, as Apple asks, and left
            // out of what the HTTP stack may log.
            value.set_sensitive(name.eq_ignore_ascii_case("authorization"));
            request = request.header(*name, value);
        }
        let request = request
            .body(Full::new(body))
            .map_err(|_| FetchError::InvalidRequest)?;
        let (mut sender, failed) = self.opened(deadline).await?;
        let sent = sender.send_request(request);
        let answer = read_answer(sent, size, max_body, deadline).await;
        let answered = matches!(
            answer,
            Ok(_) | Err(FetchError::Encoded(_) | FetchError::TooLarge(_))
        );
        if !answered {
            // The next request opens another, unless one did already.
            failed.store(true, Ordering::Relaxed);
        }
        answer
    }

    /// The open connection, or a new one, which one caller opens while the
    /// others wait.
    async fn opened(&self, deadline: Instant) -> Result<Opened, FetchError> {
        let lock = self.connection.lock();
        let mut kept = within(lock, deadline, deadline, FetchError::Deadline).await?;
        if let Some((sender, failed)) = &*kept
            && !(sender.is_closed() || failed.load(Ordering::Relaxed))
        {
            return Ok((sender.clone(), Arc::clone(failed)));
        }
        let (base, roots) = (self.base.clone(), Arc::clone(&self.roots));
        // It reads the system's certificate roots from disk.
        let client = tokio::task::spawn_blocking(move || {
            HubClient::with_tls(&base, || {
                let versions = [&rustls::version::TLS13, &rustls::version::TLS12];
                let mut config = tls_config(roots()?, &versions)?;
                config.alpn_protocols = vec![b"h2".to_vec()];
                Ok(TlsConnector::from(Arc::new(config)))
            })
        })
        .await
        .map_err(|_| FetchError::TlsSetup)??;
        let stream = client.connect(deadline).await?;
        let opened = Builder::new(TokioExecutor::new())
            // Until a service states its limit. Apple's is one request at a
            // time before it accepted the first.
            .initial_max_send_streams(1)
            .max_header_list_size(u32::try_from(MAX_RESPONSE_HEAD).unwrap_or(u32::MAX))
            .handshake(TokioIo::new(stream));
        let (sender, connection) = within(opened, deadline, deadline, FetchError::Deadline)
            .await?
            .map_err(|_| FetchError::Unavailable)?;
        // It ends with its last sender, or when the service closes it.
        tokio::spawn(connection);
        let opened = (sender, Arc::default());
        *kept = Some(opened.clone());
        Ok(opened)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use hyper::body::Incoming;
    use hyper::service::service_fn;
    use rustls::pki_types::PrivateKeyDer;

    use super::*;
    use crate::request::after;

    /// The service speaks what Apple promises and no more: HTTP/2 under
    /// TLS 1.2. It answers with the number of the connection, and never to
    /// `/silent`.
    #[tokio::test]
    async fn requests_share_a_connection_until_it_fails() {
        let issued = rcgen::generate_simple_self_signed(["127.0.0.1".to_owned()]).unwrap();
        let key = PrivateKeyDer::try_from(issued.signing_key.serialize_der()).unwrap();
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let mut server = rustls::ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS12])
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![issued.cert.der().clone()], key)
            .unwrap();
        server.alpn_protocols = vec![b"h2".to_vec()];
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("https://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server));
            for number in 1..=9u8 {
                let (tcp, _) = listener.accept().await.unwrap();
                let stream = TokioIo::new(acceptor.accept(tcp).await.unwrap());
                let service = service_fn(move |request: Request<Incoming>| async move {
                    if request.uri().path() == "/silent" {
                        std::future::pending::<()>().await;
                    }
                    let body = Full::new(Bytes::from(vec![number]));
                    Ok::<_, std::convert::Infallible>(hyper::Response::new(body))
                });
                let http = hyper::server::conn::http2::Builder::new(TokioExecutor::new());
                tokio::spawn(async move { http.serve_connection(stream, service).await });
            }
        });
        let mut client = Http2Client::new(&base);
        client.roots = Arc::new(move || {
            let mut roots = RootCertStore::empty();
            roots.add(issued.cert.der().clone()).unwrap();
            Ok(roots)
        });
        let post = async |path, secs| {
            let deadline = after(Duration::from_secs(secs));
            let answer = client.post(path, &[], Bytes::from_static(b"hi"), 8, deadline);
            answer.await.map(|answer| answer.body.to_vec())
        };
        let both = tokio::join!(post("/a", 30), post("/b", 30));
        assert_eq!(both, (Ok(vec![1]), Ok(vec![1])));
        // The second failure comes when the new connection is in use.
        let (late, ()) = tokio::join!(post("/silent", 2), async {
            assert_eq!(post("/silent", 1).await, Err(FetchError::Deadline));
            assert_eq!(post("/a", 30).await, Ok(vec![2]));
        });
        assert_eq!(late, Err(FetchError::Deadline));
        assert_eq!(post("/a", 30).await, Ok(vec![2]));
    }
}
