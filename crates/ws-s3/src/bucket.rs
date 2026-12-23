//! The operations on the bucket.

use std::time::Duration;

use bytes::Bytes;
use hyper::{Method, Response, header};
use time::OffsetDateTime;
use tokio::time::{Instant, sleep};
use ws_fetch::{FetchError, OperatorClient, deadline_for_size};

use crate::sign::{Signed, authorization, escape, is_unreserved, sha256, timestamp};
use crate::xml::{Element, parse};
use crate::{Code, Credentials, Error, Operation, SettingsError};

/// The least size of every part of a multipart upload but the last, by the
/// S3 API.
pub const MIN_PART_LEN: usize = 5 * 1024 * 1024;

/// A page of a list holds at most 1000 entries of a few hundred bytes.
const MAX_PAGE_LEN: usize = 4 * 1024 * 1024;

/// Every other answer in XML, errors too. They hold a few hundred bytes.
const MAX_ANSWER_LEN: usize = 64 * 1024;

/// The pauses before the second and the third try.
const PAUSES: [Duration; 2] = [Duration::from_millis(200), Duration::from_secs(1)];

/// No further try starts once this has passed since the first.
const RETRY_WITHIN: Duration = Duration::from_secs(10);

/// One bucket, and the key pair that opens it.
///
/// A call that is safe to repeat is tried up to three times. Dropping the
/// future of a call closes its connection. What the bucket got until then
/// may still take effect.
pub struct Bucket {
    client: OperatorClient,
    region: String,
    credentials: Credentials,
}

/// The name of a multipart upload at the service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadId(String);

/// A part that the bucket took, in the order of the parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part(String);

/// An object of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    /// Its key.
    pub key: String,
    /// Its length in bytes.
    pub len: u64,
}

/// A multipart upload that was neither completed nor aborted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unfinished {
    /// The key its object would get.
    pub key: String,
    /// The upload.
    pub id: UploadId,
}

/// One request, before it is signed.
struct Call<'a> {
    operation: Operation,
    method: Method,
    /// `None` for the bucket itself.
    key: Option<&'a str>,
    query: Vec<(&'static str, &'a str)>,
    header: Option<(&'static str, String)>,
    body: Bytes,
    max_answer: usize,
}

impl<'a> Call<'a> {
    fn new(operation: Operation, method: Method, key: Option<&'a str>) -> Self {
        Self {
            operation,
            method,
            key,
            query: Vec::new(),
            header: None,
            body: Bytes::new(),
            max_answer: MAX_ANSWER_LEN,
        }
    }

    /// The query as it goes over the wire: its pairs escaped, sorted by
    /// name, and each with an equals sign, as the signature wants it.
    fn query(&self) -> String {
        let mut pairs: Vec<_> = self
            .query
            .iter()
            .map(|(name, value)| format!("{name}={}", escape(value, b"")))
            .collect();
        pairs.sort_unstable();
        pairs.join("&")
    }
}

impl Bucket {
    /// A client for the bucket at `url`, which names the bucket in its host
    /// or in its path, as the service gives it: `https://name.host` or
    /// `https://host/name`. It reads the system's certificate roots from
    /// disk.
    ///
    /// The URL comes from the operator's settings and may lead into a
    /// private network, see [`OperatorClient`].
    ///
    /// # Errors
    ///
    /// The [`SettingsError`] of what is wrong. None holds the setting.
    pub fn new(url: &str, region: &str, credentials: Credentials) -> Result<Self, SettingsError> {
        let client = OperatorClient::new(url).map_err(|error| match error {
            FetchError::NoRoots | FetchError::TlsSetup => SettingsError::Tls(error),
            _ => SettingsError::Url,
        })?;
        let plain = |b: u8| is_unreserved(b) || b == b'/';
        if !client.base_path().bytes().all(plain) {
            return Err(SettingsError::Url);
        }
        let of_region = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_');
        if region.is_empty() || !region.bytes().all(of_region) {
            return Err(SettingsError::Region);
        }
        Ok(Self {
            client,
            region: region.to_owned(),
            credentials,
        })
    }

    /// Writes `body` as the object `key`, also over an older one.
    ///
    /// # Errors
    ///
    /// An [`Error`]. The object may be there or not then.
    pub async fn put(&self, key: &str, body: Bytes) -> Result<(), Error> {
        let mut call = Call::new(Operation::PutObject, Method::PUT, Some(key));
        call.body = body;
        self.repeated(&call).await.map(drop)
    }

