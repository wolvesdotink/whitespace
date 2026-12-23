//! Signature Version 4, as the S3 API takes it in an `Authorization`
//! header.

use std::fmt::{self, Write as _};

use aws_lc_rs::{digest, hmac};
use time::OffsetDateTime;

use crate::SettingsError;

/// The key pair that signs the requests.
#[derive(Clone)]
pub struct Credentials {
    access_key_id: String,
    secret_access_key: String,
}

impl Credentials {
    /// The key pair, as the bucket's service gave it out.
    ///
    /// # Errors
    ///
    /// [`SettingsError::AccessKeyId`] or [`SettingsError::SecretAccessKey`]
    /// if one is empty or holds a character that no key has, such as the
    /// line break of a file it was read from.
    pub fn new(access_key_id: String, secret_access_key: String) -> Result<Self, SettingsError> {
        let visible = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_graphic());
        // The slash and the comma end the id in the header.
        if !visible(&access_key_id) || access_key_id.contains(['/', ',']) {
            return Err(SettingsError::AccessKeyId);
        }
        if !visible(&secret_access_key) {
            return Err(SettingsError::SecretAccessKey);
        }
        Ok(Self {
            access_key_id,
            secret_access_key,
        })
    }
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Credentials(<redacted>)")
    }
}

/// What a signature covers.
pub(crate) struct Signed<'a> {
    pub(crate) method: &'a str,
    /// The path as it goes over the wire.
    pub(crate) path: &'a str,
    /// The query as it goes over the wire, its pairs sorted by name.
    pub(crate) query: &'a str,
    /// The headers, lower case and sorted by name. `x-amz-date` holds
    /// `timestamp`.
    pub(crate) headers: &'a [(&'a str, &'a str)],
    /// The SHA-256 of the body, in hex.
    pub(crate) payload: &'a str,
    /// The time of the request, from [`timestamp`].
    pub(crate) timestamp: &'a str,
}

/// The `Authorization` header for `request` to a bucket in `region`.
pub(crate) fn authorization(
    credentials: &Credentials,
    region: &str,
    request: &Signed<'_>,
) -> String {
    let mut names = String::new();
    let mut canonical = format!("{}\n{}\n{}\n", request.method, request.path, request.query);
    for (name, value) in request.headers {
        if !names.is_empty() {
            names.push(';');
        }
        names.push_str(name);
        for part in [name, ":", value.trim(), "\n"] {
            canonical.push_str(part);
        }
    }
    for part in ["\n", &names, "\n", request.payload] {
        canonical.push_str(part);
    }

    let day = request.timestamp.split('T').next().unwrap_or_default();
    let scope = format!("{day}/{region}/s3/aws4_request");
    let to_sign = format!(
        "AWS4-HMAC-SHA256\n{}\n{scope}\n{}",
        request.timestamp,
        sha256(canonical.as_bytes())
    );
    let start = format!("AWS4{}", credentials.secret_access_key);
    let mut key = hmac::Key::new(hmac::HMAC_SHA256, start.as_bytes());
    for part in scope.split('/') {
        let next = hmac::sign(&key, part.as_bytes());
        key = hmac::Key::new(hmac::HMAC_SHA256, next.as_ref());
    }
    let signature = hex(hmac::sign(&key, to_sign.as_bytes()).as_ref());
    format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={names}, Signature={signature}",
        credentials.access_key_id
    )
}

/// `time` in the form of the header `x-amz-date`.
pub(crate) fn timestamp(time: OffsetDateTime) -> String {
    let time = time.to_offset(time::UtcOffset::UTC);
    format!(
        "{:04}{:02}{:02}T{:02}{:02}{:02}Z",
        time.year(),
        u8::from(time.month()),
        time.day(),
        time.hour(),
        time.minute(),
        time.second()
    )
}

/// The SHA-256 of `bytes`, in hex.
pub(crate) fn sha256(bytes: &[u8]) -> String {
    hex(digest::digest(&digest::SHA256, bytes).as_ref())
}

fn hex(bytes: &[u8]) -> String {
    let mut text = String::new();
    for byte in bytes {
        // Writing to a string cannot fail.
        let _ = write!(text, "{byte:02x}");
    }
    text
}

/// `text` for a query or a path: every byte but the unreserved ones of
/// RFC 3986 and those in `keep` as a percent escape.
pub(crate) fn escape(text: &str, keep: &[u8]) -> String {
    let mut escaped = String::new();
    for byte in text.bytes() {
        if is_unreserved(byte) || keep.contains(&byte) {
            escaped.push(char::from(byte));
        } else {
            let _ = write!(escaped, "%{byte:02X}");
        }
    }
    escaped
}

pub(crate) fn is_unreserved(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~')
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The examples of the S3 API reference, "Authenticating Requests: Using
    /// the Authorization Header". Its key pair opens nothing.
    #[test]
    fn signatures_are_those_of_the_api_reference() {
        let credentials = Credentials::new(
            concat!("AKIA", "IOSFODNN7EXAMPLE").to_owned(),
            concat!("wJalrXUtnFEMI/K7MDENG", "/bPxRfiCYEXAMPLEKEY").to_owned(),
        )
        .unwrap();
        let time = OffsetDateTime::from_unix_timestamp(1_369_353_600).unwrap();
        let timestamp = timestamp(time);
        assert_eq!(timestamp, "20130524T000000Z");
        let payload = sha256(b"");
        let host = ("host", "examplebucket.s3.amazonaws.com");
        let hash = ("x-amz-content-sha256", payload.as_str());
        let date = ("x-amz-date", timestamp.as_str());
        let range = [host, ("range", "bytes=0-9"), hash, date];
        let plain = [host, hash, date];
        for (path, query, headers, signature) in [
            (
                "/test.txt",
                "",
                &range[..],
                "f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41",
            ),
            (
                "/",
                "lifecycle=",
                &plain[..],
                "fea454ca298b7da1c68078a5d1bdbfbbe0d65c699e0f91ac7a200a0136783543",
            ),
            (
                "/",
                "max-keys=2&prefix=J",
                &plain[..],
                "34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7",
            ),
        ] {
            let request = Signed {
                method: "GET",
                path,
                query,
                headers,
                payload: &payload,
                timestamp: &timestamp,
            };
            let header = authorization(&credentials, "us-east-1", &request);
            let names: Vec<_> = headers.iter().map(|(name, _)| *name).collect();
            let expected = format!(
                "AWS4-HMAC-SHA256 Credential={}/20130524/us-east-1/s3/aws4_request, \
                 SignedHeaders={}, Signature={signature}",
                credentials.access_key_id,
                names.join(";")
            );
            assert_eq!(header, expected, "{path}?{query}");
        }
    }

    #[test]
    fn a_key_pair_is_whole_and_never_printed() {
        let new = |id: &str, secret: &str| Credentials::new(id.to_owned(), secret.to_owned());
        let printed = format!("{:?}", new("id", "secret").unwrap());
        assert_eq!(printed, "Credentials(<redacted>)");
        for id in ["", "id\n", "i d", "i/d", "i,d"] {
            assert_eq!(new(id, "secret").unwrap_err(), SettingsError::AccessKeyId);
        }
        for secret in ["", "secret\n"] {
            let refused = new("id", secret).unwrap_err();
            assert_eq!(refused, SettingsError::SecretAccessKey);
        }
    }
}
