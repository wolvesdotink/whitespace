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
//! | `GET /identity/sign-up` | nobody | Who can create an account, for a person who has none. |
//! | `POST /identity/reservations` | nobody | There is no account yet, and a reservation binds nothing to anyone. |
//! | `POST /identity/account-lookups` | nobody | A person who signs in holds only the recovery phrase, and a root key is public. |
//! | `POST /identity/opener-lookups` | nobody | A person who signs in with a passkey holds only that. The hash that names it comes from its secret. Whoever knows the hash reads the list of openers; the root key in the answer opens only with the secret. |
//! | `POST /identity/accounts` | the device key that the certificate in the body certifies, for the reserved account | The certificate proves the caller holds the root key, the signature that it holds the device key (section 10.8). |
//! | `POST /identity/accounts/{account}/certificates` | the device key that the certificate in the body certifies, for this account | As above. The root key never signs requests. The voice key of an organisation also needs the approval of an owner. |
//! | `POST /identity/accounts/{account}/revocations` | another device key of this account, the revocation in the body is signed by the root key | A device that is new cannot end an older one at once. |
//! | `POST /identity/accounts/{account}/sign-outs` | nobody, the sign-out in the body is signed by the device key | A request signature would come from the same key and add nothing. |
//! | `GET /identity/accounts/{account}/keys` | a device key of this account | How many devices a person has, and when they signed in, is their own business. |
//! | `POST /identity/accounts/{account}/root-key-changes` | a device key of this account that is not new, the change in the body is signed by the old and the new root key | Somebody who only has the recovery phrase cannot replace it at once. |
//! | `POST /identity/accounts/{account}/deletion` | a device key of this account that is not new, the deletion in the body is signed by the root key | A stolen device must not end the account, and somebody who only has the recovery phrase not at once. |
//! | `GET /identity/accounts/{account}/deletion` | nobody | It says only whether and when the account was deleted. |
//! | `GET /identity/openers`, `PUT /identity/openers/opened` | a device key of this account | Which passkeys a person has is their own business. |
//! | `PUT /identity/openers` | a device key of this account, the list in the body is signed by the root key | Somebody who has only the device cannot add a way in, and a device that is new can only add. |
//! | `PUT /identity/opener-request` | the device key that signed the request in the body | It adds nothing. A person agrees to it on another device, which signs the list. |
//! | `DELETE /identity/opener-requests/{device}` | a device key of this account, one that is not new unless it asked itself | Whoever says no deletes it, and a thief cannot delete the owner's. |
//! | `DELETE /identity/earlier-backups/{root_key}` | a device key of this account that is not new | They open the backups that nobody sealed anew yet, so a thief's device must not delete them. |
//! | `PUT /identity/receiving-key` | a device key | The device names the key to which others encrypt for it. |
//! | `GET /identity/receiving-keys` | a device key of an owner or admin of the organisation | Whom they can share the voice key with is nobody else's business. |
//! | `PUT /identity/key-shares/{device}` | a device key of an owner or admin of the organisation | A role lets somebody pass on the voice key, and only an owner the root key. |
//! | `GET /identity/key-shares` | a device key of whoever may publish in the organisation's voice | It gets the shares sealed to itself, which no other device can open. |
//! | `GET /identity/voice-key` | a device key of an owner of the organisation | The next approval names it. |
//! | `PUT /identity/approval-boxes/{name}/messages/{number}`, `GET` and `DELETE /identity/approval-boxes/{name}` | nobody | The hub does not learn who lets which device in. The messages are sealed (section 22). |
//! | `GET /identity/email` | a device key of this account | The address names the mailbox to break into next. |
//! | `POST /identity/email/codes`, `PUT /identity/email` | a device key of this account that is not new | Whoever stole a passkey must not turn the notices away from the owner. |
//! | `POST /identity/email-requests` | nobody | A person who lost every device has no key. The answer says nothing about the address. |
//! | `POST /identity/recovery-accounts` | nobody | The code from the mail shows that somebody reads the address. |
//! | `PUT /identity/accounts/{account}/recovery` | the new device key in the body | The account has no device to sign with. The code says who may begin. |
//! | `GET /identity/accounts/{account}/recovery` | a device key of this account, or the one that began it | Whether somebody comes back is nobody else's business. |
//! | `POST /identity/accounts/{account}/recovery/codes`, `/finish` | the device key that began it | Whoever finishes has both: the mailbox and the device that waited. |
//! | `DELETE /identity/accounts/{account}/recovery` | a device key of this account | Every device can stop somebody who has the mailbox. |
//! | `POST /identity/recovery-links`, `/stop` | nobody | The link from the mail stops it for somebody without a device, and does nothing else. |
//! | `POST /identity/accounts/{account}/export` | a device key of this account | Only the account exports its own data, sealed for the device that asks. |
//!
//! An account is created in two steps, because the hub assigns account ids
//! (section 5.1) and the first device certificate is signed over the id:
//!
//! 1. `POST /identity/reservations` with the root key. The hub draws a
//!    random account id, records it as issued forever, and keeps it open
//!    for that root key for [`RESERVATION_LIFETIME_SECS`]. This is where
//!    the hub decides who can create an account, see [`SignUp`].
//! 2. `POST /identity/accounts` with the id and a device certificate signed
//!    by that root key over it, signed by the device key the certificate
//!    certifies. The hub verifies the certificate with the reserved root
//!    key and the request with the certified device key, and records the
//!    account, the root key and the certificate in one transaction. On a
//!    hub that publishes terms, the body also names the text the person
//!    accepted, and the hub records it there too, see [`TermsAcceptance`].
//!    If the reservation took an invitation, the same transaction spends it.
//!
//! No one can squat an id: ids are random and never reused, and a
//! reservation is useful only to the holder of its root key. No one can
//! bind a key to an account without the root key: the account exists only
//! once a certificate signed by its root key is recorded. No one can bind a
//! device key they do not hold to their own account either: a certificate
//! is recorded only from a request the certified key signed, so a device
//! key seen in flight cannot be claimed by another account first.
//!
//! The answers to the unsigned routes and to a retried creation name only
//! what the request carried, plus the hub's time and, for a lookup, the
//! account of the root key. The keys of an account
//! come only from the signed `GET /identity/accounts/{account}/keys`.
//!
//! # Error codes and statuses
//!
//! Every refusal is an RFC 9457 problem whose `code` member is the error
//! code of section 16 of the identity protocol, or one of the API codes
//! `key_in_use`, `root_key_in_use`, `revoked`, `unknown_account`, `account_exists`,
//! `account_deleted`, `not_deleted`, `account_busy`, `export_in_progress`,
//! `export_busy`, `export_unavailable`, `terms_not_current`,
//! `sign_up_closed`, `invitation_unknown`, `invitation_over`, `not_approved`,
//! `voice_key_replaced`, `last_voice_key`, `organisation_not_found`,
//! `not_a_recipient`, `opener_not_found`, `opener_in_use`, `openers_missing`,
//! `approval_used`, `approval_not_found`, `earlier_backups_missing`,
//! `email_unavailable`, `email_invalid`, `email_code_wrong`,
//! `email_code_over`, `email_consent_missing`, `email_consent_wrong`,
//! `way_back_off`, `recovery_running`, `recovery_over`, `recovery_not_ready`,
//! `devices_changed` and `root_key_changes_over`. The status depends on the
//! code and on where the check failed, see [`status`]:
//!
//! | Code | In the signature of a request | In the body or path |
//! |---|---|---|
//! | `malformed`, `over_limit`, `unknown_version`, `unsupported_algorithm` | 400 | 400 |
//! | `unknown_critical_extension`, `wrong_structure_type`, `email_invalid` | | 400 |
//! | `missing_signature`, `replayed` | 401 | |
//! | `wrong_signer`, `wrong_account`, `bad_signature` | 401 | 403 |
//! | `wrong_audience`, `device_too_new`, `sign_up_closed`, `invitation_unknown`, `invitation_over`, `not_approved`, `opener_mismatch`, `email_code_wrong` | | 403 |
//! | `device_paused` | 403 | |
//! | `not_yet_valid` | 401 | 422 |
//! | `expired` | 401 | 422 |
//! | `broken_chain`, `key_in_use`, `root_key_in_use`, `revoked`, `account_exists`, `terms_not_current`, `account_busy`, `export_in_progress`, `voice_key_replaced`, `last_voice_key`, `not_a_recipient`, `opener_in_use`, `openers_missing`, `approval_used`, `earlier_backups_missing`, `email_code_over`, `email_consent_missing`, `email_consent_wrong`, `way_back_off`, `recovery_running`, `recovery_not_ready`, `devices_changed`, `root_key_changes_over` | | 409 |
//! | `unknown_account`, `not_deleted`, `organisation_not_found`, `opener_not_found`, `approval_not_found`, `recovery_over` | | 404 |
//! | `account_deleted` | | 410 |
//! | `export_busy` | | 429 |
//! | `export_unavailable`, `email_unavailable` | | 503 |
//!
//! A 401 carries `WWW-Authenticate: Whitespace-Signature`. An export of a
//! process whose hub key configuration is not the active one gets 503
//! `hub_key_unusable`, the code of `ws_core::HUB_KEY_UNUSABLE` that every
//! other use of the hub keys answers with.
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
//! # Account deletion and export
//!
//! The root key deletes the account (section 9.5 of the identity
//! protocol). The hub records the deletion at once, in one transaction that
//! removes the account's keys, root key changes, revocations, also those that
//! wait, and replay records, keeps the account id and the bare key ids, and publishes
//! [`ws_core::AccountDeleted`] through [`ws_core::erase_account`]. Every
//! other module that stores data about an account (profiles, social,
//! posts, directory and media) removes it in its handler of that event,
//! apart from what the crate README lists as staying, and the dispatcher
//! then removes the events that name the account. The media module's
//! handler also ends the account at the hub's own storage provider.
//! [`IdentityDirectory`] implements [`ws_core::AccountStanding`], through
//! which every other module locks an account before it writes and asks
//! whether it was deleted before it serves.
//!
//! The export writes one bundle in JSON Lines with a section from every
//! module, through [`ws_core::write_bundle`], and seals it for the
//! requesting device as section 10.9 of the identity protocol says: an
//! export header signed through the app's [`ws_core::ExportHeaderSigner`],
//! then sealed chunks. The crate README describes the bundle format, the
//! limits and the snapshot rule.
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

