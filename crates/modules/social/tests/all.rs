//! The integration tests of `ws-social`, in one binary: linking one for each
//! file took most of the build. A new file in this folder needs a line here,
//! which `scripts/rules.mjs` checks (`test-listed`).

mod common;

mod blocks;
mod deletion;
mod graph;
mod likes;
mod outbox;
mod pages;
mod privacy;
mod registration;
mod routes;
