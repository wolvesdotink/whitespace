//! The identity module: accounts, device keys, revocations, and the
//! verification of signed requests for every other module.
//!
//! This crate is the hub's half of `docs/protocol/identity.md`. The formats
//! and their verification come from `ws-protocol`. This crate keeps the
//! records of section 12 in the Postgres schema `identity`, serves the
//! routes under `/identity`, and implements [`ws_core::RequestVerifier`]
//! with [`IdentityVerifier`].
//!
//! # Routes
//!
//! | Route | Signed by | Why |
//! |---|---|---|
//! | `POST /identity/reservations` | nobody | There is no account yet, and a reservation binds nothing to anyone. |
//! | `POST /identity/accounts` | the device key that the certificate in the body certifies, for the reserved account | The certificate proves the caller holds the root key, the signature that it holds the device key (section 10.8). |
//! | `POST /identity/accounts/{account}/certificates` | the device key that the certificate in the body certifies, for this account | As above. The root key never signs requests. |
//! | `POST /identity/accounts/{account}/revocations` | nobody, the revocation in the body is signed by the root key | A user who lost every device still holds the root key. |
//! | `POST /identity/accounts/{account}/sign-outs` | nobody, the sign-out in the body is signed by the device key | A request signature would come from the same key and add nothing. |
//! | `GET /identity/accounts/{account}/keys` | any device key that acts for any account | The app signs every request to the hub. |
//!
//! An account is created in two steps, because the hub assigns account ids
//! (section 5.1) and the first device certificate is signed over the id:
//!
//! 1. `POST /identity/reservations` with the root key. The hub draws a
//!    random account id, records it as issued forever, and keeps it open
//!    for that root key for [`RESERVATION_LIFETIME_SECS`].
//! 2. `POST /identity/accounts` with the id and a device certificate signed
//!    by that root key over it, signed by the device key the certificate
//!    certifies. The hub verifies the certificate with the reserved root
//!    key and the request with the certified device key, and records the
//!    account, the root key and the certificate in one transaction.
//!
//! No one can squat an id: ids are random and never reused, and a
//! reservation is useful only to the holder of its root key. No one can
//! bind a key to an account without the root key: the account exists only
//! once a certificate signed by its root key is recorded. No one can bind a
//! device key they do not hold to their own account either: a certificate
//! is recorded only from a request the certified key signed, so a device
//! key seen in flight cannot be claimed by another account first. Email
//! verification does not exist yet. It will be part of the reservation.
//!
//! The answers to the unsigned routes and to a retried creation name only
//! what the request carried, plus the hub's time. The keys of an account
//! come only from the signed `GET /identity/accounts/{account}/keys`.
//!
//! # Error codes and statuses
//!
//! Every refusal is an RFC 9457 problem whose `code` member is the error
//! code of section 16 of the identity protocol, or one of the API codes
//! `key_in_use`, `revoked`, `unknown_account` and `account_exists`. The
//! status depends on the code and on where the check failed, see
//! [`status`]:
//!
//! | Code | In the signature of a request | In the body or path |
//! |---|---|---|
//! | `malformed`, `over_limit`, `unknown_version`, `unsupported_algorithm` | 400 | 400 |
//! | `unknown_critical_extension`, `wrong_structure_type` | | 400 |
//! | `missing_signature`, `expired`, `replayed` | 401 | |
//! | `wrong_signer`, `wrong_account`, `bad_signature` | 401 | 403 |
//! | `not_yet_valid` | 401 | 422 |
//! | `key_in_use`, `revoked`, `account_exists` | | 409 |
//! | `unknown_account` | | 404 |
//!
//! A 401 carries `WWW-Authenticate: Whitespace-Signature`.
//!
//! # Signed requests for other modules
//!
//! A route of any module requires a signed request by taking a
//! [`ws_core::SignedRequest`]. `ws-api` puts an [`IdentityVerifier`] into
//! the app state, configured with the audience of the hub. No module
//! depends on this crate for that.
//!
//! # Device keys for other modules
//!
//! [`IdentityDirectory`] implements [`ws_core::KeyDirectory`]: another
//! module reads the standing of a device key and the hub clock inside its
//! own transaction, through this crate's queries. Its shared lock on a key
//! orders the read against the recording of a revocation, so a module that
//! dates something by the hub clock while it holds the lock never gets a
//! time after R for a key it saw unrevoked. The posts module relies on it
//! for the receipt time of a post.
//!
//! The module refuses a new certificate dated more than the clock skew
//! after the hub clock reading that records it, and a revocation or
//! sign-out dated more than the skew after R. Records from before that
//! check keep the times the hub recorded, and nothing rewrites them. Such
//! a legacy device key can still sign requests and posts the module
//! accepts, but the directory module verifies the recorded evidence before
//! it signs a key standing and answers 500 when it does not verify. So a
//! publish can succeed and a later read of that post fail.
//!
//! # Concurrency
//!
//! Every writing transaction runs at `READ COMMITTED`, whatever the
//! database default is, takes its row locks first and reads the hub clock
//! after. The store's module docs give the reasons and the lock order.
//!
//! # Tests
//!
//! The tests of races live in the crate's own unit test target, in
//! `src/tests`. There the module `hooks` adds named points at which a test
//! can hold an operation, so that the tests fix the order of events instead
//! of relying on the order of Postgres lock waiters. The hooks exist only
//! under `cfg(test)`, so no other build, of any profile, contains them. The
//! tests of the routes live in `tests/`. Both share the helpers in
//! `tests/common`.
//!
//! # Time
//!
//! Every time the hub records, and the replay clock, come from the hub
//! clock: the larger of the system time and the largest value stored in
//! `identity.clock`. It never goes back. The system time comes from a
//! [`Clock`], which tests replace with a [`ManualClock`].

