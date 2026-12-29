//! Error codes, HTTP statuses and the problem responses built from them.

use axum::http::StatusCode;
use tracing::error;
use ws_core::Problem;

/// A machine-readable error code. Every code of section 16 of
/// `docs/protocol/identity.md` that the hub can return, plus codes of the
/// HTTP API, which the protocol leaves open: `key_in_use`, `revoked`,
/// `unknown_account`, `account_exists`, `terms_not_current`,
/// `sign_up_closed`, `invitation_unknown`, `invitation_over`,
/// `account_deleted`, `not_deleted`, `account_busy`, `export_in_progress`,
/// `export_busy`, `not_approved`, `voice_key_replaced`, `last_voice_key`,
/// `organisation_not_found`, `not_a_recipient`, `approval_used`,
/// `approval_not_found`, `email_unavailable`, `email_invalid`,
/// `email_code_wrong`, `email_code_over`, `email_consent_missing`,
/// `email_consent_wrong`, `way_back_off`, `recovery_running`, `recovery_over`,
/// `recovery_not_ready`, `devices_changed` and `root_key_changes_over`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Code {
    /// `malformed`
    Malformed,
    /// `over_limit`
    OverLimit,
    /// `unknown_version`
    UnknownVersion,
    /// `unknown_critical_extension`
    UnknownCriticalExtension,
    /// `unsupported_algorithm`
    UnsupportedAlgorithm,
    /// `wrong_structure_type`
    WrongStructureType,
    /// `wrong_signer`
    WrongSigner,
    /// `bad_signature`
    BadSignature,
    /// `not_yet_valid`
    NotYetValid,
    /// `expired`
    Expired,
    /// `wrong_account`
    WrongAccount,
    /// `wrong_audience`
    WrongAudience,
    /// `broken_chain`: a root key change does not follow the account's
    /// recorded ones, a backup key the one the hub has, or a list of openers
    /// the last one.
    BrokenChain,
    /// `device_too_new`: the device key that signed the request is new, and
    /// what it asks for needs one that is not.
    DeviceTooNew,
    /// `device_paused`: a revocation of the device key that signed the
    /// request waits.
    DevicePaused,
    /// `missing_signature`
    MissingSignature,
    /// `replayed`
    Replayed,
    /// `key_in_use`: the device key is certified for another account, or
    /// under another certificate.
    KeyInUse,
    /// `root_key_in_use`: the new root key of a change is the root key of
    /// another account, or one that a change replaced.
    RootKeyInUse,
    /// `revoked`: the device key has a recorded revocation or sign-out.
    Revoked,
    /// `unknown_account`: no account and no open reservation has this id,
    /// or no account has this root key.
    UnknownAccount,
    /// `account_exists`: the account was already created, with another
    /// first certificate, or the root key has another account or had one.
    AccountExists,
    /// `terms_not_current`: the request that creates an account does not
    /// accept a text of the terms the hub serves now.
    TermsNotCurrent,
    /// `sign_up_closed`: the hub creates no accounts now.
    SignUpClosed,
    /// `invitation_unknown`: a new account needs an invitation, and the
    /// request has no code or one the hub does not know.
    InvitationUnknown,
    /// `invitation_over`: the invitation is used up or has ended.
    InvitationOver,
    /// `account_deleted`: the hub deleted the account. Nothing more can be
    /// done for it.
    AccountDeleted,
    /// `not_deleted`: the hub has not deleted the account.
    NotDeleted,
    /// `account_busy`: the deletion could not acquire a required lock
    /// within the lock timeout, for example while an export of the account
    /// runs. Retry later.
    AccountBusy,
    /// `export_in_progress`: an export of the account is running.
    ExportInProgress,
    /// `export_busy`: the hub runs as many exports as it allows at once.
    ExportBusy,
    /// `export_unavailable`: the hub has no signer of export headers, or
    /// its directory key is not active and certified at the export's hub
    /// clock reading, so it cannot seal an export.
    ExportUnavailable,
    /// `not_approved`: no owner of the organisation approved the voice key
    /// that enrols, or the approval ended.
    NotApproved,
    /// `voice_key_replaced`: the voice key that an approval replaces is not
    /// the current one.
    VoiceKeyReplaced,
    /// `last_voice_key`: the current voice key is not revoked while the
    /// organisation is open.
    LastVoiceKey,
    /// `organisation_not_found`: organisations have no voice on this hub.
    /// `ws_core::acting_account` answers it to whoever does not act for one.
    OrganisationNotFound,
    /// `not_a_recipient`: the device may not receive this key of the
    /// organisation now, or has another receiving key.
    NotARecipient,
    /// `opener_not_found`: no account has this opener.
    OpenerNotFound,
    /// `opener_in_use`: an opener of the list is one of another account, or the
    /// one of an opener request is in a list already.
    OpenerInUse,
    /// `opener_mismatch`: a new entry in a list of openers, or the one in an
    /// opener request, names another root key than the account's.
    OpenerMismatch,
    /// `openers_missing`: the account has openers, and the change of its root
    /// key names none that stay.
    OpenersMissing,
    /// `approval_used`: another message had this place in the box of an
    /// approval.
    ApprovalUsed,
    /// `approval_not_found`: no open box has this name, or the message before
    /// this one is missing.
    ApprovalNotFound,
    /// `earlier_backups_missing`: the hub keeps the backup keys of earlier root
    /// keys, and the change of the root key brings none.
    EarlierBackupsMissing,
    /// `email_unavailable`: this hub keeps no email addresses.
    EmailUnavailable,
    /// `email_invalid`: no mail can go to the address.
    EmailInvalid,
    /// `email_code_wrong`: the code is not the last one that the hub sent.
    EmailCodeWrong,
    /// `email_consent_missing`: the account has an address, and the change of its
    /// root key brings no consent of the new one.
    EmailConsentMissing,
    /// `email_consent_wrong`: the consent is for another address or another
    /// choice than the account has.
    EmailConsentWrong,
    /// `email_code_over`: the account waits for no code. The last one was used,
    /// ended, or was wrong too often.
    EmailCodeOver,
    /// `way_back_off`: the account does not allow the way back by mail.
    WayBackOff,
    /// `recovery_running`: somebody else began a way back into the account.
    RecoveryRunning,
    /// `recovery_over`: no way back into the account runs any more.
    RecoveryOver,
    /// `recovery_not_ready`: the 14 days are not over.
    RecoveryNotReady,
    /// `devices_changed`: the statement does not end the devices that the
    /// account has.
    DevicesChanged,
    /// `root_key_changes_over`: the root key of the account changed as often as
    /// it can.
    RootKeyChangesOver,
}

