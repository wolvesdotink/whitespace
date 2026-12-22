//! Tests for the MLS key certificate that the vectors do not exercise:
//! signing and reading back, extensions, and the constructor.

mod support;

use support::*;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::{Error, Extension, UnixTime, identity::MlsKeyCertificate, post::KeyStatus};

fn device_key() -> SigningKey {
    identity_key("device")
}

fn mls_key() -> SigningKey {
    SigningKey::from_random_seed(SignatureAlgorithm::MlDsa87, &[0x71; 32])
}

/// A certificate issued by a device key verifies and reads back.
#[test]
fn a_certificate_issued_by_a_device_key_verifies() {
    let device = device_key();
    let mls = mls_key();
    let cert = MlsKeyCertificate::new(account(), mls.verifying_key().as_bytes(), now())
        .unwrap()
        .sign(&device)
        .unwrap();
    let verified = cert
        .verify(device.verifying_key(), &account(), KeyStatus::Active, now())
        .unwrap();
    assert_eq!(verified.contents().account(), account());
    assert_eq!(
        verified.contents().mls_key().as_bytes(),
        mls.verifying_key().as_bytes()
    );
    assert_eq!(verified.contents().issued_at(), now());
    assert!(verified.contents().extensions().is_empty());
}

/// An unknown optional extension is carried through.
#[test]
fn unknown_optional_extension_is_carried() {
    let device = device_key();
    let mls = mls_key();
    let ext = Extension::new(7, b"abc").unwrap();
    let cert = MlsKeyCertificate::new(account(), mls.verifying_key().as_bytes(), now())
        .unwrap()
        .with_extensions(vec![ext.clone()])
        .unwrap()
        .sign(&device)
        .unwrap();
    let verified = cert
        .verify(device.verifying_key(), &account(), KeyStatus::Active, now())
        .unwrap();
    assert_eq!(verified.contents().extensions(), &[ext]);
}

/// The constructor refuses an ML-DSA-65 key.
#[test]
fn constructor_refuses_non_ml_dsa_87_key() {
    let ml_dsa_65_key = device_key();
    let result = MlsKeyCertificate::new(account(), ml_dsa_65_key.verifying_key().as_bytes(), now());
    assert_eq!(result.err(), Some(Error::Malformed));
}

/// The constructor refuses truncated bytes that start with the ML-DSA-87
/// tag, as the parser does.
#[test]
fn constructor_refuses_truncated_key_starting_with_tag() {
    let mls = mls_key();
    let full = mls.verifying_key().as_bytes();
    let truncated = &full[..500];
    assert_eq!(truncated[0], 0x41);
    let result = MlsKeyCertificate::new(account(), truncated, UnixTime::from_secs(NOW));
    assert_eq!(result.err(), Some(Error::Malformed));
}
