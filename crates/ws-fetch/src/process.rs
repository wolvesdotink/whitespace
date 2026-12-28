//! A fetch in a process of its own, which the system keeps off the hub's
//! private network, and the way to ask it for one.
//!
//! One connection carries one fetch, or one question for a TXT record: the
//! request, then the answer. Each is
//! a head in JSON and a body, with the length of each before it as four
//! bytes, big-endian. The body of a request goes through as it comes. Both sides come from one release, so the form has no
//! version.

use std::io::{ErrorKind, Result as IoResult};
use std::path::{Path, PathBuf};
use std::time::Duration;

use bytes::Bytes;
use hyper::Request;
use hyper::header::HeaderValue;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::sync::mpsc::{self, Sender};
use tokio::time::{Instant, timeout_at};

use crate::address::{CheckedAddress, check_address};
use crate::pieces::Pieces;
use crate::request::{Answer, Direct, FetchError, after};

/// The longest head. A request's holds a path and a grant, an answer's a
/// media type out of at most 16 KiB.
const MAX_HEAD: usize = 64 * 1024;

/// The most bytes of a request's body that the process reads at once.
const PIECE: usize = 64 * 1024;

/// How long the asking side waits past the deadline it sent, so that a fetch
/// that ran out of time says so itself. `RuntimeMaxSec` in
/// `deploy/files/ws-fetch@.service` stays above the two.
const GRACE: Duration = Duration::from_secs(2);

/// Which process makes the connections of a [`Fetcher`](crate::Fetcher).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Egress {
    /// The caller's own, with whatever the caller can reach.
    #[default]
    Own,
    /// A process that runs [`serve`] for each connection to the Unix socket
    /// at this path.
    Process(PathBuf),
}

/// What one connection asks for.
#[derive(Serialize, Deserialize)]
enum Asked {
    Fetch(Fetch),
    /// Whether `value` is a TXT record of `name`. Answered with a `bool`.
    Txt {
        name: String,
        value: String,
        time_ms: u64,
    },
}

/// A request as the caller's [`Fetcher`](crate::Fetcher) built it. Its body
/// follows.
#[derive(Serialize, Deserialize)]
struct Fetch {
    name: String,
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    max_body: usize,
    time_ms: u64,
}

/// An [`Answer`] whose body follows.
#[derive(Serialize, Deserialize)]
struct Head {
    status: u16,
    content_type: Option<String>,
    retry_after_secs: Option<u64>,
}

async fn write_part(to: &mut (impl AsyncWrite + Unpin), part: &[u8]) -> IoResult<()> {
    let len = u32::try_from(part.len()).map_err(|_| ErrorKind::InvalidData)?;
    to.write_u32(len).await?;
    to.write_all(part).await
}

/// Writes what the process is asked for, with the body as its pieces come.
async fn write_request(
    to: &mut (impl AsyncWrite + Unpin),
    asked: &Asked,
    mut body: Pieces,
) -> Result<(), FetchError> {
    let gone = |_| FetchError::NoProcess;
    let asked = serde_json::to_vec(asked).map_err(|_| FetchError::InvalidRequest)?;
    let size = u32::try_from(body.left()).map_err(|_| FetchError::InvalidRequest)?;
    write_part(to, &asked).await.map_err(gone)?;
    to.write_u32(size).await.map_err(gone)?;
    while let Some(piece) = body.next().await? {
        to.write_all(&piece).await.map_err(gone)?;
    }
    Ok(())
}

async fn read<T: DeserializeOwned>(
    stream: &mut (impl AsyncRead + Unpin),
    max_body: usize,
) -> IoResult<(T, Bytes)> {
    let head = read_part(stream, MAX_HEAD).await?;
    let body = read_part(stream, max_body).await?;
    Ok((serde_json::from_slice(&head)?, body.into()))
}

