//! The hub directory key, which signs the headers of sealed account
//! exports (section 10.9 of `docs/protocol/identity.md`).
//!
//! The hub root key certifies the directory key with a hub key
//! certificate (section 6 of `docs/protocol/directory.md`). The export
//! carries that certificate, so a device that knows only the hub root key
//! can check who signed the header without trusting the connection.

use std::fmt;

use zeroize::Zeroizing;

use ws_core::ExportHeaderSigner;
use ws_crypto::{SignatureAlgorithm, SigningKey, VerifyingKey};
use ws_protocol::directory::{HubKeyRole, HubKeyring};
use ws_protocol::identity::{Audience, ExportHeader, SignedExportHeader, check_export_signer};
use ws_protocol::{KeyId, UnixTime};

/// The length of a signing key seed.
pub const SEED_LEN: usize = 32;

/// The directory key and its certificate by the hub root key.
/// `Debug` shows only the key id.
pub struct HubExportSigner {
    seed: Zeroizing<[u8; SEED_LEN]>,
    key: SigningKey,
    certificate: Vec<u8>,
    /// The hub root key with the certificate added, for the check of each
    /// export.
    keyring: HubKeyring,
}

/// Why a directory key and certificate do not belong together.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SignerError {
    /// The hub root key does not have the audience as key id.
    #[error("the hub root key's key id is not the audience")]
    WrongRoot,
    /// The root key is not an ML-DSA-87 key.
    #[error("the hub root key is not an ML-DSA-87 public key")]
    BadRoot,
    /// The certificate does not verify with the hub root key.
    #[error("the certificate does not verify with the hub root key: {0}")]
    Certificate(ws_protocol::Error),
    /// The certificate is for another role.
    #[error("the certificate is not for a directory key")]
    WrongRole,
    /// The certificate names another key than the seed's.
    #[error("the certificate names another key than the seed's")]
    WrongKey,
    /// The certificate is retired, revoked, or not valid now.
    #[error("the certificate is not active and valid now")]
    NotUsable,
}

impl HubExportSigner {
    /// The directory key of `seed`, certified by `certificate`, which the
    /// hub root key `root` signed. `root` must have the key id `audience`,
    /// and the certificate must be active and valid at `now`. Each export
    /// checks again at its own time, see
    /// [`ExportHeaderSigner::check_usable`].
    pub fn new(
        audience: &Audience,
        root: &[u8],
        seed: &[u8; SEED_LEN],
        certificate: Vec<u8>,
        now: UnixTime,
    ) -> Result<Self, SignerError> {
        let root = VerifyingKey::from_bytes(root).map_err(|_| SignerError::BadRoot)?;
        if Audience::of(&root) != *audience {
            return Err(SignerError::WrongRoot);
        }
        let mut keyring = HubKeyring::new(&root).map_err(|_| SignerError::BadRoot)?;
        keyring
            .add(&certificate, now)
            .map_err(SignerError::Certificate)?;
        let key = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, seed);
        let id = KeyId::of(key.verifying_key());
        let Some((held_id, standing)) = keyring.keys().next() else {
            return Err(SignerError::WrongKey);
        };
        if standing.role() != HubKeyRole::Directory {
            return Err(SignerError::WrongRole);
        }
        if *held_id != id {
            return Err(SignerError::WrongKey);
        }
        check_export_signer(&keyring, &id, now).map_err(|_| SignerError::NotUsable)?;
        Ok(Self {
            seed: Zeroizing::new(*seed),
            key,
            certificate,
            keyring,
        })
    }

    /// The key id of the directory key.
    pub fn key_id(&self) -> KeyId {
        KeyId::of(self.key.verifying_key())
    }
}

impl ExportHeaderSigner for HubExportSigner {
    fn sign(&self, header: &ExportHeader) -> Result<SignedExportHeader, ws_protocol::Error> {
        header.sign(&self.key)
    }

    fn certificates(&self) -> Vec<Vec<u8>> {
        vec![self.certificate.clone()]
    }

    fn check_usable(&self, at: UnixTime) -> Result<(), ws_protocol::Error> {
        check_export_signer(&self.keyring, &self.key_id(), at)
    }
}

impl fmt::Debug for HubExportSigner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let id = self.key_id();
        let hex: String = id.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
        f.debug_struct("HubExportSigner")
            .field("key_id", &hex)
            .finish_non_exhaustive()
    }
}

impl Clone for HubExportSigner {
    fn clone(&self) -> Self {
        Self {
            seed: self.seed.clone(),
            key: SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &self.seed),
            certificate: self.certificate.clone(),
            keyring: self.keyring.clone(),
        }
    }
}
