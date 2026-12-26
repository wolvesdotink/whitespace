//! The post-quantum rule: a group may use only post-quantum and symmetric
//! algorithms. These tests fail if the suite, a credential key or a
//! member's advertised capabilities bring in a classical or hybrid
//! algorithm.

use crate::support;

use openmls::prelude::*;
use support::{CertifiedClient, account};
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_mls::{
    CERTIFICATE_EXTENSION_TYPE, CIPHERSUITE, DeviceSigner, Error, ensure_post_quantum,
    is_post_quantum,
};

#[test]
fn only_pure_post_quantum_suites_pass() {
    let passing: Vec<u16> = (0..=u16::MAX)
        .filter(|value| Ciphersuite::try_from(*value).is_ok_and(is_post_quantum))
        .collect();
    // 0x0021 and 0x0022 are the pure suites of the draft. 0x0906 is an
    // OpenMLS-only code point for ML-KEM-1024, SHA-512 and ML-DSA-87.
    // Everything else has a classical or hybrid part.
    assert_eq!(passing, vec![0x0021, 0x0022, 0x0906]);
    assert_eq!(u16::from(CIPHERSUITE), 0x0022);
}

#[test]
fn device_signer_needs_ml_dsa_87() {
    let key = SigningKey::generate(SignatureAlgorithm::MlDsa65).expect("random source");
    assert!(matches!(
        DeviceSigner::new(key),
        Err(Error::WrongSignatureAlgorithm)
    ));
}

/// Each group has one bad value in the creator's own leaf or in the group
/// context. OpenMLS does not check that leaf's key against the signer.
#[test]
fn the_guard_refuses_what_is_not_our_suite() {
    let client = CertifiedClient::new(account(1));
    let signer = &client.identity.signer;
    let guard = |suite, credential, capabilities, context| {
        let config = MlsGroupCreateConfig::builder()
            .ciphersuite(suite)
            .capabilities(capabilities)
            .with_group_context_extensions(context)
            .build();
        let group = MlsGroup::new(&client.provider, signer, &config, credential);
        ensure_post_quantum(&group.expect("create group"))
    };
    let capabilities = |suites: &[Ciphersuite], extensions: &[ExtensionType]| {
        let credentials = [CredentialType::Basic, CredentialType::X509];
        Capabilities::new(
            None,
            Some(suites),
            Some(extensions),
            None,
            Some(&credentials),
        )
    };
    let ours = || capabilities(&[CIPHERSUITE], &[CERTIFICATE_EXTENSION_TYPE]);
    let credential = || client.identity.credential.clone();
    let none = Extensions::empty;

    assert_eq!(guard(CIPHERSUITE, credential(), ours(), none()), Ok(()));

    let sender = ExternalSender::new(signer.public_key(), credential().credential);
    let senders = Extensions::single(Extension::ExternalSenders(vec![sender]));
    let senders = senders.expect("extensions");
    assert_eq!(
        guard(CIPHERSUITE, credential(), ours(), senders),
        Err(Error::ExternalSenders)
    );

    // Pure and post-quantum too, but not the one suite we allow.
    let other = Ciphersuite::try_from(0x0906).expect("known suite");
    let both = capabilities(&[CIPHERSUITE, other], &[CERTIFICATE_EXTENSION_TYPE]);
    let classical = Ciphersuite::MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519;
    let weak = capabilities(&[CIPHERSUITE, classical], &[CERTIFICATE_EXTENSION_TYPE]);
    let x509 = CredentialWithKey {
        credential: Credential::new(CredentialType::X509, b"certificate chain".to_vec()),
        signature_key: signer.public_key(),
    };
    let small = CredentialWithKey {
        signature_key: client.device_key.verifying_key().as_bytes()[1..].into(),
        ..credential()
    };
    let cases = [
        (other, credential(), both, "group cipher suite"),
        (CIPHERSUITE, small, ours(), "is not ML-DSA-87"),
        (CIPHERSUITE, x509, ours(), "not a basic credential"),
        (CIPHERSUITE, credential(), weak, "cipher suite 0x0001"),
        (
            CIPHERSUITE,
            credential(),
            capabilities(&[CIPHERSUITE], &[]),
            "extension 0xF001",
        ),
    ];
    for (suite, credential, capabilities, expected) in cases {
        let found = guard(suite, credential, capabilities, none());
        assert!(
            matches!(&found, Err(Error::NotPostQuantum(why)) if why.contains(expected)),
            "{expected}: {found:?}"
        );
    }
}