/// The buffer grows with the bytes that arrive, not with the stated length.
async fn read_part(stream: &mut (impl AsyncRead + Unpin), max: usize) -> IoResult<Vec<u8>> {
    let len = stream.read_u32().await?;
    if usize::try_from(len).map_or(true, |len| len > max) {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut part = Vec::new();
    let read = stream.take(len.into()).read_to_end(&mut part).await?;
    if usize::try_from(len) != Ok(read) {
        return Err(ErrorKind::UnexpectedEof.into());
    }
    Ok(part)
}

fn left_ms(deadline: Instant) -> u64 {
    let left = deadline.saturating_duration_since(Instant::now());
    u64::try_from(left.as_millis()).unwrap_or(u64::MAX)
}

/// Sends the process at `socket` what it is asked for and reads its answer.
async fn exchange<T: DeserializeOwned>(
    socket: &Path,
    asked: &Asked,
    body: Pieces,
    max_body: usize,
    deadline: Instant,
) -> Result<(T, Bytes), FetchError> {
    let exchange = async {
        let stream = UnixStream::connect(socket).await;
        let mut stream = stream.map_err(|_| FetchError::NoProcess)?;
        let (mut from, mut to) = stream.split();
        let mut answer = std::pin::pin!(read::<Result<T, FetchError>>(&mut from, max_body));
        let answer = tokio::select! {
            biased;
            // A node may answer before it took the whole body.
            answer = &mut answer => answer,
            sent = write_request(&mut to, asked, body) => match sent {
                // A process that ended may have answered first.
                Ok(()) | Err(FetchError::NoProcess) => answer.await,
                Err(error) => return Err(error),
            },
        };
        answer.map_err(|_| FetchError::NoProcess)
    };
    let end = deadline.checked_add(GRACE).unwrap_or(deadline);
    let (head, body) = timeout_at(end, exchange)
        .await
        .map_err(|_| FetchError::NoProcess)??;
    Ok((head?, body))
}

/// Has the process at `socket` ask whether `value` is a TXT record of `name`.
pub(crate) async fn ask_txt(
    socket: &Path,
    name: String,
    value: &str,
    deadline: Instant,
) -> Result<bool, FetchError> {
    let asked = Asked::Txt {
        name,
        value: value.to_owned(),
        time_ms: left_ms(deadline),
    };
    let nothing = Pieces::whole(Bytes::new())?;
    let (found, _) = exchange(socket, &asked, nothing, 0, deadline).await?;
    Ok(found)
}

/// Has the process at `socket` send `request` to `address`.
pub(crate) async fn ask(
    socket: &Path,
    address: &CheckedAddress,
    request: Request<Pieces>,
    max_body: usize,
    deadline: Instant,
) -> Result<Answer, FetchError> {
    let (parts, body) = request.into_parts();
    let headers = parts.headers.iter().map(|(name, value)| {
        let value = value.to_str().map_err(|_| FetchError::InvalidRequest)?;
        Ok((name.to_string(), value.to_owned()))
    });
    let asked = Asked::Fetch(Fetch {
        name: address.name().to_owned(),
        method: parts.method.to_string(),
        target: parts.uri.to_string(),
        headers: headers.collect::<Result<_, FetchError>>()?,
        max_body,
        time_ms: left_ms(deadline),
    });
    let (head, body) = exchange::<Head>(socket, &asked, body, max_body, deadline).await?;
    Ok(Answer {
        status: head.status,
        content_type: head
            .content_type
            .and_then(|value| HeaderValue::try_from(value).ok()),
        retry_after: head.retry_after_secs.map(Duration::from_secs),
        body,
    })
}

/// Does the one thing that `stream` asks for and answers it, under every
/// rule of the [`Fetcher`](crate::Fetcher) but the slots, which the asking
/// side holds. It gives up when that side goes.
///
/// # Errors
///
/// If `stream` breaks or carries no request.
pub async fn serve(stream: UnixStream) -> IoResult<()> {
    serve_with(stream, Direct::new).await
}

pub(crate) async fn serve_with(
    mut stream: UnixStream,
    direct: impl FnOnce() -> Result<Direct, FetchError>,
) -> IoResult<()> {
    let (mut from, mut to) = stream.split();
    let asked = serde_json::from_slice(&read_part(&mut from, MAX_HEAD).await?)?;
    let size = from.read_u32().await?;
    let (pieces, body) = mpsc::channel(1);
    let body = Pieces::new(size.into(), body);
    let (head, body) = tokio::select! {
        answer = answer(direct, asked, body) => answer?,
        () = pass_on(&mut from, size, pieces) => return Ok(()),
    };
    write_part(&mut to, &head).await?;
    write_part(&mut to, &body).await
}

/// Passes the `left` bytes of a request's body on as they come. Ends when the
/// asking side goes: it sends nothing after its request.
async fn pass_on(from: &mut (impl AsyncRead + Unpin), mut left: u32, pieces: Sender<Bytes>) {
    while left > 0 {
        let most = usize::try_from(left).map_or(PIECE, |left| left.min(PIECE));
        let mut piece = vec![0; most];
        let read = from.read(&mut piece).await.unwrap_or(0);
        let len = u32::try_from(read).unwrap_or(0);
        if len == 0 {
            return;
        }
        piece.truncate(read);
        left = left.saturating_sub(len);
        if pieces.send(piece.into()).await.is_err() {
            // The answer is there, or about to be.
            return std::future::pending().await;
        }
    }
    let _ = from.read_u8().await;
}

/// The head and the body of the answer.
async fn answer(
    direct: impl FnOnce() -> Result<Direct, FetchError>,
    asked: Asked,
    body: Pieces,
) -> IoResult<(Vec<u8>, Bytes)> {
    let asked = match asked {
        Asked::Fetch(asked) => asked,
        Asked::Txt {
            name,
            value,
            time_ms,
        } => {
            let deadline = after(Duration::from_millis(time_ms));
            let found = match direct() {
                Ok(direct) => direct.has_txt(&name, &value, deadline).await,
                Err(error) => Err(error),
            };
            return Ok((serde_json::to_vec(&found)?, Bytes::new()));
        }
    };
    let (head, body) = match fetch(direct, asked, body).await {
        Ok(answer) => (
            Ok(Head {
                status: answer.status,
                content_type: answer
                    .content_type
                    .and_then(|value| Some(value.to_str().ok()?.to_owned())),
                retry_after_secs: answer.retry_after.map(|time| time.as_secs()),
            }),
            answer.body,
        ),
        Err(error) => (Err(error), Bytes::new()),
    };
    Ok((serde_json::to_vec(&head)?, body))
}

async fn fetch(
    direct: impl FnOnce() -> Result<Direct, FetchError>,
    asked: Fetch,
    body: Pieces,
) -> Result<Answer, FetchError> {
    let deadline = after(Duration::from_millis(asked.time_ms));
    let address = check_address(&format!("https://{}", asked.name))
        .map_err(|_| FetchError::InvalidRequest)?;
    let mut request = Request::builder()
        .method(asked.method.as_str())
        .uri(asked.target);
    for (name, value) in asked.headers {
        request = request.header(name, value);
    }
    let request = request.body(body).map_err(|_| FetchError::InvalidRequest)?;
    direct()?
        .send(&address, request, asked.max_body, deadline)
        .await
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, SocketAddr};

    use super::*;
    use crate::request::{Connection, IoFuture, Network, build_tls_connector};

    /// A network that never answers.
    struct Silent;

    impl Network for Silent {
        fn resolve<'a>(&'a self, _name: &'a str) -> IoFuture<'a, Vec<IpAddr>> {
            Box::pin(std::future::pending())
        }

        fn connect(&self, _addr: SocketAddr) -> IoFuture<'_, Box<dyn Connection>> {
            Box::pin(std::future::pending())
        }
    }

    /// What a process on [`Silent`] ends with after the hub sent `head`, a
    /// request without a body, and went.
    async fn ends(len: usize, head: &[u8]) -> Result<(), ErrorKind> {
        let (mut hub, process) = UnixStream::pair().unwrap();
        let process = tokio::spawn(serve_with(process, || {
            Ok(Direct::on(Box::new(Silent), build_tls_connector()?))
        }));
        hub.write_u32(len.try_into().unwrap()).await.unwrap();
        hub.write_all(head).await.unwrap();
        hub.write_u32(0).await.unwrap();
        drop(hub);
        process.await.unwrap().map_err(|error| error.kind())
    }

    /// One that somebody took over, or that systemd cannot start: the node or
    /// the website is not to blame.
    #[tokio::test(start_paused = true)]
    async fn a_process_that_says_nothing_is_the_fault_of_the_hub() {
        let socket = std::env::temp_dir().join(format!("ws-fetch-{}", std::process::id()));
        let _process = tokio::net::UnixListener::bind(&socket).unwrap();
        let address = check_address("https://node.example.com").unwrap();
        let request = Request::new(Pieces::whole(Bytes::new()).unwrap());
        let asked = ask(
            &socket,
            &address,
            request,
            0,
            after(Duration::from_secs(20)),
        );
        let asked = asked.await;
        std::fs::remove_file(socket).unwrap();
        assert_eq!(asked.err(), Some(FetchError::NoProcess));
    }

    #[tokio::test]
    async fn a_process_ends_with_the_hub_and_takes_no_oversized_request() {
        let head = br#"{"Fetch":{"name":"node.example.com","method":"GET","target":"/",
            "headers":[],"max_body":0,"time_ms":60000}}"#;
        assert_eq!(ends(head.len(), head).await, Ok(()));
        let long = ends(MAX_HEAD + 1, head).await;
        assert_eq!(long, Err(ErrorKind::InvalidData));
    }
}
