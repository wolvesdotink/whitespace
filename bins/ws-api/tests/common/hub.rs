//! The hub's keys for tests: a hub root key, the working keys, and the
//! certificates the root signs for them, as the operator makes them with
//! `ws-rootkey`, and a viewer that holds only the root public key. Every
//! seed is an obvious test value.

use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::Value;
use ws_api::HubKeySettings;
use ws_api::{FrankingKeys, HubMediaKey};
use ws_crypto::{SignatureAlgorithm, SigningKey, SymmetricKey, VerifyingKey};
use ws_directory::{CertificateFile, DirectoryKey};
use ws_protocol::directory::{
    DirectoryState, HubKeyCertificate, HubKeyRole, HubKeyState, HubKeyring, RootKeyPins,
    SignedRootKeyStatement,
};
use ws_protocol::post::PublishedPost;
use ws_protocol::{AccountId, ContentId, Error, UnixTime};

/// The seed of the test hub root key.
pub const ROOT_SEED: [u8; 32] = [0x01; 32];
/// The seed of the test hub media key.
pub const MEDIA_SEED: [u8; 32] = [0x02; 32];
/// The seed of the test hub directory key.
pub const DIRECTORY_SEED: [u8; 32] = [0x03; 32];
/// The seed of the test hub grant key.
pub const GRANT_SEED: [u8; 32] = [0x04; 32];

/// The test franking key.
pub const FRANKING_KEY: [u8; 32] = [0x05; 32];

/// The franking keys of a hub that never changed its key.
pub fn franking_keys() -> FrankingKeys {
    FrankingKeys::new(SymmetricKey::from_random_bytes(&FRANKING_KEY), Vec::new())
}

/// The seed as the settings take it: 64 lowercase hex digits.
pub fn seed_hex(seed: &[u8; 32]) -> String {
    seed.iter().map(|b| format!("{b:02x}")).collect()
}

/// The test hub root key.
pub fn root() -> SigningKey {
    SigningKey::from_random_seed(SignatureAlgorithm::MlDsa87, &ROOT_SEED)
}

/// The working key of `seed`.
pub fn working(seed: &[u8; 32]) -> SigningKey {
    SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, seed)
}

/// A certificate for the working key of `seed`, signed by the test root.
pub fn certificate(
    seed: &[u8; 32],
    role: HubKeyRole,
    issued_at: u64,
    valid_until: u64,
    state: HubKeyState,
) -> Vec<u8> {
    key_certificate(
        working(seed).verifying_key(),
        role,
        issued_at,
        valid_until,
        state,
    )
}

/// A certificate for `key`, signed by the test root.
pub fn key_certificate(
    key: &VerifyingKey,
    role: HubKeyRole,
    issued_at: u64,
    valid_until: u64,
    state: HubKeyState,
) -> Vec<u8> {
    HubKeyCertificate::new(
        role,
        key,
        UnixTime::from_secs(issued_at),
        UnixTime::from_secs(valid_until),
        state,
    )
    .and_then(|c| c.sign(&root()))
    .unwrap_or_else(|err| panic!("{err}"))
    .as_bytes()
    .to_vec()
}

/// Active certificates for the media and directory keys, valid from 60
/// seconds before `now` until 30 days after `now`.
pub fn certificates(now: u64) -> Vec<CertificateFile> {
    let until = now + 30 * 86_400;
    [
        ("media.cert", MEDIA_SEED, HubKeyRole::Media),
        ("directory.cert", DIRECTORY_SEED, HubKeyRole::Directory),
    ]
    .into_iter()
    .map(|(name, seed, role)| CertificateFile {
        name: name.to_owned(),
        bytes: certificate(&seed, role, now - 60, until, HubKeyState::Active),
    })
    .collect()
}

/// The settings of a hub with the test keys and `certificates`.
pub fn settings(certificates: Vec<CertificateFile>) -> HubKeySettings {
    HubKeySettings {
        root_key: root().verifying_key().clone(),
        certificates,
        media_key: HubMediaKey::from_seed(&MEDIA_SEED),
        directory_key: DirectoryKey::from_seed(&DIRECTORY_SEED),
        grant_key: None,
        providers: Vec::new(),
    }
}

