//! [`DirectoryExportSigner`]: the hub directory key as the signer of the
//! headers of sealed account exports (section 10.9 of
//! `docs/protocol/identity.md`, section 6.1 of
//! `docs/protocol/directory.md`).
//!
//! The export header is the fourth statement the directory key signs, next
//! to key standing answers, root key statements and provider entries. The
//! signer is the directory key that [`SignedDirectory::start`] loaded and
//! checked, shared with the directory, not a copy of its seed. The identity
//! module reaches it through [`ws_core::ExportHeaderSigner`], so it does
//! not depend on this crate.
//!
//! - Fence. [`ExportHeaderSigner::check_configuration`] is the
//!   configuration check of every other use of the directory key: a
//!   process whose hub key configuration is not the active one signs no
//!   new export header.
//! - Signing window. [`ExportHeaderSigner::check_usable`] applies the rule
//!   of section 10.9 with
//!   [`check_export_signer`](ws_protocol::identity::check_export_signer) to
//!   the keyring of every certificate the directory holds: at the hub
//!   clock reading the header carries, the key must be active and within
//!   its certified time, from the earliest issued at of its certificates up
//!   to their latest valid until, with no clock skew. That is narrower than
//!   the directory's own signing window, which starts 300 seconds before
//!   the earliest issued at.
//! - Certificates. The export carries the directory key's certificates, as
//!   [`HubKeys::certificates_of`] gives them. A sealed export carries at
//!   most [`MAX_EXPORT_CERTIFICATES`]. For a key with more, it carries the
//!   one with the earliest issued at and those with the latest valid until.
//!   A key the hub signs with has only active certificates, so a keyring
//!   that adds these merges to the same standing as one that adds all of
//!   them: a device that holds only the hub root key checks the header
//!   with them exactly as the hub checked it.

use std::sync::Arc;

use sqlx::PgConnection;
use ws_core::{ExportHeaderSigner, LookupError, LookupFuture};
use ws_protocol::directory::{HubKeyring, SignedHubKeyCertificate};
use ws_protocol::identity::{
    ExportHeader, MAX_EXPORT_CERTIFICATES, SignedExportHeader, check_export_signer,
};
use ws_protocol::{KeyId, UnixTime};

use crate::keys::HubKeys;
use crate::service::SignedDirectory;
use crate::settings::DirectoryKey;
use crate::store;

/// The directory key of a [`SignedDirectory`] as the signer of export
/// headers. Make it with [`SignedDirectory::export_signer`] and put it into
/// the app state with
/// [`AppState::with_export_signer`](ws_core::AppState::with_export_signer).
/// `Debug` shows only the key id.
#[derive(Clone)]
pub struct DirectoryExportSigner {
    key: Arc<DirectoryKey>,
    keyring: HubKeyring,
    certificates: Vec<Vec<u8>>,
    fingerprint: [u8; 32],
}

impl DirectoryExportSigner {
    pub(crate) fn new(key: Arc<DirectoryKey>, keys: &HubKeys, fingerprint: [u8; 32]) -> Self {
        let key_id = key.key_id();
        let all: Vec<&[u8]> = keys.certificates_of(&key_id).collect();
        Self {
            certificates: carried(keys, &all),
            keyring: keys.keyring().clone(),
            key,
            fingerprint,
        }
    }

    /// The key id of the directory key.
    pub fn key_id(&self) -> KeyId {
        self.key.key_id()
    }
}

