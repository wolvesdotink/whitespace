//! The MLS signing key of a device and the certificate that ties it to the
//! account.

use openmls::prelude::{
    BasicCredential, CredentialWithKey, Extension, Extensions, LeafNode, SignaturePublicKey,
    SignatureScheme, UnknownExtension,
};
use openmls_traits::signatures::{Signer, SignerError};
use ws_crypto::{SIGNING_SEED_LEN, SignatureAlgorithm, SigningContext, SigningKey};
use ws_protocol::{AccountId, UnixTime, identity::MlsKeyCertificate};

use crate::{CERTIFICATE_EXTENSION_TYPE_ID, Error, untagged};

/// An OpenMLS [`Signer`] backed by a `ws-crypto` ML-DSA-87 signing key.
///
/// It signs with the empty FIPS 204 context, as the draft requires, and is
/// the only code that may (messaging section 5.1). MLS wants the bare FIPS
/// 204 encodings, so the signer strips the one-byte `ws-crypto` tag from the
/// public key and from each signature.
pub struct DeviceSigner {
    key: SigningKey,
}

impl DeviceSigner {
    /// Wraps an ML-DSA-87 signing key.
    ///
    /// # Errors
    ///
    /// [`Error::WrongSignatureAlgorithm`] for any other parameter set.
    pub fn new(key: SigningKey) -> Result<Self, Error> {
        if key.algorithm() != SignatureAlgorithm::MlDsa87 {
            return Err(Error::WrongSignatureAlgorithm);
        }
        Ok(Self { key })
    }

    /// The public key in the form MLS carries it: the FIPS 204 encoding,
    /// without the `ws-crypto` tag.
    pub fn public_key(&self) -> SignaturePublicKey {
        SignaturePublicKey::from(untagged(self.key.verifying_key().as_bytes()).to_vec())
    }

    /// A basic credential for `identity`, bound to this signer's key.
    ///
    /// The credential carries only the identity. The signature key next to
    /// it is what members verify.
    pub fn credential(&self, identity: impl Into<Vec<u8>>) -> CredentialWithKey {
        CredentialWithKey {
            credential: BasicCredential::new(identity.into()).into(),
            signature_key: self.public_key(),
        }
    }

    /// The seed of the signing key, for [`DeviceState`](crate::DeviceState).
    pub(crate) fn seed(&self) -> &[u8; SIGNING_SEED_LEN] {
        self.key.export_seed()
    }
}

impl Signer for DeviceSigner {
    fn sign(&self, payload: &[u8]) -> Result<Vec<u8>, SignerError> {
        let signature = self
            .key
            .sign(&SigningContext::mls(), payload)
            .map_err(|_| SignerError::SigningError)?;
        Ok(untagged(signature.as_bytes()).to_vec())
    }

    fn signature_scheme(&self) -> SignatureScheme {
        SignatureScheme::MLDSA87
    }
}

/// A device's MLS identity: the signer, the credential, and the leaf
/// extension that carries the MLS key certificate.
pub struct MlsIdentity {
    /// The MLS signer, backed by a fresh ML-DSA-87 key.
    pub signer: DeviceSigner,
    /// A basic credential whose identity is the 16-byte account id.
    pub credential: CredentialWithKey,
    /// The leaf extension `0xF001` that carries the signed MLS key
    /// certificate.
    pub leaf_extensions: Extensions<LeafNode>,
}

impl MlsIdentity {
    /// Joins an MLS key, the account id and the signed certificate for both, for
    /// a caller whose device key is elsewhere. It does not check the
    /// certificate: members and the hub refuse a leaf with a wrong one.
    ///
    /// # Errors
    ///
    /// [`Error::WrongSignatureAlgorithm`] if `key` is not ML-DSA-87.
    pub fn from_parts(
        key: SigningKey,
        account: Vec<u8>,
        certificate: Vec<u8>,
    ) -> Result<Self, Error> {
        let signer = DeviceSigner::new(key)?;
        let leaf_extensions = Extensions::single(Extension::Unknown(
            CERTIFICATE_EXTENSION_TYPE_ID,
            UnknownExtension(certificate),
        ))
        .map_err(|_| Error::Provider)?;
        Ok(Self {
            credential: signer.credential(account),
            signer,
            leaf_extensions,
        })
    }
}

/// Generates a device's MLS identity.
///
/// It makes a fresh ML-DSA-87 key and has `device_key` certify it as an MLS
/// key for `account` at time `now`.
///
/// # Errors
///
/// [`Error::Provider`] if the random source fails, and
/// [`Error::CertificateInvalid`] with the protocol's error if the
/// certificate cannot be made or signed, for example
/// `UnsupportedAlgorithm` when `device_key` is not ML-DSA-65.
pub fn new_mls_identity(
    device_key: &SigningKey,
    account: AccountId,
    now: UnixTime,
) -> Result<MlsIdentity, Error> {
    let mls_key = SigningKey::generate(SignatureAlgorithm::MlDsa87).map_err(|_| Error::Provider)?;
    let certificate = MlsKeyCertificate::new(account, mls_key.verifying_key(), now)
        .and_then(|certificate| certificate.sign(device_key))
        .map_err(|e| Error::CertificateInvalid(0, e))?;
    MlsIdentity::from_parts(
        mls_key,
        account.as_bytes().to_vec(),
        certificate.as_bytes().to_vec(),
    )
}
