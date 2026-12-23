//! Why a call failed.

use std::fmt;

use ws_fetch::FetchError;

/// The operations of the S3 API that the client calls, by their names there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(missing_docs, reason = "the names are those of the S3 API reference")]
pub enum Operation {
    PutObject,
    GetObject,
    DeleteObject,
    ListObjectsV2,
    CreateMultipartUpload,
    UploadPart,
    CompleteMultipartUpload,
    AbortMultipartUpload,
    ListMultipartUploads,
    GetBucketVersioning,
}

impl fmt::Display for Operation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

/// Why a call to the bucket failed. No variant holds a header, a key or a
/// text of the service beyond its error code.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The bucket answers, and holds no object under the key.
    #[error("the bucket holds no such object")]
    NoSuchKey,
    /// The multipart upload is unknown: ended, or never begun.
    #[error("the bucket knows no such upload")]
    NoSuchUpload,
    /// The object ends before the bytes asked for.
    #[error("the object is shorter than the range asked for")]
    OutOfRange,
    /// The bucket could not be reached or broke off its answer. The call may
    /// have had its effect.
    #[error("{0}: no answer from the bucket: {1}")]
    Unreachable(Operation, #[source] FetchError),
    /// The bucket says it cannot answer now. The call may have had its
    /// effect.
    #[error("{0}: the bucket is not available: status {1}, code {2}")]
    Busy(Operation, u16, Code),
    /// The bucket refused the call: the settings are wrong, the bucket is
    /// gone, or it lacks the operation.
    #[error("{0}: the bucket refused: status {1}, code {2}")]
    Refused(Operation, u16, Code),
    /// The answer is not one of the S3 API.
    #[error("{0}: the bucket gave an answer that the S3 API does not know")]
    Malformed(Operation),
}

impl Error {
    /// Whether the same call may succeed a moment later.
    pub(crate) fn is_passing(&self) -> bool {
        matches!(self, Self::Unreachable(..) | Self::Busy(..))
    }
}

/// The error code of an answer: letters and digits, or `none` if the answer
/// holds no such code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Code(String);

impl Code {
    pub(crate) fn new(code: Option<String>) -> Self {
        // The longest code of the reference has 47 letters.
        let known = code.filter(|code| {
            (1..=64).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_alphanumeric())
        });
        Self(known.unwrap_or_else(|| "none".to_owned()))
    }

    /// The code as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Why the settings make no client.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SettingsError {
    /// The URL is neither `https` nor `http` to a loopback address, or it
    /// holds a user, a password, a query, a fragment, a slash at the end or
    /// a character that a bucket's URL does not need.
    #[error("the bucket's URL is not allowed")]
    Url,
    /// The region is empty or holds a character that no region has.
    #[error("the region is not one")]
    Region,
    /// The access key id is empty or holds a character that none has.
    #[error("the access key id is not one")]
    AccessKeyId,
    /// The secret access key is empty or holds a character that none has.
    #[error("the secret access key is not one")]
    SecretAccessKey,
    /// The process cannot speak TLS.
    #[error("{0}")]
    Tls(#[source] FetchError),
}