/// The certificates of one key that an export carries, from `all`, in the
/// order the hub read them: all of them if they fit, else the one with the
/// earliest issued at and those with the latest valid until.
fn carried(keys: &HubKeys, all: &[&[u8]]) -> Vec<Vec<u8>> {
    if all.len() <= MAX_EXPORT_CERTIFICATES {
        return all.iter().map(|bytes| bytes.to_vec()).collect();
    }
    // Every certificate verified at start. Read its times again without a
    // time limit on issued at.
    let times: Vec<(UnixTime, UnixTime)> = all
        .iter()
        .map(|bytes| {
            SignedHubKeyCertificate::from_bytes(bytes)
                .and_then(|signed| signed.verify(keys.root_key(), UnixTime::NEVER))
                .map(|verified| {
                    let c = verified.contents();
                    (c.issued_at(), c.valid_until())
                })
                .unwrap_or((UnixTime::NEVER, UnixTime::from_secs(0)))
        })
        .collect();
    let earliest = (0..all.len()).min_by_key(|&i| times[i].0).unwrap_or(0);
    let mut by_until: Vec<usize> = (0..all.len()).filter(|&i| i != earliest).collect();
    by_until.sort_by_key(|&i| std::cmp::Reverse(times[i].1));
    let mut chosen: Vec<usize> = std::iter::once(earliest)
        .chain(by_until.into_iter().take(MAX_EXPORT_CERTIFICATES - 1))
        .collect();
    chosen.sort_unstable();
    chosen.into_iter().map(|i| all[i].to_vec()).collect()
}

impl SignedDirectory {
    /// The directory key as the signer of export headers, with the
    /// certificates and the configuration fingerprint of this directory.
    pub fn export_signer(&self) -> DirectoryExportSigner {
        DirectoryExportSigner::new(self.shared_signer(), self.keys(), *self.configuration())
    }
}

impl ExportHeaderSigner for DirectoryExportSigner {
    fn sign(&self, header: &ExportHeader) -> Result<SignedExportHeader, ws_protocol::Error> {
        header.sign(self.key.signing_key())
    }

    fn certificates(&self) -> Vec<Vec<u8>> {
        self.certificates.clone()
    }

    fn check_usable(&self, at: UnixTime) -> Result<(), ws_protocol::Error> {
        check_export_signer(&self.keyring, &self.key.key_id(), at)
    }

    fn check_configuration<'a>(&'a self, conn: &'a mut PgConnection) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            store::check_fingerprint(conn, &self.fingerprint)
                .await
                .map_err(LookupError::from)
        })
    }
}

