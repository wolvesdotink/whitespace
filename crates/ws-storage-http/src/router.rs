//! The provider's HTTP API: one handler that routes by path, so that the
//! version prefix, `405` with `Allow` and the CORS preflights follow the
//! binding exactly.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use futures_util::StreamExt;
use http_body_util::BodyExt;
use ws_protocol::ContentId;
use ws_protocol::http::{GRANT_HEADER, LeaseBatch, LeaseBatchAnswer, LeaseResult, ProblemCode};
use ws_protocol::limits::{MAX_GRANT_HEADER_LEN, MAX_LEASE_BATCH_LEN};
use ws_storage::{
    Download, KeySource, ProviderError, Refusal, StateStore, StorageBackend, SystemClock,
};

use crate::Shared;
use crate::conditional::{self, Precondition};
use crate::problem::{code_of, problem};
use crate::serve::{ConnectionAbort, DownloadTicket};

/// Media types of section 1 of the binding.
pub(crate) const OCTET_STREAM: &str = "application/octet-stream";
pub(crate) const LEASE_BATCH: &str = "application/vnd.whitespace.lease-batch";
pub(crate) const LEASE_BATCH_ANSWER: &str = "application/vnd.whitespace.lease-batch-answer";
pub(crate) const PROVIDER_DESCRIPTION: &str = "application/vnd.whitespace.provider-description";

/// What a path names.
#[derive(Debug, PartialEq, Eq)]
enum Route<'a> {
    Description,
    Uploads,
    Leases,
    Object(&'a str),
    UnknownVersion,
    NotFound,
}

impl<'a> Route<'a> {
    /// Section 3.3: every path but the description starts with `/v` and
    /// the protocol version in decimal. A version the provider does not
    /// speak gives `unknown_protocol_version` whatever the rest of the
    /// path. The provider speaks version 1, written `1`.
    fn of(path: &'a str) -> Self {
        if path == "/provider" {
            return Self::Description;
        }
        let Some(rest) = path.strip_prefix("/v") else {
            return Self::NotFound;
        };
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        // The digits are ASCII, so they end on a character boundary.
        let Some((version, rest)) = rest.split_at_checked(digits) else {
            return Self::NotFound;
        };
        if version.is_empty() || !(rest.is_empty() || rest.starts_with('/')) {
            return Self::NotFound;
        }
        if version != "1" {
            return Self::UnknownVersion;
        }
        match rest {
            "/uploads" => Self::Uploads,
            "/leases" => Self::Leases,
            _ => match rest.strip_prefix("/objects/") {
                Some(id) if !id.is_empty() && !id.contains('/') => Self::Object(id),
                _ => Self::NotFound,
            },
        }
    }

    /// The methods the path takes, for `Allow`.
    fn allow(&self) -> &'static str {
        match self {
            Self::Description => "GET, HEAD",
            Self::Uploads => "POST, OPTIONS",
            Self::Leases => "POST",
            Self::Object(_) => "GET, HEAD, OPTIONS",
            Self::UnknownVersion | Self::NotFound => "",
        }
    }
}

/// The one handler of the router.
pub(crate) async fn dispatch<B, S, K, C>(
    State(shared): State<Arc<Shared<B, S, K, C>>>,
    request: Request,
) -> Response
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    let path = request.uri().path().to_owned();
    let method = request.method().clone();
    let route = Route::of(&path);
    let preflight = method == Method::OPTIONS
        && request
            .headers()
            .contains_key(header::ACCESS_CONTROL_REQUEST_METHOD);
    let mut response = match (&route, &method) {
        (Route::NotFound, _) => shared.problem(&method, "not_found"),
        (Route::UnknownVersion, _) => shared.problem(&method, "unknown_protocol_version"),
        (Route::Uploads, &Method::POST) => upload(&shared, request).await,
        (Route::Uploads, &Method::OPTIONS) if preflight => {
            preflight_answer("POST", "Whitespace-Grant, Content-Type")
        }
        (Route::Leases, &Method::POST) => leases(&shared, request).await,
        (Route::Object(id), &Method::GET | &Method::HEAD) => object(&shared, request, id).await,
        (Route::Object(id), &Method::OPTIONS) if preflight => {
            // A preflight answers for any syntactically valid content id,
            // served or not, without checking anything else.
            match ContentId::from_text(id) {
                Ok(_) => preflight_answer("GET, HEAD", "Range"),
                Err(error) => shared.problem(&method, error.code()),
            }
        }
        (Route::Description, &Method::GET | &Method::HEAD) => shared.description(&method),
        _ => {
            let mut response = shared.problem(&method, "method_not_allowed");
            response
                .headers_mut()
                .insert(header::ALLOW, HeaderValue::from_static(route.allow()));
            response
        }
    };
    cors(&route, response.headers_mut());
    response
}

