//! How the posts, comments, stories, media and collaborations modules get
//! records signed with the hub media key, without holding it.

use ws_crypto::VerifyingKey;
use ws_protocol::comment::{CommentRecord, SignedCommentRecord};
use ws_protocol::figures::{FiguresRecord, SignedFiguresRecord};
use ws_protocol::post::{Publication, SignedPublication};
use ws_protocol::{Derivation, KeyId, SignedDerivation, UnixTime};

/// Signs the records a viewer takes as the hub's word, with the hub media
/// key: publication records (section 12.5 of `docs/protocol/posts.md`) for
/// the posts and stories modules, and comment records (section 7 of
/// `docs/protocol/comments.md`) for the comments module. Nothing else.
///
/// The binary that holds the key implements it and puts it into the app
/// state with [`AppState::with_record_signer`](crate::AppState::with_record_signer).
/// No module can get the key itself, nor sign any other structure with it:
/// the interface takes only these two records, and the key's type lives in
/// the binary, which no module can depend on. A route that would sign and
/// finds no signer in the state answers 500 and logs the wiring mistake.
///
/// A caller checks [`check_signing`](Self::check_signing) at the time the
/// record states before it signs, and refuses with `hub_key_unusable` if
/// the check fails.
pub trait HubRecordSigner: Send + Sync + 'static {
    /// The key id of the hub media key.
    fn key_id(&self) -> KeyId;

    /// The verifying key of the hub media key, which the posts module
    /// records for each key that signed one of its records.
    fn verifying_key(&self) -> &VerifyingKey;

    /// Checks that the key may sign at `at`, by the hub clock: inside the
    /// window the hub root key's certificates give it.
    ///
    /// # Errors
    ///
    /// The reason, for the log, if `at` lies outside the window.
    fn check_signing(&self, at: UnixTime) -> Result<(), String>;

    /// Signs a publication record.
    ///
    /// # Errors
    ///
    /// As for [`Publication::sign`].
    fn sign_publication(
        &self,
        record: &Publication,
    ) -> Result<SignedPublication, ws_protocol::Error>;

    /// Signs a comment record.
    ///
    /// # Errors
    ///
    /// As for [`CommentRecord::sign`].
    fn sign_comment_record(
        &self,
        record: &CommentRecord,
    ) -> Result<SignedCommentRecord, ws_protocol::Error>;
}

/// Signs derivation records (section 9.2 of `docs/protocol/storage.md`)
/// with the hub media key, for the media module, and nothing else: that
/// module cannot sign a publication or a comment record, and the modules
/// that sign those cannot sign a derivation.
///
/// The binary that holds the key implements it and puts it into the app
/// state with
/// [`AppState::with_derivation_signer`](crate::AppState::with_derivation_signer).
/// A caller checks [`check_signing`](Self::check_signing) at the time the
/// record states before it signs.
pub trait DerivationSigner: Send + Sync + 'static {
    /// Checks that the key may sign at `at`, as
    /// [`HubRecordSigner::check_signing`].
    ///
    /// # Errors
    ///
    /// The reason, for the log, if the key may not sign then.
    fn check_signing(&self, at: UnixTime) -> Result<(), String>;

    /// Signs a derivation record.
    ///
    /// # Errors
    ///
    /// As for [`Derivation::sign`].
    fn sign_derivation(&self, record: &Derivation) -> Result<SignedDerivation, ws_protocol::Error>;
}

/// Signs figures records (section 11 of `docs/protocol/collaborations.md`)
/// with the hub media key, for the collaborations module, and nothing else.
///
/// The binary that holds the key implements it and puts it into the app
/// state with
/// [`AppState::with_figures_signer`](crate::AppState::with_figures_signer).
pub trait FiguresSigner: Send + Sync + 'static {
    /// Checks that the key may sign at `at`, as
    /// [`HubRecordSigner::check_signing`]. A caller asks for the time it signs
    /// at, because the record may state an earlier one.
    ///
    /// # Errors
    ///
    /// The reason, for the log, if the key may not sign then.
    fn check_signing(&self, at: UnixTime) -> Result<(), String>;

    /// Signs a figures record.
    ///
    /// # Errors
    ///
    /// As for [`FiguresRecord::sign`].
    fn sign_figures(
        &self,
        record: &FiguresRecord,
    ) -> Result<SignedFiguresRecord, ws_protocol::Error>;
}
