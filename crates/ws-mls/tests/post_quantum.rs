//! The post-quantum rule: a group may use only post-quantum and symmetric
//! algorithms. These tests fail if the suite, a credential key or a
//! member's advertised capabilities bring in a classical or hybrid
//! algorithm.

mod support;

use openmls::prelude::*;
use openmls_traits::{
    OpenMlsProvider,
    crypto::OpenMlsCrypto,
    signatures::{Signer, SignerError},
};
use support::Client;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_mls::{CIPHERSUITE, DeviceSigner, Error, ensure_post_quantum, is_post_quantum};

/// Every cipher suite OpenMLS knows, by code point.
fn known_suites() -> Vec<Ciphersuite> {
    (0..=u16::MAX)
        .filter_map(|value| Ciphersuite::try_from(value).ok())
        .collect()
}

#[test]
fn only_pure_post_quantum_suites_pass() {
    let passing: Vec<u16> = known_suites()
        .into_iter()
        .filter(|suite| is_post_quantum(*suite))
        .map(u16::from)
        .collect();
    // 0x0021 and 0x0022 are the pure suites of the draft. 0x0906 is an
    // OpenMLS-only code point for ML-KEM-1024, SHA-512 and ML-DSA-87.
    // Everything else has a classical or hybrid part.
    assert_eq!(passing, vec![0x0021, 0x0022, 0x0906]);
    assert!(is_post_quantum(CIPHERSUITE));
    assert_eq!(u16::from(CIPHERSUITE), 0x0022);
}

#[test]
fn hybrid_suites_fail() {
    for suite in [
        Ciphersuite::MLS_256_XWING_CHACHA20POLY1305_SHA256_Ed25519,
        Ciphersuite::MLS_128_MLKEM768X25519_AES128GCM_SHA256_Ed25519,
        Ciphersuite::MLS_128_MLKEM768X25519_CHACHA20POLY1305_SHA384_MLDSA44,
        Ciphersuite::MLS_192_MLKEM1024P384_AES256GCM_SHA384_P384,
        Ciphersuite::MLS_192_MLKEM1024_AES256GCM_SHA384_P384,
    ] {
        assert!(!is_post_quantum(suite), "{suite} passed");
    }
}

#[test]
fn device_signer_needs_ml_dsa_87() {
    let key = SigningKey::generate(SignatureAlgorithm::MlDsa65).expect("random source");
    assert!(matches!(
        DeviceSigner::new(key),
        Err(Error::WrongSignatureAlgorithm)
    ));
}

/// A signer whose key lives in the provider, for suites `ws-crypto` cannot
/// sign for, such as Ed25519.
struct ProviderSigner {
    scheme: SignatureScheme,
    private: Vec<u8>,
    public: Vec<u8>,
    provider: ws_mls::Provider,
}

impl ProviderSigner {
    fn new(scheme: SignatureScheme) -> Self {
        let provider = ws_mls::provider().expect("provider");
        let (private, public) = provider
            .crypto()
            .signature_key_gen(scheme)
            .expect("key generation");
        Self {
            scheme,
            private,
            public,
            provider,
        }
    }
}

impl Signer for ProviderSigner {
    fn sign(&self, payload: &[u8]) -> Result<Vec<u8>, SignerError> {
        self.provider
            .crypto()
            .sign(self.scheme, payload, &self.private)
            .map_err(SignerError::CryptoError)
    }

    fn signature_scheme(&self) -> SignatureScheme {
        self.scheme
    }
}

fn group_with(suite: Ciphersuite) -> MlsGroup {
    let signer = ProviderSigner::new(suite.signature_algorithm());
    let credential = CredentialWithKey {
        credential: BasicCredential::new(b"someone".to_vec()).into(),
        signature_key: signer.public.clone().into(),
    };
    let config = MlsGroupCreateConfig::builder().ciphersuite(suite).build();
    MlsGroup::new(&signer.provider, &signer, &config, credential).expect("create group")
}

#[test]
fn classical_group_fails() {
    let group = group_with(Ciphersuite::MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519);
    assert!(matches!(
        ensure_post_quantum(&group),
        Err(Error::NotPostQuantum(why)) if why.starts_with("group cipher suite")
    ));
}

#[test]
fn hybrid_group_fails() {
    let group = group_with(Ciphersuite::MLS_256_XWING_CHACHA20POLY1305_SHA256_Ed25519);
    assert!(matches!(
        ensure_post_quantum(&group),
        Err(Error::NotPostQuantum(why)) if why.starts_with("group cipher suite")
    ));
}

