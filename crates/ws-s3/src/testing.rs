//! A bucket in memory behind a real connection, for tests. It computes the
//! signature of each request again from what came over the wire, and fails
//! on demand. It is our reading of the S3 API and shows nothing about how a
//! real service behaves.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use aws_lc_rs::hmac;
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::header::{self, HeaderMap};
use hyper::http::request::Parts;
use hyper::service::service_fn;
use hyper::{Method, Request, Response};
use hyper_util::rt::TokioIo;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use crate::sign::sha256;
use crate::{Credentials, MIN_PART_LEN, Operation, SettingsError};

/// The region of the double.
pub const REGION: &str = "test-1";
/// The access key id that the double takes.
pub const ACCESS_KEY_ID: &str = "double";
/// The secret access key that the double takes.
pub const SECRET_ACCESS_KEY: &str = "opens-nothing";

/// How the double fails a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// It closes the connection and does nothing.
    Dropped,
    /// It does what the request asks and closes the connection.
    DroppedAfter,
    /// It never answers and does nothing.
    Silent,
    /// It does what the request asks. Before it answers, somebody else
    /// writes this text as the object with this key.
    Meanwhile(&'static str, &'static str),
    /// It answers with this status and code and does nothing.
    Error(u16, &'static str),
    /// It answers with the status 200 and this text and does nothing.
    Text(&'static str),
}

/// What differs between services.
#[derive(Debug, Clone, Copy)]
pub struct Behaviour {
    /// Entries on a page of a list.
    pub page: usize,
    /// Whether it knows `If-None-Match`.
    pub conditions: bool,
    /// The status of the versioning, if it was ever on.
    pub versioning: Option<&'static str>,
}

impl Default for Behaviour {
    fn default() -> Self {
        Self {
            page: 1000,
            conditions: true,
            versioning: None,
        }
    }
}

#[derive(Default)]
struct Upload {
    key: String,
    parts: BTreeMap<u32, Bytes>,
}

#[derive(Default)]
struct State {
    behaviour: Behaviour,
    objects: BTreeMap<String, Bytes>,
    uploads: BTreeMap<String, Upload>,
    begun: u32,
    faults: VecDeque<(Operation, Fault)>,
    requests: Vec<Operation>,
}

/// The double. It ends when this is dropped.
pub struct Double {
    url: String,
    state: Arc<Mutex<State>>,
    server: JoinHandle<()>,
}

impl Drop for Double {
    fn drop(&mut self) {
        self.server.abort();
    }
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Double {
    /// Starts an empty bucket on a free port of the loopback address.
    ///
    /// # Errors
    ///
    /// The error of the listener.
    pub async fn start() -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/bucket", listener.local_addr()?);
        let state = Arc::<Mutex<State>>::default();
        let shared = Arc::clone(&state);
        let server = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let state = Arc::clone(&shared);
                let service = service_fn(move |request| answer(Arc::clone(&state), request));
                let http = hyper::server::conn::http1::Builder::new();
                tokio::spawn(http.serve_connection(TokioIo::new(stream), service));
            }
        });
        Ok(Self { url, state, server })
    }

    /// The URL of the bucket.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// A client for the bucket.
    ///
    /// # Errors
    ///
    /// None but [`SettingsError::Tls`].
    pub fn bucket(&self) -> Result<crate::Bucket, SettingsError> {
        let keys = Credentials::new(ACCESS_KEY_ID.to_owned(), SECRET_ACCESS_KEY.to_owned())?;
        crate::Bucket::new(&self.url, REGION, keys)
    }

    /// Changes how the double behaves from now on.
    pub fn behave(&self, behaviour: Behaviour) {
        lock(&self.state).behaviour = behaviour;
    }

    /// Fails the next `times` requests for `operation`, after the failures
    /// set before.
    pub fn fail(&self, operation: Operation, fault: Fault, times: usize) {
        let faults = std::iter::repeat_n((operation, fault), times);
        lock(&self.state).faults.extend(faults);
    }

    /// Fails nothing from now on.
    pub fn heal(&self) {
        lock(&self.state).faults.clear();
    }

    /// The objects, by key.
    pub fn objects(&self) -> BTreeMap<String, Bytes> {
        lock(&self.state).objects.clone()
    }

    /// The keys of the multipart uploads that have not ended.
    pub fn uploads(&self) -> Vec<String> {
        let state = lock(&self.state);
        state.uploads.values().map(|u| u.key.clone()).collect()
    }

    /// Puts an object into the bucket past the client.
    pub fn insert(&self, key: &str, body: Bytes) {
        lock(&self.state).objects.insert(key.to_owned(), body);
    }

    /// Takes an object out of the bucket past the client.
    pub fn remove(&self, key: &str) {
        lock(&self.state).objects.remove(key);
    }

    /// The operations of the requests so far, those that failed too.
    pub fn requests(&self) -> Vec<Operation> {
        lock(&self.state).requests.clone()
    }
}

