//! A minimal MLS client for the tests: one device, one provider, one group.
//!
//! There is no delivery service. The tests pass serialized messages from one
//! client to the others by hand, which also lets them measure sizes.

#![allow(dead_code, reason = "each test target uses part of these helpers")]

pub mod disk;
pub mod hub;

use openmls::prelude::{
    tls_codec::{Deserialize as _, Serialize as _, VLBytes},
    *,
};
use openmls_traits::signatures::Signer as _;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_mls::{CIPHERSUITE, DeviceSigner, Provider, capabilities};
use ws_protocol::post::KeyStatus;
use ws_protocol::{AccountId, UnixTime};

/// The time at which every test certifies and checks.
pub const NOW: UnixTime = UnixTime::from_secs(1_700_000_000);

pub fn account(n: u8) -> AccountId {
    AccountId::from_bytes([n; 16])
}

/// A certified MLS client: a device key (ML-DSA-65) certifies the
/// MLS key, and the leaf carries the certificate in extension 0xF001.
pub struct CertifiedClient<P = Provider> {
    pub account: AccountId,
    pub device_key: SigningKey,
    pub identity: ws_mls::MlsIdentity,
    pub provider: P,
    pub group: Option<MlsGroup>,
}

impl CertifiedClient {
    /// A new certified device for `account`.
    pub fn new(account: AccountId) -> Self {
        Self::with_provider(account, ws_mls::provider().expect("provider"))
    }
}

impl<P: OpenMlsProvider> CertifiedClient<P> {
    /// A new certified device for `account` that keeps its state in
    /// `provider`.
    pub fn with_provider(account: AccountId, provider: P) -> Self {
        let device_key = SigningKey::generate(SignatureAlgorithm::MlDsa65).expect("random source");
        let identity = ws_mls::new_mls_identity(&device_key, account, NOW).expect("mls identity");
        Self {
            account,
            device_key,
            identity,
            provider,
            group: None,
        }
    }

    /// A key package with the certified leaf.
    pub fn key_package(&self) -> KeyPackage {
        KeyPackage::builder()
            .leaf_node_capabilities(capabilities())
            .leaf_node_extensions(self.identity.leaf_extensions.clone())
            .build(
                CIPHERSUITE,
                &self.provider,
                &self.identity.signer,
                self.identity.credential.clone(),
            )
            .expect("key package")
            .key_package()
            .clone()
    }

    /// Creates a new group with this client as its only member.
    pub fn create_group(&mut self) {
        let config = MlsGroupCreateConfig::builder()
            .ciphersuite(CIPHERSUITE)
            .capabilities(capabilities())
            .with_leaf_node_extensions(self.identity.leaf_extensions.clone())
            .expect("leaf extensions")
            .use_ratchet_tree_extension(true)
            .build();
        let group = MlsGroup::new(
            &self.provider,
            &self.identity.signer,
            &config,
            self.identity.credential.clone(),
        )
        .expect("create group");
        self.group = Some(group);
    }

    pub fn group(&self) -> &MlsGroup {
        self.group.as_ref().expect("in a group")
    }

    /// Adds members and merges the commit.
    pub fn add(&mut self, key_packages: &[KeyPackage]) -> (Vec<u8>, Vec<u8>) {
        let provider = &self.provider;
        let signer = &self.identity.signer;
        let group = self.group.as_mut().expect("in a group");
        let (commit, welcome, _group_info) = group
            .add_members(provider, signer, key_packages)
            .expect("add members");
        group.merge_pending_commit(provider).expect("merge add");
        (serialize(&commit), serialize(&welcome))
    }

    /// Removes the members at `leaves` and merges the commit.
    pub fn remove(&mut self, leaves: &[LeafNodeIndex]) -> Vec<u8> {
        let provider = &self.provider;
        let signer = &self.identity.signer;
        let group = self.group.as_mut().expect("in a group");
        let (commit, welcome, _group_info) = group
            .remove_members(provider, signer, leaves)
            .expect("remove members");
        assert!(welcome.is_none());
        group.merge_pending_commit(provider).expect("merge remove");
        serialize(&commit)
    }

    /// Joins a group from a serialized welcome.
    pub fn join(&mut self, welcome: &[u8]) {
        let message = MlsMessageIn::tls_deserialize_exact(welcome).expect("welcome encoding");
        let MlsMessageBodyIn::Welcome(welcome) = message.extract() else {
            panic!("not a welcome");
        };
        let config = MlsGroupJoinConfig::builder()
            .use_ratchet_tree_extension(true)
            .build();
        let group = StagedWelcome::new_from_welcome(&self.provider, &config, welcome, None)
            .expect("stage welcome")
            .into_group(&self.provider)
            .expect("join group");
        self.group = Some(group);
    }

