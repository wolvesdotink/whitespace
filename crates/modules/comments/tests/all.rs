//! The integration tests of `ws-comments`, in one binary: linking one for each
//! file took most of the build. A new file in this folder needs a line here,
//! which `scripts/rules.mjs` checks (`test-listed`).

mod common;

mod deletion;
mod migration;
mod privacy;
mod queue;
mod review;
mod routes;
