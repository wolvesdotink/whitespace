//! The integration tests of `ws-core`, in one binary: linking one for each
//! file took most of the build. A new file in this folder needs a line here,
//! which `scripts/rules.mjs` checks (`test-listed`).

mod common;

mod erasure;
mod logging;
mod migrations;
mod outbox;
mod payment_double;
mod programs;
