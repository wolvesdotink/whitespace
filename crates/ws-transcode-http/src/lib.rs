//! What the hub and the service that converts videos say to each other, by
//! decision record 0008, and the hub's side of it.
//!
//! One connection is one job. The hub sends `POST /jobs` with a [`Job`] as one
//! line of JSON and then the original. The service answers `200` once it has
//! read the line, before the video, and then a row of [`Frame`]s.
//!
//! [`Transcoders`] is the hub's side. The service writes with [`Frame::head`]
//! and reads with [`Job::from_line`].
//!
//! The hub does not trust the service: every answer is bounded in size and in
//! time, and no word of it reaches an error or a log.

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

mod client;
#[cfg(test)]
mod tests;
mod wire;

pub use client::{Failure, InvalidAddress, Transcoders};
pub use wire::{Asked, Frame, GivenUp, Job, MAX_LINE_BYTES, PATH, WORKING_SECS};
