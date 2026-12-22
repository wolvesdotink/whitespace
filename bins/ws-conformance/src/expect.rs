//! What a check expects of one answer. Each function fails with a sentence
//! that names what it expected and what it got.

use std::fmt::Display;

use ws_protocol::{ContentId, MediaType};

use crate::client::Response;

pub(crate) type Checked = Result<(), String>;

pub(crate) fn differs(expected: impl Display, got: impl Display) -> String {
    format!("expected {expected}, got {got}")
}

pub(crate) fn status(r: &Response, expected: u16) -> Checked {
    if r.status.as_u16() == expected {
        Ok(())
    } else {
        Err(differs(expected, r.status))
    }
}

pub(crate) fn body(r: &Response, expected: &[u8]) -> Checked {
    if r.body == expected {
        Ok(())
    } else {
        Err(differs(
            format!("the {} bytes asked for", expected.len()),
            format!("{} other bytes", r.body.len()),
        ))
    }
}

/// The value of `name`, if `ok` holds for it.
fn header_where(r: &Response, name: &str, expected: &str, ok: impl Fn(&str) -> bool) -> Checked {
    match r.header(name) {
        Some(value) if ok(value) => Ok(()),
        value => Err(differs(
            format!("{name}: {expected}"),
            value.unwrap_or("no such header"),
        )),
    }
}

/// A header whose value is exactly `expected`.
pub(crate) fn header(r: &Response, name: &str, expected: &str) -> Checked {
    header_where(r, name, expected, |value| value == expected)
}

/// A header whose value is a case-insensitive token.
pub(crate) fn token(r: &Response, name: &str, expected: &str) -> Checked {
    header_where(r, name, expected, |v| v.eq_ignore_ascii_case(expected))
}

/// A list header that names each of `tokens`, in any case and order.
pub(crate) fn tokens(r: &Response, name: &str, tokens: &[&str]) -> Checked {
    tokens.iter().try_for_each(|token| {
        header_where(r, name, token, |value| {
            value
                .split(',')
                .any(|part| part.trim().eq_ignore_ascii_case(token))
        })
    })
}

/// `Access-Control-Allow-Methods` with each of `methods`. Method names are
/// case-sensitive (RFC 9110, section 9.1), unlike other tokens.
pub(crate) fn methods(r: &Response, methods: &[&str]) -> Checked {
    methods.iter().try_for_each(|method| {
        header_where(r, "access-control-allow-methods", method, |value| {
            value.split(',').any(|part| part.trim() == *method)
        })
    })
}

/// A media type may carry parameters and is case-insensitive (RFC 9110,
/// section 8.3.1).
pub(crate) fn media_type(r: &Response, expected: &str) -> Checked {
    header_where(r, "content-type", expected, |value| {
        let essence = value.split(';').next().unwrap_or("");
        essence.trim().eq_ignore_ascii_case(expected)
    })
}

pub(crate) fn no_store(r: &Response) -> Checked {
    tokens(r, "cache-control", &["no-store"])
}

/// A refusal with a problem body, section 9.
pub(crate) fn problem(r: &Response, expected: u16, code: &str) -> Checked {
    status(r, expected)?;
    media_type(r, "application/problem+json")?;
    let problem: serde_json::Value =
        serde_json::from_slice(&r.body).map_err(|x| differs("valid JSON", x))?;
    let member = |name: &str| problem.get(name).unwrap_or(&serde_json::Value::Null);
    for (name, value) in [
        ("type", serde_json::Value::from("about:blank")),
        ("status", expected.into()),
        ("code", code.into()),
    ] {
        if *member(name) != value {
            return Err(differs(
                format!("{name}: {value}"),
                format!("{name}: {}", member(name)),
            ));
        }
    }
    if member("title").as_str().unwrap_or("").is_empty() {
        return Err(differs("a title", "none"));
    }
    Ok(())
}

/// A refusal of the object endpoint, which no cache may keep.
pub(crate) fn object_problem(r: &Response, expected: u16, code: &str) -> Checked {
    problem(r, expected, code)?;
    no_store(r)
}

/// The answer to `HEAD` where a `GET` gets [`object_problem`].
pub(crate) fn object_problem_head(r: &Response, expected: u16) -> Checked {
    status(r, expected)?;
    media_type(r, "application/problem+json")?;
    body(r, b"")?;
    no_store(r)
}

/// The headers of an object, section 8.3, on an answer of `len` bytes.
pub(crate) fn object_headers(r: &Response, len: usize, id: ContentId) -> Checked {
    header(r, "content-length", &len.to_string())?;
    media_type(r, MediaType::Jpeg.mime().unwrap_or(""))?;
    header(r, "etag", &etag(id))?;
    token(r, "accept-ranges", "bytes")?;
    no_store(r)?;
    token(r, "x-content-type-options", "nosniff")?;
    header(r, "content-security-policy", "sandbox; default-src 'none'")?;
    object_cors(r)?;
    header(r, "cross-origin-resource-policy", "cross-origin")
}

pub(crate) fn etag(id: ContentId) -> String {
    format!("\"{}\"", id.to_text())
}

pub(crate) fn object_cors(r: &Response) -> Checked {
    header(r, "access-control-allow-origin", "*")?;
    let exposed = ["Content-Range", "Accept-Ranges", "ETag", "Retry-After"];
    tokens(r, "access-control-expose-headers", &exposed)
}

pub(crate) fn upload_cors(r: &Response) -> Checked {
    header(r, "access-control-allow-origin", "*")?;
    tokens(r, "access-control-expose-headers", &["Retry-After"])
}

/// A 206 with the bytes `first` to `last` of `object`.
pub(crate) fn part(
    r: &Response,
    object: &[u8],
    first: usize,
    last: usize,
    id: ContentId,
) -> Checked {
    let expected = object
        .get(first..=last)
        .ok_or("the range is outside the object")?;
    status(r, 206)?;
    body(r, expected)?;
    let range = format!("bytes {first}-{last}/{}", object.len());
    token(r, "content-range", &range)?;
    object_headers(r, expected.len(), id)
}
