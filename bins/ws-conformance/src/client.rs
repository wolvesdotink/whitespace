//! A minimal HTTP/1.1 client for the conformance suite: one TCP
//! connection per request, no TLS, no redirect following. Repeated
//! header lines are joined with `, ` as RFC 9110 section 5.3 allows.

use std::collections::HashMap;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper::{Method, Request, StatusCode, Uri, header};
use hyper_util::rt::TokioIo;
use tokio::net::TcpStream;

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// One answer, read whole.
#[derive(Debug, Clone)]
pub(crate) struct Response {
    pub(crate) status: StatusCode,
    pub(crate) headers: HashMap<String, String>,
    pub(crate) body: Vec<u8>,
}

impl Response {
    /// The value of `header`, case-insensitive.
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }
}

/// The base URL of a provider, split for request building.
pub(crate) struct Client {
    authority: String,
    prefix: String,
}

const TIMEOUT: Duration = Duration::from_secs(30);
const BODY_LIMIT: usize = 1024 * 1024;

impl Client {
    pub(crate) fn new(base_url: &str) -> Result<Self, String> {
        ws_protocol::check_base_url(base_url.as_bytes())
            .map_err(|e| format!("bad base URL: {e}"))?;
        if base_url.starts_with("https://") {
            return Err(
                "the suite speaks plain HTTP only, for a provider under test \
                 on a local address or behind a tunnel"
                    .into(),
            );
        }
        let uri: Uri = base_url.parse().map_err(|e| format!("{e}"))?;
        let authority = uri.authority().ok_or("no authority in URL")?;
        let authority = if authority.port().is_some() {
            authority.as_str().to_owned()
        } else {
            format!("{}:80", authority.host())
        };
        let prefix = uri.path().trim_end_matches('/').to_owned();
        Ok(Self { authority, prefix })
    }

    pub(crate) async fn get(&self, path: &str) -> Result<Response, String> {
        self.request(Method::GET, path, None, &[]).await
    }

    pub(crate) async fn head(&self, path: &str) -> Result<Response, String> {
        self.request(Method::HEAD, path, None, &[]).await
    }

    pub(crate) async fn post(
        &self,
        path: &str,
        body: Vec<u8>,
        headers: &[(&str, &str)],
    ) -> Result<Response, String> {
        self.request(Method::POST, path, Some(body), headers).await
    }

    pub(crate) async fn get_with(
        &self,
        path: &str,
        headers: &[(&str, &str)],
    ) -> Result<Response, String> {
        self.request(Method::GET, path, None, headers).await
    }

    /// The preflight a browser sends before `method` with `headers`.
    pub(crate) async fn preflight(
        &self,
        path: &str,
        method: &str,
        headers: &str,
    ) -> Result<Response, String> {
        let headers = [
            ("Access-Control-Request-Method", method),
            ("Access-Control-Request-Headers", headers),
            ("Origin", "https://example.com"),
        ];
        self.request(Method::OPTIONS, path, None, &headers).await
    }

    pub(crate) async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
        extra_headers: &[(&str, &str)],
    ) -> Result<Response, String> {
        let full_path = format!("{}{path}", self.prefix);
        let stream = tokio::time::timeout(TIMEOUT, TcpStream::connect(&self.authority))
            .await
            .map_err(|_| "connect timed out".to_owned())?
            .map_err(|e| format!("connect failed: {e}"))?;
        let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|e| format!("handshake failed: {e}"))?;
        let _driver = AbortOnDrop(tokio::spawn(async { drop(connection.await) }));

        let mut builder = Request::builder()
            .method(&method)
            .uri(&full_path)
            .header(header::HOST, self.authority.as_str());

        for &(name, value) in extra_headers {
            builder = builder.header(name, value);
        }

        let body_bytes = body.unwrap_or_default();
        if !body_bytes.is_empty() {
            builder = builder.header(header::CONTENT_LENGTH, body_bytes.len());
        }
        let request = builder
            .body(Full::new(Bytes::from(body_bytes)))
            .map_err(|e| format!("request build: {e}"))?;
        let response = tokio::time::timeout(TIMEOUT, sender.send_request(request))
            .await
            .map_err(|_| "request timed out".to_owned())?
            .map_err(|e| format!("request failed: {e}"))?;

        let status = response.status();
        let mut headers = HashMap::new();
        for (name, value) in response.headers() {
            let key = name.as_str().to_ascii_lowercase();
            let val = value.to_str().unwrap_or("");
            headers
                .entry(key)
                .and_modify(|existing: &mut String| {
                    existing.push_str(", ");
                    existing.push_str(val);
                })
                .or_insert_with(|| val.to_owned());
        }
        let body_bytes = tokio::time::timeout(
            TIMEOUT,
            Limited::new(response.into_body(), BODY_LIMIT).collect(),
        )
        .await
        .map_err(|_| "body timed out".to_owned())?
        .map_err(|e| format!("body read failed: {e}"))?
        .to_bytes()
        .to_vec();

        Ok(Response {
            status,
            headers,
            body: body_bytes,
        })
    }
}
