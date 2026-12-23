//! The hub under test, reached only through this machine.

use std::net::SocketAddr;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use bytes::Bytes;
use http_body_util::{BodyExt as _, Full};
use hyper::client::conn::http1::{SendRequest, handshake};
use hyper::{Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::Value;
use tokio::net::TcpStream;
use ws_crypto::VerifyingKey;
use ws_protocol::UnixTime;
use ws_protocol::identity::Audience;

use crate::Fault;
use crate::look::Statements;

/// A request: its route, how long the whole answer took, and its status, 0
/// without an answer.
pub(crate) type Heard = (&'static str, Duration, u16);

/// The hub under test.
pub struct Hub {
    address: SocketAddr,
    pub(crate) audience: Audience,
    /// The connections that wait for a request, shared by all people, as those
    /// of the proxy are.
    idle: Mutex<Vec<SendRequest<Full<Bytes>>>>,
    heard: Mutex<Vec<Heard>>,
    /// Counts the statements of each request, which then go one by one.
    pub(crate) statements: OnceLock<Statements>,
}

impl Hub {
    /// The hub that listens at `address` on this machine.
    ///
    /// No other address is taken, so nobody can point the program at a
    /// server that they cannot sign in to: another machine takes an SSH
    /// tunnel. It also plays only accounts that `fill` wrote into the
    /// database of the hub.
    ///
    /// # Errors
    ///
    /// If the address is not a loopback one, or no hub answers there.
    pub async fn at(address: SocketAddr) -> Result<Self, Fault> {
        if !address.ip().is_loopback() {
            return Err(format!("{address} is not on this machine: see docs/load-tests.md").into());
        }
        // Any key stands in until the hub names its own.
        let mut hub = Self {
            address,
            audience: Audience::from_bytes([0; 32]),
            idle: Mutex::default(),
            heard: Mutex::default(),
            statements: OnceLock::new(),
        };
        let asked = Request::get("/directory/hub-root-key").body(Full::default())?;
        let answer = hub.send("GET /directory/hub-root-key", asked).await?;
        let key = unbase64(&serde_json::from_slice::<Value>(&answer)?["root_key"])?;
        hub.audience = Audience::of(&VerifyingKey::from_bytes(&key)?);
        Ok(hub)
    }

    /// Sends `request`, notes it under `route`, and answers the body. A
    /// refusal is an error.
    pub(crate) async fn send(
        &self,
        route: &'static str,
        request: Request<Full<Bytes>>,
    ) -> Result<Bytes, Fault> {
        let counting = match self.statements.get() {
            Some(statements) => Some(statements.begin().await?),
            None => None,
        };
        let begun = Instant::now();
        let limit = Duration::from_secs(60);
        let answer = tokio::time::timeout(limit, self.exchange(request)).await;
        let answer = answer.unwrap_or_else(|late| Err(late.into()));
        let status = answer.as_ref().map_or(0, |(status, _)| status.as_u16());
        lock(&self.heard).push((route, begun.elapsed(), status));
        if let Some(counting) = counting {
            counting.end(route).await?;
        }
        match answer? {
            (status, body) if status.is_success() => Ok(body),
            (status, body) => {
                Err(format!("{route}: {status} {}", String::from_utf8_lossy(&body)).into())
            }
        }
    }

    async fn exchange(
        &self,
        mut request: Request<Full<Bytes>>,
    ) -> Result<(StatusCode, Bytes), Fault> {
        request
            .headers_mut()
            .insert("host", self.address.to_string().parse()?);
        let kept = lock(&self.idle).pop().filter(|kept| !kept.is_closed());
        let mut connection = match kept {
            Some(kept) => kept,
            None => {
                let stream = TcpStream::connect(self.address).await?;
                stream.set_nodelay(true)?;
                let (sender, driver) = handshake(TokioIo::new(stream)).await?;
                tokio::spawn(driver);
                sender
            }
        };
        connection.ready().await?;
        let answer = connection.send_request(request).await?;
        let status = answer.status();
        let body = answer.into_body().collect().await?.to_bytes();
        lock(&self.idle).push(connection);
        Ok((status, body))
    }

    /// Takes what was heard so far.
    pub(crate) fn take_heard(&self) -> Vec<Heard> {
        std::mem::take(&mut lock(&self.heard))
    }
}

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(crate) fn base64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub(crate) fn unbase64(text: &Value) -> Result<Vec<u8>, Fault> {
    Ok(URL_SAFE_NO_PAD.decode(text.as_str().ok_or("the hub's answer lacks a field")?)?)
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn unhex(text: &str) -> Result<Vec<u8>, Fault> {
    let pairs = text.as_bytes().chunks(2).map(std::str::from_utf8);
    pairs
        .map(|pair| Ok(u8::from_str_radix(pair?, 16)?))
        .collect()
}

pub(crate) fn now() -> UnixTime {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    UnixTime::from_secs(now.as_secs())
}