mod approval;
mod backup_key;
mod clock;
mod directory;
mod email;
mod email_key;
mod env;
mod error;
mod export;
mod export_route;
mod hooks;
mod invitations;
mod mail_queue;
mod mail_texts;
mod openers;
mod payout_bank;
mod readers;
mod recovery;
mod recovery_finish;
mod routes;
mod sharing;
mod store;
mod terms;
#[cfg(test)]
mod tests;
mod text;
mod verifier;

// Lets the helpers in `tests/common`, which `src/tests` shares with the
// integration tests, name this crate as `ws_identity` in both places.
#[cfg(test)]
extern crate self as ws_identity;

use std::sync::Arc;
use std::time::Duration;

use utoipa_axum::router::OpenApiRouter;
use ws_core::{
    AccountExport, AppState, CancellationToken, Migration, Module, Subscription, Task, TaskExit,
};

use crate::env::Env;

pub use approval::{ApprovalBoxView, NewApprovalMessage};
pub use backup_key::{BackupKeyView, NewBackupKey};
pub use clock::{Clock, ManualClock, SystemClock};
pub use directory::IdentityDirectory;
pub use email::{EmailAddress, EmailView, NewEmail, NewEmailCode};
pub use email_key::{EmailKey, Language};
pub use env::DELETION_LOCK_TIMEOUT;
pub use error::{Code, Place, Refusal, status};
pub use export_route::{NewExport, SealedExportBytes};
pub use invitations::{SignUp, invite};
pub use mail_queue::{AppUrl, MailsPerDay};
pub use readers::{Readers, ReadersSetting};
pub use recovery::{
    EmailProof, NewRecovery, RecoveryAccount, RecoveryAccounts, RecoveryLink, RecoveryLinkView,
    RecoveryToSign, RecoveryView,
};
pub use recovery_finish::RecoveryFinish;
pub use routes::{
    AccountCreated, AccountKeysView, AccountLookup, DeletionView, DeviceView, FoundAccount,
    ListedDevice, NewAccount, NewAccountDeletion, NewCertificate, NewRevocation, NewRootKeyChange,
    NewSignOut, Reservation, ReservationRequest, RevocationKindView, RevocationReceipt,
    RootKeyChangeReceipt, SignUpView, WaitingRevocation,
};
pub use sharing::{
    CurrentVoiceKey, KeyShares, NewKeyShare, NewReceivingKey, ReceivingDevice, ReceivingDevices,
    SharedKeyKind,
};
pub use store::RESERVATION_LIFETIME_SECS;
pub use terms::{CurrentTerms, TermsAcceptance};
pub use text::parse_key_id;
pub use verifier::IdentityVerifier;

