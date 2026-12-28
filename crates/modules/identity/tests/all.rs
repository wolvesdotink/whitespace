//! The integration tests of `ws-identity`, in one binary: linking one for each
//! file took most of the build. A new file in this folder needs a line here,
//! which `scripts/rules.mjs` checks (`test-listed`).

mod common;

mod approval;
mod deletion;
mod directory;
mod openers;
mod organisations;
mod routes;
