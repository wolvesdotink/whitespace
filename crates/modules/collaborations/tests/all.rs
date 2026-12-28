//! The integration tests of `ws-collaborations`, in one binary: linking one for each
//! file took most of the build. A new file in this folder needs a line here,
//! which `scripts/rules.mjs` checks (`test-listed`).

mod common;

mod answers;
mod directory;
mod drafts;
mod objections;
mod parts;
mod prices;
mod requests;
mod terms;
