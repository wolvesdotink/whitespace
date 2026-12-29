//! The one error type of this crate: a closed set of codes.

use core::fmt;

use ws_protocol::post::{PostError, PublishCode, PublishError};

macro_rules! codes {
    ($( $(#[$doc:meta])* $variant:ident => $code:literal, )*) => {
        /// What went wrong, as one code out of a closed set.
        ///
        /// The codes of the protocol documents keep their names: a code that
        /// `docs/protocol/identity.md`, `posts.md` or `directory.md` defines
        /// means what the document says. The publish codes are those of
        /// section 18 of `docs/protocol/posts.md`, and
        /// `media_type_not_supported` is that of the hub's media module.
        /// The rest are this crate's own.
        ///
        /// The set is closed on purpose: a binding generator maps it to one
        /// enum in Swift, Kotlin or TypeScript, and a caller can branch on
        /// every value. No code carries data, so no error can carry key
        /// bytes, text from a post or anything else a caller passed in.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
        pub enum ErrorCode {
            $( $(#[$doc])* $variant, )*
        }

        impl ErrorCode {
            /// Every code, in declaration order.
            pub const ALL: &'static [ErrorCode] = &[$(ErrorCode::$variant,)*];

            /// The code as text, such as `"bad_signature"`.
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(ErrorCode::$variant => $code,)*
                }
            }
        }
    };
}

codes! {
    // Codes of the protocol documents.
    /// The bytes break the format.
    Malformed => "malformed",
    /// A length or count above its limit.
    OverLimit => "over_limit",
    /// A version this implementation does not know.
    UnknownVersion => "unknown_version",
    /// A critical extension of unknown type.
    UnknownCriticalExtension => "unknown_critical_extension",
    /// A key or signature of a parameter set the structure does not allow.
    UnsupportedAlgorithm => "unsupported_algorithm",
    /// A media type this implementation does not know.
    UnknownMediaType => "unknown_media_type",
    /// The envelope holds another structure type than expected.
    WrongStructureType => "wrong_structure_type",
    /// Another key than the expected one signed, or the key does not act
    /// for the account, or it was revoked before the hub received the
    /// structure.
    WrongSigner => "wrong_signer",
    /// A signature does not verify.
    BadSignature => "bad_signature",
    /// A time lies more than the allowed skew in the future.
    NotYetValid => "not_yet_valid",
    /// A time lies too far in the past, or an answer is no longer fresh.
    Expired => "expired",
    /// A structure names another storage provider.
    WrongProvider => "wrong_provider",
    /// A post and its manifest do not belong together.
    ManifestMismatch => "manifest_mismatch",
    /// An image names an object that is not an original of the manifest.
    UnknownSource => "unknown_source",
    /// A post names a manifest with an expiry time.
    ExpiringManifest => "expiring_manifest",
    /// An image block names an original that is not an image.
    MediaMismatch => "media_mismatch",
    /// An image story names a manifest without an expiry time.
    LastingManifest => "lasting_manifest",
    /// A publication record does not belong to the post or the request.
    PublicationMismatch => "publication_mismatch",
    /// A lease acknowledgement does not belong to the lease.
    LeaseMismatch => "lease_mismatch",
    /// A delist page answers another cursor.
    CursorMismatch => "cursor_mismatch",
    /// An object has another size than declared.
    SizeMismatch => "size_mismatch",
    /// An object has another hash than declared.
    HashMismatch => "hash_mismatch",
    /// A structure names another account than expected.
    WrongAccount => "wrong_account",
    /// A structure names another hub or service than expected.
    WrongAudience => "wrong_audience",
    /// A key standing answer carries a revocation of another key.
    RevocationMismatch => "revocation_mismatch",
    /// The directory names another root key than the one pinned.
    RootKeyChanged => "root_key_changed",
    /// The root key changes lead to the statement's root key, but one of them
    /// is an organisation's replacement of a key it lost, which nobody agreed
    /// to yet.
    RootKeyReplaced => "root_key_replaced",
    /// The root key changes lead to the statement's root key, and one of them
    /// is the way back of a person who lost the key before.
    RootKeyRecovered => "root_key_recovered",
    /// The root key changes served for an account do not form one chain that
    /// leads to its root key.
    BrokenChain => "broken_chain",
    /// A hub key certificate names a key held for another role.
    RoleConflict => "role_conflict",
    /// The list of openers does not have this opener, or not as it was made.
    OpenerMismatch => "opener_mismatch",
    /// A directory time went back. [`ViewerState`](crate::ViewerState)
    /// keeps its own floor, so a caller of this crate does not see it.
    ClockWentBack => "clock_went_back",
    /// A request without a signature header.
    MissingSignature => "missing_signature",
    /// A request nonce was used before.
    Replayed => "replayed",
    /// A signature covers other terms than the ones shown, or is for the
    /// other side.
    TermsMismatch => "terms_mismatch",
    /// Signing failed: the random source failed, or FIPS 204 rejection
    /// sampling ran past its bound.
    SigningFailed => "signing_failed",

    // Publish codes of section 18 of the posts protocol.
    /// A block the hub would show as a fallback card.
    UnsupportedBlock => "unsupported_block",
    /// The manifest lists an original that no block shows.
    UnusedMedia => "unused_media",
    /// A text holds a character the publish rule refuses.
    InvalidCharacters => "invalid_characters",
    /// A text is not in NFC.
    NotNormalized => "not_normalized",
    /// A text starts or ends with a space or a line break, or has too many
    /// line breaks in a row.
    InvalidFormat => "invalid_format",
    /// A grapheme cluster has too many code points.
    ClusterTooLong => "cluster_too_long",
    /// A text has too many grapheme clusters.
    TooLong => "too_long",
    /// A collaboration deliverable without the paid-partnership label.
    MissingPartnershipLabel => "missing_partnership_label",
    /// An image does not have its block's aspect ratio.
    AspectMismatch => "aspect_mismatch",
    /// The terms of a collaboration hold a number outside its limits, or an
    /// extension this version cannot show.
    OutOfRange => "out_of_range",

    // Codes of the hub's media module.
    /// An original has a media type the hub does not scan. The hub
    /// answers a manifest with it `media_type_not_supported`.
    MediaTypeNotSupported => "media_type_not_supported",

    // Codes of this crate.
    /// An argument has the wrong length or form, such as an account id
    /// that is not 16 bytes or a key that is not an encoded ML-DSA key.
    InvalidInput => "invalid_input",
    /// Stored key bytes hold another kind of key than the call expects,
    /// such as a root key given where a device key is needed.
    WrongKeyKind => "wrong_key_kind",
    /// Stored bytes belong to another hub than the one given.
    WrongHub => "wrong_hub",
    /// This session handle signed out and dropped its device key, so it
    /// cannot sign.
    SignedOut => "signed_out",
    /// Stored state does not pass its checksum, or its layout is broken.
    StateCorrupt => "state_corrupt",
    /// The platform's secure random source failed.
    Randomness => "randomness",
    /// An error of a newer `ws-protocol` that this crate does not know
    /// yet. It is a bug in this crate if a caller ever sees it.
    Unexpected => "unexpected",
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// An error of this crate: a code and nothing else.
///
/// The message is the code. It never holds an argument of the failed call,
/// so it is safe to log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
#[cfg_attr(feature = "uniffi", uniffi::export(Display))]
pub struct ClientError {
    code: ErrorCode,
}

impl ClientError {
    /// An error with `code`.
    pub const fn new(code: ErrorCode) -> Self {
        Self { code }
    }

    /// The code.
    pub const fn code(&self) -> ErrorCode {
        self.code
    }
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code.as_str())
    }
}

impl std::error::Error for ClientError {}

impl From<ErrorCode> for ClientError {
    fn from(code: ErrorCode) -> Self {
        Self::new(code)
    }
}

impl From<ws_protocol::Error> for ClientError {
    fn from(error: ws_protocol::Error) -> Self {
        use ws_protocol::Error as E;
        let code = match error {
            E::Malformed => ErrorCode::Malformed,
            E::OverLimit => ErrorCode::OverLimit,
            E::UnknownVersion => ErrorCode::UnknownVersion,
            E::UnknownCriticalExtension => ErrorCode::UnknownCriticalExtension,
            E::UnsupportedAlgorithm => ErrorCode::UnsupportedAlgorithm,
            E::UnknownMediaType => ErrorCode::UnknownMediaType,
            E::WrongStructureType => ErrorCode::WrongStructureType,
            E::WrongSigner => ErrorCode::WrongSigner,
            E::BadSignature => ErrorCode::BadSignature,
            E::NotYetValid => ErrorCode::NotYetValid,
            E::Expired => ErrorCode::Expired,
            E::WrongProvider => ErrorCode::WrongProvider,
            E::ManifestMismatch => ErrorCode::ManifestMismatch,
            E::UnknownSource => ErrorCode::UnknownSource,
            E::ExpiringManifest => ErrorCode::ExpiringManifest,
            E::LastingManifest => ErrorCode::LastingManifest,
            E::MediaMismatch => ErrorCode::MediaMismatch,
            E::PublicationMismatch => ErrorCode::PublicationMismatch,
            E::LeaseMismatch => ErrorCode::LeaseMismatch,
            E::CursorMismatch => ErrorCode::CursorMismatch,
            E::SizeMismatch => ErrorCode::SizeMismatch,
            E::HashMismatch => ErrorCode::HashMismatch,
            E::WrongAccount => ErrorCode::WrongAccount,
            E::WrongAudience => ErrorCode::WrongAudience,
            E::RevocationMismatch => ErrorCode::RevocationMismatch,
            E::RootKeyChanged => ErrorCode::RootKeyChanged,
            E::RootKeyReplaced => ErrorCode::RootKeyReplaced,
            E::RootKeyRecovered => ErrorCode::RootKeyRecovered,
            E::BrokenChain => ErrorCode::BrokenChain,
            E::RoleConflict => ErrorCode::RoleConflict,
            E::OpenerMismatch => ErrorCode::OpenerMismatch,
            E::ClockWentBack => ErrorCode::ClockWentBack,
            E::MissingSignature => ErrorCode::MissingSignature,
            E::Replayed => ErrorCode::Replayed,
            E::TermsMismatch => ErrorCode::TermsMismatch,
            E::Signing => ErrorCode::SigningFailed,
            E::UnsupportedBlock => ErrorCode::UnsupportedBlock,
            _ => ErrorCode::Unexpected,
        };
        Self::new(code)
    }
}

impl From<PostError> for ClientError {
    fn from(error: PostError) -> Self {
        error.error().into()
    }
}

impl From<PublishError> for ClientError {
    fn from(error: PublishError) -> Self {
        error.code().into()
    }
}

impl From<PublishCode> for ClientError {
    fn from(code: PublishCode) -> Self {
        let code = match code {
            PublishCode::UnsupportedBlock => ErrorCode::UnsupportedBlock,
            PublishCode::UnusedMedia => ErrorCode::UnusedMedia,
            PublishCode::InvalidCharacters => ErrorCode::InvalidCharacters,
            PublishCode::NotNormalized => ErrorCode::NotNormalized,
            PublishCode::InvalidFormat => ErrorCode::InvalidFormat,
            PublishCode::ClusterTooLong => ErrorCode::ClusterTooLong,
            PublishCode::TooLong => ErrorCode::TooLong,
            PublishCode::MissingPartnershipLabel => ErrorCode::MissingPartnershipLabel,
            PublishCode::AspectMismatch => ErrorCode::AspectMismatch,
            PublishCode::OutOfRange => ErrorCode::OutOfRange,
            _ => ErrorCode::Unexpected,
        };
        Self::new(code)
    }
}

impl From<ws_crypto::Error> for ClientError {
    fn from(error: ws_crypto::Error) -> Self {
        let code = match error {
            ws_crypto::Error::Randomness => ErrorCode::Randomness,
            ws_crypto::Error::Signing => ErrorCode::SigningFailed,
            ws_crypto::Error::InvalidEncoding => ErrorCode::InvalidInput,
            ws_crypto::Error::InvalidSignature => ErrorCode::BadSignature,
            _ => ErrorCode::Unexpected,
        };
        Self::new(code)
    }
}

/// The result type of this crate.
pub type Result<T> = core::result::Result<T, ClientError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_distinct_lowercase_words() {
        let mut seen: Vec<&str> = ErrorCode::ALL.iter().map(|c| c.as_str()).collect();
        assert!(
            seen.iter().all(|c| {
                !c.is_empty() && c.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
            })
        );
        let count = seen.len();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), count);
    }

    #[test]
    fn protocol_codes_keep_the_protocol_names() {
        use ws_protocol::Error as E;
        for error in [
            E::Malformed,
            E::OverLimit,
            E::UnknownVersion,
            E::UnknownCriticalExtension,
            E::UnsupportedAlgorithm,
            E::UnknownMediaType,
            E::WrongStructureType,
            E::WrongSigner,
            E::BadSignature,
            E::NotYetValid,
            E::Expired,
            E::WrongProvider,
            E::ManifestMismatch,
            E::UnknownSource,
            E::ExpiringManifest,
            E::LastingManifest,
            E::MediaMismatch,
            E::PublicationMismatch,
            E::LeaseMismatch,
            E::CursorMismatch,
            E::SizeMismatch,
            E::HashMismatch,
            E::WrongAccount,
            E::WrongAudience,
            E::RevocationMismatch,
            E::RootKeyChanged,
            E::RootKeyReplaced,
            E::RootKeyRecovered,
            E::BrokenChain,
            E::OpenerMismatch,
            E::RoleConflict,
            E::ClockWentBack,
            E::MissingSignature,
            E::Replayed,
            E::TermsMismatch,
            E::Signing,
            E::UnsupportedBlock,
        ] {
            assert_eq!(ClientError::from(error).code().as_str(), error.code());
        }
    }

    #[test]
    fn publish_codes_keep_the_protocol_names() {
        use PublishCode as P;
        for code in [
            P::UnsupportedBlock,
            P::UnusedMedia,
            P::InvalidCharacters,
            P::NotNormalized,
            P::InvalidFormat,
            P::ClusterTooLong,
            P::TooLong,
            P::MissingPartnershipLabel,
            P::AspectMismatch,
            P::OutOfRange,
        ] {
            let error = ClientError::from(PublishError::new(code, Some(3)));
            assert_eq!(error.code().as_str(), code.code());
            assert_eq!(error.to_string(), code.code());
        }
    }
}
