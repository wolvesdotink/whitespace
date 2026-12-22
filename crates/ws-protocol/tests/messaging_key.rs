//! Tests for the MLS key certificate: parsing, verification and refusals.

mod support;

use support::*;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::{
    AccountId, Error, Extension, StructureType, UnixTime,
    identity::{MlsKeyCertificate, SignedMlsKeyCertificate},
    post::KeyStatus,
};

fn device_key() -> SigningKey {
    identity_key("device")
}

fn mls_key() -> SigningKey {
    // An ML-DSA-87 key for the MLS signing key.
    SigningKey::from_random_seed(SignatureAlgorithm::MlDsa87, &[0x71; 32])
}

/// A certificate issued by a device key verifies.
#[test]
fn a_certificate_issued_by_a_device_key_verifies() {
    let device = device_key();
    let mls = mls_key();
    let cert = MlsKeyCertificate::new(account(), mls.verifying_key().as_bytes(), now())
        .unwrap()
        .sign(&device)
        .unwrap();
    let verified = cert
        .verify(device.verifying_key(), &account(), now())
        .unwrap();
    assert_eq!(verified.contents().account(), account());
    assert_eq!(
        verified.contents().mls_key().as_bytes(),
        mls.verifying_key().as_bytes()
    );
    assert_eq!(verified.contents().issued_at(), now());
    assert!(verified.contents().extensions().is_empty());
    assert_eq!(verified.check_device_key_status(KeyStatus::Active), Ok(()));
}

/// Each parsing and verification refusal, with its error code.
#[test]
fn parsing_and_verification_refusals() {
    let device = device_key();
    let other_device = identity_key("other-device");
    let root = identity_key("root");
    let mls = mls_key();
    let mls_bytes = mls.verifying_key().as_bytes();

    let cert = MlsKeyCertificate::new(account(), mls_bytes, now()).unwrap();
    let valid = cert.sign(&device).unwrap();
    let valid_bytes = valid.as_bytes().to_vec();
    let payload = cert.to_payload_bytes().unwrap();

    struct Case {
        name: &'static str,
        envelope: Vec<u8>,
        key: &'static str,
        account: AccountId,
        now: u64,
        expected: Error,
    }

    let cases = [
        // Wrong structure type: a device certificate verified as MLS key cert.
        Case {
            name: "wrong structure type",
            envelope: {
                use ws_protocol::identity::DeviceCertificate;
                let dc_payload = DeviceCertificate::new(account(), device.verifying_key(), now())
                    .unwrap()
                    .to_payload_bytes()
                    .unwrap();
                EnvelopeSpec::new(StructureType::DeviceCertificate, dc_payload, &root).build()
            },
            key: "device",
            account: account(),
            now: NOW,
            expected: Error::WrongStructureType,
        },
        // Signer is ML-DSA-87 (root key), not ML-DSA-65.
        Case {
            name: "signer not ML-DSA-65",
            envelope: {
                let spec =
                    EnvelopeSpec::new(StructureType::MlsKeyCertificate, payload.clone(), &root);
                spec.build()
            },
            key: "root",
            account: account(),
            now: NOW,
            expected: Error::UnsupportedAlgorithm,
        },
        // Wrong signer: signed by other-device, verified with device.
        Case {
            name: "wrong signer",
            envelope: {
                let spec = EnvelopeSpec::new(
                    StructureType::MlsKeyCertificate,
                    payload.clone(),
                    &other_device,
                );
                spec.build()
            },
            key: "device",
            account: account(),
            now: NOW,
            expected: Error::WrongSigner,
        },
        // Bad signature: one bit changed after signing.
        Case {
            name: "bad signature",
            envelope: {
                let mut bytes = valid_bytes.clone();
                bytes[42 + 100] ^= 1;
                bytes
            },
            key: "device",
            account: account(),
            now: NOW,
            expected: Error::BadSignature,
        },
        // Unknown version.
        Case {
            name: "unknown version",
            envelope: {
                let mut p = payload.clone();
                p[0] = 2;
                EnvelopeSpec::new(StructureType::MlsKeyCertificate, p, &device).build()
            },
            key: "device",
            account: account(),
            now: NOW,
            expected: Error::UnknownVersion,
        },
        // MLS key tag is ML-DSA-65 (0x31) instead of ML-DSA-87 (0x41).
        Case {
            name: "unsupported algorithm (wrong tag)",
            envelope: {
                let mut p = payload.clone();
                p[17] = 0x31;
                EnvelopeSpec::new(StructureType::MlsKeyCertificate, p, &device).build()
            },
            key: "device",
            account: account(),
            now: NOW,
            expected: Error::UnsupportedAlgorithm,
        },
        // Truncated inside MLS key.
        Case {
            name: "malformed (truncated in key)",
            envelope: {
                let p = payload[..500].to_vec();
                EnvelopeSpec::new(StructureType::MlsKeyCertificate, p, &device).build()
            },
            key: "device",
            account: account(),
            now: NOW,
            expected: Error::Malformed,
        },
        // Wrong account.
        Case {
            name: "wrong account",
            envelope: valid_bytes.clone(),
            key: "device",
            account: other_account(),
            now: NOW,
            expected: Error::WrongAccount,
        },
        // Not yet valid: issued 301 seconds in the future.
        Case {
            name: "not yet valid (301s ahead)",
            envelope: {
                let future_cert =
                    MlsKeyCertificate::new(account(), mls_bytes, UnixTime::from_secs(NOW + 301))
                        .unwrap();
                future_cert.sign(&device).unwrap().as_bytes().to_vec()
            },
            key: "device",
            account: account(),
            now: NOW,
            expected: Error::NotYetValid,
        },
        // Trailing byte after extension list.
        Case {
            name: "malformed (trailing byte)",
            envelope: {
                let mut p = payload.clone();
                p.push(0);
                EnvelopeSpec::new(StructureType::MlsKeyCertificate, p, &device).build()
            },
            key: "device",
            account: account(),
            now: NOW,
            expected: Error::Malformed,
        },
    ];

    for case in &cases {
        let key = identity_key(case.key);
        let result = SignedMlsKeyCertificate::from_bytes(&case.envelope).and_then(|s| {
            s.verify(
                key.verifying_key(),
                &case.account,
                UnixTime::from_secs(case.now),
            )
        });
        assert_eq!(result.err(), Some(case.expected), "case: {}", case.name);
    }
}

