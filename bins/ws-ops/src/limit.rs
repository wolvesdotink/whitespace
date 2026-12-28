//! How many requests the service serves at once.

use std::sync::Arc;

use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use tokio::sync::Semaphore;
use ws_core::Problem;

use crate::problems::retry_after;

/// The requests served at once. The service shares its server and its
/// database with the hub, and serves a few operators.
pub(crate) const AT_ONCE: usize = 8;

/// The longest body read. No route takes one.
const MAX_BODY: usize = 1024;

/// Serves a request while one of the `places` is free, and answers 503
/// otherwise. The body is read before, so a caller who sends it slowly
/// holds no place.
pub(crate) async fn at_once(
    State(places): State<Arc<Semaphore>>,
    request: Request,
    next: Next,
) -> Response {
    let (parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, MAX_BODY).await else {
        return Problem::new(StatusCode::PAYLOAD_TOO_LARGE).into_response();
    };
    let Ok(_place) = places.try_acquire() else {
        let busy = Problem::new(StatusCode::SERVICE_UNAVAILABLE)
            .with_detail("The service serves other requests now. Try again after Retry-After.");
        return retry_after(busy.into_response(), 1);
    };
    next.run(Request::from_parts(parts, Body::from(body))).await
}
