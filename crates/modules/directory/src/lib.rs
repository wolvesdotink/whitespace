//! The key directory module: the hub's side of
//! `docs/protocol/directory.md`.
//!
//! The hub serves what a verifier needs to check everything the hub signs
//! with nothing but the hub root key it ships with (section 13):
//!
//! - the hub key certificates of its grant, media and directory keys, as
//!   the offline hub root key signed them;
//! - key standing answers for device keys, signed by the hub directory key;
//! - root key statements for accounts;
//! - provider entries for the storage providers in its settings.
//!
//! The formats and their verification come from `ws-protocol`. This crate
//! keeps the answers it signed in the Postgres schema `directory`, serves
//! the routes under `/directory`, and implements [`ws_core::HubDirectory`]
//! with [`SignedDirectory`], through which the posts module gets the
//! answers a viewer needs next to a post.
//!
//! The module reads the identity module's records through
//! [`ws_core::KeyRecords`] and the hub clock through
//! [`ws_core::KeyDirectory`], inside its own transactions. It reads no
//! other module's tables and depends on no other module crate.
//!
//! # Routes
//!
//! | Route | Answers |
//! |---|---|
//! | `GET /directory/hub-keys` | every hub key certificate |
//! | `GET /directory/key-standings/{key_id}` | the key standing answer of a device key |
//! | `GET /directory/accounts/{account}/key-standings` | the answers of every device key of an account |
//! | `GET /directory/accounts/{account}/root-key` | the root key statement of an account |
//! | `GET /directory/providers/{provider_id}` | the provider entry of a provider |
//!
//! No route is signed: answers are not secret (section 4), and storage
//! providers hold no device key to sign with. Every answer is a signed
//! envelope a verifier checks itself.
//!
//! # Hub keys
//!
//! The hub root key stays offline. The binary reads the hub root public
//! key, every certificate the root signed and the seeds of the working
//! keys from its settings, and [`HubKeys::load`] checks them with the hub
//! clock before the hub serves anything: a working key without a
//! certificate for its role under which the hub may sign now stops the
//! process with a message that names the key and says why. When a window
//! closes while the hub runs, the module refuses to sign and answers
//! `hub_key_unusable` (503), and logs an error, so no answer that no
//! verifier accepts goes out unnoticed. See [`keys`].
//!
//! # Freshness and caching
//!
//! The hub signs an answer again once it is 21600 seconds old, and lets a
//! cache keep it until it is 43200 seconds old (section 13). See
//! [`fresh`].
//!
//! # Concurrency
//!
//! A stored answer is served only after the serving transaction compared
//! it with the identity module's records, under the shared lock on each
//! device key that a revocation waits for. So no answer that leaves out a
//! revocation is served after the revocation was recorded, and an answer
//! signed while a revocation waits carries an answered at at or before R.
//! The store's module docs give the lock order and the argument.
//!
//! # Tests
//!
//! The tests of races live in the crate's own unit test target, in
//! `src/tests`, with the hooks of the module `hooks`, which exist only
//! under `cfg(test)`. The tests of the routes live in `tests/`. Both share
//! the helpers in `tests/common`, which stand in for the identity module's
//! records and clock: this crate may not depend on the identity module.
//! The tests in `bins/ws-api` run the routes with the real ones.

mod env;
mod error;
pub mod fresh;
mod hooks;
pub mod keys;
mod routes;
mod service;
mod settings;
mod store;
mod text;

#[cfg(test)]
mod tests;

// Lets the helpers in `tests/common`, which `src/tests` shares with the
// integration tests, name this crate as `ws_directory` in both places.
#[cfg(test)]
extern crate self as ws_directory;

use utoipa_axum::router::OpenApiRouter;
use ws_core::{AppState, Migration, Module};

pub use error::Code;
pub use keys::{
    CertificateFile, HubKeys, KeyError, RENEWAL_MARGIN_SECS, SigningWindow, Unusable,
    read_certificates, read_root_key,
};
pub use routes::{
    HUB_KEYS_MAX_AGE_SECS, HubKeysView, KeyStandingView, KeyStandingsView, NO_STORE, ProviderView,
    RootKeyView,
};
pub use service::{SignedDirectory, StartError, StartSettings};
pub use settings::{
    DirectoryKey, MAX_PROVIDERS_FILE_LEN, ProviderError, ProviderSetting, parse_providers,
    read_providers,
};
pub use store::{
    MAX_SIGNED_PER_REQUEST, POST_SIGNING_PERMITS, ROUTE_LOOKUPS, ROUTE_SIGNING_PERMITS, SIGN_CHUNK,
};

/// The directory module.
#[derive(Debug, Default)]
pub struct Directory;

impl Directory {
    /// The module.
    pub fn new() -> Self {
        Self
    }
}

impl Module for Directory {
    fn name(&self) -> &'static str {
        "directory"
    }

    fn migrations(&self) -> Vec<Migration> {
        vec![Migration::new(
            1,
            "signed key standing answers, root key statements and provider entries",
            include_str!("../migrations/0001_directory.sql"),
        )]
    }

    fn routes(&self) -> OpenApiRouter<AppState> {
        routes::router()
    }
}