/// The connection closes without an answer.
#[derive(Debug, thiserror::Error)]
#[error("dropped")]
struct Closed;

type Reply = Response<Full<Bytes>>;

async fn answer(state: Arc<Mutex<State>>, request: Request<Incoming>) -> Result<Reply, Closed> {
    let (head, body) = request.into_parts();
    let body = body.collect().await.map_err(|_| Closed)?.to_bytes();
    let Some(asked) = Asked::read(&head, &body) else {
        return Ok(error(400, "InvalidRequest"));
    };
    if !signed(&head, &body).unwrap_or(false) {
        return Ok(error(403, "SignatureDoesNotMatch"));
    }
    let fault = {
        let mut state = lock(&state);
        state.requests.push(asked.operation);
        let next = state.faults.iter().position(|f| f.0 == asked.operation);
        next.and_then(|next| state.faults.remove(next)).map(|f| f.1)
    };
    match fault {
        None => Ok(asked.apply(&mut lock(&state))),
        Some(Fault::Dropped) => Err(Closed),
        Some(Fault::DroppedAfter) => {
            asked.apply(&mut lock(&state));
            Err(Closed)
        }
        Some(Fault::Silent) => std::future::pending().await,
        Some(Fault::Meanwhile(key, text)) => {
            let mut state = lock(&state);
            let answer = asked.apply(&mut state);
            state.objects.insert(key.to_owned(), text.into());
            Ok(answer)
        }
        Some(Fault::Error(status, code)) => Ok(error(status, code)),
        Some(Fault::Text(text)) => Ok(reply(200, text)),
    }
}

/// Whether the request bears the signature of the key pair over everything
/// that matters.
fn signed(head: &Parts, body: &[u8]) -> Option<bool> {
    let text = |name: &str| head.headers.get(name)?.to_str().ok();
    let given = text("authorization")?.strip_prefix("AWS4-HMAC-SHA256 ")?;
    let fields = given.split(", ").filter_map(|field| field.split_once('='));
    let (mut credential, mut names, mut signature) = (None, None, None);
    for (name, value) in fields {
        match name {
            "Credential" => credential = Some(value),
            "SignedHeaders" => names = Some(value),
            "Signature" => signature = Some(value),
            _ => return None,
        }
    }
    let (credential, names) = (credential?, names?);
    let covered: Vec<&str> = names.split(';').collect();
    let must = |name: &str| {
        name.starts_with("x-amz-") || matches!(name, "host" | "range" | "if-none-match")
    };
    let all = |headers: &HeaderMap| {
        let mut names = headers.keys().map(|name| name.as_str());
        names.all(|name| !must(name) || covered.contains(&name))
    };
    let payload = text("x-amz-content-sha256")?;
    if !all(&head.headers) || !covered.is_sorted() || payload != sha256(body) {
        return Some(false);
    }

    let mut canonical = vec![head.method.to_string(), head.uri.path().to_owned()];
    let mut pairs: Vec<&str> = head.uri.query().unwrap_or_default().split('&').collect();
    pairs.sort_unstable();
    canonical.push(pairs.join("&"));
    for name in &covered {
        canonical.push(format!("{name}:{}", text(name)?.trim()));
    }
    canonical.extend([String::new(), names.to_owned(), payload.to_owned()]);

    let date = text("x-amz-date")?;
    let scope = credential.strip_prefix(ACCESS_KEY_ID)?.strip_prefix('/')?;
    let day = date.split_once('T')?.0;
    if scope != format!("{day}/{REGION}/s3/aws4_request") {
        return Some(false);
    }
    let sign = |key: &[u8], text: &str| {
        let key = hmac::Key::new(hmac::HMAC_SHA256, key);
        hmac::sign(&key, text.as_bytes())
    };
    let mut key = sign(format!("AWS4{SECRET_ACCESS_KEY}").as_bytes(), day);
    for part in [REGION, "s3", "aws4_request"] {
        key = sign(key.as_ref(), part);
    }
    let canonical = sha256(canonical.join("\n").as_bytes());
    let text = format!("AWS4-HMAC-SHA256\n{date}\n{scope}\n{canonical}");
    let own: String = sign(key.as_ref(), &text)
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Some(signature? == own)
}

/// A request, read as an operation.
struct Asked {
    operation: Operation,
    key: String,
    query: BTreeMap<String, String>,
    headers: HeaderMap,
    body: Bytes,
}

