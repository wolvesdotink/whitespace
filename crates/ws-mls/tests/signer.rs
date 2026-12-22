//! `ws-crypto` and the OpenMLS provider agree on ML-DSA-87 as the draft
//! defines it for MLS: bare FIPS 204 encodings and an empty context.

use openmls::prelude::SignatureScheme;
use openmls_traits::{OpenMlsProvider, crypto::OpenMlsCrypto, signatures::Signer};
use ws_crypto::{Signature, SignatureAlgorithm, SigningContext, SigningKey, VerifyingKey};
use ws_mls::DeviceSigner;

const PAYLOAD: &[u8] = b"serialized SignContent";

fn signer() -> DeviceSigner {
    let key = SigningKey::generate(SignatureAlgorithm::MlDsa87).expect("random source");
    DeviceSigner::new(key).expect("ML-DSA-87 key")
}

/// Puts the `ws-crypto` tag back in front of a bare FIPS 204 encoding.
fn tagged(tag: u8, bare: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    out.extend_from_slice(bare);
    out
}

#[test]
fn provider_verifies_device_signatures() {
    let signer = signer();
    let provider = ws_mls::provider().expect("provider");
    let signature = signer.sign(PAYLOAD).expect("sign");
    assert_eq!(signature.len(), 4627);
    assert_eq!(signer.public_key().as_slice().len(), 2592);
    provider
        .crypto()
        .verify_signature(
            SignatureScheme::MLDSA87,
            PAYLOAD,
            signer.public_key().as_slice(),
            &signature,
        )
        .expect("provider accepts a ws-crypto signature");

    let mut altered = signature.clone();
    altered[10] ^= 1;
    assert!(
        provider
            .crypto()
            .verify_signature(
                SignatureScheme::MLDSA87,
                PAYLOAD,
                signer.public_key().as_slice(),
                &altered,
            )
            .is_err()
    );
}

#[test]
fn ws_crypto_verifies_provider_signatures() {
    let provider = ws_mls::provider().expect("provider");
    let (private, public) = provider
        .crypto()
        .signature_key_gen(SignatureScheme::MLDSA87)
        .expect("key generation");
    let signature = provider
        .crypto()
        .sign(SignatureScheme::MLDSA87, PAYLOAD, &private)
        .expect("sign");

    let key = VerifyingKey::from_bytes(&tagged(0x41, &public)).expect("verifying key");
    let signature = Signature::from_bytes(&tagged(0x42, &signature)).expect("signature");
    key.verify(&SigningContext::mls(), PAYLOAD, &signature)
        .expect("ws-crypto accepts a provider signature with the empty context");
}