impl Code {
    /// Every code, for tests and documentation.
    pub const ALL: [Self; 56] = [
        Self::Malformed,
        Self::OverLimit,
        Self::UnknownVersion,
        Self::UnknownCriticalExtension,
        Self::UnsupportedAlgorithm,
        Self::WrongStructureType,
        Self::WrongSigner,
        Self::BadSignature,
        Self::NotYetValid,
        Self::Expired,
        Self::WrongAccount,
        Self::WrongAudience,
        Self::BrokenChain,
        Self::DeviceTooNew,
        Self::DevicePaused,
        Self::MissingSignature,
        Self::Replayed,
        Self::KeyInUse,
        Self::RootKeyInUse,
        Self::Revoked,
        Self::UnknownAccount,
        Self::AccountExists,
        Self::TermsNotCurrent,
        Self::SignUpClosed,
        Self::InvitationUnknown,
        Self::InvitationOver,
        Self::AccountDeleted,
        Self::NotDeleted,
        Self::AccountBusy,
        Self::ExportInProgress,
        Self::ExportBusy,
        Self::ExportUnavailable,
        Self::NotApproved,
        Self::VoiceKeyReplaced,
        Self::LastVoiceKey,
        Self::OrganisationNotFound,
        Self::NotARecipient,
        Self::OpenerNotFound,
        Self::OpenerInUse,
        Self::OpenerMismatch,
        Self::OpenersMissing,
        Self::ApprovalUsed,
        Self::ApprovalNotFound,
        Self::EarlierBackupsMissing,
        Self::EmailUnavailable,
        Self::EmailInvalid,
        Self::EmailCodeWrong,
        Self::EmailCodeOver,
        Self::EmailConsentMissing,
        Self::EmailConsentWrong,
        Self::WayBackOff,
        Self::RecoveryRunning,
        Self::RecoveryOver,
        Self::RecoveryNotReady,
        Self::DevicesChanged,
        Self::RootKeyChangesOver,
    ];

