//! A real socket: the router served by `ws_storage_http::serve` on an
//! ephemeral port of 127.0.0.1, and a raw HTTP/1.1 client that can stop,
//! stall or cut a request anywhere.

use std::net::SocketAddr;
use std::time::Duration;

use axum::Router;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::sync::oneshot;

use super::WAIT_LIMIT;

/// The router on a socket, until dropped.
pub struct Server {
    pub addr: SocketAddr,
    _stop: oneshot::Sender<()>,
}

impl Server {
    pub async fn start(router: Router, header_read_timeout: Duration) -> Self {
        let limits = super::Limits {
            header_read_timeout,
            ..super::limits()
        };
        Self::start_with(router, limits).await
    }

    /// The router on a socket, served with `limits`.
    pub async fn start_with(router: Router, limits: super::Limits) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, stopped) = oneshot::channel::<()>();
        tokio::spawn(ws_storage_http::serve(
            listener,
            router,
            limits,
            async move {
                let _ = stopped.await;
            },
        ));
        Self { addr, _stop: stop }
    }

    pub async fn connect(&self) -> Conn {
        Conn::over(TcpStream::connect(self.addr).await.unwrap())
    }

    /// A connection with a small receive buffer, for a client that reads
    /// slowly.
    pub async fn connect_small(&self) -> Conn {
        let socket = TcpSocket::new_v4().unwrap();
        socket.set_recv_buffer_size(4096).unwrap();
        Conn::over(socket.connect(self.addr).await.unwrap())
    }
}

/// One connection, over a socket or another transport.
pub struct Conn(pub Box<dyn Transport>);

/// What a [`Conn`] runs over.
pub trait Transport: AsyncRead + AsyncWrite + Unpin + Send {}

impl<T: AsyncRead + AsyncWrite + Unpin + Send> Transport for T {}

/// The head of an answer, and what came of its body.
#[derive(Debug)]
pub struct Head {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    /// Body bytes that came with the head.
    pub rest: Vec<u8>,
}

impl Head {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// The `Content-Length`, 0 without one.
    pub fn content_length(&self) -> usize {
        self.header("content-length")
            .map_or(0, |v| v.parse().unwrap())
    }
}

impl Conn {
    /// A connection over `transport`.
    pub fn over(transport: impl Transport + 'static) -> Self {
        Self(Box::new(transport))
    }

    pub async fn send(&mut self, bytes: &[u8]) {
        self.0.write_all(bytes).await.unwrap();
    }

    /// Sends bytes, and tells whether the peer still took them.
    pub async fn try_send(&mut self, bytes: &[u8]) -> bool {
        self.0.write_all(bytes).await.is_ok()
    }

    /// Closes the sending half: the server sees the request end here.
    pub async fn finish_sending(&mut self) {
        self.0.shutdown().await.unwrap();
    }

    /// Reads the head of an answer.
    pub async fn head(&mut self) -> Head {
        let mut buffer = Vec::new();
        let read = async {
            loop {
                if let Some(end) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
                    return end;
                }
                let mut chunk = [0u8; 4096];
                let n = self.0.read(&mut chunk).await.unwrap();
                assert!(n > 0, "the connection closed before an answer: {buffer:?}");
                buffer.extend_from_slice(&chunk[..n]);
            }
        };
        let end = tokio::time::timeout(WAIT_LIMIT, read)
            .await
            .expect("no answer");
        let text = String::from_utf8(buffer[..end].to_vec()).unwrap();
        let mut lines = text.split("\r\n");
        let status = lines
            .next()
            .unwrap()
            .split(' ')
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        let headers = lines
            .map(|line| {
                let (name, value) = line.split_once(':').unwrap();
                (name.to_owned(), value.trim().to_owned())
            })
            .collect();
        Head {
            status,
            headers,
            rest: buffer[end + 4..].to_vec(),
        }
    }

    /// Reads up to `n` more bytes, fewer only at the end of the stream.
    pub async fn read_up_to(&mut self, n: usize) -> Vec<u8> {
        let mut out = vec![0u8; n];
        let mut filled = 0;
        let read = async {
            while filled < n {
                match self.0.read(&mut out[filled..]).await {
                    Ok(0) | Err(_) => break,
                    Ok(k) => filled += k,
                }
            }
        };
        tokio::time::timeout(WAIT_LIMIT, read)
            .await
            .expect("the read stalled");
        out.truncate(filled);
        out
    }

    /// Reads until the server closes the connection, and returns how many
    /// bytes came.
    pub async fn read_to_close(&mut self) -> usize {
        let mut total = 0;
        let read = async {
            let mut chunk = vec![0u8; 1 << 16];
            loop {
                match self.0.read(&mut chunk).await {
                    Ok(0) | Err(_) => break,
                    Ok(k) => total += k,
                }
            }
        };
        tokio::time::timeout(WAIT_LIMIT, read)
            .await
            .expect("the server did not close the connection");
        total
    }

    /// Reads a whole answer with a `Content-Length` body.
    pub async fn answer(&mut self) -> (Head, Vec<u8>) {
        let head = self.head().await;
        let len = head.content_length();
        let mut body = head.rest.clone();
        if body.len() < len {
            let more = self.read_up_to(len - body.len()).await;
            body.extend_from_slice(&more);
        }
        (head, body)
    }
}

/// The head of an upload request for `len` bytes under `grant`.
pub fn upload_head(grant: &[u8], len: usize) -> Vec<u8> {
    format!(
        "POST /v1/uploads HTTP/1.1\r\nHost: provider\r\n{}: {}\r\n\
         Content-Type: application/octet-stream\r\nContent-Length: {len}\r\n\r\n",
        ws_protocol::http::GRANT_HEADER,
        super::grant_header(grant)
    )
    .into_bytes()
}

/// A GET request, with extra header lines.
pub fn get_head(path: &str, extra: &str) -> Vec<u8> {
    format!("GET {path} HTTP/1.1\r\nHost: provider\r\n{extra}\r\n").into_bytes()
}

/// The `code` of a problem body.
pub fn code_of(body: &[u8]) -> String {
    let problem: serde_json::Value = serde_json::from_slice(body).unwrap();
    problem["code"].as_str().unwrap().to_owned()
}
