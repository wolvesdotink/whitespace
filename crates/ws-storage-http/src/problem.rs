//! The error answers of section 9 of the binding.

use std::time::Duration;

use axum::body::Body;
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use ws_core::Problem;
use ws_storage::{ProviderError, Refusal, StorageError};

/// The status of a problem code, by the two tables of section 9. A code
/// the tables do not list is a failure of the provider. `storage_full`
/// has no status of its own: it appears only inside a 200 lease batch
/// answer, so as the code of a whole answer it would be a failure.
pub fn status_of(code: &str) -> StatusCode {
    match code {
        "malformed"
        | "over_limit"
        | "unknown_version"
        | "unknown_critical_extension"
        | "unsupported_algorithm"
        | "unknown_media_type"
        | "wrong_structure_type"
        | "missing_grant" => StatusCode::BAD_REQUEST,
        "wrong_signer" | "bad_signature" | "not_yet_valid" | "expired" | "wrong_provider"
        | "delisted" | "account_not_served" => StatusCode::FORBIDDEN,
        "not_found" | "unknown_protocol_version" => StatusCode::NOT_FOUND,
        "method_not_allowed" => StatusCode::METHOD_NOT_ALLOWED,
        "request_timeout" => StatusCode::REQUEST_TIMEOUT,
        "grant_in_use" | "reservation_lost" | "offset_mismatch" => StatusCode::CONFLICT,
        "length_required" => StatusCode::LENGTH_REQUIRED,
        "too_large" => StatusCode::PAYLOAD_TOO_LARGE,
        "unsupported_media_type" => StatusCode::UNSUPPORTED_MEDIA_TYPE,
        "range_not_satisfiable" => StatusCode::RANGE_NOT_SATISFIABLE,
        // Section 9 lists it for an If-Match that names no entity tag of
        // the object (RFC 9110 section 13.1.1).
        "precondition_failed" => StatusCode::PRECONDITION_FAILED,
        "size_mismatch" | "hash_mismatch" => StatusCode::UNPROCESSABLE_ENTITY,
        "rate_limited" => StatusCode::TOO_MANY_REQUESTS,
        "unavailable" => StatusCode::SERVICE_UNAVAILABLE,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// The problem code of a provider error: the refusal's code, `unavailable`
/// before restart recovery and while the storage does not answer, and
/// `provider_failure` for a failure of the provider's storage.
pub fn code_of(error: &ProviderError) -> &'static str {
    match error {
        ProviderError::Refused(refusal) => refusal_code(*refusal),
        ProviderError::NotRecovered | ProviderError::Storage(StorageError::Unavailable(_)) => {
            "unavailable"
        }
        _ => "provider_failure",
    }
}

/// The code of a refusal. A code that is never sent over HTTP, such as
/// `cursor_mismatch`, cannot come from the provider's request paths; if it
/// did, it would be the provider's own failure.
fn refusal_code(refusal: Refusal) -> &'static str {
    match refusal.code() {
        "manifest_mismatch" | "unknown_source" | "lease_mismatch" | "cursor_mismatch"
        | "signing" => "provider_failure",
        code => code,
    }
}

/// An error answer with the problem details of section 9 for `code`.
///
/// `GET` and `HEAD` get the same status and the same headers, with the
/// `Content-Length` of the problem body (section 8.1). Only the `HEAD`
/// answer leaves the body out.
pub fn problem(method: &Method, code: &str, retry_after: Duration) -> Response {
    let status = status_of(code);
    let bytes = serde_json::to_vec(&Problem::new(status).with_code(code)).unwrap_or_default();
    let len = bytes.len();
    let body = if method == Method::HEAD {
        Body::empty()
    } else {
        Body::from(bytes)
    };
    let mut response = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, ws_core::PROBLEM_JSON)
        .header(header::CONTENT_LENGTH, len)
        .body(body)
        .unwrap_or_else(|_| status.into_response());
    if matches!(
        status,
        StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE
    ) {
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, retry_after_value(retry_after));
    }
    response
}

/// A `Retry-After` value in whole seconds, at least 1.
pub fn retry_after_value(after: Duration) -> HeaderValue {
    HeaderValue::from(after.as_secs().max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_never_sent_over_http_are_failures() {
        for error in [
            ws_protocol::Error::CursorMismatch,
            ws_protocol::Error::LeaseMismatch,
            ws_protocol::Error::ManifestMismatch,
            ws_protocol::Error::UnknownSource,
        ] {
            let error = ProviderError::Refused(Refusal::Protocol(error));
            assert_eq!(code_of(&error), "provider_failure");
        }
        for passing in [
            ProviderError::NotRecovered,
            StorageError::Unavailable("no answer".to_owned()).into(),
        ] {
            assert_eq!(code_of(&passing), "unavailable");
        }
    }
}
