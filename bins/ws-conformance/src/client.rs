//! A minimal HTTP/1.1 client for the conformance suite: one TCP
//! connection per request, no TLS, no redirect following.

use std::collections::HashMap;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode, Uri, header};
use hyper_util::rt::TokioIo;
use tokio::net::TcpStream;

/// One answer, read whole.
#[derive(Debug)]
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

    /// The `code` member of a problem+json body.
    pub(crate) fn code(&self) -> Option<String> {
        let v: serde_json::Value = serde_json::from_slice(&self.body).ok()?;
        v.get("code")?.as_str().map(String::from)
    }
}

/// The base URL of a provider, split for request building.
pub(crate) struct Client {
    authority: String,
    prefix: String,
}

const TIMEOUT: Duration = Duration::from_secs(30);

impl Client {
    pub(crate) fn new(base_url: &str) -> Self {
        let uri: Uri = base_url.parse().expect("valid base URL");
        let authority = uri.authority().expect("base URL has authority");
        let authority = if authority.port().is_some() {
            authority.as_str().to_owned()
        } else {
            let port = if uri.scheme_str() == Some("https") {
                443
            } else {
                80
            };
            format!("{}:{port}", authority.host())
        };
        let prefix = uri.path().trim_end_matches('/').to_owned();
        Self { authority, prefix }
    }

    /// GET `path` (appended to the base URL prefix).
    pub(crate) async fn get(&self, path: &str) -> Response {
        self.request(Method::GET, path, None, &[]).await
    }

    /// HEAD `path`.
    pub(crate) async fn head(&self, path: &str) -> Response {
        self.request(Method::HEAD, path, None, &[]).await
    }

    /// POST `path` with `body` and extra headers.
    pub(crate) async fn post(
        &self,
        path: &str,
        body: Vec<u8>,
        headers: &[(&str, &str)],
    ) -> Response {
        self.request(Method::POST, path, Some(body), headers).await
    }

    /// GET `path` with extra headers.
    pub(crate) async fn get_with(&self, path: &str, headers: &[(&str, &str)]) -> Response {
        self.request(Method::GET, path, None, headers).await
    }

    /// OPTIONS `path` with extra headers.
    pub(crate) async fn options(&self, path: &str, headers: &[(&str, &str)]) -> Response {
        self.request(Method::OPTIONS, path, None, headers).await
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
        extra_headers: &[(&str, &str)],
    ) -> Response {
        let full_path = format!("{}{path}", self.prefix);
        let stream = tokio::time::timeout(TIMEOUT, TcpStream::connect(&self.authority))
            .await
            .expect("connect timed out")
            .expect("connect failed");
        let (mut sender, connection) =
            hyper::client::conn::http1::handshake(TokioIo::new(stream))
                .await
                .expect("handshake failed");
        let driver = tokio::spawn(connection);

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
            .expect("request build");
        let response = tokio::time::timeout(TIMEOUT, sender.send_request(request))
            .await
            .expect("request timed out")
            .expect("request failed");

        let status = response.status();
        let mut headers = HashMap::new();
        for (name, value) in response.headers() {
            headers
                .entry(name.as_str().to_ascii_lowercase())
                .or_insert_with(|| value.to_str().unwrap_or("").to_owned());
        }
        let body_bytes = tokio::time::timeout(
            TIMEOUT,
            response.into_body().collect(),
        )
        .await
        .expect("body timed out")
        .expect("body read failed")
        .to_bytes()
        .to_vec();

        driver.abort();

        Response {
            status,
            headers,
            body: body_bytes,
        }
    }
}
