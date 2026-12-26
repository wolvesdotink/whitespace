//! The integration tests of `ws-storage`, in one binary: linking one for each
//! file took most of the build. A new file in this folder needs a line here,
//! which `scripts/rules.mjs` checks (`test-listed`).

mod common;

mod accounting_model;
mod accounts;
mod backends;
mod clock;
mod delist;
mod download;
mod ending;
mod fs_backend;
mod keys;
mod lease;
mod metering;
mod properties;
mod recovery;
mod retention;
mod s3_backend;
mod state_claim;
mod top_of_range;
mod upload;