#[test]
fn hybrid_kem_with_ml_dsa_fails() {
    let group = group_with(Ciphersuite::MLS_128_MLKEM768X25519_CHACHA20POLY1305_SHA384_MLDSA44);
    assert!(matches!(
        ensure_post_quantum(&group),
        Err(Error::NotPostQuantum(why)) if why.starts_with("group cipher suite")
    ));
}

#[test]
fn pure_suite_with_other_code_point_fails() {
    // ML-KEM-768 with ML-DSA-65 is post-quantum, but it is not our suite.
    let group = group_with(Ciphersuite::MLS_192_MLKEM768_AES256GCM_SHA384_MLDSA65);
    assert!(matches!(
        ensure_post_quantum(&group),
        Err(Error::NotPostQuantum(why)) if why.starts_with("group cipher suite")
    ));
}

#[test]
fn member_advertising_a_classical_suite_fails() {
    let mut a = Client::new(b"alice/phone");
    a.create_group();
    ensure_post_quantum(a.group()).expect("post-quantum group");

    // B's key package also advertises the default classical suite.
    let b = Client::new(b"bob/phone");
    let key_package = KeyPackage::builder()
        .leaf_node_capabilities(Capabilities::new(
            None,
            Some(&[
                CIPHERSUITE,
                Ciphersuite::MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519,
            ]),
            Some(&[ws_mls::CERTIFICATE_EXTENSION_TYPE]),
            None,
            Some(&[CredentialType::Basic]),
        ))
        .build(CIPHERSUITE, &b.provider, &b.signer, b.credential())
        .expect("key package")
        .key_package()
        .clone();
    a.add(&[key_package]);

    let err = ensure_post_quantum(a.group()).expect_err("classical capability passed");
    assert!(matches!(err, Error::NotPostQuantum(ref why) if why.contains("0x0001")));
}

/// Creates a group with our suite. `client` signs, but the creator's leaf
/// carries `credential`, whose key need not be the client's.
fn our_group_with(
    client: &Client,
    credential: CredentialWithKey,
    capabilities: Capabilities,
    extensions: Extensions<GroupContext>,
) -> MlsGroup {
    let config = MlsGroupCreateConfig::builder()
        .ciphersuite(CIPHERSUITE)
        .capabilities(capabilities)
        .with_group_context_extensions(extensions)
        .build();
    MlsGroup::new(&client.provider, &client.signer, &config, credential).expect("create group")
}

#[test]
fn external_sender_fails() {
    // The external sender has an Ed25519 key. No member check sees it.
    let sender = ProviderSigner::new(SignatureScheme::ED25519);
    let external = ExternalSender::new(
        sender.public.clone().into(),
        BasicCredential::new(b"server".to_vec()).into(),
    );
    let client = Client::new(b"alice/phone");
    let group = our_group_with(
        &client,
        client.credential(),
        ws_mls::capabilities(),
        Extensions::single(Extension::ExternalSenders(vec![external])).expect("extensions"),
    );
    assert_eq!(ensure_post_quantum(&group), Err(Error::ExternalSenders));
}

#[test]
fn x509_credential_fails() {
    let client = Client::new(b"alice/phone");
    let credential = CredentialWithKey {
        credential: Credential::new(CredentialType::X509, b"certificate chain".to_vec()),
        signature_key: client.signer.public_key(),
    };
    let capabilities = Capabilities::new(
        None,
        Some(&[CIPHERSUITE]),
        None,
        None,
        Some(&[CredentialType::Basic, CredentialType::X509]),
    );
    let group = our_group_with(&client, credential, capabilities, Extensions::empty());
    let err = ensure_post_quantum(&group).expect_err("X.509 credential passed");
    assert!(
        matches!(err, Error::NotPostQuantum(ref why) if why.contains("not a basic credential")),
        "wrong check: {err}"
    );
}

/// OpenMLS does not check that the creator's leaf key matches the signer,
/// so the creator's leaf can carry an ML-DSA-65 key in an ML-DSA-87 group.
#[test]
fn ml_dsa_65_member_key_fails() {
    let client = Client::new(b"alice/phone");
    let other = SigningKey::generate(SignatureAlgorithm::MlDsa65).expect("random source");
    let credential = CredentialWithKey {
        credential: BasicCredential::new(b"alice/phone".to_vec()).into(),
        signature_key: other.verifying_key().as_bytes()[1..].to_vec().into(),
    };
    let group = our_group_with(
        &client,
        credential,
        ws_mls::capabilities(),
        Extensions::empty(),
    );
    let err = ensure_post_quantum(&group).expect_err("ML-DSA-65 key passed");
    assert!(
        matches!(err, Error::NotPostQuantum(ref why) if why.contains("is not ML-DSA-87")),
        "wrong check: {err}"
    );
}