impl Asked {
    fn read(head: &Parts, body: &Bytes) -> Option<Self> {
        let key = head.uri.path().strip_prefix("/bucket")?;
        let key = unescape(key.strip_prefix('/').unwrap_or_default())?;
        let mut query = BTreeMap::new();
        for pair in head.uri.query().unwrap_or_default().split('&') {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            if !name.is_empty() {
                query.insert(name.to_owned(), unescape(value)?);
            }
        }
        let has = |name: &str| query.contains_key(name);
        let operation = match (&head.method, key.is_empty()) {
            (&Method::GET, true) if has("list-type") => Operation::ListObjectsV2,
            (&Method::GET, true) if has("uploads") => Operation::ListMultipartUploads,
            (&Method::GET, true) if has("versioning") => Operation::GetBucketVersioning,
            (&Method::GET, false) => Operation::GetObject,
            (&Method::PUT, false) if has("partNumber") => Operation::UploadPart,
            (&Method::PUT, false) => Operation::PutObject,
            (&Method::POST, false) if has("uploads") => Operation::CreateMultipartUpload,
            (&Method::POST, false) if has("uploadId") => Operation::CompleteMultipartUpload,
            (&Method::DELETE, false) if has("uploadId") => Operation::AbortMultipartUpload,
            (&Method::DELETE, false) => Operation::DeleteObject,
            _ => return None,
        };
        Some(Self {
            operation,
            key,
            query,
            headers: head.headers.clone(),
            body: body.clone(),
        })
    }

    fn param(&self, name: &str) -> &str {
        self.query.get(name).map_or("", String::as_str)
    }

    fn header(&self, name: header::HeaderName) -> Option<&str> {
        self.headers.get(name)?.to_str().ok()
    }

    fn apply(&self, state: &mut State) -> Reply {
        match self.operation {
            Operation::PutObject => {
                let only_new = self.header(header::IF_NONE_MATCH) == Some("*");
                if only_new && state.behaviour.conditions && state.objects.contains_key(&self.key) {
                    return error(412, "PreconditionFailed");
                }
                state.objects.insert(self.key.clone(), self.body.clone());
                reply(200, "")
            }
            Operation::GetObject => match state.objects.get(&self.key) {
                None => error(404, "NoSuchKey"),
                Some(object) => self.read_object(object),
            },
            Operation::DeleteObject => {
                state.objects.remove(&self.key);
                reply(204, "")
            }
            Operation::ListObjectsV2 => self.list(state),
            Operation::CreateMultipartUpload => {
                state.begun = state.begun.saturating_add(1);
                // As a real one, it needs escapes in a query.
                let id = format!("{:04}+/=", state.begun);
                let key = self.key.clone();
                let parts = BTreeMap::new();
                state.uploads.insert(id.clone(), Upload { key, parts });
                let id = format!("<Key>{}</Key><UploadId>{id}</UploadId>", self.key);
                document("InitiateMultipartUploadResult", &id)
            }
            Operation::UploadPart => self.take_part(state),
            Operation::CompleteMultipartUpload => self.complete(state),
            Operation::AbortMultipartUpload => match state.uploads.remove(self.param("uploadId")) {
                Some(_) => reply(204, ""),
                None => error(404, "NoSuchUpload"),
            },
            Operation::ListMultipartUploads => self.list_uploads(state),
            Operation::GetBucketVersioning => {
                let status = state
                    .behaviour
                    .versioning
                    .map(|status| format!("<Status>{status}</Status>"));
                document("VersioningConfiguration", &status.unwrap_or_default())
            }
        }
    }

    fn read_object(&self, object: &Bytes) -> Reply {
        let Some(range) = self.header(header::RANGE) else {
            return Response::new(Full::new(object.clone()));
        };
        let ends = range.strip_prefix("bytes=").and_then(|r| r.split_once('-'));
        let Some((Ok(first), Ok(last))) =
            ends.map(|(first, last)| (first.parse::<usize>(), last.parse::<usize>()))
        else {
            return error(400, "InvalidArgument");
        };
        let end = last.saturating_add(1).min(object.len());
        let Some(bytes) = object.get(first..end).filter(|bytes| !bytes.is_empty()) else {
            return error(416, "InvalidRange");
        };
        let last = end.saturating_sub(1);
        let range = format!("bytes {first}-{last}/{}", object.len());
        Response::builder()
            .status(206)
            .header(header::CONTENT_RANGE, range)
            .body(Full::new(Bytes::copy_from_slice(bytes)))
            .unwrap_or_default()
    }

    fn take_part(&self, state: &mut State) -> Reply {
        let Ok(number) = self.param("partNumber").parse::<u32>() else {
            return error(400, "InvalidArgument");
        };
        let Some(upload) = state.uploads.get_mut(self.param("uploadId")) else {
            return error(404, "NoSuchUpload");
        };
        upload.parts.insert(number, self.body.clone());
        Response::builder()
            .header(header::ETAG, tag(&self.body))
            .body(Full::default())
            .unwrap_or_default()
    }

