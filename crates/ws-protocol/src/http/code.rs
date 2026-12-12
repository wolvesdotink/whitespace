//! Problem codes: the stable error codes of problem details and of
//! refusals in a lease batch answer.

use std::fmt;

use crate::{Error, limits::MAX_PROBLEM_CODE_LEN};

/// A machine-readable error code, such as `expired` or `rate_limited`.
///
/// It is the `code` member of a problem details body, and the reason a
/// provider gives for refusing one lease of a batch. Section 9 of
/// `docs/protocol/storage-http.md` lists the codes. A receiver keeps a
/// code it does not know and treats it like a failure without a reason.
///
/// A code is 1 to [`MAX_PROBLEM_CODE_LEN`] bytes: a lowercase ASCII letter,
/// then lowercase letters, digits and `_`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProblemCode(Box<str>);

impl ProblemCode {
    /// Checks and wraps a code.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] for an empty code or a character the rule
    /// forbids, and [`Error::OverLimit`] for a code longer than
    /// [`MAX_PROBLEM_CODE_LEN`] bytes. Length goes first.
    pub fn new(code: &str) -> Result<Self, Error> {
        Self::from_ascii(code.as_bytes())
    }

    pub(crate) fn from_ascii(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > MAX_PROBLEM_CODE_LEN {
            return Err(Error::OverLimit);
        }
        let Some((first, rest)) = bytes.split_first() else {
            return Err(Error::Malformed);
        };
        if !first.is_ascii_lowercase()
            || !rest
                .iter()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
        {
            return Err(Error::Malformed);
        }
        // Every byte is ASCII, so this never fails.
        let text = std::str::from_utf8(bytes).map_err(|_| Error::Malformed)?;
        Ok(Self(text.into()))
    }

    /// `too_large`: a body above a limit of the provider, section 9 of
    /// the HTTP document.
    pub fn too_large() -> Self {
        Self("too_large".into())
    }

    /// The code.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<Error> for ProblemCode {
    /// The code of a protocol error, such as `expired`.
    fn from(error: Error) -> Self {
        Self(error.code().into())
    }
}

impl fmt::Display for ProblemCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_protocol_error_code_is_a_problem_code() {
        for error in [
            Error::Malformed,
            Error::UnknownCriticalExtension,
            Error::Signing,
            Error::LeaseMismatch,
        ] {
            assert_eq!(
                ProblemCode::new(error.code()).unwrap(),
                ProblemCode::from(error)
            );
        }
    }

    #[test]
    fn rules() {
        assert!(ProblemCode::new("a").is_ok());
        assert!(ProblemCode::new("range_not_satisfiable").is_ok());
        assert!(ProblemCode::new("x9_").is_ok());
        assert_eq!(ProblemCode::new(""), Err(Error::Malformed));
        assert_eq!(ProblemCode::new("_a"), Err(Error::Malformed));
        assert_eq!(ProblemCode::new("9a"), Err(Error::Malformed));
        assert_eq!(ProblemCode::new("Expired"), Err(Error::Malformed));
        assert_eq!(ProblemCode::new("a-b"), Err(Error::Malformed));
        assert_eq!(ProblemCode::new("a b"), Err(Error::Malformed));
        assert_eq!(ProblemCode::new("é"), Err(Error::Malformed));
        assert!(ProblemCode::new(&"a".repeat(32)).is_ok());
        assert_eq!(ProblemCode::new(&"a".repeat(33)), Err(Error::OverLimit));
        assert_eq!(ProblemCode::new(&"-".repeat(33)), Err(Error::OverLimit));
    }
}
