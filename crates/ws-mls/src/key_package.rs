//! What the hub checks before it stores a key package, and a device before it
//! adds one to a group.

use openmls::group::LeafNodeLifetimePolicy;
use openmls::prelude::{
    KeyPackage, KeyPackageIn, KeyPackageVerifyError as Refused, OpenMlsCrypto, ProtocolVersion,
    tls_codec::Deserialize as _,
};
use openmls_traits::OpenMlsProvider as _;
use ws_protocol::UnixTime;

use crate::verify::is_ml_kem_1024_key;
use crate::{CIPHERSUITE, DeviceKeyAnswer, Error, Provider, capabilities, verify_leaf};

/// Checks a serialized key package before the hub stores it (messaging
/// section 6.1). `device` is the directory's answer for the device that
/// publishes it, `now` the hub's time. Returns when the leaf's lifetime
/// ends.
///
/// The leaf's capabilities must equal those of [`capabilities`]. Decision:
/// equality, not a superset. Rejected: accepting more than the hub asks
/// for, which lets a package advertise the extensions and proposals the
/// rule keeps out of groups.
///
/// # Errors
///
/// [`KeyPackageCheckError`] naming the first check that fails.
pub fn verify_key_package(
    provider: &Provider,
    bytes: &[u8],
    device: &DeviceKeyAnswer<'_>,
    now: UnixTime,
) -> Result<UnixTime, KeyPackageCheckError> {
    let key_package = read_key_package(provider.crypto(), bytes, now)?;
    // The answer is for the publishing device whoever signed the certificate,
    // so a certificate of another device fails as `WrongSigner`. A key
    // package has no leaf index; 0 stands in for it.
    verify_leaf(key_package.leaf_node(), 0, &|_| Some(*device), now)?;
    Ok(UnixTime::from_secs(key_package.life_time().not_after()))
}

/// Reads a key package and makes the checks of [`verify_key_package`] but
/// that of its leaf's certificate.
pub(crate) fn read_key_package(
    crypto: &impl OpenMlsCrypto,
    bytes: &[u8],
    now: UnixTime,
) -> Result<KeyPackage, KeyPackageCheckError> {
    let key_package = KeyPackageIn::tls_deserialize_exact(bytes)
        .map_err(|_| KeyPackageCheckError::Malformed)?
        .validate_with_lifetime_policy(
            crypto,
            ProtocolVersion::Mls10,
            LeafNodeLifetimePolicy::VerifyAt(now.as_secs()),
        )
        .map_err(|error| match error {
            Refused::UnsupportedCiphersuite(_) => KeyPackageCheckError::WrongSuite,
            Refused::InvalidSignature | Refused::InvalidLeafNodeSignature => {
                KeyPackageCheckError::BadSignature
            }
            Refused::LifetimeError(_) => KeyPackageCheckError::Lifetime,
            _ => KeyPackageCheckError::Malformed,
        })?;
    if key_package.ciphersuite() != CIPHERSUITE {
        return Err(KeyPackageCheckError::WrongSuite);
    }
    if !is_ml_kem_1024_key(key_package.hpke_init_key().as_slice()) {
        return Err(KeyPackageCheckError::Malformed);
    }
    if key_package.leaf_node().capabilities() != &capabilities() {
        return Err(KeyPackageCheckError::WrongCapabilities);
    }
    Ok(key_package)
}

/// Why [`verify_key_package`] refused a key package.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum KeyPackageCheckError {
    /// The bytes are not one valid MLS key package.
    #[error("it is not a well-formed MLS key package")]
    Malformed,
    /// The key package is not for [`CIPHERSUITE`].
    #[error("it is for the wrong cipher suite")]
    WrongSuite,
    /// The signature of the key package or of its leaf is not valid.
    #[error("its MLS signature is not valid")]
    BadSignature,
    /// The leaf's lifetime is over or has not begun.
    #[error("its lifetime does not hold the current time")]
    Lifetime,
    /// The capabilities are not those of [`capabilities`].
    #[error("its capabilities are not the ones every client advertises")]
    WrongCapabilities,
    /// The leaf's credential or certificate failed [`verify_leaf`].
    #[error("its credential or certificate was refused: {0}")]
    Leaf(#[from] Error),
}
