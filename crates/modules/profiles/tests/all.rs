//! The integration tests of `ws-profiles`, in one binary: linking one for each
//! file took most of the build. A new file in this folder needs a line here,
//! which `scripts/rules.mjs` checks (`test-listed`).

mod common;

mod deletion;
mod holds;
mod no_counts;
mod outbox;
mod routes;
mod search;
mod validation;
