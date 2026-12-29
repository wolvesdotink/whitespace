//! Formats of the Whitespace identity protocol: which keys act for which
//! account, and how the app signs API requests.
//!
//! This module is the reference implementation of
//! `docs/protocol/identity.md`. Each account has an ML-DSA-87 root key.
//! Each device has its own ML-DSA-65 device key, which the root key
//! certifies.
//!
//! - [`DeviceCertificate`]: the root key states that a device key acts for
//!   the account.
//! - [`MlsKeyCertificate`]: a device key certifies an ML-DSA-87 MLS
//!   signing key for the account.
//! - [`ReceivingKey`]: a device key names the key to which an
//!   organisation's keys are encrypted for this device.
//! - [`BackupKey`]: the root key names the key to which the account's
//!   devices seal their backups.
//! - [`Openers`]: the root key lists the passkeys and key files that open the
//!   sealed copies of its secret.
//! - [`OpenerRequest`]: a device key asks that an opener joins the list.
//! - [`DeviceRevocation`]: the root key revokes one device key of the
//!   account.
//! - [`SignOut`]: a device key revokes itself.
//! - [`RootKeyChange`]: the old and the new root key state that the new one
//!   takes over the account, and which devices go on.
//! - [`RootKeyReplacement`]: the new root key of an organisation that lost
//!   its old one states the same alone.
//! - [`RecoveryConsent`]: the root key says which mail address the account has,
//!   and whether somebody who reads that mail may give it a new root key.
//! - [`RootKeyRecovery`]: such a new root key takes over, with that consent.
//! - [`AccountDeletion`]: the root key asks one hub to delete the account.
//! - [`ExportHeader`]: the hub directory key states which sealed export it
//!   sends to which device, for which request.
//! - [`KeyShare`]: the voice key or the root key of an organisation, sealed
//!   to one receiving key. It is not signed.
//! - [`EarlierBackups`]: the backup keys of the account's earlier root keys,
//!   sealed for the current one.
//! - [`OpenerShare`]: the root secret of a person, sealed to one opener in the
//!   same format. It is not signed.
//! - [`ApprovalCode`]: what a QR code holds with which a device that is signed
//!   in lets a new one in. The messages between the two are sealed and not
//!   signed.
//! - [`RequestSignature`]: a device key signs one API request.
//!
//! All but the last four travel in the signed envelope that the storage
//! structures use, with their own structure types and signing contexts. As
//! there, parsing gives a [`Signed`](crate::Signed) value whose contents
//! cannot be read, and only `verify` gives a [`Verified`](crate::Verified)
//! value. A request signature works the same way: [`RequestSignature`]
//! exposes only the account and key id needed to look up the key, and only
//! [`RequestSignature::verify`] gives a [`VerifiedRequest`].
//!
//! ```
//! use ws_crypto::{SignatureAlgorithm, SigningKey};
//! use ws_protocol::AccountId;
//! use ws_protocol::UnixTime;
//! use ws_protocol::identity::{
//!     Audience, DeviceCertificate, HttpRequest, RequestSignature, SignedDeviceCertificate,
//! };
//!
//! let root = SigningKey::generate(SignatureAlgorithm::MlDsa87)?;
//! let device = SigningKey::generate(SignatureAlgorithm::MlDsa65)?;
//! let hub = SigningKey::generate(SignatureAlgorithm::MlDsa87)?;
//! let account = AccountId::from_bytes([1; 16]);
//! let now = UnixTime::from_secs(1_800_000_000);
//!
//! // The root key certifies the device key.
//! let certificate = DeviceCertificate::new(account, device.verifying_key(), now)?
//!     .sign(&root)?
//!     .as_bytes()
//!     .to_vec();
//!
//! // The app signs a request with the device key.
//! let audience = Audience::of(hub.verifying_key());
//! let request = HttpRequest::new("POST", "/v1/posts", "draft=1", b"{}");
//! let header = RequestSignature::sign(&device, account, &audience, &request, now)?
//!     .to_header_value();
//!
//! // The hub checks the chain root key, certificate, device key, then the
//! // request.
//! let certificate =
//!     SignedDeviceCertificate::from_bytes(&certificate)?.verify(root.verifying_key(), &account, now)?;
//! let device_key = certificate.contents().device_key();
//! let verified = RequestSignature::from_header(&header)?
//!     .verify(device_key, &account, &audience, &request, now)?;
//! assert_eq!(verified.key_id(), certificate.contents().device_key_id());
//! // Next: the replay check, see VerifiedRequest.
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Unverified data stays unreadable
//!
//! The contents of an unverified certificate cannot be read:
//!
//! ```compile_fail,E0599
//! use ws_protocol::identity::SignedDeviceCertificate;
//!
//! fn peek(signed: &SignedDeviceCertificate) {
//!     let _ = signed.contents();
//! }
//! ```
//!
//! The time and nonce of an unverified request signature cannot be read:
//!
//! ```compile_fail,E0599
//! use ws_protocol::identity::RequestSignature;
//!
//! fn peek(signature: &RequestSignature) {
//!     let _ = signature.time();
//! }
//! ```
//!
//! A [`VerifiedRequest`] cannot be built outside this crate:
//!
//! ```compile_fail,E0451
//! use ws_protocol::{AccountId, KeyId, UnixTime};
//! use ws_protocol::identity::{RequestNonce, VerifiedRequest};
//!
//! let forged = VerifiedRequest {
//!     account: AccountId::from_bytes([0; 16]),
//!     key_id: KeyId::from_bytes([0; 32]),
//!     time: UnixTime::from_secs(0),
//!     nonce: RequestNonce::from_bytes([0; 16]),
//! };
//! ```
//!
//! # What callers must still do
//!
//! - Find the right keys. The account's root key must come from a source
//!   the caller trusts for that account, and a device key from a verified
//!   certificate that has not been revoked.
//! - Keep state. Revocations, the hub's receipt times and the replay
//!   records of requests need storage. [`VerifiedRequest`] lists the replay
//!   check step by step.