/// [`settings`] with the certificates of `now`, for a hub whose grant key
/// is `grant`.
pub fn settings_with_grant(now: u64, grant: &VerifyingKey) -> HubKeySettings {
    let mut settings = settings(certificates(now));
    settings.certificates.push(CertificateFile {
        name: "grant.cert".to_owned(),
        bytes: key_certificate(
            grant,
            HubKeyRole::Grant,
            now - 60,
            now + 30 * 86_400,
            HubKeyState::Active,
        ),
    });
    settings.grant_key = Some(grant.clone());
    settings
}

/// A directory under the system temp directory, removed on drop.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new() -> Self {
        let name: [u8; 16] = ws_crypto::random_bytes().unwrap_or_else(|e| panic!("{e}"));
        let hex: String = name.iter().map(|b| format!("{b:02x}")).collect();
        let path = std::env::temp_dir().join(format!("ws-api-test-{hex}"));
        std::fs::create_dir_all(&path).unwrap_or_else(|e| panic!("{e}"));
        Self(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Writes `bytes` to the file `name` in the directory, and returns its
    /// path.
    pub fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).unwrap_or_else(|e| panic!("{e}"));
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A viewer that holds only the hub root key, as the app does, and
/// verifies posts from the bytes the hub serves.
pub struct Viewer {
    pub state: DirectoryState,
}

impl Viewer {
    pub fn new(root_key: &VerifyingKey) -> Self {
        let keyring = HubKeyring::new(root_key).unwrap_or_else(|err| panic!("{err}"));
        Self {
            state: DirectoryState::new(keyring, RootKeyPins::new()),
        }
    }

    /// The viewer of the test hub root key.
    pub fn of_test_root() -> Self {
        Self::new(root().verifying_key())
    }

    /// Learns the hub key certificates of `body`, the JSON of
    /// `GET /directory/hub-keys`, at `now`.
    ///
    /// # Errors
    ///
    /// The protocol's error.
    pub fn learn(&mut self, body: &Value, now: UnixTime) -> Result<(), Error> {
        for certificate in list(&body["certificates"]) {
            self.state.keyring_mut().add(&certificate, now)?;
        }
        Ok(())
    }

    /// Pins the root key of `account` from `body`, the JSON of
    /// `GET /directory/accounts/{account}/root-key`, at `now`, by section
    /// 8.2 of the directory protocol. A viewer does this once per account
    /// and keeps the pin.
    ///
    /// # Errors
    ///
    /// The protocol's error.
    pub fn pin(&mut self, account: &AccountId, body: &Value, now: UnixTime) -> Result<(), Error> {
        let statement = SignedRootKeyStatement::from_bytes(&unb64(&body["statement"]))?;
        self.state.pin(account, &statement, &[], now).map(|_| ())
    }

    /// Verifies the post of `body`, the JSON of `GET /posts/{post_id}`, at
    /// `now`, for a viewer that pinned the root key of the post's account:
    /// it learns the served certificates, then runs
    /// `DirectoryState::verify_published_post` with the served standings
    /// and the served manifest, if any. Nothing else goes in.
    ///
    /// # Errors
    ///
    /// The protocol's error.
    pub fn verify(&mut self, body: &Value, now: UnixTime) -> Result<PublishedPost, Error> {
        let directory = &body["directory"];
        for certificate in list(&directory["hub_key_certificates"]) {
            self.state.keyring_mut().add(&certificate, now)?;
        }
        let standings = list(&directory["key_standings"]);
        let post = unb64(&body["post"]);
        let record = unb64(&body["publication"]);
        let manifest = body["manifest"].as_str().map(|_| unb64(&body["manifest"]));
        let requested = ContentId::from_text(body["post_id"].as_str().unwrap_or_default())
            .unwrap_or_else(|err| panic!("{err}"));
        self.state.verify_published_post(
            &record,
            &post,
            manifest.as_deref(),
            standings.iter().map(Vec::as_slice),
            Some(&requested),
            None,
            now,
        )
    }
}

pub fn unb64(value: &Value) -> Vec<u8> {
    URL_SAFE_NO_PAD
        .decode(
            value
                .as_str()
                .unwrap_or_else(|| panic!("not a string: {value}")),
        )
        .unwrap_or_else(|err| panic!("{err}: {value}"))
}

/// The base64url strings of a JSON list, decoded.
pub fn list(value: &Value) -> Vec<Vec<u8>> {
    value
        .as_array()
        .unwrap_or_else(|| panic!("not a list: {value}"))
        .iter()
        .map(unb64)
        .collect()
}