/// The CORS headers of section 3.4 on every answer of the upload, object
/// and description endpoints, and the object endpoint's headers that
/// every one of its answers carries (section 8), with the reservation of
/// text and data mining that the hub's API sends too (see the root README).
fn cors(route: &Route<'_>, headers: &mut HeaderMap) {
    let expose = match route {
        Route::Uploads => Some("Retry-After"),
        Route::Object(_) => Some("Content-Range, Accept-Ranges, ETag, Retry-After"),
        Route::Description => None,
        _ => return,
    };
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    if let Some(expose) = expose {
        headers.insert(
            header::ACCESS_CONTROL_EXPOSE_HEADERS,
            HeaderValue::from_static(expose),
        );
    }
    if matches!(route, Route::Object(_)) {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        headers.insert(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        );
        headers.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("sandbox; default-src 'none'"),
        );
        headers.insert(
            HeaderName::from_static("cross-origin-resource-policy"),
            HeaderValue::from_static("cross-origin"),
        );
        headers.insert(
            HeaderName::from_static("tdm-reservation"),
            HeaderValue::from_static("1"),
        );
    }
}

/// A preflight answer: 204 without checking a grant or credentials.
fn preflight_answer(methods: &'static str, allow_headers: &'static str) -> Response {
    let mut response = StatusCode::NO_CONTENT.into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static(methods),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static(allow_headers),
    );
    headers.insert(
        header::ACCESS_CONTROL_MAX_AGE,
        HeaderValue::from_static("600"),
    );
    response
}

/// Whether a request's `Content-Type`, if it has one, names `expected`.
/// Parameters are ignored, and so is case. A request without the header
/// passes, as a browser that sends a `Blob` without a type does.
fn content_type_is(headers: &HeaderMap, expected: &str) -> bool {
    let Some(value) = headers.get(header::CONTENT_TYPE) else {
        return true;
    };
    let Ok(value) = value.to_str() else {
        return false;
    };
    let essence = value.split(';').next().unwrap_or("").trim();
    essence.eq_ignore_ascii_case(expected)
}

/// The `Content-Length` of a request: `Ok(None)` without one, `Err` for a
/// value that is not a decimal number. Hyper refuses conflicting framing
/// headers before a handler runs.
fn content_length(headers: &HeaderMap) -> Result<Option<u64>, ()> {
    match headers.get(header::CONTENT_LENGTH) {
        None => Ok(None),
        Some(value) => value
            .to_str()
            .ok()
            .and_then(|text| text.parse::<u64>().ok())
            .map(Some)
            .ok_or(()),
    }
}

