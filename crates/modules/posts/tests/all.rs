//! The integration tests of `ws-posts`, in one binary: linking one for each
//! file took most of the build. A new file in this folder needs a line here,
//! which `scripts/rules.mjs` checks (`test-listed`).

mod common;

mod areas;
mod collections;
mod deletion;
mod directory;
mod explore;
mod highlights;
mod images;
mod lists;
mod publish;
mod routes;
mod search;
mod topics;
