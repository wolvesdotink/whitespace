//! The integration tests of `ws-storage-http`, in one binary: linking one for each
//! file took most of the build. A new file in this folder needs a line here,
//! which `scripts/rules.mjs` checks (`test-listed`).

mod common;

mod api;
mod conformance;
mod errors;
mod parts;
mod poller;
mod streams;