impl std::fmt::Debug for DirectoryExportSigner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectoryExportSigner")
            .field("key_id", &crate::text::hex(self.key.key_id().as_bytes()))
            .field("certificates", &self.certificates.len())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use ws_crypto::{SignatureAlgorithm, SigningKey};
    use ws_protocol::directory::{HubKeyCertificate, HubKeyRole, HubKeyState};

    use super::*;
    use crate::keys::CertificateFile;

    const NOW: u64 = 1_800_000_000;
    const DAY: u64 = 86_400;

    fn certificate(root: &SigningKey, key: &DirectoryKey, from: u64, until: u64) -> Vec<u8> {
        HubKeyCertificate::new(
            HubKeyRole::Directory,
            key.verifying_key(),
            UnixTime::from_secs(from),
            UnixTime::from_secs(until),
            HubKeyState::Active,
        )
        .and_then(|c| c.sign(root))
        .unwrap_or_else(|err| panic!("{err}"))
        .as_bytes()
        .to_vec()
    }

    /// The directory key's keys with `certificates`, as a start loads them.
    fn keys(root: &SigningKey, key: &DirectoryKey, certificates: &[Vec<u8>]) -> HubKeys {
        let files: Vec<CertificateFile> = certificates
            .iter()
            .enumerate()
            .map(|(i, bytes)| CertificateFile {
                name: format!("directory-{i}.cert"),
                bytes: bytes.clone(),
            })
            .collect();
        HubKeys::load(
            root.verifying_key(),
            &files,
            &[(HubKeyRole::Directory, key.verifying_key())],
            UnixTime::from_secs(NOW),
        )
        .unwrap_or_else(|err| panic!("{err}"))
    }

    /// The keyring a device builds from the certificates an export carries.
    fn device_keyring(root: &SigningKey, carried: &[Vec<u8>]) -> HubKeyring {
        let mut keyring = HubKeyring::new(root.verifying_key()).unwrap_or_else(|e| panic!("{e}"));
        for certificate in carried {
            keyring
                .add(certificate, UnixTime::from_secs(NOW))
                .unwrap_or_else(|err| panic!("{err}"));
        }
        keyring
    }

    fn signer(
        root: &SigningKey,
        key: DirectoryKey,
        certificates: &[Vec<u8>],
    ) -> (DirectoryExportSigner, HubKeys) {
        let keys = keys(root, &key, certificates);
        (
            DirectoryExportSigner::new(Arc::new(key), &keys, [0; 32]),
            keys,
        )
    }

    /// A renewed directory key: the export carries every certificate of
    /// the key, in the order the hub read them, and a device that holds
    /// only the hub root key and adds them checks the header exactly as
    /// the hub did.
    #[test]
    fn a_renewed_key_carries_every_certificate() {
        let root =
            SigningKey::generate(SignatureAlgorithm::MlDsa87).unwrap_or_else(|e| panic!("{e}"));
        let key = DirectoryKey::generate().unwrap_or_else(|e| panic!("{e}"));
        let first = certificate(&root, &key, NOW - 40 * DAY, NOW + 50 * DAY);
        let renewal = certificate(&root, &key, NOW - 10 * DAY, NOW + 80 * DAY);
        let (signer, keys) = signer(&root, key, &[first.clone(), renewal.clone()]);
        assert_eq!(signer.certificates(), vec![first, renewal]);
        let device = device_keyring(&root, &signer.certificates());
        let id = signer.key_id();
        for at in [
            NOW - 40 * DAY - 1,
            NOW - 40 * DAY,
            NOW,
            NOW + 50 * DAY,
            NOW + 80 * DAY - 1,
            NOW + 80 * DAY,
        ] {
            let at = UnixTime::from_secs(at);
            assert_eq!(
                check_export_signer(&device, &id, at).is_ok(),
                signer.check_usable(at).is_ok(),
                "at {at:?}"
            );
            assert_eq!(
                check_export_signer(keys.keyring(), &id, at).is_ok(),
                signer.check_usable(at).is_ok()
            );
        }
        assert!(
            signer
                .check_usable(UnixTime::from_secs(NOW + 60 * DAY))
                .is_ok()
        );
        assert!(
            signer
                .check_usable(UnixTime::from_secs(NOW - 40 * DAY - 1))
                .is_err()
        );
        assert!(
            signer
                .check_usable(UnixTime::from_secs(NOW + 80 * DAY))
                .is_err()
        );
    }

    /// More certificates than a sealed export carries: it carries the
    /// earliest issued and those valid the longest, and a device's keyring
    /// of them holds the same certified time as the hub's of all of them.
    #[test]
    fn a_key_with_more_certificates_than_an_export_carries() {
        let root =
            SigningKey::generate(SignatureAlgorithm::MlDsa87).unwrap_or_else(|e| panic!("{e}"));
        let key = DirectoryKey::generate().unwrap_or_else(|e| panic!("{e}"));
        // Eleven certificates, five days apart, the earliest first, each
        // valid for 30 days but the fourth, valid for 90 days and so the
        // longest: the order of validity differs from the order of issue.
        let all: Vec<Vec<u8>> = (0..11u64)
            .map(|i| {
                let from = NOW - 85 * DAY + i * 5 * DAY;
                let days = if i == 3 { 90 } else { 30 };
                certificate(&root, &key, from, from + days * DAY)
            })
            .collect();
        let (signer, keys) = signer(&root, key, &all);
        let carried = signer.certificates();
        assert_eq!(carried.len(), MAX_EXPORT_CERTIFICATES);
        // The earliest issued, then the seven valid longest: the fourth
        // and the six issued last. In the order the hub read them.
        let expected: Vec<Vec<u8>> = [0, 3, 5, 6, 7, 8, 9, 10]
            .into_iter()
            .map(|i| all[i].clone())
            .collect();
        assert_eq!(carried, expected);
        let id = signer.key_id();
        let device = device_keyring(&root, &carried);
        let held = keys
            .keyring()
            .standing(&id)
            .map(|s| (s.issued_from(), s.valid_until()));
        let learned = device
            .standing(&id)
            .map(|s| (s.issued_from(), s.valid_until()));
        assert_eq!(learned, held);
    }
}