/// An upload, section 5.3 of the binding, in its order of steps.
async fn upload<B, S, K, C>(shared: &Shared<B, S, K, C>, request: Request) -> Response
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    let method = Method::POST;
    // Every refusal of an upload closes the connection: the body may be
    // unread, and HTTP lets a server close instead of reading it.
    let refuse = |code: &str| {
        let mut response = shared.problem(&method, code);
        response
            .headers_mut()
            .insert(header::CONNECTION, HeaderValue::from_static("close"));
        response
    };
    if !shared.provider.recovered() {
        return refuse("unavailable");
    }
    let headers = request.headers();
    // Step 1.
    let mut grants = headers.get_all(GRANT_HEADER).iter();
    let Some(grant) = grants.next() else {
        return refuse("missing_grant");
    };
    if grants.next().is_some() {
        return refuse("malformed");
    }
    // Step 2. The length goes first, before the value is read as text.
    if grant.len() > MAX_GRANT_HEADER_LEN {
        return refuse("over_limit");
    }
    let envelope = match grant
        .to_str()
        .map_err(|_| ws_protocol::Error::Malformed)
        .and_then(ws_protocol::http::decode_grant_header)
    {
        Ok(envelope) => envelope,
        Err(error) => return refuse(error.code()),
    };
    // Step 3.
    let declared = match content_length(headers) {
        Ok(Some(len)) => len,
        Ok(None) => return refuse("length_required"),
        Err(()) => return refuse("malformed"),
    };
    if declared > shared.limits.max_object_size {
        return refuse("too_large");
    }
    if !content_type_is(headers, OCTET_STREAM) {
        return refuse("unsupported_media_type");
    }
    // An overload refuses before the grant id is reserved, so the grant
    // stays as it was.
    let Ok(_permit) = shared.uploads.clone().try_acquire_owned() else {
        return refuse("unavailable");
    };
    // Step 4: the steps of storage section 10.3 before the first byte.
    let mut upload = match shared
        .provider
        .start_upload(&envelope, Some(declared))
        .await
    {
        Ok(upload) => upload,
        Err(error) => return refuse(code_of(&error)),
    };
    // Step 5: only now is the body read. Hyper sends `100 Continue` when
    // the body is first polled, if the client asked for it.
    let deadline = upload
        .grant()
        .expires_at
        .saturating_add(ws_protocol::limits::MAX_CLOCK_SKEW_SECS);
    let clock = shared.provider.system_clock();
    let idle = shared.limits.upload_idle_timeout;
    let mut body = request.into_body();
    loop {
        // Storage section 10.3: an upload completes only before its
        // completion deadline, so receiving stops there.
        let now = clock.now();
        let until_deadline = match deadline.as_secs().checked_sub(now.as_secs()) {
            None | Some(0) => {
                upload.abort().await;
                return refuse("expired");
            }
            Some(left) => Duration::from_secs(left),
        };
        let frame = tokio::select! {
            frame = tokio::time::timeout(idle, body.frame()) => frame,
            () = tokio::time::sleep(until_deadline) => continue,
        };
        match frame {
            // Section 5.6: no byte for too long. The transfer ended early.
            Err(_) => {
                upload.abort().await;
                return refuse("request_timeout");
            }
            Ok(None) => break,
            // The body ended before `Content-Length` bytes came: the
            // transfer ended early, and the bytes have another size. The
            // client is usually gone and gets no answer.
            Ok(Some(Err(_))) => {
                upload.abort().await;
                return refuse("size_mismatch");
            }
            Ok(Some(Ok(frame))) => {
                if let Ok(data) = frame.into_data()
                    && let Err(error) = upload.write(&data).await
                {
                    return refuse(code_of(&error));
                }
            }
        }
    }
    // Steps 6 and 7.
    match upload.finish().await {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => refuse(code_of(&error)),
    }
}

/// Reads a whole body of at most `cap` bytes, with the idle timeout
/// between frames. `Err` holds the problem code.
async fn read_capped(body: Body, cap: usize, idle: Duration) -> Result<Vec<u8>, &'static str> {
    let mut body = body;
    let mut out = Vec::new();
    loop {
        match tokio::time::timeout(idle, body.frame()).await {
            Err(_) => return Err("request_timeout"),
            Ok(None) => return Ok(out),
            Ok(Some(Err(_))) => return Err("malformed"),
            Ok(Some(Ok(frame))) => {
                if let Ok(data) = frame.into_data() {
                    if out.len().saturating_add(data.len()) > cap {
                        return Err("too_large");
                    }
                    out.extend_from_slice(&data);
                }
            }
        }
    }
}