/// The account's own export and deletion without its signature, for a
/// person who lost their keys. No route leads here, only commands of the
/// hub binary on the server.
pub mod operator {
    pub use crate::export_route::export_unsealed;
    pub use crate::store::{delete_unsigned, give_reason, recorded_at};
}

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

    /// The same module, with the key for email addresses. Without one the hub
    /// keeps no addresses and sends no mails.
    pub fn with_email_key(mut self, key: Option<EmailKey>) -> Self {
        self.env = self.env.with_email_key(key);
        self
    }

    /// The same module, pausing at the points `hooks` asks for. Only in
    /// this crate's unit tests.
    #[cfg(test)]
    pub(crate) fn with_hooks(mut self, hooks: Arc<dyn hooks::Hooks>) -> Self {
        self.env = self.env.with_hooks(hooks);
        self
    }

    /// The same module, with an account deletion waiting at most `timeout`
    /// for a lock. Only in this crate's unit tests, which need no real
    /// five-second wait.
    #[cfg(test)]
    pub(crate) fn with_deletion_lock_timeout(mut self, timeout: std::time::Duration) -> Self {
        self.env = self.env.with_deletion_lock_timeout(timeout);
        self
    }

    /// The same module, with other export limits. Only in this crate's
    /// unit tests.
    #[cfg(test)]
    pub(crate) fn with_export_limits(mut self, limits: env::ExportLimits) -> Self {
        self.env.export = limits;
        self
    }
}