    fn complete(&self, state: &mut State) -> Reply {
        let Some(upload) = state.uploads.get(self.param("uploadId")) else {
            return error(404, "NoSuchUpload");
        };
        let mut wanted = "<CompleteMultipartUpload>".to_owned();
        for (number, part) in &upload.parts {
            let tag = tag(part);
            wanted.push_str(&format!(
                "<Part><PartNumber>{number}</PartNumber><ETag>{tag}</ETag></Part>"
            ));
        }
        wanted.push_str("</CompleteMultipartUpload>");
        if wanted.as_bytes() != self.body {
            return error(400, "InvalidPart");
        }
        let parts = upload.parts.values();
        let short = parts.clone().rev().skip(1).any(|p| p.len() < MIN_PART_LEN);
        if short || upload.parts.is_empty() {
            return error(400, "EntityTooSmall");
        }
        let whole: Vec<u8> = parts.flatten().copied().collect();
        state.objects.insert(self.key.clone(), Bytes::from(whole));
        state.uploads.remove(self.param("uploadId"));
        document("CompleteMultipartUploadResult", "")
    }

    fn list(&self, state: &State) -> Reply {
        let after = self.param("continuation-token");
        let mut entries = state
            .objects
            .iter()
            .filter(|(key, _)| key.starts_with(self.param("prefix")) && key.as_str() > after)
            .peekable();
        let mut last = "";
        let mut page = String::new();
        for (key, object) in entries.by_ref().take(state.behaviour.page) {
            last = key;
            let (len, tag) = (object.len(), tag(object).replace('"', "&#34;"));
            page.push_str(&format!(
                "<Contents><Key>{key}</Key><ETag>{tag}</ETag><Size>{len}</Size></Contents>"
            ));
        }
        let more = entries.peek().is_some();
        page.push_str(&format!("<IsTruncated>{more}</IsTruncated>"));
        if more {
            page.push_str(&format!(
                "<NextContinuationToken>{last}</NextContinuationToken>"
            ));
        }
        document("ListBucketResult", &page)
    }

    fn list_uploads(&self, state: &State) -> Reply {
        let mut found: Vec<(&str, &str)> = state
            .uploads
            .iter()
            .map(|(id, upload)| (upload.key.as_str(), id.as_str()))
            .filter(|(key, _)| key.starts_with(self.param("prefix")))
            .collect();
        found.sort_unstable();
        let after = (self.param("key-marker"), self.param("upload-id-marker"));
        let mut entries = found.into_iter().filter(|entry| *entry > after).peekable();
        let mut last = ("", "");
        let mut page = String::new();
        for (key, id) in entries.by_ref().take(state.behaviour.page) {
            last = (key, id);
            page.push_str(&format!(
                "<Upload><Key>{key}</Key><UploadId>{id}</UploadId></Upload>"
            ));
        }
        let more = entries.peek().is_some();
        page.push_str(&format!("<IsTruncated>{more}</IsTruncated>"));
        if more {
            let (key, id) = last;
            page.push_str(&format!(
                "<NextKeyMarker>{key}</NextKeyMarker><NextUploadIdMarker>{id}</NextUploadIdMarker>"
            ));
        }
        document("ListMultipartUploadsResult", &page)
    }
}

fn tag(body: &[u8]) -> String {
    format!("\"{}\"", sha256(body))
}

fn unescape(text: &str) -> Option<String> {
    let mut bytes = Vec::new();
    let mut pieces = text.split('%');
    bytes.extend_from_slice(pieces.next()?.as_bytes());
    for piece in pieces {
        bytes.push(u8::from_str_radix(piece.get(..2)?, 16).ok()?);
        bytes.extend_from_slice(piece.get(2..)?.as_bytes());
    }
    String::from_utf8(bytes).ok()
}

fn reply(status: u16, body: &str) -> Reply {
    Response::builder()
        .status(status)
        .body(Full::new(Bytes::copy_from_slice(body.as_bytes())))
        .unwrap_or_default()
}

fn document(name: &str, content: &str) -> Reply {
    let space = "http://s3.amazonaws.com/doc/2006-03-01/";
    reply(
        200,
        &format!("<?xml version=\"1.0\"?>\n<{name} xmlns=\"{space}\">{content}</{name}>"),
    )
}

fn error(status: u16, code: &str) -> Reply {
    let text = "<Message>It failed.</Message><Resource/>";
    reply(status, &format!("<Error><Code>{code}</Code>{text}</Error>"))
}