/// A lease batch, section 6 of the binding.
async fn leases<B, S, K, C>(shared: &Shared<B, S, K, C>, request: Request) -> Response
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    let method = Method::POST;
    // Section 6.2: before restart recovery, the whole request.
    if !shared.provider.recovered() {
        return shared.problem(&method, "unavailable");
    }
    // Section 10: an overload refuses the whole batch, before its body.
    let Ok(permit) = Arc::clone(&shared.lease_batches).try_acquire_owned() else {
        return shared.problem(&method, "unavailable");
    };
    let headers = request.headers();
    // Section 6.1: a body above the cap is refused before parsing, here
    // even before reading it when its length says so. Every other check
    // comes after the body was read within the cap, so that a body above
    // it gets `too_large` whatever its framing.
    match content_length(headers) {
        Ok(Some(len)) if len > MAX_LEASE_BATCH_LEN as u64 => {
            return shared.problem(&method, "too_large");
        }
        Err(()) => return shared.problem(&method, "malformed"),
        _ => {}
    }
    let media_type_ok = content_type_is(headers, LEASE_BATCH);
    let body = match tokio::time::timeout(
        shared.limits.lease_body_timeout,
        read_capped(
            request.into_body(),
            MAX_LEASE_BATCH_LEN,
            shared.limits.upload_idle_timeout,
        ),
    )
    .await
    {
        Ok(Ok(body)) => body,
        Ok(Err(code)) => return shared.problem(&method, code),
        Err(_) => return shared.problem(&method, "request_timeout"),
    };
    if !media_type_ok {
        return shared.problem(&method, "unsupported_media_type");
    }
    let batch = match LeaseBatch::from_request_body(&body, shared.limits.max_lease_batch) {
        Ok(batch) => batch,
        Err(code) => return shared.problem(&method, code.as_str()),
    };
    // Each lease after the one before it, each durable before the answer.
    // The leases are handled in a task that holds the permit, so a batch
    // whose client went away still counts until its last lease was
    // handled, and the work the provider does for batches stays bounded.
    let provider = shared.provider.clone();
    let handled = tokio::spawn(async move {
        let _permit = permit;
        let mut results = Vec::with_capacity(batch.leases().len());
        for lease in batch.leases() {
            let result = match provider.accept_lease(lease).await {
                Ok(acknowledgement) => LeaseResult::Acknowledged(acknowledgement),
                Err(error) => LeaseResult::Refused(
                    ProblemCode::new(code_of(&error)).unwrap_or_else(|_| ProblemCode::too_large()),
                ),
            };
            results.push(result);
        }
        results
    });
    let Ok(results) = handled.await else {
        return shared.problem(&method, "provider_failure");
    };
    let answer = match LeaseBatchAnswer::new(results).and_then(|answer| answer.to_bytes()) {
        Ok(answer) => answer,
        Err(_) => return shared.problem(&method, "provider_failure"),
    };
    (
        StatusCode::OK,
        [(
            header::CONTENT_TYPE,
            HeaderValue::from_static(LEASE_BATCH_ANSWER),
        )],
        answer,
    )
        .into_response()
}

/// The query of a download that counts for no account (section 8.1).
const UNATTRIBUTED: &str = "attribution=none";

