//! The way from a storage node to its hub.
//!
//! The node's operator names the hub, so the rules against strangers'
//! addresses do not apply: any port, any address, and plain HTTP to the
//! machine itself. The limits on time and size do.

use std::net::{IpAddr, SocketAddr};

use bytes::Bytes;
use http_body_util::Full;
use hyper::{Method, Request, Uri, header};
use tokio::time::Instant;
use tokio_rustls::TlsConnector;

use crate::request::{
    Answer, CONNECT_TIMEOUT, Connection, FetchError, System, after, build_tls_connector,
    connect_first, handshake, send_over, service_request, within,
};

/// A client for the hub that the operator of this process named, or for a
/// service whose address the code names, such as Google's. It is no
/// substitute for [`Fetcher`](crate::Fetcher): it connects to whatever
/// address the hub's name has, so its base must never come from a request.
pub struct HubClient {
    /// `None` for plain HTTP to a loopback address.
    tls: Option<TlsConnector>,
    host: String,
    port: u16,
    /// The host and port as the base states them.
    pub(crate) authority: String,
    /// The path of the base, without a slash at the end.
    pub(crate) path: String,
}

impl HubClient {
    /// A client for the hub at `base`: an `https://` URL, or an `http://`
    /// URL whose host is a loopback address, for a hub or a proxy on the
    /// same machine. The syntax is [`ws_protocol::check_base_url`].
    ///
    /// # Errors
    ///
    /// [`FetchError::HubAddress`] for any other base,
    /// [`FetchError::NoRoots`] and [`FetchError::TlsSetup`] as for
    /// [`Fetcher::new`](crate::Fetcher::new).
    pub fn new(base: &str) -> Result<Self, FetchError> {
        Self::with_tls(base, build_tls_connector)
    }

    pub(crate) fn with_tls(
        base: &str,
        tls: impl FnOnce() -> Result<TlsConnector, FetchError>,
    ) -> Result<Self, FetchError> {
        ws_protocol::check_base_url(base.as_bytes()).map_err(|_| FetchError::HubAddress)?;
        let uri: Uri = base.parse().map_err(|_| FetchError::HubAddress)?;
        let authority = uri.authority().ok_or(FetchError::HubAddress)?;
        let host = authority.host().trim_matches(['[', ']']);
        let (tls, default_port) = if uri.scheme_str() == Some("https") {
            (Some(tls()?), 443)
        } else if host.parse().is_ok_and(|ip: IpAddr| ip.is_loopback()) {
            (None, 80)
        } else {
            return Err(FetchError::HubAddress);
        };
        Ok(Self {
            tls,
            host: host.to_owned(),
            port: authority.port_u16().unwrap_or(default_port),
            authority: authority.as_str().to_owned(),
            path: uri.path().trim_end_matches('/').to_owned(),
        })
    }

    /// Sends a `GET` for `path`, with its query, under the base on a
    /// connection of its own and reads at most `max_body` bytes of the
    /// answer. A redirect is an answer like any other. No cache on the way
    /// may answer without asking the hub.
    ///
    /// # Errors
    ///
    /// The [`FetchError`] of the step that failed or of the limit the
    /// answer breaks.
    pub async fn get(
        &self,
        path: &str,
        max_body: usize,
        deadline: Instant,
    ) -> Result<Answer, FetchError> {
        let request = Request::get(format!("{}{path}", self.path))
            .header(header::HOST, &self.authority)
            .header(header::ACCEPT_ENCODING, "identity")
            .header(header::CACHE_CONTROL, "no-cache")
            .header(header::CONNECTION, "close")
            .body(Full::new(Bytes::new()))
            .map_err(|_| FetchError::InvalidRequest)?;
        let stream = self.connect(deadline).await?;
        send_over(stream, request, max_body, deadline).await
    }

    /// Sends a `POST` of `body` to `path` under the base, as
    /// [`get`](Self::get) sends its request.
    ///
    /// # Errors
    ///
    /// As [`get`](Self::get).
    pub async fn post(
        &self,
        path: &str,
        headers: &[(&str, &str)],
        body: Bytes,
        max_body: usize,
        deadline: Instant,
    ) -> Result<Answer, FetchError> {
        self.send(Method::POST, path, headers, body, max_body, deadline)
            .await
    }