impl Default for Identity {
    fn default() -> Self {
        Self::new()
    }
}

/// How often the worker writes down the waiting revocations that are due, and
/// deletes the approvals of voice keys, the boxes of new devices, the opener
/// requests, the codes and the mails that expired. All of it counts without the worker.
const DUE_INTERVAL: Duration = Duration::from_secs(60);

async fn write_due_revocations(env: Env, state: AppState, shutdown: CancellationToken) -> TaskExit {
    loop {
        let round = async {
            let written = store::write_due_revocations(state.pool(), &env).await;
            let cleaned = store::organisations::delete_expired_approvals(state.pool(), &env).await;
            let boxes = approval::delete_expired(state.pool(), &env).await;
            let ended = store::opener_requests::delete_expired(state.pool(), &env).await;
            let recoveries = store::recoveries::remind(state.pool(), &env).await;
            let mails = mail_queue::delete_expired(state.pool(), &env).await;
            for done in [written, cleaned, boxes, ended, recoveries, mails] {
                match done {
                    Ok(()) => {}
                    Err(error::Failure::Database(error)) => tracing::warn!(
                        error = %ws_core::loggable_database_error(&error),
                        "identity: writing down what is due failed"
                    ),
                    Err(failure) => {
                        tracing::warn!(?failure, "identity: writing down what is due failed");
                    }
                }
            }
            tokio::time::sleep(DUE_INTERVAL).await;
        };
        tokio::select! {
            () = shutdown.cancelled() => return TaskExit::ShutDown,
            () = round => {}
        }
    }
}