    /// The code as it appears in the `code` member of a problem.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Malformed => "malformed",
            Self::OverLimit => "over_limit",
            Self::UnknownVersion => "unknown_version",
            Self::UnknownCriticalExtension => "unknown_critical_extension",
            Self::UnsupportedAlgorithm => "unsupported_algorithm",
            Self::WrongStructureType => "wrong_structure_type",
            Self::WrongSigner => "wrong_signer",
            Self::BadSignature => "bad_signature",
            Self::NotYetValid => "not_yet_valid",
            Self::Expired => "expired",
            Self::WrongAccount => "wrong_account",
            Self::WrongAudience => "wrong_audience",
            Self::BrokenChain => "broken_chain",
            Self::DeviceTooNew => "device_too_new",
            Self::DevicePaused => "device_paused",
            Self::MissingSignature => "missing_signature",
            Self::Replayed => "replayed",
            Self::KeyInUse => "key_in_use",
            Self::RootKeyInUse => "root_key_in_use",
            Self::Revoked => "revoked",
            Self::UnknownAccount => "unknown_account",
            Self::AccountExists => "account_exists",
            Self::TermsNotCurrent => "terms_not_current",
            Self::SignUpClosed => "sign_up_closed",
            Self::InvitationUnknown => "invitation_unknown",
            Self::InvitationOver => "invitation_over",
            Self::AccountDeleted => "account_deleted",
            Self::NotDeleted => "not_deleted",
            Self::AccountBusy => "account_busy",
            Self::ExportInProgress => "export_in_progress",
            Self::ExportBusy => "export_busy",
            Self::ExportUnavailable => "export_unavailable",
            Self::NotApproved => "not_approved",
            Self::VoiceKeyReplaced => "voice_key_replaced",
            Self::LastVoiceKey => "last_voice_key",
            Self::OrganisationNotFound => "organisation_not_found",
            Self::NotARecipient => "not_a_recipient",
            Self::OpenerNotFound => "opener_not_found",
            Self::OpenerInUse => "opener_in_use",
            Self::OpenerMismatch => "opener_mismatch",
            Self::OpenersMissing => "openers_missing",
            Self::ApprovalUsed => "approval_used",
            Self::ApprovalNotFound => "approval_not_found",
            Self::EarlierBackupsMissing => "earlier_backups_missing",
            Self::EmailUnavailable => "email_unavailable",
            Self::EmailInvalid => "email_invalid",
            Self::EmailCodeWrong => "email_code_wrong",
            Self::EmailCodeOver => "email_code_over",
            Self::EmailConsentMissing => "email_consent_missing",
            Self::EmailConsentWrong => "email_consent_wrong",
            Self::WayBackOff => "way_back_off",
            Self::RecoveryRunning => "recovery_running",
            Self::RecoveryOver => "recovery_over",
            Self::RecoveryNotReady => "recovery_not_ready",
            Self::DevicesChanged => "devices_changed",
            Self::RootKeyChangesOver => "root_key_changes_over",
        }
    }

    /// The code for a protocol error, or `None` for errors that cannot
    /// come from parsing or verifying identity structures.
    pub(crate) fn from_protocol(error: ws_protocol::Error) -> Option<Self> {
        use ws_protocol::Error as E;
        Some(match error {
            E::Malformed => Self::Malformed,
            E::OverLimit => Self::OverLimit,
            E::UnknownVersion => Self::UnknownVersion,
            E::UnknownCriticalExtension => Self::UnknownCriticalExtension,
            E::UnsupportedAlgorithm => Self::UnsupportedAlgorithm,
            E::WrongStructureType => Self::WrongStructureType,
            E::WrongSigner => Self::WrongSigner,
            E::BadSignature => Self::BadSignature,
            E::NotYetValid => Self::NotYetValid,
            E::Expired => Self::Expired,
            E::WrongAccount => Self::WrongAccount,
            E::WrongAudience => Self::WrongAudience,
            E::MissingSignature => Self::MissingSignature,
            E::Replayed => Self::Replayed,
            E::OpenerMismatch => Self::OpenerMismatch,
            E::BrokenChain => Self::BrokenChain,
            _ => return None,
        })
    }
}