mod approval;
mod backup_key;
mod certificate;
mod deletion;
mod earlier_backups;
mod export;
mod key_sharing;
mod messaging_key;
mod opener;
mod recovery;
mod request;
mod revocation;
mod root_key_change;

pub use approval::{
    APPROVAL_BOX_CONTEXT, APPROVAL_DIGITS_CONTEXT, APPROVAL_KEM_ALGORITHM, APPROVAL_KEY_CONTEXT,
    APPROVAL_SECRET_LEN, APPROVAL_VERSION, ApprovalCode, Approved, NewDevice, OfferedDevice,
    ShownApproval, ShownBy, UnconfirmedOffer,
};
pub use backup_key::{
    BACKUP_KEY_ALGORITHM, BACKUP_KEY_CONTEXT, BACKUP_KEY_VERSION, BackupKey, SignedBackupKey,
    VerifiedBackupKey, backup_key_pair,
};
pub use certificate::{
    DEVICE_CERTIFICATE_VERSION, DEVICE_KEY_ALGORITHM, DeviceCertificate, ROOT_KEY_ALGORITHM,
    SignedDeviceCertificate, VerifiedDeviceCertificate,
};
pub use deletion::{
    ACCOUNT_DELETION_VERSION, AccountDeletion, SignedAccountDeletion, VerifiedAccountDeletion,
};
pub use earlier_backups::{EARLIER_BACKUPS_CONTEXT, EARLIER_BACKUPS_VERSION, EarlierBackups};
pub use export::{
    EXPORT_HEADER_VERSION, EXPORT_KEM_ALGORITHM, EXPORT_KEY_CONTEXT, ExpectedExport, ExportHeader,
    ExportOpenError, ExportOpener, ExportSealer, MAX_EXPORT_CERTIFICATES, MAX_EXPORT_CHUNK_LEN,
    SEALED_EXPORT_MAGIC, SEALED_EXPORT_VERSION, SignedExportHeader, VerifiedExportHeader,
    check_export_signer, open_sealed_export, request_id,
};
pub use key_sharing::{
    KEY_SHARE_CONTEXT, KEY_SHARE_MAGIC, KEY_SHARE_VERSION, KeyShare, OpenerShare,
    RECEIVING_KEY_ALGORITHM, RECEIVING_KEY_VERSION, ReceivingKey, SharedKey, SignedReceivingKey,
    VerifiedReceivingKey,
};
pub use messaging_key::{
    MLS_KEY_ALGORITHM, MLS_KEY_CERTIFICATE_VERSION, MlsKeyCertificate, SignedMlsKeyCertificate,
    VerifiedMlsKeyCertificate,
};
pub use opener::{
    OPENER_KEY_ALGORITHM, OPENER_KEY_CONTEXT, OPENER_REQUEST_VERSION, OPENER_SECRET_LEN,
    OPENER_TAG_CONTEXT, OPENERS_VERSION, Opener, OpenerEntry, OpenerKind, OpenerRequest, Openers,
    SignedOpenerRequest, SignedOpeners, VerifiedOpenerRequest, VerifiedOpeners,
};
pub use recovery::{
    RECOVERY_ADDRESS_CONTEXT, RECOVERY_CONSENT_VERSION, RECOVERY_SALT_LEN, RecoveryAddress,
    RecoveryConsent, RootKeyRecovery, SignedRecoveryConsent, SignedRootKeyRecovery,
    VerifiedRecoveryConsent, VerifiedRootKeyRecovery, recovery_address_hash,
};
pub use request::{
    Audience, CanonicalQuery, HttpRequest, REQUEST_CONTEXT, REQUEST_MAGIC, REQUEST_VERSION,
    RequestDomain, RequestNonce, RequestSignature, SIGNATURE_BLOCK_HEADER_LEN, SIGNATURE_HEADER,
    STAFF_REQUEST_CONTEXT, VerifiedRequest, canonical_request,
};
pub use revocation::{
    DEVICE_REVOCATION_VERSION, DeviceRevocation, SIGN_OUT_VERSION, SignOut, SignedDeviceRevocation,
    SignedSignOut, VerifiedDeviceRevocation, VerifiedSignOut,
};
pub use root_key_change::{
    DeviceState, ROOT_KEY_ACCEPTANCE_CONTEXT, ROOT_KEY_CHANGE_VERSION, RootKeyChange,
    RootKeyChangeFields, RootKeyReplacement, SignedRootKeyChange, SignedRootKeyReplacement,
    VerifiedRootKeyChange, VerifiedRootKeyReplacement,
};