    /// Sends a request of any method with `headers`, as [`get`](Self::get)
    /// sends its own.
    ///
    /// # Errors
    ///
    /// As [`get`](Self::get).
    pub async fn send(
        &self,
        method: Method,
        path: &str,
        headers: &[(&str, &str)],
        body: Bytes,
        max_body: usize,
        deadline: Instant,
    ) -> Result<Answer, FetchError> {
        let request = service_request(method, format!("{}{path}", self.path), headers)?
            .header(header::HOST, &self.authority)
            .header(header::CONNECTION, "close")
            .body(Full::new(body))
            .map_err(|_| FetchError::InvalidRequest)?;
        let stream = self.connect(deadline).await?;
        send_over(stream, request, max_body, deadline).await
    }

    /// A connection to the hub, under TLS unless the base is plain HTTP.
    pub(crate) async fn connect(
        &self,
        deadline: Instant,
    ) -> Result<Box<dyn Connection>, FetchError> {
        let end = after(CONNECT_TIMEOUT);
        let found = tokio::net::lookup_host((self.host.as_str(), self.port));
        let addrs: Vec<SocketAddr> = within(found, end, deadline, FetchError::ConnectTimeout)
            .await?
            .map_err(|_| FetchError::NameNotResolved)?
            .collect();
        let tcp = connect_first(&System, &addrs, end.min(deadline), deadline).await?;
        Ok(match &self.tls {
            None => tcp,
            Some(tls) => Box::new(handshake(tls, &self.host, tcp, end, deadline).await?),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    #[test]
    fn a_hub_is_reached_over_https_or_on_this_machine() {
        for (base, port, tls, path) in [
            ("https://hub.example.org", 443, true, ""),
            ("https://hub.example.org:8443/api", 8443, true, "/api"),
            ("https://192.0.2.7", 443, true, ""),
            ("http://127.0.0.1:8080", 8080, false, ""),
            ("http://[::1]", 80, false, ""),
        ] {
            let hub = HubClient::new(base).unwrap_or_else(|e| panic!("{base}: {e}"));
            let got = (hub.port, hub.tls.is_some(), hub.path.as_str());
            assert_eq!(got, (port, tls, path), "{base}");
        }
        for base in [
            "http://hub.example.org",
            "http://192.0.2.7",
            "http://localhost:8080",
            "hub.example.org",
            "https://hub.example.org?x=1",
            "https://user@hub.example.org",
        ] {
            let refused = HubClient::new(base).err();
            assert_eq!(refused, Some(FetchError::HubAddress), "{base}");
        }
    }

    /// Only a certificate for the hub's name from a root the client trusts
    /// gets a request.
    #[tokio::test]
    async fn an_https_hub_answers_only_under_its_certificate() {
        let issued = rcgen::generate_simple_self_signed(["127.0.0.1".to_owned()]).unwrap();
        let key = rustls::pki_types::PrivateKeyDer::try_from(issued.signing_key.serialize_der());
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let server = rustls::ServerConfig::builder_with_provider(Arc::clone(&provider))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![issued.cert.der().clone()], key.unwrap())
            .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("https://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server));
            loop {
                let (tcp, _) = listener.accept().await.unwrap();
                let Ok(mut stream) = acceptor.accept(tcp).await else {
                    continue;
                };
                let mut asked = Vec::new();
                while !asked.ends_with(b"\r\n\r\n") {
                    asked.push(stream.read_u8().await.unwrap());
                }
                let answer = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
                stream.write_all(answer).await.unwrap();
            }
        });

        let trusting = || {
            let mut roots = rustls::RootCertStore::empty();
            roots.add(issued.cert.der().clone()).unwrap();
            let config = rustls::ClientConfig::builder_with_provider(provider)
                .with_protocol_versions(&[&rustls::version::TLS13])
                .unwrap()
                .with_root_certificates(roots)
                .with_no_client_auth();
            Ok(TlsConnector::from(Arc::new(config)))
        };
        let deadline = after(Duration::from_secs(30));
        let known = HubClient::with_tls(&base, trusting).unwrap();
        let answer = known.get("/x", 8, deadline).await.unwrap();
        assert_eq!((answer.status, &answer.body[..]), (200, &b"ok"[..]));
        let stranger = HubClient::new(&base).unwrap();
        let refused = stranger.get("/x", 8, deadline).await.unwrap_err();
        assert_eq!(refused, FetchError::Tls);
    }
}