/// A download, section 8 of the binding.
async fn object<B, S, K, C>(shared: &Shared<B, S, K, C>, request: Request, id: &str) -> Response
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    let method = request.method().clone();
    let content_id = match ContentId::from_text(id) {
        Ok(content_id) => content_id,
        Err(error) => return shared.problem(&method, error.code()),
    };
    if !shared.provider.recovered() {
        return shared.problem(&method, "unavailable");
    }
    // A download over the limit is refused as an overload, never as 404.
    let Ok(permit) = shared.downloads.clone().try_acquire_owned() else {
        return shared.problem(&method, "unavailable");
    };
    // The serving check comes first: an object the provider does not serve
    // is not found, whatever the preconditions and the range.
    let mut download = match shared.provider.open_range(content_id, None).await {
        Ok(download) => download,
        Err(error) => return shared.problem(&method, code_of(&error)),
    };
    if request.uri().query() == Some(UNATTRIBUTED) {
        download = download.unattributed();
    }
    let etag = format!("\"{}\"", content_id.to_text());
    let headers = request.headers();
    // Then the preconditions of RFC 9110 section 13.2.2, in its order.
    match conditional::evaluate(headers, &etag) {
        Precondition::Pass => {}
        Precondition::Failed => return shared.problem(&method, "precondition_failed"),
        Precondition::NotModified => {
            let mut response = StatusCode::NOT_MODIFIED.into_response();
            insert_etag(response.headers_mut(), &etag);
            return response;
        }
    }
    // Then `If-Range` and the range, on GET only. A range that is honoured
    // gets 206, also one that covers the whole object (RFC 9110 section
    // 14.2); the binding names no other answer for it.
    let size = download.object_size();
    let mut honoured = false;
    if method == Method::GET
        && let Some(request) = conditional::requested_range(headers, &etag)
    {
        if download.narrow(request).is_err() {
            let mut response = shared.problem(&method, "range_not_satisfiable");
            if let Ok(value) = HeaderValue::from_str(&format!("bytes */{size}")) {
                response.headers_mut().insert(header::CONTENT_RANGE, value);
            }
            return response;
        }
        honoured = true;
    }
    let range = download.range();
    let status = if honoured {
        StatusCode::PARTIAL_CONTENT
    } else {
        StatusCode::OK
    };
    // A resolved range never ends before it starts.
    let Some(length) = range.end.checked_sub(range.start) else {
        return shared.problem(&method, "provider_failure");
    };
    let mut builder = Response::builder()
        .status(status)
        .header(header::CONTENT_LENGTH, length)
        .header(
            header::CONTENT_TYPE,
            download.media_type().mime().unwrap_or(OCTET_STREAM),
        )
        .header(header::ACCEPT_RANGES, "bytes");
    // A resolved range is never empty, so it has a last byte.
    if status == StatusCode::PARTIAL_CONTENT {
        let Some(last) = range.end.checked_sub(1) else {
            return shared.problem(&method, "provider_failure");
        };
        builder = builder.header(
            header::CONTENT_RANGE,
            format!("bytes {}-{last}/{size}", range.start),
        );
    }
    let body = if method == Method::HEAD {
        Body::empty()
    } else {
        stream_body(
            shared,
            download,
            request.extensions().get::<ConnectionAbort>(),
            permit,
        )
    };
    let mut response = builder
        .body(body)
        .unwrap_or_else(|_| shared.problem(&method, "provider_failure"));
    insert_etag(response.headers_mut(), &etag);
    response
}

fn insert_etag(headers: &mut HeaderMap, etag: &str) {
    if let Ok(value) = HeaderValue::from_str(etag) {
        headers.insert(header::ETAG, value);
    }
}

