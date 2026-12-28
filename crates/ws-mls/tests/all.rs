//! The integration tests of `ws-mls`, in one binary: linking one for each
//! file took most of the build. A new file in this folder needs a line here,
//! which `scripts/rules.mjs` checks (`test-listed`).

mod support;

mod commit;
mod group;
mod hpke_vectors;
mod hub_group;
mod key_package;
mod leaf;
mod messenger;
mod passive_client;
mod post_quantum;
mod signer;
mod sizes;
mod state;