    /// Processes a serialized message. Returns the plaintext of an
    /// application message, or `None` after merging a commit or storing a
    /// proposal.
    pub fn receive(&mut self, bytes: &[u8]) -> Result<Option<Vec<u8>>, String> {
        let message = MlsMessageIn::tls_deserialize_exact(bytes).map_err(|e| e.to_string())?;
        let protocol = message
            .try_into_protocol_message()
            .map_err(|e| e.to_string())?;
        let provider = &self.provider;
        let group = self.group.as_mut().ok_or("not in a group")?;
        let processed = group
            .process_message(provider, protocol)
            .map_err(|e| e.to_string())?;
        match processed.into_content() {
            ProcessedMessageContent::ApplicationMessage(message) => Ok(Some(message.into_bytes())),
            ProcessedMessageContent::StagedCommitMessage(commit) => {
                group
                    .merge_staged_commit(provider, *commit)
                    .map_err(|e| e.to_string())?;
                Ok(None)
            }
            ProcessedMessageContent::ProposalMessage(proposal) => {
                group
                    .store_pending_proposal(provider.storage(), *proposal)
                    .map_err(|e| e.to_string())?;
                Ok(None)
            }
            _ => Err("unexpected message type".into()),
        }
    }

    /// Encrypts an application message.
    pub fn send(&mut self, plaintext: &[u8]) -> Vec<u8> {
        let provider = &self.provider;
        let signer = &self.identity.signer;
        let message = self
            .group
            .as_mut()
            .expect("in a group")
            .create_message(provider, signer, plaintext)
            .expect("create message");
        serialize(&message)
    }

    pub fn leaf_index(&self) -> LeafNodeIndex {
        self.group().own_leaf_index()
    }

    pub fn epoch(&self) -> u64 {
        self.group().epoch().as_u64()
    }

    pub fn is_active(&self) -> bool {
        self.group().is_active()
    }

    /// Returns the device key answer for this client.
    pub fn device_key_answer(&self) -> ws_mls::DeviceKeyAnswer<'_> {
        ws_mls::DeviceKeyAnswer {
            key: self.device_key.verifying_key(),
            account: self.account,
            status: KeyStatus::Active,
        }
    }
}

/// Builds a lookup function from a list of certified clients.
pub fn lookup_for<'a>(
    clients: &'a [&'a CertifiedClient],
) -> impl Fn(&ws_protocol::KeyId) -> Option<ws_mls::DeviceKeyAnswer<'a>> + 'a {
    move |key_id| {
        clients
            .iter()
            .find(|c| ws_protocol::KeyId::of(c.device_key.verifying_key()) == *key_id)
            .map(|client| client.device_key_answer())
    }
}

pub fn serialize(message: &MlsMessageOut) -> Vec<u8> {
    message.tls_serialize_detached().expect("serialize")
}

pub fn serialize_key_package(key_package: &KeyPackage) -> Vec<u8> {
    key_package.tls_serialize_detached().expect("serialize")
}

/// Where the init key and the leaf's encryption key start in a serialized
/// key package of our suite: after the version, the suite and a two-byte
/// length, and after the init key and another length.
pub const INIT_KEY_AT: usize = 6;
pub const ENCRYPTION_KEY_AT: usize = INIT_KEY_AT + 1568 + 2;

/// The signature of `SignWithLabel` (RFC 9420, section 5.1.2).
pub fn sign_with_label(signer: &DeviceSigner, label: &str, content: &[u8]) -> Vec<u8> {
    let label = VLBytes::new(format!("MLS 1.0 {label}").into_bytes());
    let content = VLBytes::new(content.to_vec());
    let signed = (label, content).tls_serialize_detached().expect("encode");
    signer.sign(&signed).expect("sign")
}

/// `package` with the ML-KEM key at `at` replaced by bytes that fail the
/// FIPS 203 modulus check, signed again by `signer`.
pub fn with_broken_key(package: &[u8], at: usize, signer: &DeviceSigner) -> Vec<u8> {
    with_key(package, at, &[0xff; 1568], signer)
}

/// `package` with `key` as the ML-KEM key at `at`, signed again by `signer`.
/// The leaf's signature, an empty extension list and the package's signature
/// end the package, each signature with a two-byte length.
pub fn with_key(package: &[u8], at: usize, key: &[u8], signer: &DeviceSigner) -> Vec<u8> {
    let sign = |label, content: &[u8]| sign_with_label(signer, label, content);
    let mut bytes = package.to_vec();
    bytes[at..at + 1568].copy_from_slice(key);
    let package_end = bytes.len() - 4629;
    let leaf_end = package_end - 1 - 4629;
    let signature = sign("LeafNodeTBS", &bytes[ENCRYPTION_KEY_AT - 2..leaf_end]);
    bytes[leaf_end + 2..package_end - 1].copy_from_slice(&signature);
    let signature = sign("KeyPackageTBS", &bytes[..package_end]);
    bytes[package_end + 2..].copy_from_slice(&signature);
    bytes
}
