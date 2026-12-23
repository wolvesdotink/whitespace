//! The hub's side: one connection for each job, with its limits.

use std::io::{self, Read, Write};
use std::net::Ipv4Addr;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use bytes::buf::Reader;
use bytes::{Buf, Bytes};
use futures_util::{FutureExt, Stream, StreamExt, TryStreamExt, stream};
use http_body_util::{BodyExt, StreamBody};
use hyper::body::{Frame as Piece, Incoming};
use hyper::{Request, StatusCode, Uri, header};
use hyper_util::rt::TokioIo;
use tokio::net::TcpStream;
use tokio::sync::oneshot;
use tokio::time::timeout;

use crate::wire::{Asked, Frame, Job, PATH};

/// Room for the boxes of a rendition before its samples, as much as
/// `ws-video` reads of them.
const MAX_HEAD_BYTES: u64 = 4 * 1024 * 1024;

/// The seconds of its highest rate a rendition may have beyond its length:
/// the buffer of the encoder. A part of a second counts as a whole one.
const BUFFER_SECS: u64 = 2;

/// Why there are no renditions.
#[derive(Debug, thiserror::Error)]
pub enum Failure {
    /// No server took the job, so nothing was tried: they are busy, away, or
    /// of another version. The video waits.
    #[error("no server took the job:{0}")]
    NoServer(String),
    /// A server took the job and did not do it. This counts as a try.
    #[error("the conversion failed: {0}")]
    Failed(&'static str),
    /// The caller's own part failed: the original did not come, or a file
    /// could not be written. No server is to blame.
    #[error("the hub could not read the original or write a rendition: {0}")]
    Own(String),
}

/// An address no job can go to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("is not http://host:port and nothing more; jobs cross the private network without TLS")]
pub struct InvalidAddress;

/// How long the hub waits.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    /// For a server to take a job, the connection included.
    pub take: Duration,
    /// For the next bytes of an answer.
    pub silence: Duration,
    /// For a whole job, beside ten times the length of the video.
    pub job: Duration,
}

/// The servers that convert videos.
#[derive(Debug, Clone)]
pub struct Transcoders {
    /// The host and the port of each.
    servers: Vec<String>,
    pub(crate) limits: Limits,
}

impl Transcoders {
    /// The servers at these addresses, such as `http://10.0.0.5:8090`. Each
    /// job goes to the first that takes it.
    ///
    /// # Errors
    ///
    /// [`InvalidAddress`] if one is not `http` with a host, a port and no more.
    pub fn new<'a>(addresses: impl IntoIterator<Item = &'a str>) -> Result<Self, InvalidAddress> {
        let server = |address: &str| {
            let uri: Uri = address.parse().ok()?;
            let authority = uri.authority()?;
            let host = authority.host();
            // A resolver reads 010.0.0.5 and 0x8.0.0.5 as 8.0.0.5.
            let last = host.trim_end_matches('.').rsplit('.').next()?;
            let number = last.starts_with(|c: char| c.is_ascii_digit()) && !host.starts_with('[');
            let plain = uri.scheme_str() == Some("http")
                && authority.port_u16().is_some_and(|port| port > 0)
                && !host.is_empty()
                && (!number || host.parse::<Ipv4Addr>().is_ok())
                && uri.path() == "/"
                // `Uri` drops a fragment without a word.
                && !address.contains(['?', '#', '@']);
            plain.then(|| authority.to_string())
        };
        let servers = addresses
            .into_iter()
            .map(|a| server(a).ok_or(InvalidAddress));
        Ok(Self {
            servers: servers.collect::<Result<_, _>>()?,
            limits: Limits {
                take: Duration::from_secs(10),
                silence: Duration::from_secs(30),
                job: Duration::from_secs(120),
            },
        })
    }

    /// How many servers there are.
    pub fn servers(&self) -> usize {
        self.servers.len()
    }

    /// Has a video of the length `lasts` converted, and returns the file of
    /// each rendition in the order of the job. Nothing has checked them:
    /// `ws_video::repackage_with` does.
    ///
    /// `original` gives the [`Job::size`] bytes of the video. It is read only
    /// once a server has taken the job. `file` opens an empty file for the
    /// next rendition, and is written to on the task that polls this.
    ///
    /// Whoever drops the future closes the connection, which ends the job on
    /// the server too.
    pub async fn convert<S, W: Write>(
        &self,
        job: &Job,
        lasts: Duration,
        original: S,
        file: impl FnMut() -> io::Result<W>,
    ) -> Result<Vec<W>, Failure>
    where
        S: Stream<Item = io::Result<Bytes>> + Send + 'static,
    {
        let long = || Failure::Own("the line of the job is too long".to_owned());
        let line = Bytes::from(job.to_line().ok_or_else(long)?);
        let unread = Arc::new(OnceLock::new());
        let mut refused = String::new();
        for server in &self.servers {
            let (go, gate) = oneshot::channel();
            let taken = timeout(self.limits.take, take(server, &line, job.size, gate)).await;
            let (connection, body) = match taken.unwrap_or_else(|_| Err("no answer".to_owned())) {
                Ok(taken) => taken,
                Err(why) => {
                    refused = format!("{refused} {server}: {why};");
                    continue;
                }
            };
            let (kept, mut left) = (Arc::clone(&unread), job.size);
            let end = stream::iter([Err(io::Error::other("the original is too short"))]);
            // If the connection is gone already, the answer says so.
            let _ = go.send(original.chain(end).inspect(move |piece| match piece {
                Ok(bytes) => left = left.saturating_sub(bytes.len() as u64),
                Err(error) if left > 0 => drop(kept.set(error.to_string())),
                Err(_) => {}
            }));
            let answer = Answer {
                _connection: connection,
                body,
                waiting: Bytes::new().reader(),
                silence: self.limits.silence,
            };
            let most = lasts.saturating_mul(10).saturating_add(self.limits.job);
            let result = timeout(most, answer.files(job, lasts, file))
                .await
                .unwrap_or(Err(Failure::Failed("the job took too long")));
            return match unread.get() {
                Some(why) if result.is_err() => Err(Failure::Own(why.clone())),
                _ => result,
            };
        }
        Err(Failure::NoServer(refused))
    }
}

