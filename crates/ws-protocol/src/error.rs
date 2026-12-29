//! The one error type of this crate.

/// Everything that can go wrong when building, parsing or verifying a
/// protocol structure, a signed request or a downloaded object.
///
/// Each variant matches one error code in the specifications, section
/// "Error codes" of `docs/protocol/storage.md`, of
/// `docs/protocol/identity.md`, of `docs/protocol/posts.md`, of
/// `docs/protocol/stories.md` and of `docs/protocol/directory.md`.
/// [`Error::code`] returns that code. The test
/// vectors use the same codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The bytes do not follow the format: truncated input, trailing bytes,
    /// a bad magic number, a zero where a value is required, a duplicate,
    /// fields out of order or a value the rules forbid.
    #[error("malformed input")]
    Malformed,

    /// A length, count, size or lifetime is above the limit the
    /// specification sets for it.
    #[error("over limit")]
    OverLimit,

    /// The envelope version or the structure version is not one this
    /// implementation knows.
    #[error("unknown version")]
    UnknownVersion,

    /// An extension marked critical has a type this implementation does not
    /// know.
    #[error("unknown critical extension")]
    UnknownCriticalExtension,

    /// A hash algorithm, signature algorithm or key parameter set that this
    /// version of the protocol does not allow.
    #[error("unsupported algorithm")]
    UnsupportedAlgorithm,

    /// An upload grant names a media type this implementation does not
    /// know.
    #[error("unknown media type")]
    UnknownMediaType,

    /// The envelope holds another kind of structure than the caller asked
    /// for.
    #[error("wrong structure type")]
    WrongStructureType,

    /// The envelope names a signer key other than the expected key, or
    /// the key does not act for the expected account, or the hub recorded
    /// its revocation at or before it received the envelope.
    #[error("wrong signer")]
    WrongSigner,

    /// The signature does not verify.
    #[error("bad signature")]
    BadSignature,

    /// A time in the structure lies further in the future than the allowed
    /// clock skew.
    #[error("not yet valid")]
    NotYetValid,

    /// An upload grant or a manifest has expired, a lease can no longer
    /// be accepted, a delist page is too old, or a story is too old for
    /// the hub to publish, each after the allowance the specification
    /// gives.
    #[error("expired")]
    Expired,

    /// An upload grant, a lease or a delist page names another storage
    /// provider.
    #[error("wrong provider")]
    WrongProvider,

    /// A derivation or a post refers to another manifest than the one
    /// given, or a post names a manifest and none was given, or the
    /// reverse.
    #[error("manifest mismatch")]
    ManifestMismatch,

    /// A derivation names a source object that is not an original in its
    /// manifest, or an image block of a post names an object that is not
    /// an original in the post's manifest.
    #[error("unknown source")]
    UnknownSource,

    /// A post names a manifest that has an expiry time. A post's media
    /// must not end.
    #[error("expiring manifest")]
    ExpiringManifest,

    /// An image block of a post names an original whose media type is a
    /// known type that is not an image.
    #[error("media mismatch")]
    MediaMismatch,

    /// A story names a manifest without an expiry time. A story's media
    /// must end, so that the storage protocol's expiry applies to it.
    #[error("lasting manifest")]
    LastingManifest,

    /// A story holds a block this version cannot show. A viewer refuses
    /// the story rather than show part of it.
    #[error("unsupported block")]
    UnsupportedBlock,

    /// A publication record names another post than the one given or
    /// requested, or another manifest than the post, or the post has no
    /// record.
    #[error("publication mismatch")]
    PublicationMismatch,

    /// A lease acknowledgement names another lease, or has another number
    /// of states than the lease has objects.
    #[error("lease mismatch")]
    LeaseMismatch,

    /// A delist page answers another cursor than the one the provider
    /// asked with.
    #[error("cursor mismatch")]
    CursorMismatch,

    /// A signature under the terms of a collaboration covers other terms
    /// than the ones shown, or is for the other side.
    #[error("terms mismatch")]
    TermsMismatch,

    /// A downloaded or uploaded object has a different size than declared.
    #[error("size mismatch")]
    SizeMismatch,

    /// A downloaded or uploaded object has a different hash than declared.
    #[error("hash mismatch")]
    HashMismatch,

    /// A message whose franking commitment does not open (section 12.2 of
    /// `docs/protocol/messaging.md`).
    #[error("commitment mismatch")]
    CommitmentMismatch,

    /// An identity structure, a signed request or a post names another
    /// account than the one the verifier expects, or a post's manifest
    /// names another account than the post.
    #[error("wrong account")]
    WrongAccount,

    /// A key standing answer carries a device revocation that names
    /// another device key than the answer's certificate.
    #[error("revocation mismatch")]
    RevocationMismatch,

    /// A root key statement of the key directory names another root key
    /// for an account than the one the verifier has pinned.
    #[error("root key changed")]
    RootKeyChanged,
    /// The root key changes lead to the statement's root key, but the holder
    /// of the key before did not sign one of them: an organisation replaced a
    /// key it lost, or somebody claims so. Directory section 8.7.
    #[error("root key replaced without the old one")]
    RootKeyReplaced,
    /// The root key changes lead to the statement's root key, and one of them
    /// is the way back of a person who lost the key before and had allowed it.
    /// Directory section 8.8.
    #[error("root key recovered without the old one")]
    RootKeyRecovered,

    /// The list of openers has no entry of this opener, or the opener did not
    /// make the entry's tag, or an opener request names another root key than
    /// the account's current one. Identity section 21.
    #[error("opener mismatch")]
    OpenerMismatch,

    /// A hub key certificate names a key that the verifier already holds
    /// for another role.
    #[error("role conflict")]
    RoleConflict,

    /// A verifier of the key directory was given a current time earlier
    /// than one it already used. Its clock floor never goes back (section
    /// 1 of `docs/protocol/directory.md`). A local error: it never travels
    /// between parties.
    #[error("clock went back")]
    ClockWentBack,

    /// A request carries no signature header.
    #[error("missing signature")]
    MissingSignature,

    /// An account deletion or a root key change names another hub than the
    /// one that verifies it: its audience is not the verifier's own.
    #[error("wrong audience")]
    WrongAudience,

    /// A request reuses a nonce the server has already recorded for the
    /// same device key. This crate never returns it: replay protection
    /// needs state, so the server's replay check returns it. It is here so
    /// that every error code of the specification has one variant.
    #[error("replayed")]
    Replayed,

    /// A root key change does not follow the account's earlier ones.
    #[error("broken chain")]
    BrokenChain,

    /// The device that asks is new, and what it asks for needs one that is
    /// not (section 9.7 of `docs/protocol/identity.md`). Like
    /// [`Error::Replayed`], only a server returns it.
    #[error("device too new")]
    DeviceTooNew,

    /// A waiting revocation pauses the device key that signed the request.
    /// Like [`Error::Replayed`], only a server returns it.
    #[error("device paused")]
    DevicePaused,

    /// Signing failed: the random source failed, or FIPS 204 rejection
    /// sampling ran past its bound.
    #[error("signing failed")]
    Signing,
}

