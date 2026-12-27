//! What a route reads from a request beside its body, and the answer to a
//! request that made something.

use axum::Json;
use axum::extract::Path;
use axum::extract::rejection::PathRejection;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Serialize;

use crate::{Failure, RefusalCode, SignedRequest, parse_hex};

/// The one id in the path of a route, as the extractor gives it.
pub type PathId = Result<Path<String>, PathRejection>;

/// The two ids in the path of a route, as the extractor gives them.
pub type PathIds = Result<Path<(String, String)>, PathRejection>;

/// The id of a path: exactly 32 lowercase hex digits. `detail` says so when
/// it is not.
pub fn path_id<C: RefusalCode>(path: PathId, detail: &'static str) -> Result<[u8; 16], Failure<C>> {
    path.ok()
        .and_then(|Path(id)| parse_hex(id.as_bytes()))
        .ok_or(Failure::refuse(C::MALFORMED, detail))
}

/// The two ids of a path, each exactly 32 lowercase hex digits.
pub fn path_ids<C: RefusalCode>(path: PathIds) -> Result<([u8; 16], [u8; 16]), Failure<C>> {
    path.ok()
        .and_then(|Path((a, b))| parse_hex(a.as_bytes()).zip(parse_hex(b.as_bytes())))
        .ok_or(Failure::refuse(
            C::MALFORMED,
            "An id is 32 lowercase hex digits.",
        ))
}

/// Refuses a request that has a query.
pub fn no_query<C: RefusalCode>(signed: &SignedRequest) -> Result<(), Failure<C>> {
    query(signed.query_pairs(), []).map(|[]| ())
}

/// Whether the request names an organisation, for a route that acts through
/// [`acting_account`](crate::acting_account). Refuses any other parameter.
pub fn organisation_query<C: RefusalCode>(signed: &SignedRequest) -> Result<bool, Failure<C>> {
    query(signed.query_pairs(), [b"organisation"]).map(|[named]| named.is_some())
}

/// The value of each `allowed` parameter. Refuses any other, and one that
/// is there twice.
pub(crate) fn query<'a, C: RefusalCode, const N: usize>(
    pairs: impl IntoIterator<Item = &'a (Vec<u8>, Vec<u8>)>,
    allowed: [&'static [u8]; N],
) -> Result<[Option<&'a [u8]>; N], Failure<C>> {
    let refused = || {
        Failure::refuse(
            C::MALFORMED,
            "The query has a parameter this endpoint does not take, or one twice.",
        )
    };
    let mut values = [None; N];
    for (name, value) in pairs {
        let slot = allowed
            .iter()
            .zip(&mut values)
            .find_map(|(allowed, slot)| (allowed == name).then_some(slot))
            .ok_or_else(refused)?;
        if slot.replace(value.as_slice()).is_some() {
            return Err(refused());
        }
    }
    Ok(values)
}

/// 201 with `view` and its path in `Location`.
pub fn created<C>(path: &str, view: impl Serialize) -> Result<Response, Failure<C>> {
    let location = HeaderValue::from_str(path)
        .map_err(|_| Failure::Internal("a path that is not a header value"))?;
    Ok((
        StatusCode::CREATED,
        [(header::LOCATION, location)],
        Json(view),
    )
        .into_response())
}
