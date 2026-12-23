//! A client for one S3-compatible bucket. [`Bucket`] holds the operations
//! that the storage backend needs, signs each request and tells apart what
//! the caller must: an object that is not there, and a bucket that is not.

// Bytes from strangers reach this crate. In code outside tests, no index,
// slice, arithmetic, cast or call in the lists of clippy.toml may panic or
// wrap: use get, checked_*, try_from and iterators. See docs/engineering.md,
// "Types that refuse wrong states".
#![cfg_attr(
    not(test),
    warn(
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::string_slice,
        clippy::disallowed_methods,
        clippy::disallowed_macros
    )
)]

mod bucket;
mod error;
mod sign;
#[cfg(feature = "testing")]
pub mod testing;
mod xml;

pub use bucket::{Bucket, Listed, MIN_PART_LEN, Part, Unfinished, UploadId};
pub use error::{Code, Error, Operation, SettingsError};
pub use sign::Credentials;
