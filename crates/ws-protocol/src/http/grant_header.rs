//! The grant envelope in the `Whitespace-Grant` header of an upload.

use crate::{
    Error, base64,
    limits::{MAX_GRANT_HEADER_ENVELOPE_LEN, MAX_GRANT_HEADER_LEN},
};

/// The name of the header that carries the grant envelope of an upload.
pub const GRANT_HEADER: &str = "Whitespace-Grant";

/// The header value for a grant envelope: its base64url encoding without
/// padding.
///
/// # Errors
///
/// [`Error::Malformed`] for an empty envelope, and [`Error::OverLimit`] for
/// one longer than [`MAX_GRANT_HEADER_ENVELOPE_LEN`] bytes, whose value
/// would pass [`MAX_GRANT_HEADER_LEN`] characters. The hub does not issue
/// such a grant, section 5.2 of `docs/protocol/storage-http.md`.
pub fn encode_grant_header(envelope: &[u8]) -> Result<String, Error> {
    if envelope.is_empty() {
        return Err(Error::Malformed);
    }
    if envelope.len() > MAX_GRANT_HEADER_ENVELOPE_LEN {
        return Err(Error::OverLimit);
    }
    Ok(base64::encode(envelope))
}

/// The grant envelope a header value carries. Parse the result with
/// [`SignedGrant::from_bytes`](crate::SignedGrant::from_bytes).
///
/// # Errors
///
/// In this order: [`Error::OverLimit`] for a value longer than
/// [`MAX_GRANT_HEADER_LEN`] characters, and [`Error::Malformed`] for an
/// empty value or anything that is not strict base64url without padding.
pub fn decode_grant_header(value: &str) -> Result<Vec<u8>, Error> {
    if value.len() > MAX_GRANT_HEADER_LEN {
        return Err(Error::OverLimit);
    }
    if value.is_empty() {
        return Err(Error::Malformed);
    }
    base64::decode(value).ok_or(Error::Malformed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn largest_envelope_fills_the_header() {
        let envelope = vec![0xa5; MAX_GRANT_HEADER_ENVELOPE_LEN];
        let value = encode_grant_header(&envelope).unwrap();
        assert_eq!(value.len(), MAX_GRANT_HEADER_LEN);
        assert_eq!(decode_grant_header(&value).unwrap(), envelope);
        assert_eq!(
            encode_grant_header(&vec![0; MAX_GRANT_HEADER_ENVELOPE_LEN + 1]),
            Err(Error::OverLimit)
        );
    }

    #[test]
    fn rejects() {
        assert_eq!(encode_grant_header(&[]), Err(Error::Malformed));
        assert_eq!(decode_grant_header(""), Err(Error::Malformed));
        assert_eq!(decode_grant_header("d3Nz cA"), Err(Error::Malformed));
        assert_eq!(decode_grant_header("d3NzcA=="), Err(Error::Malformed));
        assert_eq!(decode_grant_header("d3Nzc+"), Err(Error::Malformed));
        assert_eq!(
            decode_grant_header(&"A".repeat(MAX_GRANT_HEADER_LEN + 1)),
            Err(Error::OverLimit)
        );
        assert_eq!(decode_grant_header("d3NzcA").unwrap(), b"wssp");
    }
}