/// The body of a download. It ends, with an error that makes the server
/// close the connection or reset the stream, when the provider observes
/// that the object stopped being live (section 8.3). With a
/// [`ConnectionAbort`] from
/// [`serve`](crate::serve), the download's end signal also closes the
/// connection, inside the step that sets it, while a slow client keeps
/// the body from being polled.
///
/// A chunk that the body handed to the server before the signal and that
/// still waits in the server's buffer is covered too: the server writes
/// it to the transport only through the connection's [`TrackedIo`], under
/// the lock that the signal's abort takes, and the download stays active
/// until the transport took that chunk. Once the end callback records
/// the request, the adapter refuses further transport calls while the
/// download is active. A call admitted before the request was recorded
/// may run to completion. The body rejects a chunk when the final provider
/// check sees that the download has ended. The transport gate covers an
/// end signal that races with handing over the chunk.
///
/// The download's slot lasts until the transport took the last byte of
/// the answer, or the connection closed. The body knows the answer's
/// length, so when it yields the last chunk it hands the ticket, which
/// holds the slot, to the connection, before the server buffers that
/// chunk: those bytes are not yet handed to the transport. The next flush
/// that finds the server's buffer empty, which is the one that drains
/// that chunk at the latest, completes the download, also when the server
/// flushes before it drops the body, as hyper does with a chunk at least
/// as large as its buffer. Once completed, the download's signal closes
/// the connection no more.
///
/// [`TrackedIo`]: crate::TrackedIo
fn stream_body<B, S, K, C>(
    shared: &Shared<B, S, K, C>,
    download: Download<B, S, K, C>,
    abort: Option<&ConnectionAbort>,
    permit: tokio::sync::OwnedSemaphorePermit,
) -> Body
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    let reset = Arc::new(AtomicBool::new(false));
    let counters = Arc::clone(&shared.counters);
    let note_reset = {
        let reset = Arc::clone(&reset);
        let counters = Arc::clone(&counters);
        move || {
            if !reset.swap(true, Ordering::SeqCst) {
                counters.streams_reset.fetch_add(1, Ordering::SeqCst);
            }
        }
    };
    // With a connection, the ticket holds the slot until the transport
    // took the last byte. Without one, the slot goes with the body.
    let (ticket, permit) = match abort {
        Some(abort) => (
            Some(abort.watch_download(
                |callback| download.on_end(callback),
                download.ended(),
                shared.limits.download_write_timeout,
                Box::new(permit),
                note_reset.clone(),
            )),
            None,
        ),
        None => (None, Some(permit)),
    };
    let state = Streaming {
        ended: Box::pin(download.ended()),
        download,
        _ticket: ticket,
        _permit: permit,
    };
    let stream = futures_util::stream::unfold(Some(state), move |state| {
        let note_reset = note_reset.clone();
        let counters = Arc::clone(&counters);
        async move {
            let mut state = state?;
            let next = tokio::select! {
                biased;
                () = &mut state.ended => Err(()),
                chunk = state.download.next_chunk() => match chunk {
                    Ok(Some(bytes)) => Ok(Some(Bytes::from(bytes))),
                    Ok(None) => Ok(None),
                    Err(ProviderError::Refused(Refusal::NotFound)) => Err(()),
                    Err(error) => {
                        tracing::warn!(%error, "a download failed");
                        return Some((Err(std::io::Error::other("storage failed")), None));
                    }
                },
            };
            match next {
                Ok(Some(bytes)) => {
                    counters
                        .bytes_sent
                        .fetch_add(bytes.len() as u64, Ordering::SeqCst);
                    if state.download.remaining() > 0 {
                        return Some((Ok(bytes), Some(state)));
                    }
                    // The last chunk: the ticket goes to the connection now,
                    // before the server buffers the chunk, so that the
                    // flush that drains the chunk completes the download.
                    // The server may flush a large chunk before it drops
                    // the body.
                    drop(state);
                    Some((Ok(bytes), None))
                }
                Ok(None) => None,
                Err(()) => {
                    note_reset();
                    Some((
                        Err(std::io::Error::other("the object is no longer served")),
                        None,
                    ))
                }
            }
        }
    });
    Body::from_stream(stream.boxed())
}

struct Streaming<B, S, K, C> {
    download: Download<B, S, K, C>,
    ended: std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>,
    _ticket: Option<DownloadTicket>,
    _permit: Option<tokio::sync::OwnedSemaphorePermit>,
}

impl<B, S, K, C> Shared<B, S, K, C>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    pub(crate) fn problem(&self, method: &Method, code: &str) -> Response {
        problem(method, code, self.limits.retry_after)
    }

    /// The provider description, section 3.2.
    fn description(&self, method: &Method) -> Response {
        let mut response = if method == Method::HEAD {
            let mut response = StatusCode::OK.into_response();
            response.headers_mut().insert(
                header::CONTENT_LENGTH,
                HeaderValue::from(self.description.len()),
            );
            response
        } else {
            (StatusCode::OK, self.description.clone()).into_response()
        };
        let headers = response.headers_mut();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static(PROVIDER_DESCRIPTION),
        );
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("max-age=300"),
        );
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes() {
        assert_eq!(Route::of("/provider"), Route::Description);
        assert_eq!(Route::of("/v1/uploads"), Route::Uploads);
        assert_eq!(Route::of("/v1/leases"), Route::Leases);
        assert_eq!(Route::of("/v1/objects/ab"), Route::Object("ab"));
        for path in [
            "/v2/uploads",
            "/v0/leases",
            "/v01/uploads",
            "/v2",
            "/v12/x/y",
        ] {
            assert_eq!(Route::of(path), Route::UnknownVersion, "{path}");
        }
        for path in [
            "/",
            "/v",
            "/vx/uploads",
            "/v1",
            "/v1/",
            "/v1/uploads/",
            "/v1/objects/",
            "/v1/objects/a/b",
            "/v1x/uploads",
            "/provider/",
            "/uploads",
        ] {
            assert_eq!(Route::of(path), Route::NotFound, "{path}");
        }
    }
}