/// Where a check failed. The same code gets a different status in the
/// signature of a request than in a statement the request carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// The `Whitespace-Signature` header and the request it signs.
    Signature,
    /// The body or the path: a key, a certificate, a revocation or a
    /// sign-out, or an account id.
    Content,
}

/// The HTTP status of a refusal with `code` at `place`.
///
/// For the signature of a request, everything that says the caller is not
/// who it claims, or the request is not fresh, is 401. A header that does
/// not parse is 400. For content, a statement that does not parse is 400,
/// one signed by a key without authority over the account or meant for
/// another hub is 403, and so is a new account the hub is not open to, a time outside its window is 422, a conflict with
/// what the hub recorded is 409, and an unknown account is 404. A deleted
/// account is 410, an account another operation holds 409, and an export
/// beyond the hub's limit 429.
pub const fn status(code: Code, place: Place) -> StatusCode {
    match (code, place) {
        (
            Code::Malformed
            | Code::OverLimit
            | Code::UnknownVersion
            | Code::UnknownCriticalExtension
            | Code::UnsupportedAlgorithm
            | Code::WrongStructureType
            | Code::EmailInvalid,
            _,
        ) => StatusCode::BAD_REQUEST,
        (
            Code::MissingSignature
            | Code::WrongSigner
            | Code::BadSignature
            | Code::NotYetValid
            | Code::Expired
            | Code::WrongAccount
            | Code::Replayed,
            Place::Signature,
        ) => StatusCode::UNAUTHORIZED,
        (
            Code::WrongSigner | Code::BadSignature | Code::WrongAccount | Code::WrongAudience,
            Place::Content,
        )
        | (Code::DeviceTooNew | Code::DevicePaused | Code::OpenerMismatch, _) => {
            StatusCode::FORBIDDEN
        }
        (
            Code::SignUpClosed
            | Code::InvitationUnknown
            | Code::InvitationOver
            | Code::NotApproved
            | Code::EmailCodeWrong,
            _,
        ) => StatusCode::FORBIDDEN,
        (Code::NotYetValid | Code::Expired, Place::Content) => StatusCode::UNPROCESSABLE_ENTITY,
        (
            Code::BrokenChain
            | Code::KeyInUse
            | Code::RootKeyInUse
            | Code::Revoked
            | Code::AccountExists
            | Code::TermsNotCurrent
            | Code::AccountBusy
            | Code::ExportInProgress
            | Code::VoiceKeyReplaced
            | Code::LastVoiceKey
            | Code::NotARecipient
            | Code::OpenerInUse
            | Code::OpenersMissing
            | Code::ApprovalUsed
            | Code::EarlierBackupsMissing
            | Code::EmailCodeOver
            | Code::EmailConsentMissing
            | Code::EmailConsentWrong
            | Code::WayBackOff
            | Code::RecoveryRunning
            | Code::RecoveryNotReady
            | Code::DevicesChanged
            | Code::RootKeyChangesOver,
            _,
        ) => StatusCode::CONFLICT,
        (
            Code::UnknownAccount
            | Code::NotDeleted
            | Code::OrganisationNotFound
            | Code::OpenerNotFound
            | Code::ApprovalNotFound
            | Code::RecoveryOver,
            _,
        ) => StatusCode::NOT_FOUND,
        (Code::AccountDeleted, _) => StatusCode::GONE,
        (Code::ExportBusy, _) => StatusCode::TOO_MANY_REQUESTS,
        (Code::ExportUnavailable | Code::EmailUnavailable, _) => StatusCode::SERVICE_UNAVAILABLE,
        // An account deletion names a hub, a request does not: a request
        // for another hub fails with `bad_signature`. Request-only codes
        // never occur in content. Should one appear, it is still a client
        // error.
        (Code::WrongAudience, Place::Signature)
        | (Code::MissingSignature | Code::Replayed, Place::Content) => StatusCode::BAD_REQUEST,
    }
}

