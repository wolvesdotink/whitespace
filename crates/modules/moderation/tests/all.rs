//! The integration tests of `ws-moderation`, in one binary: linking one for each
//! file took most of the build. A new file in this folder needs a line here,
//! which `scripts/rules.mjs` checks (`test-listed`).

mod common;

mod comments;
mod complaints;
mod decisions;
mod information;
mod open;
mod orders;
mod own;
mod reports;
mod silence;
mod taken_back;
mod transparency;
mod unfounded;
