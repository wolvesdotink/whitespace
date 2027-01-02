//! The key directory module: the hub's side of
//! `docs/protocol/directory.md`.
//!
//! A verifier starts with the hub root public key, learns the hub key
//! certificates, and authenticates and pins the account root before
//! verifying a key standing. The hub serves what that takes (section 13):
//!
//! - the hub key certificates of its grant, media and directory keys, as
//!   the offline hub root key signed them;
//! - key standing answers for device keys, signed by the hub directory key;
//! - root key statements for accounts;
//! - provider entries for the storage providers in its settings and for the
//!   storage nodes people connected.
//!
//! The directory key also signs the headers of sealed account exports
//! (section 10.9 of `docs/protocol/identity.md`).
//! [`SignedDirectory::export_signer`] gives the identity module that key
//! as a [`ws_core::ExportHeaderSigner`], fenced by the same configuration
//! check as the directory's answers, see [`DirectoryExportSigner`].
//!
//! Its handler of `identity.account_deleted` removes the key standing
//! answers and the root key statement it stored about a deleted account,
//! so the hub keeps nothing about the account but what section 9.5 of
//! `docs/protocol/identity.md` allows (`src/erase.rs`).
//!
//! The formats and their verification come from `ws-protocol`. This crate
//! keeps the answers it signed in the Postgres schema `directory`, serves
//! the routes under `/directory`, and implements [`ws_core::HubDirectory`]
//! with [`SignedDirectory`], through which the posts module gets the
//! answers a viewer needs next to a post.
//!
//! The module reads the identity module's records through
//! [`ws_core::KeyRecords`] and the hub clock through
//! [`ws_core::KeyDirectory`], and the addresses of connected nodes through
//! [`ws_core::ConnectedNodes`], inside its own transactions. It reads no
//! other module's tables and depends on no other module crate.
//!
//! # Routes
//!
//! | Route | Answers |
//! |---|---|
//! | `GET /directory/hub-keys` | every hub key certificate |
//! | `GET /directory/hub-root-key` | the hub root key, which signs them |
//! | `GET /directory/key-standings/{key_id}` | the key standing answer of a device key |
//! | `GET /directory/accounts/{account}/key-standings` | the answers of every device key of an account |
//! | `GET /directory/accounts/{account}/root-key` | the root key statement of an account and its root key changes |
//! | `GET /directory/root-keys` | the same for up to 32 accounts |
//! | `GET /directory/providers/{provider_id}` | the provider entry of a provider |
//!
//! No route is signed: answers are not secret (section 4), and storage
//! providers hold no device key to sign with. Every answer is a signed
//! envelope a verifier checks itself, or the hub root key, which it checks
//! against the key id it knows.
//!
//! # Hub keys
//!
//! The hub root key stays offline. The binary reads the hub root public
//! key, every certificate the root signed and the seeds of the working
//! keys from its settings. At startup, [`SignedDirectory::start`] verifies
//! the combined retained and configured certificate set with
//! [`VerifiedCertificates::verify`] before checking the configured working
//! keys with [`HubKeys::with_working`], at the hub clock, before the hub
//! serves anything: a working key without a
//! certificate for its role under which the hub may sign now stops the
//! process with a message that names the key and says why. When a window
//! closes while the hub runs, the module refuses to sign and answers
//! `hub_key_unusable` (503), and logs an error, so no answer that no
//! verifier accepts goes out unnoticed. See [`keys`].
//!
//! # Freshness and caching
//!
//! On demand, the hub refreshes answers whose stated facts changed or
//! whose age reached 21,600 seconds. A lookup can commit usable answers in
//! chunks and return 503 `busy` if it reaches its work limit. Committed
//! answers remain available to subsequent requests while they are fresh.
//! See [`fresh`] for how long a cache may keep them.
//!
//! # Concurrency
//!
//! A stored answer is served only after the serving transaction compared it
//! with the identity module's records. A key standing lookup reads both in
//! one snapshot, and takes the shared lock on a device key, which a
//! revocation waits for, only to sign. A lookup that starts after a
//! revocation committed sees it. A lookup that read first can finish
//! sending its earlier answer after the revocation commits. An answer
//! signed while a revocation waits carries an answered at at or before R.
//! The store's module docs give the lock order, the configuration fence and
//! the work limits.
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
mod erase;
mod error;
mod export;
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
use ws_core::{AppState, Migration, Module, Subscription};

pub use error::Code;
pub use export::DirectoryExportSigner;
pub use keys::{
    CertificateFile, HubKeys, KeyError, RENEWAL_MARGIN_SECS, SigningWindow, Unusable,
    VerifiedCertificates, read_certificates, read_root_key,
};
pub use routes::{
    HUB_KEYS_MAX_AGE_SECS, HubKeysView, KeyStandingView, KeyStandingsView, NO_STORE, ProviderView,
    RootKeyView,
};
pub use service::{KeyCheck, SignedDirectory, StartError, StartSettings};
pub use settings::{
    DirectoryKey, MAX_PROVIDERS_FILE_LEN, ProviderError, ProviderSetting, parse_providers,
    read_providers,
};
pub use store::{
    MAX_SIGNED_PER_REQUEST, POST_SIGNING_PERMITS, ROUTE_LOOKUPS, ROUTE_SIGNING_PERMITS, ROUTE_WAIT,
    ROUTE_WAITING, SIGN_CHUNK,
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
        vec![
            Migration::new(
                1,
                "signed key standing answers, root key statements and provider entries",
                include_str!("../migrations/0001_directory.sql"),
            ),
            Migration::new(
                2,
                "the stored answers of an account, for its erasure",
                include_str!("../migrations/0002_erasure.sql"),
            ),
        ]
    }

    fn routes(&self) -> OpenApiRouter<AppState> {
        routes::router()
    }

    fn subscriptions(&self) -> Vec<Subscription> {
        vec![erase::erase_on_deletion()]
    }
}