/// Why the hub refused a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    code: Code,
    place: Place,
    detail: String,
}

impl Refusal {
    /// A refusal with `code` at `place`, explained by `detail`.
    pub(crate) fn new(code: Code, place: Place, detail: impl Into<String>) -> Self {
        Self {
            code,
            place,
            detail: detail.into(),
        }
    }

    /// The error code.
    pub fn code(&self) -> Code {
        self.code
    }
}

/// Everything a route or the verifier can fail with.
#[derive(Debug)]
pub(crate) enum Failure {
    /// The request breaks a rule. The client gets the code.
    Refused(Refusal),
    /// The database failed.
    Database(sqlx::Error),
    /// The hub's own records are inconsistent, or a protocol call failed in
    /// a way that input cannot cause.
    Internal(&'static str),
    /// The export signer's configuration check refused: this process's hub
    /// key configuration is not the active one. 503 with
    /// [`ws_core::HUB_KEY_UNUSABLE`], the code of every module for it,
    /// which is not a [`Code`]. The detail says why, for the log only.
    HubKeyUnusable(String),
    /// The account's rate limit budget for the route is spent. 429 with
    /// `Retry-After`, see [`ws_core::RateLimited`].
    RateLimited(ws_core::RateLimited),
    /// A moderator suspended or closed the account while the hub worked on its
    /// request. 403, see [`ws_core::Suspended`].
    Suspended(ws_core::Suspended),
}

impl Failure {
    /// A refusal with `code` at `place`.
    pub(crate) fn refuse(code: Code, place: Place, detail: impl Into<String>) -> Self {
        Self::Refused(Refusal::new(code, place, detail))
    }

    /// A refusal for a protocol error found in `what` at `place`.
    pub(crate) fn protocol(error: ws_protocol::Error, place: Place, what: &str) -> Self {
        match Code::from_protocol(error) {
            Some(code) => Self::refuse(code, place, format!("{what}: {error}.")),
            None => Self::Internal("unexpected protocol error"),
        }
    }
}

impl From<sqlx::Error> for Failure {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

impl From<Failure> for Problem {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Refused(refusal) => Problem::new(status(refusal.code, refusal.place))
                .with_code(refusal.code.as_str())
                .with_detail(refusal.detail),
            Failure::Database(err) => {
                error!(error = %ws_core::loggable_database_error(&err), "identity: database error");
                Problem::new(StatusCode::SERVICE_UNAVAILABLE)
                    .with_detail("The database did not answer.")
            }
            Failure::Internal(what) => {
                error!(what, "identity: internal error");
                Problem::new(StatusCode::INTERNAL_SERVER_ERROR)
            }
            Failure::RateLimited(limited) => limited.problem(),
            Failure::Suspended(suspended) => suspended.into(),
            Failure::HubKeyUnusable(why) => {
                error!(why, "identity: a hub key is unusable");
                Problem::new(StatusCode::SERVICE_UNAVAILABLE)
                    .with_code(ws_core::HUB_KEY_UNUSABLE)
                    .with_detail(
                        "The hub cannot sign with its directory key under its current hub key \
                         configuration.",
                    )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_match_the_protocol_crate() {
        use ws_protocol::Error as E;
        for error in [
            E::Malformed,
            E::OverLimit,
            E::UnknownVersion,
            E::UnknownCriticalExtension,
            E::UnsupportedAlgorithm,
            E::WrongStructureType,
            E::WrongSigner,
            E::BadSignature,
            E::NotYetValid,
            E::Expired,
            E::WrongAccount,
            E::WrongAudience,
            E::MissingSignature,
            E::Replayed,
            E::BrokenChain,
        ] {
            assert_eq!(
                Code::from_protocol(error).map(Code::as_str),
                Some(error.code())
            );
        }
    }

    #[test]
    fn every_status_but_of_what_is_unavailable_is_a_client_error() {
        for code in Code::ALL {
            for place in [Place::Signature, Place::Content] {
                let status = status(code, place);
                if matches!(code, Code::ExportUnavailable | Code::EmailUnavailable) {
                    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
                } else {
                    assert!(status.is_client_error(), "{code:?} {place:?}");
                }
            }
        }
    }
}
