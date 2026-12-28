//! The integration tests of `ws-organisations`, in one binary: linking one for each
//! file took most of the build. A new file in this folder needs a line here,
//! which `scripts/rules.mjs` checks (`test-listed`).

mod common;

mod drafts;
mod invitations;
mod membership;
mod organisations;
mod search;
mod verification;
mod voice_key;