/// Issued 300 seconds in the future is accepted; 301 is refused.
#[test]
fn issued_300_seconds_ahead_is_accepted() {
    let device = device_key();
    let mls = mls_key();
    let cert = MlsKeyCertificate::new(
        account(),
        mls.verifying_key().as_bytes(),
        UnixTime::from_secs(NOW + 300),
    )
    .unwrap()
    .sign(&device)
    .unwrap();
    assert!(
        cert.verify(device.verifying_key(), &account(), now())
            .is_ok()
    );
}

/// A revoked device key fails step 5.
#[test]
fn revoked_device_key_fails() {
    let device = device_key();
    let mls = mls_key();
    let cert = MlsKeyCertificate::new(account(), mls.verifying_key().as_bytes(), now())
        .unwrap()
        .sign(&device)
        .unwrap();
    let verified = cert
        .verify(device.verifying_key(), &account(), now())
        .unwrap();
    assert_eq!(
        verified.check_device_key_status(KeyStatus::RevokedAt(now())),
        Err(Error::WrongSigner)
    );
}

/// An unknown optional extension is carried.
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
        .verify(device.verifying_key(), &account(), now())
        .unwrap();
    assert_eq!(verified.contents().extensions(), &[ext]);
}

/// A critical extension of unknown type is refused.
#[test]
fn unknown_critical_extension_is_refused() {
    let device = device_key();
    let mls = mls_key();
    let payload_without_ext = {
        let cert =
            MlsKeyCertificate::new(account(), mls.verifying_key().as_bytes(), now()).unwrap();
        let mut p = cert.to_payload_bytes().unwrap();
        // Remove the trailing zero (empty extension list).
        p.pop();
        p
    };
    // One critical extension of type 2.
    let mut p = payload_without_ext;
    p.extend_from_slice(&[1, 0, 2, 0, 0]);
    let envelope = EnvelopeSpec::new(StructureType::MlsKeyCertificate, p, &device).build();
    let result = SignedMlsKeyCertificate::from_bytes(&envelope)
        .and_then(|s| s.verify(device.verifying_key(), &account(), now()));
    assert_eq!(result.err(), Some(Error::UnknownCriticalExtension));
}

/// The MLS key in the constructor must be ML-DSA-87.
#[test]
fn constructor_refuses_non_ml_dsa_87_key() {
    let ml_dsa_65_key = device_key();
    let result = MlsKeyCertificate::new(account(), ml_dsa_65_key.verifying_key().as_bytes(), now());
    assert_eq!(result.err(), Some(Error::UnsupportedAlgorithm));
}
