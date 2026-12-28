//! The integration tests of `ws-media`, in one binary: linking one for each
//! file took most of the build. A new file in this folder needs a line here,
//! which `scripts/rules.mjs` checks (`test-listed`).

mod common;

mod attachments;
mod backups;
mod delistings;
mod known_images;
mod leases;
mod nodes;
mod provider;
mod routes;
mod unposted;