mod clock;
mod directory;
mod env;
mod error;
mod hooks;
mod routes;
mod store;
#[cfg(test)]
mod tests;
mod text;
mod verifier;

// Lets the helpers in `tests/common`, which `src/tests` shares with the
// integration tests, name this crate as `ws_identity` in both places.
#[cfg(test)]
extern crate self as ws_identity;

use std::sync::Arc;

use utoipa_axum::router::OpenApiRouter;
use ws_core::{AppState, Migration, Module};

use crate::env::Env;

pub use clock::{Clock, ManualClock, SystemClock};
pub use directory::IdentityDirectory;
pub use error::{Code, Place, Refusal, status};
pub use routes::{
    AccountCreated, AccountKeysView, DeviceView, NewAccount, NewCertificate, NewRevocation,
    NewSignOut, Reservation, ReservationRequest, RevocationKindView, RevocationReceipt,
    RevocationView,
};
pub use store::RESERVATION_LIFETIME_SECS;
pub use text::parse_key_id;
pub use verifier::IdentityVerifier;

/// The identity module.
pub struct Identity {
    env: Env,
}

impl Identity {
    /// The module, reading the system time from the operating system.
    pub fn new() -> Self {
        Self::with_clock(Arc::new(SystemClock))
    }

    /// The module, reading the system time from `clock`. For tests.
    pub fn with_clock(clock: Arc<dyn Clock>) -> Self {
        Self {
            env: Env::new(clock),
        }
    }

    /// The same module, pausing at the points `hooks` asks for. Only in
    /// this crate's unit tests.
    #[cfg(test)]
    pub(crate) fn with_hooks(mut self, hooks: Arc<dyn hooks::Hooks>) -> Self {
        self.env = self.env.with_hooks(hooks);
        self
    }
}

impl Default for Identity {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for Identity {
    fn name(&self) -> &'static str {
        "identity"
    }

    fn migrations(&self) -> Vec<Migration> {
        vec![Migration::new(
            1,
            "accounts, device keys, revocations and replay records",
            include_str!("../migrations/0001_identity.sql"),
        )]
    }

    fn routes(&self) -> OpenApiRouter<AppState> {
        routes::router(self.env.clone())
    }
}
