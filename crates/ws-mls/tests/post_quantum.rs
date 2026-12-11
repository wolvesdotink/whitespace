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
        Err(Error::NotPostQuantum(_))
    ));
}

#[test]
fn hybrid_group_fails() {
    let group = group_with(Ciphersuite::MLS_256_XWING_CHACHA20POLY1305_SHA256_Ed25519);
    assert!(matches!(
        ensure_post_quantum(&group),
        Err(Error::NotPostQuantum(_))
    ));
}

#[test]
fn hybrid_kem_with_ml_dsa_fails() {
    let group = group_with(Ciphersuite::MLS_128_MLKEM768X25519_CHACHA20POLY1305_SHA384_MLDSA44);
    assert!(matches!(
        ensure_post_quantum(&group),
        Err(Error::NotPostQuantum(_))
    ));
}

#[test]
fn pure_suite_with_other_code_point_fails() {
    // ML-KEM-768 with ML-DSA-65 is post-quantum, but it is not our suite.
    let group = group_with(Ciphersuite::MLS_192_MLKEM768_AES256GCM_SHA384_MLDSA65);
    assert!(matches!(
        ensure_post_quantum(&group),
        Err(Error::NotPostQuantum(_))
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
            None,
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
