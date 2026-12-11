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
//! | `POST /identity/reservations` | nobody | There is no account or device key yet. |
//! | `POST /identity/accounts` | nobody, the certificate in the body is signed by the root key | The new device key is not known to the hub before this request. |
//! | `POST /identity/accounts/{account}/certificates` | nobody, the certificate in the body is signed by the root key | The new device key is not known to the hub yet. The root key never signs requests. |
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
//!    by that root key over it. The hub verifies the certificate with the
//!    reserved root key and records the account, the root key and the
//!    certificate in one transaction.
//!
//! No one can squat an id: ids are random and never reused, and a
//! reservation is useful only to the holder of its root key. No one can
//! bind a key to an account without the root key: the account exists only
//! once a certificate signed by its root key is recorded. Email
//! verification does not exist yet. It will be part of the reservation.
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
//! # Time
//!
//! Every time the hub records, and the replay clock, come from the hub
//! clock: the larger of the system time and the largest value stored in
//! `identity.clock`. It never goes back. The system time comes from a
//! [`Clock`], which tests replace with a [`ManualClock`].

mod clock;
mod error;
mod routes;
mod store;
mod text;
mod verifier;

use std::sync::Arc;

use utoipa_axum::router::OpenApiRouter;
use ws_core::{AppState, Migration, Module};

pub use clock::{Clock, ManualClock, SystemClock};
pub use error::{Code, Place, Refusal, status};
pub use routes::{
    AccountKeysView, DeviceView, NewAccount, NewCertificate, NewRevocation, NewSignOut,
    Reservation, ReservationRequest, RevocationKindView, RevocationView,
};
pub use store::RESERVATION_LIFETIME_SECS;
pub use text::parse_key_id;
pub use verifier::IdentityVerifier;

/// The identity module.
pub struct Identity {
    clock: Arc<dyn Clock>,
}

impl Identity {
    /// The module, reading the system time from the operating system.
    pub fn new() -> Self {
        Self::with_clock(Arc::new(SystemClock))
    }

    /// The module, reading the system time from `clock`. For tests.
    pub fn with_clock(clock: Arc<dyn Clock>) -> Self {
        Self { clock }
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
        routes::router(Arc::clone(&self.clock))
    }
}