/// Offers the job to a server. Returns the connection and the answer once it has
/// taken the job. The original follows the line when `gate` gives it: before
/// the server has said yes, no byte of the video leaves.
async fn take<S>(
    server: &str,
    line: &Bytes,
    size: u64,
    gate: oneshot::Receiver<S>,
) -> Result<(AbortOnDrop<hyper::Result<()>>, Incoming), String>
where
    S: Stream<Item = io::Result<Bytes>> + Send + 'static,
{
    let gone = |error: &dyn std::error::Error| error.to_string();
    let stream = TcpStream::connect(server).await.map_err(|e| gone(&e))?;
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .map_err(|e| gone(&e))?;
    let connection = AbortOnDrop(tokio::spawn(connection));
    let original = gate.map(|given| stream::iter(given.ok()).flatten());
    let body = stream::iter([Ok(line.clone())]).chain(original.flatten_stream());
    let length = u64::try_from(line.len()).unwrap_or(u64::MAX);
    let request = Request::post(PATH)
        .header(header::HOST, server)
        .header(header::CONTENT_LENGTH, length.saturating_add(size))
        .body(StreamBody::new(body.map_ok(Piece::data)))
        .map_err(|e| gone(&e))?;
    let response = sender.send_request(request).await.map_err(|e| gone(&e))?;
    match response.status() {
        StatusCode::OK => Ok((connection, response.into_body())),
        status => Err(format!("status {}", status.as_u16())),
    }
}

/// The answer of a server that took a job.
struct Answer {
    _connection: AbortOnDrop<hyper::Result<()>>,
    body: Incoming,
    /// What came and is not read yet.
    waiting: Reader<Bytes>,
    silence: Duration,
}

impl Answer {
    /// Reads all of it: the renditions in their order, each once and none too
    /// large, and the word that these are all.
    async fn files<W: Write>(
        mut self,
        job: &Job,
        lasts: Duration,
        mut file: impl FnMut() -> io::Result<W>,
    ) -> Result<Vec<W>, Failure> {
        let mut files = Vec::new();
        loop {
            let mut head = Vec::with_capacity(Frame::HEAD_BYTES);
            self.copy(Frame::HEAD_BYTES as u64, &mut head).await?;
            match Frame::read(&head) {
                Some(Frame::Working) => {}
                Some(Frame::Rendition { number, size }) => {
                    let asked = job.renditions.get(files.len());
                    let asked = asked.filter(|_| usize::from(number) == files.len());
                    let asked = asked.ok_or(Failure::Failed("a rendition nobody asked for"))?;
                    if u64::from(size) > most_bytes(asked, lasts) {
                        return Err(Failure::Failed("a rendition is too large"));
                    }
                    let mut out = file().map_err(own)?;
                    self.copy(size.into(), &mut out).await?;
                    files.push(out);
                }
                Some(Frame::GivenUp(why)) => return Err(Failure::Failed(why.text())),
                Some(Frame::Done) if files.len() == job.renditions.len() => return Ok(files),
                Some(Frame::Done) => return Err(Failure::Failed("a rendition is missing")),
                None => return Err(Failure::Failed("a frame of no known kind")),
            }
        }
    }

    /// Copies the next `count` bytes, and waits for them.
    async fn copy(&mut self, count: u64, out: &mut impl Write) -> Result<(), Failure> {
        let mut left = count;
        loop {
            let copied = io::copy(&mut (&mut self.waiting).take(left), out).map_err(own)?;
            left = left.saturating_sub(copied);
            if left == 0 {
                return Ok(());
            }
            let piece = timeout(self.silence, self.body.frame())
                .await
                .map_err(|_| Failure::Failed("the service fell silent"))?;
            let piece = piece.and_then(Result::ok);
            let piece = piece.ok_or(Failure::Failed("the answer broke off"))?;
            // Trailers hold nothing for us.
            self.waiting = piece.into_data().unwrap_or_default().reader();
        }
    }
}

/// Aborts a task when dropped. A dropped `JoinHandle` detaches its task, and
/// hyper then goes on with the original for as long as the server keeps the
/// connection.
struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// The most bytes a rendition has that keeps to its highest rate.
fn most_bytes(asked: &Asked, lasts: Duration) -> u64 {
    let seconds = lasts.as_secs().saturating_add(1 + BUFFER_SECS);
    let samples = asked.max_bps.div_ceil(8).saturating_mul(seconds);
    samples.saturating_add(MAX_HEAD_BYTES)
}

fn own(error: io::Error) -> Failure {
    Failure::Own(error.to_string())
}
