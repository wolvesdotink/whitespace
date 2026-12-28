//! The integration tests of `ws-payments`, in one binary: linking one for each
//! file took most of the build. A new file in this folder needs a line here,
//! which `scripts/rules.mjs` checks (`test-listed`).

mod common;
#[expect(dead_code, reason = "these tests use part of the shared helpers")]
#[path = "../../../ws-core/tests/support/site.rs"]
mod site;

mod books;
mod goals;
mod ledger;
mod monthly;
mod onboarding;
mod parts;
mod payouts;
mod reconcile;
mod share;
mod split;
mod staff;
mod support;
mod totals;
mod transfers;
mod webhook;