impl Module for Identity {
    fn name(&self) -> &'static str {
        "identity"
    }

    fn migrations(&self) -> Vec<Migration> {
        vec![
            Migration::new(
                1,
                "accounts, device keys, revocations and replay records",
                include_str!("../migrations/0001_identity.sql"),
            ),
            Migration::new(
                2,
                "deleted accounts and retired keys",
                include_str!("../migrations/0002_deletion.sql"),
            ),
            Migration::new(
                3,
                "suspensions of accounts",
                include_str!("../migrations/0003_suspensions.sql"),
            ),
            Migration::new(
                4,
                "one account per root key",
                include_str!("../migrations/0004_one_account_per_root_key.sql"),
            ),
            Migration::new(
                5,
                "accepted terms",
                include_str!("../migrations/0005_terms.sql"),
            ),
            Migration::new(
                6,
                "who may read what an account publishes, and the reading passes",
                include_str!("../migrations/0006_readers.sql"),
            ),
            Migration::new(
                9,
                "closed accounts",
                include_str!("../migrations/0009_closed_accounts.sql"),
            ),
            Migration::new(
                12,
                "invitations",
                include_str!("../migrations/0012_invitations.sql"),
            ),
            Migration::new(
                13,
                "reasons of the operator's exports and deletions",
                include_str!("../migrations/0013_operator_reasons.sql"),
            ),
            Migration::new(
                14,
                "root key changes",
                include_str!("../migrations/0014_root_key_changes.sql"),
            ),
            Migration::new(
                15,
                "device keys that a root key change leaves out",
                include_str!("../migrations/0015_left_out_keys.sql"),
            ),
            Migration::new(
                16,
                "root keys that a change replaced",
                include_str!("../migrations/0016_replaced_root_keys.sql"),
            ),
            Migration::new(
                17,
                "revocations that wait",
                include_str!("../migrations/0017_waiting_revocations.sql"),
            ),
            Migration::new(
                18,
                "accounts of organisations",
                include_str!("../migrations/0018_organisation_accounts.sql"),
            ),
            Migration::new(
                19,
                "devices that approved a voice key",
                include_str!("../migrations/0019_approving_devices.sql"),
            ),
            Migration::new(
                20,
                "receiving keys of devices",
                include_str!("../migrations/0020_receiving_keys.sql"),
            ),
            Migration::new(
                21,
                "organisation keys shared with devices",
                include_str!("../migrations/0021_key_shares.sql"),
            ),
            Migration::new(
                22,
                "voice keys that are due to be replaced",
                include_str!("../migrations/0022_voice_losses.sql"),
            ),
            Migration::new(
                23,
                "keys for backups",
                include_str!("../migrations/0023_backup_keys.sql"),
            ),
            Migration::new(
                24,
                "who changed the root key of an organisation",
                include_str!("../migrations/0024_organisation_root_keys.sql"),
            ),
            Migration::new(
                25,
                "openers of an account",
                include_str!("../migrations/0025_openers.sql"),
            ),
            Migration::new(
                26,
                "boxes for the approval of a new device",
                include_str!("../migrations/0026_approval_boxes.sql"),
            ),
            Migration::new(
                27,
                "requests for an opener",
                include_str!("../migrations/0027_opener_requests.sql"),
            ),
            Migration::new(
                28,
                "backup keys of earlier root keys",
                include_str!("../migrations/0028_earlier_backups.sql"),
            ),
            Migration::new(
                29,
                "email addresses, their codes and the mails that wait",
                include_str!("../migrations/0029_emails.sql"),
            ),
            Migration::new(
                30,
                "what the root key says of the email address and the way back",
                include_str!("../migrations/0030_recovery_consents.sql"),
            ),
            Migration::new(
                31,
                "ways back by mail that run",
                include_str!("../migrations/0031_recoveries.sql"),
            ),
            Migration::new(
                32,
                "the codes for the last step of a way back",
                include_str!("../migrations/0032_recovery_codes.sql"),
            ),
            Migration::new(
                33,
                "mails about another bank account for payouts",
                include_str!("../migrations/0033_payout_bank_mails.sql"),
            ),
            Migration::new(
                34,
                "when the hub took what the root key says of the email address",
                include_str!("../migrations/0034_consent_times.sql"),
            ),
            Migration::new(
                35,
                "the acceptance of a signed request in one call",
                include_str!("../migrations/0035_accept_request.sql"),
            ),
        ]
    }

    fn routes(&self) -> OpenApiRouter<AppState> {
        routes::router(self.env.clone())
    }

    fn subscriptions(&self) -> Vec<Subscription> {
        vec![payout_bank::tell(self.env.clone())]
    }

    fn tasks(&self) -> Vec<Task> {
        let (due, mails) = (self.env.clone(), self.env.clone());
        vec![
            Task::new("write_due_revocations", move |state, shutdown| {
                write_due_revocations(due.clone(), state, shutdown)
            }),
            Task::new("send_mails", move |state, shutdown| {
                mail_queue::run(mails.clone(), state, shutdown)
            }),
        ]
    }

    fn account_export(&self) -> Option<Arc<dyn AccountExport>> {
        Some(Arc::new(export::IdentityExport {
            email_key: self.env.email_key.clone(),
        }))
    }
}