impl Error {
    /// The error code from the specification, such as `"bad_signature"`.
    ///
    /// Codes are stable. Test vectors name the expected outcome with them.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Malformed => "malformed",
            Self::OverLimit => "over_limit",
            Self::UnknownVersion => "unknown_version",
            Self::UnknownCriticalExtension => "unknown_critical_extension",
            Self::UnsupportedAlgorithm => "unsupported_algorithm",
            Self::UnknownMediaType => "unknown_media_type",
            Self::WrongStructureType => "wrong_structure_type",
            Self::WrongSigner => "wrong_signer",
            Self::BadSignature => "bad_signature",
            Self::NotYetValid => "not_yet_valid",
            Self::Expired => "expired",
            Self::WrongProvider => "wrong_provider",
            Self::ManifestMismatch => "manifest_mismatch",
            Self::UnknownSource => "unknown_source",
            Self::ExpiringManifest => "expiring_manifest",
            Self::MediaMismatch => "media_mismatch",
            Self::LastingManifest => "lasting_manifest",
            Self::UnsupportedBlock => "unsupported_block",
            Self::PublicationMismatch => "publication_mismatch",
            Self::LeaseMismatch => "lease_mismatch",
            Self::CursorMismatch => "cursor_mismatch",
            Self::TermsMismatch => "terms_mismatch",
            Self::SizeMismatch => "size_mismatch",
            Self::HashMismatch => "hash_mismatch",
            Self::CommitmentMismatch => "commitment_mismatch",
            Self::WrongAccount => "wrong_account",
            Self::RevocationMismatch => "revocation_mismatch",
            Self::RootKeyChanged => "root_key_changed",
            Self::RootKeyReplaced => "root_key_replaced",
            Self::RootKeyRecovered => "root_key_recovered",
            Self::OpenerMismatch => "opener_mismatch",
            Self::RoleConflict => "role_conflict",
            Self::ClockWentBack => "clock_went_back",
            Self::MissingSignature => "missing_signature",
            Self::WrongAudience => "wrong_audience",
            Self::Replayed => "replayed",
            Self::BrokenChain => "broken_chain",
            Self::DeviceTooNew => "device_too_new",
            Self::DevicePaused => "device_paused",
            Self::Signing => "signing_failed",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_distinct() {
        let all = [
            Error::Malformed,
            Error::OverLimit,
            Error::UnknownVersion,
            Error::UnknownCriticalExtension,
            Error::UnsupportedAlgorithm,
            Error::UnknownMediaType,
            Error::WrongStructureType,
            Error::WrongSigner,
            Error::BadSignature,
            Error::NotYetValid,
            Error::Expired,
            Error::WrongProvider,
            Error::ManifestMismatch,
            Error::UnknownSource,
            Error::ExpiringManifest,
            Error::MediaMismatch,
            Error::LastingManifest,
            Error::UnsupportedBlock,
            Error::PublicationMismatch,
            Error::LeaseMismatch,
            Error::CursorMismatch,
            Error::TermsMismatch,
            Error::SizeMismatch,
            Error::HashMismatch,
            Error::CommitmentMismatch,
            Error::WrongAccount,
            Error::RevocationMismatch,
            Error::RootKeyChanged,
            Error::RootKeyReplaced,
            Error::RootKeyRecovered,
            Error::OpenerMismatch,
            Error::RoleConflict,
            Error::ClockWentBack,
            Error::MissingSignature,
            Error::WrongAudience,
            Error::Replayed,
            Error::BrokenChain,
            Error::DeviceTooNew,
            Error::DevicePaused,
            Error::Signing,
        ];
        let mut codes: Vec<_> = all.iter().map(|e| e.code()).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), all.len());
    }
}