    /// Writes `body` as the object `key` if there is none, and returns
    /// whether it did. Tried once: after a try without an answer, a second
    /// could not tell its own object from somebody else's.
    ///
    /// A service that does not know the condition writes over the object and
    /// returns `true`. The caller must try that out before it relies on it.
    ///
    /// # Errors
    ///
    /// An [`Error`]. The object may be there or not then.
    pub async fn put_new(&self, key: &str, body: Bytes) -> Result<bool, Error> {
        let mut call = Call::new(Operation::PutObject, Method::PUT, Some(key));
        call.header = Some(("if-none-match", "*".to_owned()));
        call.body = body;
        match self.once(&call).await {
            Ok(_) => Ok(true),
            Err(Error::Refused(_, 412, _)) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// The whole object `key`, which has at most `max` bytes.
    ///
    /// # Errors
    ///
    /// [`Error::NoSuchKey`] only if the bucket answers and has no such
    /// object, and any other [`Error`].
    pub async fn get(&self, key: &str, max: usize) -> Result<Bytes, Error> {
        let mut call = Call::new(Operation::GetObject, Method::GET, Some(key));
        call.max_answer = max.max(MAX_ANSWER_LEN);
        let body = self.repeated(&call).await?.into_body();
        if body.len() > max {
            return Err(Error::Malformed(call.operation));
        }
        Ok(body)
    }

    /// The `len` bytes of the object `key` from `offset`, and the length of
    /// the whole object. `len` is at least 1.
    ///
    /// # Errors
    ///
    /// As [`get`](Self::get), and [`Error::OutOfRange`] if the object ends
    /// before the last of the bytes.
    pub async fn read(&self, key: &str, offset: u64, len: usize) -> Result<(Bytes, u64), Error> {
        let mut call = Call::new(Operation::GetObject, Method::GET, Some(key));
        let malformed = || Error::Malformed(Operation::GetObject);
        let last = u64::try_from(len)
            .ok()
            .and_then(|len| offset.checked_add(len)?.checked_sub(1))
            .ok_or(Error::OutOfRange)?;
        call.header = Some(("range", format!("bytes={offset}-{last}")));
        call.max_answer = len.max(MAX_ANSWER_LEN);
        let answer = self.repeated(&call).await?;
        let (first, end, total) = answer
            .headers()
            .get(header::CONTENT_RANGE)
            .and_then(|value| content_range(value.to_str().ok()?))
            .ok_or_else(malformed)?;
        if first != offset || end > last {
            return Err(malformed());
        }
        if end < last {
            return Err(Error::OutOfRange);
        }
        let body = answer.into_body();
        if body.len() != len {
            return Err(malformed());
        }
        Ok((body, total))
    }

    /// The length of the object `key`. It asks for the first byte and not
    /// with `HEAD`, whose answer has no body: a missing object and a missing
    /// bucket would look the same.
    ///
    /// # Errors
    ///
    /// As [`get`](Self::get).
    pub async fn length(&self, key: &str) -> Result<u64, Error> {
        match self.read(key, 0, 1).await {
            Ok((_, total)) => Ok(total),
            // Only an empty object has no first byte.
            Err(Error::OutOfRange) => Ok(0),
            Err(error) => Err(error),
        }
    }

    /// Deletes the object `key`, or finds that there is none.
    ///
    /// # Errors
    ///
    /// An [`Error`]. The object may be there or not then.
    pub async fn delete(&self, key: &str) -> Result<(), Error> {
        let call = Call::new(Operation::DeleteObject, Method::DELETE, Some(key));
        match self.repeated(&call).await {
            Ok(_) | Err(Error::NoSuchKey) => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// Every object whose key starts with `prefix`, in the order of the
    /// service.
    ///
    /// # Errors
    ///
    /// An [`Error`], and never a part of the list.
    pub async fn list(&self, prefix: &str) -> Result<Vec<Listed>, Error> {
        let malformed = || Error::Malformed(Operation::ListObjectsV2);
        let mut found = Vec::new();
        let mut token = None::<String>;
        loop {
            let mut call = Call::new(Operation::ListObjectsV2, Method::GET, None);
            call.query = vec![("list-type", "2"), ("prefix", prefix)];
            if let Some(token) = &token {
                call.query.push(("continuation-token", token));
            }
            call.max_answer = MAX_PAGE_LEN;
            let answer = self.repeated(&call).await?;
            let page = document(&call, answer.body(), "ListBucketResult")?;
            let before = found.len();
            for entry in page.all("Contents") {
                let key = entry.get("Key").map_err(|_| malformed())?;
                let len = entry.get("Size").map_err(|_| malformed())?;
                let len = len.parse().map_err(|_| malformed())?;
                found.push(Listed { key, len });
            }
            if !truncated(&call, &page)? {
                return Ok(found);
            }
            let next = page.get("NextContinuationToken").map_err(|_| malformed())?;
            // A list that stands still would never end.
            if found.len() == before || token.as_ref() == Some(&next) {
                return Err(malformed());
            }
            token = Some(next);
        }
    }

    /// Begins a multipart upload for the object `key`. Tried once: a try
    /// without an answer may leave an upload that only
    /// [`unfinished`](Self::unfinished) finds.
    ///
    /// # Errors
    ///
    /// An [`Error`].
    pub async fn begin(&self, key: &str) -> Result<UploadId, Error> {
        let mut call = Call::new(Operation::CreateMultipartUpload, Method::POST, Some(key));
        call.query = vec![("uploads", "")];
        let answer = self.once(&call).await?;
        let begun = document(&call, answer.body(), "InitiateMultipartUploadResult")?;
        match begun.get("UploadId") {
            Ok(id) if !id.is_empty() => Ok(UploadId(id)),
            _ => Err(Error::Malformed(call.operation)),
        }
    }

    /// Sends the part `number` of an upload, counted from 1. Every part but
    /// the last has at least [`MIN_PART_LEN`] bytes.
    ///
    /// # Errors
    ///
    /// [`Error::NoSuchUpload`] if the upload was aborted, and any other
    /// [`Error`].
    pub async fn send_part(
        &self,
        key: &str,
        upload: &UploadId,
        number: u32,
        body: Bytes,
    ) -> Result<Part, Error> {
        let number = number.to_string();
        let mut call = Call::new(Operation::UploadPart, Method::PUT, Some(key));
        call.query = vec![
            ("partNumber", number.as_str()),
            ("uploadId", upload.0.as_str()),
        ];
        call.body = body;
        let answer = self.repeated(&call).await?;
        // It goes back in XML, where it needs no entity.
        let plain = |b: u8| b.is_ascii_graphic() && !matches!(b, b'<' | b'>' | b'&');
        answer
            .headers()
            .get(header::ETAG)
            .and_then(|tag| tag.to_str().ok())
            .filter(|tag| (1..=256).contains(&tag.len()) && tag.bytes().all(plain))
            .map(|tag| Part(tag.to_owned()))
            .ok_or(Error::Malformed(call.operation))
    }

    /// Makes the object `key` of `len` bytes out of all `parts` of an
    /// upload. Only then the object is there, and at once as a whole.
    ///
    /// A try without a clear answer may have made it. So this looks for an
    /// object of that length before it tries again or fails. The caller uses
    /// a key once, so that no older object can be found.
    ///
    /// # Errors
    ///
    /// [`Error::NoSuchUpload`] if the upload was aborted, and any other
    /// [`Error`].
    pub async fn complete(
        &self,
        key: &str,
        upload: &UploadId,
        parts: &[Part],
        len: u64,
    ) -> Result<(), Error> {
        let mut body = "<CompleteMultipartUpload>".to_owned();
        for (part, number) in parts.iter().zip(1u32..) {
            body.push_str("<Part><PartNumber>");
            body.push_str(&number.to_string());
            body.push_str("</PartNumber><ETag>");
            body.push_str(&part.0);
            body.push_str("</ETag></Part>");
        }
        body.push_str("</CompleteMultipartUpload>");
        let mut call = Call::new(Operation::CompleteMultipartUpload, Method::POST, Some(key));
        call.query = vec![("uploadId", upload.0.as_str())];
        call.body = Bytes::from(body);
        let mut tries = Tries::new();
        loop {
            let unclear = match self.completed(&call).await {
                Ok(()) => return Ok(()),
                Err(error @ (Error::Refused(..) | Error::NoSuchKey | Error::OutOfRange)) => {
                    return Err(error);
                }
                Err(unclear) => unclear,
            };
            let error = match self.length(key).await {
                Ok(found) if found == len => return Ok(()),
                Ok(_) => Error::Malformed(call.operation),
                Err(Error::NoSuchKey) => unclear,
                Err(error) => error,
            };
            if !tries.again(&error).await {
                return Err(error);
            }
        }
    }

    /// One try to complete an upload. The service may state a failure in an
    /// answer with the status 200, because it sends the head before it is
    /// done.
    async fn completed(&self, call: &Call<'_>) -> Result<(), Error> {
        let answer = self.once(call).await?;
        let malformed = Error::Malformed(call.operation);
        let root = parse(answer.body()).map_err(|_| malformed.clone())?;
        match root.name {
            "CompleteMultipartUploadResult" => Ok(()),
            "Error" => Err(Error::Busy(call.operation, 200, code(&root))),
            _ => Err(malformed),
        }
    }

    /// Ends an upload without an object, or finds that it has ended. A part
    /// that is on its way may outlive this: ask
    /// [`unfinished`](Self::unfinished) again.
    ///
    /// # Errors
    ///
    /// An [`Error`].
    pub async fn abort(&self, key: &str, upload: &UploadId) -> Result<(), Error> {
        let mut call = Call::new(Operation::AbortMultipartUpload, Method::DELETE, Some(key));
        call.query = vec![("uploadId", upload.0.as_str())];
        match self.repeated(&call).await {
            Ok(_) | Err(Error::NoSuchUpload) => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// Every multipart upload that has not ended and whose key starts with
    /// `prefix`.
    ///
    /// # Errors
    ///
    /// An [`Error`], and never a part of the list.
    pub async fn unfinished(&self, prefix: &str) -> Result<Vec<Unfinished>, Error> {
        let malformed = || Error::Malformed(Operation::ListMultipartUploads);
        let mut found = Vec::new();
        let mut marker = None::<(String, String)>;
        loop {
            let mut call = Call::new(Operation::ListMultipartUploads, Method::GET, None);
            call.query = vec![("uploads", ""), ("prefix", prefix)];
            if let Some((key, id)) = &marker {
                call.query.extend([
                    ("key-marker", key.as_str()),
                    ("upload-id-marker", id.as_str()),
                ]);
            }
            call.max_answer = MAX_PAGE_LEN;
            let answer = self.repeated(&call).await?;
            let page = document(&call, answer.body(), "ListMultipartUploadsResult")?;
            let before = found.len();
            for entry in page.all("Upload") {
                let key = entry.get("Key").map_err(|_| malformed())?;
                let id = entry.get("UploadId").map_err(|_| malformed())?;
                let id = UploadId(id);
                found.push(Unfinished { key, id });
            }
            if !truncated(&call, &page)? {
                return Ok(found);
            }
            let next = (
                page.get("NextKeyMarker").map_err(|_| malformed())?,
                page.get("NextUploadIdMarker").map_err(|_| malformed())?,
            );
            if found.len() == before || marker.as_ref() == Some(&next) {
                return Err(malformed());
            }
            marker = Some(next);
        }
    }

    /// Whether the bucket keeps old versions of its objects, or once did. A
    /// delete in such a bucket can leave the bytes behind.
    ///
    /// # Errors
    ///
    /// An [`Error`], also if the service does not know the question.
    pub async fn versioned(&self) -> Result<bool, Error> {
        let mut call = Call::new(Operation::GetBucketVersioning, Method::GET, None);
        call.query = vec![("versioning", "")];
        let answer = self.repeated(&call).await?;
        let versioning = document(&call, answer.body(), "VersioningConfiguration")?;
        let status = versioning.find("Status");
        let status = status.map_err(|_| Error::Malformed(call.operation))?;
        Ok(status.is_some())
    }

    /// Sends a call that may be repeated, up to three times.
    async fn repeated(&self, call: &Call<'_>) -> Result<Response<Bytes>, Error> {
        let mut tries = Tries::new();
        loop {
            let error = match self.once(call).await {
                Ok(answer) => return Ok(answer),
                Err(error) => error,
            };
            if !tries.again(&error).await {
                return Err(error);
            }
        }
    }

    /// Signs and sends a call, and reads an answer that is no success as its
    /// error.
    async fn once(&self, call: &Call<'_>) -> Result<Response<Bytes>, Error> {
        let operation = call.operation;
        let mut path = self.client.base_path().to_owned();
        if let Some(key) = call.key {
            path.push('/');
            path.push_str(&escape(key, b"/"));
        } else if path.is_empty() {
            path.push('/');
        }
        let query = call.query();
        let payload = sha256(&call.body);
        let timestamp = timestamp(OffsetDateTime::now_utc());
        let mut headers = vec![
            ("host", self.client.authority()),
            ("x-amz-content-sha256", payload.as_str()),
            ("x-amz-date", timestamp.as_str()),
        ];
        if let Some((name, value)) = &call.header {
            headers.push((name, value));
        }
        headers.sort_unstable();
        let request = Signed {
            method: call.method.as_str(),
            path: &path,
            query: &query,
            headers: &headers,
            payload: &payload,
            timestamp: &timestamp,
        };
        let signature = authorization(&self.credentials, &self.region, &request);
        // The client sends it itself.
        headers.retain(|(name, _)| *name != "host");
        headers.push(("authorization", &signature));

        if !query.is_empty() {
            path.push('?');
            path.push_str(&query);
        }
        let size = call.body.len().saturating_add(call.max_answer);
        let deadline = u64::try_from(size)
            .ok()
            .and_then(deadline_for_size)
            .and_then(|time| Instant::now().checked_add(time))
            .ok_or(Error::Malformed(operation))?;
        let answer = self
            .client
            .send(
                call.method.clone(),
                &path,
                &headers,
                call.body.clone(),
                call.max_answer,
                deadline,
            )
            .await
            .map_err(|error| match error {
                // The bucket did answer. Its answer is no text of the API.
                FetchError::TooLarge(status @ 300..) | FetchError::Encoded(status @ 300..) => {
                    failure(operation, status, b"")
                }
                FetchError::TooLarge(_) | FetchError::Encoded(_) => Error::Malformed(operation),
                error => Error::Unreachable(operation, error),
            })?;
        if answer.status().is_success() {
            Ok(answer)
        } else {
            Err(failure(operation, answer.status().as_u16(), answer.body()))
        }
    }
}

/// How often one call was tried.
struct Tries {
    started: Instant,
    pauses: std::array::IntoIter<Duration, 2>,
}

impl Tries {
    fn new() -> Self {
        Self {
            started: Instant::now(),
            pauses: PAUSES.into_iter(),
        }
    }

    /// Whether to try again after `error`. Waits for the pause before it
    /// says so.
    async fn again(&mut self, error: &Error) -> bool {
        if !error.is_passing() || self.started.elapsed() >= RETRY_WITHIN {
            return false;
        }
        let Some(pause) = self.pauses.next() else {
            return false;
        };
        sleep(pause).await;
        true
    }
}

/// The error that an answer with `status` states.
fn failure(operation: Operation, status: u16, body: &[u8]) -> Error {
    let code = parse(body)
        .ok()
        .filter(|root| root.name == "Error")
        .map_or_else(|| Code::new(None), |root| code(&root));
    match (status, code.as_str()) {
        // Without the code it may be the bucket that is missing.
        (404, "NoSuchKey") => Error::NoSuchKey,
        (404, "NoSuchUpload") => Error::NoSuchUpload,
        (416, "InvalidRange") => Error::OutOfRange,
        (400, "RequestTimeout") | (408 | 409 | 429 | 500 | 502 | 503 | 504, _) => {
            Error::Busy(operation, status, code)
        }
        _ => Error::Refused(operation, status, code),
    }
}

fn code(error: &Element<'_>) -> Code {
    Code::new(error.find("Code").ok().flatten())
}

/// The root of an answer, which must have `name`.
fn document<'a>(call: &Call<'_>, body: &'a [u8], name: &str) -> Result<Element<'a>, Error> {
    parse(body)
        .ok()
        .filter(|root| root.name == name)
        .ok_or(Error::Malformed(call.operation))
}

/// Whether a list goes on after this page. A page that does not say so is
/// refused: a list cut short would pass for a whole one.
fn truncated(call: &Call<'_>, page: &Element<'_>) -> Result<bool, Error> {
    match page.get("IsTruncated").as_deref() {
        Ok("true") => Ok(true),
        Ok("false") => Ok(false),
        _ => Err(Error::Malformed(call.operation)),
    }
}

/// The first and the last position and the whole length in `bytes 0-9/200`.
fn content_range(value: &str) -> Option<(u64, u64, u64)> {
    let (range, total) = value.strip_prefix("bytes ")?.split_once('/')?;
    let (first, last) = range.split_once('-')?;
    Some((first.parse().ok()?, last.parse().ok()?, total.parse().ok()?))
}
