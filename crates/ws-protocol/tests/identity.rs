//! One test per validation rule and error case of the identity
//! specification, run through the public API.

mod support;

use support::*;
use ws_crypto::{
    ContentHash, DecapsulationKey, KemAlgorithm, SigningContext, SigningKey, VerifyingKey,
};
use ws_protocol::{
    AccountId, Error, Extension, KeyId, ProviderId, SignedDelistPage, SignedDerivation,
    SignedGrant, SignedLease, SignedManifest, StructureType, UnixTime,
    backup::SignedBackupIndex,
    identity::{
        AccountDeletion, Audience, BackupKey, CanonicalQuery, DeviceCertificate, DeviceRevocation,
        DeviceState, HttpRequest, MlsKeyCertificate, REQUEST_CONTEXT, ROOT_KEY_ACCEPTANCE_CONTEXT,
        ReceivingKey, RequestNonce, RequestSignature, RootKeyChange, RootKeyChangeFields,
        SIGNATURE_BLOCK_HEADER_LEN, STAFF_REQUEST_CONTEXT, SignOut, SignedAccountDeletion,
        SignedBackupKey, SignedDeviceCertificate, SignedDeviceRevocation, SignedMlsKeyCertificate,
        SignedReceivingKey, SignedRootKeyChange, SignedSignOut, VerifiedRequest, backup_key_pair,
        canonical_request,
    },
    limits::{MAX_EXTENSION_LEN, MAX_ROOT_KEY_CHANGE_DEVICES, MAX_SIGNATURE_HEADER_LEN},
    post::KeyStatus,
};

fn root() -> SigningKey {
    identity_key("root")
}

fn device() -> SigningKey {
    identity_key("device")
}

fn certificate(issued_at: UnixTime) -> DeviceCertificate {
    DeviceCertificate::new(account(), device().verifying_key(), issued_at).unwrap()
}

fn revocation(signed_at: UnixTime) -> DeviceRevocation {
    DeviceRevocation::new(
        account(),
        KeyId::of(identity_key("other-device").verifying_key()),
        signed_at,
    )
}

fn verify_certificate(
    bytes: &[u8],
) -> Result<ws_protocol::identity::VerifiedDeviceCertificate, Error> {
    SignedDeviceCertificate::from_bytes(bytes)?.verify(root().verifying_key(), &account(), now())
}

fn verify_revocation(
    bytes: &[u8],
) -> Result<ws_protocol::identity::VerifiedDeviceRevocation, Error> {
    SignedDeviceRevocation::from_bytes(bytes)?.verify(root().verifying_key(), &account(), now())
}

fn verify_sign_out(bytes: &[u8]) -> Result<ws_protocol::identity::VerifiedSignOut, Error> {
    SignedSignOut::from_bytes(bytes)?.verify(device().verifying_key(), &account(), now())
}

/// The structures signed in envelopes, with the key that signs each.
const ENVELOPE_TYPES: [(StructureType, &str); 14] = [
    (StructureType::MediaManifest, "device"),
    (StructureType::UploadGrant, "device"),
    (StructureType::Derivation, "device"),
    (StructureType::Lease, "device"),
    (StructureType::DelistPage, "device"),
    (StructureType::DeviceCertificate, "root"),
    (StructureType::DeviceRevocation, "root"),
    (StructureType::SignOut, "device"),
    (StructureType::RootKeyChange, "root"),
    (StructureType::AccountDeletion, "root"),
    (StructureType::MlsKeyCertificate, "device"),
    (StructureType::ReceivingKey, "device"),
    (StructureType::BackupKey, "root"),
    (StructureType::BackupIndex, "device"),
];

fn mls_key() -> ws_crypto::SigningKey {
    ws_crypto::SigningKey::from_random_seed(ws_crypto::SignatureAlgorithm::MlDsa87, &[0x71; 32])
}

/// A valid payload for each structure type.
fn payload(structure: StructureType) -> Vec<u8> {
    match structure {
        StructureType::MediaManifest => simple_manifest(now()).to_payload_bytes().unwrap(),
        StructureType::UploadGrant => simple_grant().to_payload_bytes().unwrap(),
        StructureType::Derivation => simple_derivation(ws_protocol::ContentId::of(b"m"))
            .to_payload_bytes()
            .unwrap(),
        StructureType::DeviceCertificate => certificate(now()).to_payload_bytes().unwrap(),
        StructureType::DeviceRevocation => revocation(now()).to_payload_bytes().unwrap(),
        StructureType::SignOut => SignOut::new(account(), now()).to_payload_bytes().unwrap(),
        StructureType::Lease => simple_lease(ws_protocol::ContentId::of(b"m"), UnixTime::NEVER)
            .to_payload_bytes()
            .unwrap(),
        StructureType::DelistPage => simple_delist_page().to_payload_bytes().unwrap(),
        StructureType::AccountDeletion => AccountDeletion::new(account(), hub_audience(), now())
            .to_payload_bytes()
            .unwrap(),
        StructureType::RootKeyChange => {
            let devices = vec![(KeyId::from_bytes([1; 32]), DeviceState::GoesOn)];
            sign_change(devices, "root", "other-root")
        }
        .unwrap()
        .verify(root().verifying_key(), &account(), &hub_audience(), now())
        .unwrap()
        .contents()
        .to_payload_bytes()
        .unwrap(),
        StructureType::MlsKeyCertificate => {
            MlsKeyCertificate::new(account(), mls_key().verifying_key(), now())
                .unwrap()
                .to_payload_bytes()
                .unwrap()
        }
        StructureType::ReceivingKey => {
            let key = DecapsulationKey::from_random_seed(KemAlgorithm::MlKem1024, &[0x72; 64]);
            ReceivingKey::new(account(), key.encapsulation_key(), now())
                .unwrap()
                .to_payload_bytes()
                .unwrap()
        }
        StructureType::BackupKey => {
            let key = backup_key_pair(&root()).unwrap();
            BackupKey::new(account(), key.encapsulation_key(), 1, now())
                .unwrap()
                .to_payload_bytes()
                .unwrap()
        }
        StructureType::BackupIndex => {
            let head = [&[1][..], &[0xac; 16], &NOW.to_be_bytes()].concat();
            // No conversation, no part, no extension.
            [&head[..], &[0; 5]].concat()
        }
        _ => unreachable!("fourteen structure types"),
    }
}

/// Verifies `bytes` as `structure` with `key`, as far as the signature: a
/// derivation needs a manifest, so it is checked against one that does not
/// match, and a correct signature then gives `ManifestMismatch`.
fn verify_as(structure: StructureType, bytes: &[u8], key: &VerifyingKey) -> Result<(), Error> {
    match structure {
        StructureType::MediaManifest => SignedManifest::from_bytes(bytes)?
            .verify(key, now())
            .map(|_| ()),
        StructureType::UploadGrant => SignedGrant::from_bytes(bytes)?
            .verify(key, &provider_id("provider"), now())
            .map(|_| ()),
        StructureType::Derivation => {
            let creator = support::key("creator");
            let manifest = SignedManifest::from_bytes(
                simple_manifest(now()).sign(&creator).unwrap().as_bytes(),
            )?
            .verify(creator.verifying_key(), now())?;
            SignedDerivation::from_bytes(bytes)?
                .verify(key, &manifest, now())
                .map(|_| ())
        }
        StructureType::DeviceCertificate => SignedDeviceCertificate::from_bytes(bytes)?
            .verify(key, &account(), now())
            .map(|_| ()),
        StructureType::DeviceRevocation => SignedDeviceRevocation::from_bytes(bytes)?
            .verify(key, &account(), now())
            .map(|_| ()),
        StructureType::SignOut => SignedSignOut::from_bytes(bytes)?
            .verify(key, &account(), now())
            .map(|_| ()),
        StructureType::Lease => SignedLease::from_bytes(bytes)?
            .verify(key, &provider_id("provider"), now())
            .map(|_| ()),
        StructureType::DelistPage => SignedDelistPage::from_bytes(bytes)?
            .verify(key, &provider_id("provider"), 0, now())
            .map(|_| ()),
        StructureType::AccountDeletion => SignedAccountDeletion::from_bytes(bytes)?
            .verify(key, &account(), &hub_audience(), now())
            .map(|_| ()),
        StructureType::RootKeyChange => SignedRootKeyChange::from_bytes(bytes)?
            .verify(key, &account(), &hub_audience(), now())
            .map(|_| ()),
        StructureType::MlsKeyCertificate => SignedMlsKeyCertificate::from_bytes(bytes)?
            .verify(key, &account(), KeyStatus::Active, now())
            .map(|_| ()),
        StructureType::ReceivingKey => SignedReceivingKey::from_bytes(bytes)?
            .verify(key, &account(), KeyStatus::Active, now())
            .map(|_| ()),
        StructureType::BackupKey => SignedBackupKey::from_bytes(bytes)?
            .verify(key, &account(), None, now())
            .map(|_| ()),
        StructureType::BackupIndex => SignedBackupIndex::from_bytes(bytes)?
            .verify(key, &account(), now())
            .map(|_| ()),
        _ => unreachable!("fourteen structure types"),
    }
}

// Structure types, contexts and parameter sets.

#[test]
fn identity_type_codes_contexts_and_parameter_sets() {
    use ws_crypto::SignatureAlgorithm::{MlDsa65, MlDsa87};
    let table = [
        (
            StructureType::MediaManifest,
            1,
            MlDsa65,
            "whitespace/storage/v1/media-manifest",
        ),
        (
            StructureType::UploadGrant,
            2,
            MlDsa65,
            "whitespace/storage/v1/upload-grant",
        ),
        (
            StructureType::Derivation,
            3,
            MlDsa65,
            "whitespace/storage/v1/derivation",
        ),
        (
            StructureType::Lease,
            4,
            MlDsa65,
            "whitespace/storage/v1/lease",
        ),
        (
            StructureType::DelistPage,
            5,
            MlDsa65,
            "whitespace/storage/v1/delist-page",
        ),
        (
            StructureType::DeviceCertificate,
            16,
            MlDsa87,
            "whitespace/identity/v1/device-certificate",
        ),
        (
            StructureType::DeviceRevocation,
            17,
            MlDsa87,
            "whitespace/identity/v1/device-revocation",
        ),
        (
            StructureType::SignOut,
            18,
            MlDsa65,
            "whitespace/identity/v1/sign-out",
        ),
        (
            StructureType::RootKeyChange,
            20,
            MlDsa87,
            "whitespace/identity/v1/root-key-change",
        ),
        (
            StructureType::RootKeyReplacement,
            24,
            MlDsa87,
            "whitespace/identity/v1/root-key-replacement",
        ),
        (
            StructureType::AccountDeletion,
            21,
            MlDsa87,
            "whitespace/identity/v1/account-deletion",
        ),
        (
            StructureType::MlsKeyCertificate,
            19,
            MlDsa65,
            "whitespace/identity/v1/messaging-key-certificate",
        ),
        (
            StructureType::ReceivingKey,
            23,
            MlDsa65,
            "whitespace/identity/v1/receiving-key",
        ),
        (
            StructureType::BackupKey,
            25,
            MlDsa87,
            "whitespace/identity/v1/backup-key",
        ),
        (
            StructureType::BackupIndex,
            26,
            MlDsa65,
            "whitespace/identity/v1/backup-index",
        ),
    ];
    for (structure, code, algorithm, context) in table {
        assert_eq!(structure.code(), code);
        assert_eq!(structure.signature_algorithm(), algorithm);
        assert_eq!(structure.context().as_bytes(), context.as_bytes());
    }
    assert_eq!(
        REQUEST_CONTEXT.as_bytes(),
        b"whitespace/identity/v1/api-request"
    );
    let mut contexts: Vec<&[u8]> = table.iter().map(|t| t.3.as_bytes()).collect();
    contexts.push(REQUEST_CONTEXT.as_bytes());
    contexts.push(ROOT_KEY_ACCEPTANCE_CONTEXT.as_bytes());
    contexts.push(STAFF_REQUEST_CONTEXT.as_bytes());
    contexts.sort_unstable();
    contexts.dedup();
    assert_eq!(contexts.len(), 18);
}

#[test]
fn each_envelope_signature_fails_under_every_other_context() {
    for (structure, signer) in ENVELOPE_TYPES {
        let key = identity_key(signer);
        let contexts = ENVELOPE_TYPES
            .iter()
            .map(|(s, _)| s.context())
            .chain([REQUEST_CONTEXT, ROOT_KEY_ACCEPTANCE_CONTEXT]);
        for context in contexts {
            let mut spec = EnvelopeSpec::new(structure, payload(structure), &key);
            spec.context = context;
            let result = verify_as(structure, &spec.build(), key.verifying_key());
            if context == structure.context() {
                let expected = if structure == StructureType::Derivation {
                    Err(Error::ManifestMismatch)
                } else {
                    Ok(())
                };
                assert_eq!(result, expected, "{structure:?} under its own context");
            } else {
                assert_eq!(
                    result,
                    Err(Error::BadSignature),
                    "{structure:?} signed under {:?}",
                    String::from_utf8_lossy(context.as_bytes())
                );
            }
        }
    }
}

#[test]
fn each_envelope_type_is_refused_as_every_other_type() {
    for (structure, signer) in ENVELOPE_TYPES {
        let key = identity_key(signer);
        let bytes = EnvelopeSpec::new(structure, payload(structure), &key).build();
        for (other, _) in ENVELOPE_TYPES {
            if other != structure {
                assert_eq!(
                    verify_as(other, &bytes, key.verifying_key()),
                    Err(Error::WrongStructureType),
                    "{structure:?} as {other:?}"
                );
            }
        }
    }
}

#[test]
fn changed_type_byte_breaks_the_signature() {
    for (structure, signer) in ENVELOPE_TYPES {
        let key = identity_key(signer);
        let bytes = EnvelopeSpec::new(structure, payload(structure), &key).build();
        for (other, other_signer) in ENVELOPE_TYPES {
            if other == structure || signer != other_signer {
                continue;
            }
            let mut relabelled = bytes.clone();
            relabelled[5] = other.code();
            assert_eq!(
                verify_as(other, &relabelled, key.verifying_key()),
                Err(Error::BadSignature),
                "{structure:?} relabelled as {other:?}"
            );
        }
    }
}

#[test]
fn request_signatures_fail_under_every_envelope_context_and_back() {
    let device = device();
    let request = HttpRequest::new("GET", "/v1/me", "", b"");
    let audience = hub_audience();
    let nonce = RequestNonce::from_bytes([9; 16]);
    let message = canonical_request(
        &audience,
        &account(),
        &KeyId::of(device.verifying_key()),
        now(),
        &nonce,
        &request,
    )
    .unwrap();
    for (structure, _) in ENVELOPE_TYPES {
        let header = block(&device, message.clone(), structure.context()).header();
        assert_eq!(
            verify_request(&header, &request, &device),
            Err(Error::BadSignature),
            "{structure:?}"
        );
    }
    assert!(
        verify_request(
            &block(&device, message, REQUEST_CONTEXT).header(),
            &request,
            &device
        )
        .is_ok()
    );
    // An envelope's signed bytes signed under the request context do not
    // verify as that envelope.
    for (structure, signer) in ENVELOPE_TYPES {
        if signer != "device" {
            continue;
        }
        let mut spec = EnvelopeSpec::new(structure, payload(structure), &device);
        spec.context = REQUEST_CONTEXT;
        let result = verify_as(structure, &spec.build(), device.verifying_key());
        assert_eq!(result, Err(Error::BadSignature), "{structure:?}");
    }
}

// Device certificates.

#[test]
fn certificate_matches_independent_builder_and_verifies() {
    let root = root();
    let cert = certificate(now());
    let signed = cert.sign(&root).unwrap();
    let spec = EnvelopeSpec::new(
        StructureType::DeviceCertificate,
        cert.to_payload_bytes().unwrap(),
        &root,
    );
    let expected = spec.signed_part();
    assert_eq!(&signed.as_bytes()[..expected.len()], expected.as_slice());
    assert_eq!(signed.as_bytes().len(), expected.len() + 4628);
    assert_eq!(cert.to_payload_bytes().unwrap().len(), 1979);
    let verified = verify_certificate(signed.as_bytes()).unwrap();
    assert_eq!(verified.contents(), &cert);
    assert_eq!(verified.signer(), KeyId::of(root.verifying_key()));
    assert_eq!(verified.contents().account(), account());
    assert_eq!(verified.contents().issued_at(), now());
    assert_eq!(verified.contents().device_key(), device().verifying_key());
    assert_eq!(
        verified.contents().device_key_id(),
        KeyId::of(device().verifying_key())
    );
}

#[test]
fn certificate_parameter_sets() {
    // The certified key must be ML-DSA-65.
    let key87 = identity_key("device-ml-dsa-87");
    assert_eq!(
        DeviceCertificate::new(account(), key87.verifying_key(), now()),
        Err(Error::UnsupportedAlgorithm)
    );
    // The signer must be ML-DSA-87, when signing and when verifying.
    let root65 = identity_key("root-ml-dsa-65");
    assert_eq!(
        certificate(now()).sign(&root65),
        Err(Error::UnsupportedAlgorithm)
    );
    let spec = EnvelopeSpec::new(
        StructureType::DeviceCertificate,
        certificate(now()).to_payload_bytes().unwrap(),
        &root65,
    );
    let signed = SignedDeviceCertificate::from_bytes(&spec.build()).unwrap();
    assert_eq!(
        signed.verify(root65.verifying_key(), &account(), now()),
        Err(Error::UnsupportedAlgorithm)
    );
    // An ML-DSA-87 key with an ML-DSA-65 signature.
    assert_eq!(
        signed.verify(root().verifying_key(), &account(), now()),
        Err(Error::UnsupportedAlgorithm)
    );
}

#[test]
fn certificate_signer_and_signature() {
    let other = identity_key("other-root");
    let signed = certificate(now()).sign(&other).unwrap();
    assert_eq!(
        verify_certificate(signed.as_bytes()),
        Err(Error::WrongSigner)
    );
    // Claiming the expected key id does not help.
    let mut spec = EnvelopeSpec::new(
        StructureType::DeviceCertificate,
        certificate(now()).to_payload_bytes().unwrap(),
        &other,
    );
    spec.key_id = *KeyId::of(root().verifying_key()).as_bytes();
    assert_eq!(verify_certificate(&spec.build()), Err(Error::BadSignature));
    // A changed byte in the certified key.
    let mut bytes = certificate(now())
        .sign(&root())
        .unwrap()
        .as_bytes()
        .to_vec();
    bytes[42 + 1000] ^= 1;
    assert_eq!(verify_certificate(&bytes), Err(Error::BadSignature));
}

fn certificate_envelope(payload: Vec<u8>) -> Vec<u8> {
    let root = root();
    EnvelopeSpec::new(StructureType::DeviceCertificate, payload, &root).build()
}

#[test]
fn a_certificate_takes_no_key_of_another_parameter_set() {
    let device = identity_key("device");
    let result = MlsKeyCertificate::new(account(), device.verifying_key(), now());
    assert_eq!(result.err(), Some(Error::UnsupportedAlgorithm));
}

#[test]
fn certificate_payload_rules() {
    let base = certificate(now()).to_payload_bytes().unwrap();
    // Offsets: version 0, account 1, device key 17, issued at 1970,
    // extension count 1978.
    let cases: [(usize, &[u8], Error); 5] = [
        (0, &[2], Error::UnknownVersion),
        (0, &[0], Error::UnknownVersion),
        (17, &[0x41], Error::UnsupportedAlgorithm),
        (17, &[0x00], Error::UnsupportedAlgorithm),
        (1978, &[9], Error::OverLimit),
    ];
    for (offset, value, expected) in cases {
        let mut p = base.clone();
        p[offset..offset + value.len()].copy_from_slice(value);
        assert_eq!(
            verify_certificate(&certificate_envelope(p)).map(|_| ()),
            Err(expected),
            "offset {offset}"
        );
    }
    // Signing with ML-DSA-87 is slow in debug builds, so cut at each field
    // boundary and one byte either side instead of at every length. The
    // property tests cut at random lengths.
    for len in [1, 2, 16, 17, 18, 1000, 1969, 1970, 1971, 1977, 1978] {
        assert_eq!(
            verify_certificate(&certificate_envelope(base[..len].to_vec())).map(|_| ()),
            Err(Error::Malformed),
            "length {len}"
        );
    }
    let mut long = base.clone();
    long.push(0);
    assert_eq!(
        verify_certificate(&certificate_envelope(long)).map(|_| ()),
        Err(Error::Malformed)
    );
    // An ML-DSA-87 key in the key field, which is too long for it, still
    // fails on the tag first.
    let mut wide = base[..17].to_vec();
    wide.extend_from_slice(identity_key("device-ml-dsa-87").verifying_key().as_bytes());
    wide.extend_from_slice(&NOW.to_be_bytes());
    wide.push(0);
    assert_eq!(
        verify_certificate(&certificate_envelope(wide)).map(|_| ()),
        Err(Error::UnsupportedAlgorithm)
    );
}

#[test]
fn certificate_extensions() {
    let cert = certificate(now())
        .with_extensions(vec![Extension::new(7, b"label").unwrap()])
        .unwrap();
    let verified = verify_certificate(cert.sign(&root()).unwrap().as_bytes()).unwrap();
    assert_eq!(verified.contents().extensions()[0].value(), b"label");
    let mut base = certificate(now()).to_payload_bytes().unwrap();
    base.pop();
    let cases: [(&[u8], Error); 3] = [
        (&[1, 0, 2, 0, 0], Error::UnknownCriticalExtension),
        (&[2, 0, 5, 0, 0, 0, 3, 0, 0], Error::Malformed),
        (&[1, 0, 5, 0x04, 0x01], Error::OverLimit),
    ];
    for (tail, expected) in cases {
        let mut p = base.clone();
        p.extend_from_slice(tail);
        assert_eq!(
            verify_certificate(&certificate_envelope(p)).map(|_| ()),
            Err(expected)
        );
    }
    let mut max = base.clone();
    max.extend_from_slice(&[1, 0, 5]);
    max.extend_from_slice(&(MAX_EXTENSION_LEN as u16).to_be_bytes());
    max.extend_from_slice(&[0; MAX_EXTENSION_LEN]);
    assert!(verify_certificate(&certificate_envelope(max)).is_ok());
}

#[test]
fn certificate_account_and_time() {
    let bytes = certificate(now()).sign(&root()).unwrap();
    let signed = SignedDeviceCertificate::from_bytes(bytes.as_bytes()).unwrap();
    assert_eq!(
        signed.verify(root().verifying_key(), &other_account(), now()),
        Err(Error::WrongAccount)
    );
    let at = |t: u64| {
        verify_certificate(
            certificate(UnixTime::from_secs(t))
                .sign(&root())
                .unwrap()
                .as_bytes(),
        )
        .map(|_| ())
    };
    assert_eq!(at(NOW + 300), Ok(()));
    assert_eq!(at(NOW + 301), Err(Error::NotYetValid));
    assert_eq!(at(0), Ok(()));
    // The account check comes before the time check.
    let future = certificate(UnixTime::from_secs(NOW + 301))
        .sign(&root())
        .unwrap();
    assert_eq!(
        future.verify(root().verifying_key(), &other_account(), now()),
        Err(Error::WrongAccount)
    );
}

// Revocations.

#[test]
fn revocation_verifies() {
    let r = revocation(now());
    let signed = r.sign(&root()).unwrap();
    assert_eq!(r.to_payload_bytes().unwrap().len(), 58);
    let verified = verify_revocation(signed.as_bytes()).unwrap();
    assert_eq!(verified.contents(), &r);
    assert_eq!(
        verified.contents().device_key(),
        KeyId::of(identity_key("other-device").verifying_key())
    );
    assert_eq!(verified.contents().signed_at(), now());
    assert_eq!(verified.contents().account(), account());
}

#[test]
fn revocation_rules() {
    // Only the root key, never a device key.
    assert_eq!(
        revocation(now()).sign(&device()),
        Err(Error::UnsupportedAlgorithm)
    );
    let other = revocation(now()).sign(&identity_key("other-root")).unwrap();
    assert_eq!(verify_revocation(other.as_bytes()), Err(Error::WrongSigner));
    let signed = revocation(now()).sign(&root()).unwrap();
    assert_eq!(
        signed.verify(root().verifying_key(), &other_account(), now()),
        Err(Error::WrongAccount)
    );
    let future = revocation(UnixTime::from_secs(NOW + 301))
        .sign(&root())
        .unwrap();
    assert_eq!(
        verify_revocation(future.as_bytes()),
        Err(Error::NotYetValid)
    );
    let edge = revocation(UnixTime::from_secs(NOW + 300))
        .sign(&root())
        .unwrap();
    assert!(verify_revocation(edge.as_bytes()).is_ok());

    let root = root();
    let envelope =
        |p: Vec<u8>| EnvelopeSpec::new(StructureType::DeviceRevocation, p, &root).build();
    let base = revocation(now()).to_payload_bytes().unwrap();
    let mut version = base.clone();
    version[0] = 2;
    assert_eq!(
        verify_revocation(&envelope(version)).map(|_| ()),
        Err(Error::UnknownVersion)
    );
    for len in 1..base.len() {
        assert_eq!(
            verify_revocation(&envelope(base[..len].to_vec())).map(|_| ()),
            Err(Error::Malformed),
            "length {len}"
        );
    }
    let mut long = base.clone();
    long.push(0);
    assert_eq!(
        verify_revocation(&envelope(long)).map(|_| ()),
        Err(Error::Malformed)
    );
    let mut critical = base[..base.len() - 1].to_vec();
    critical.extend_from_slice(&[1, 0, 2, 0, 0]);
    assert_eq!(
        verify_revocation(&envelope(critical)).map(|_| ()),
        Err(Error::UnknownCriticalExtension)
    );
}

// Sign-out.

#[test]
fn sign_out_verifies_with_the_key_it_revokes() {
    let s = SignOut::new(account(), now())
        .with_extensions(vec![Extension::new(1, b"").unwrap()])
        .unwrap();
    let signed = s.sign(&device()).unwrap();
    let verified = verify_sign_out(signed.as_bytes()).unwrap();
    assert_eq!(verified.contents(), &s);
    assert_eq!(verified.signer(), KeyId::of(device().verifying_key()));
    assert_eq!(verified.contents().signed_at(), now());
    assert_eq!(
        SignOut::new(account(), now())
            .to_payload_bytes()
            .unwrap()
            .len(),
        26
    );
}

#[test]
fn sign_out_rules() {
    // A sign-out by another device does not revoke this one.
    let other = SignOut::new(account(), now())
        .sign(&identity_key("other-device"))
        .unwrap();
    assert_eq!(verify_sign_out(other.as_bytes()), Err(Error::WrongSigner));
    // The root key does not sign sign-outs.
    assert_eq!(
        SignOut::new(account(), now()).sign(&root()),
        Err(Error::UnsupportedAlgorithm)
    );
    let signed = SignOut::new(account(), now()).sign(&device()).unwrap();
    assert_eq!(
        signed.verify(device().verifying_key(), &other_account(), now()),
        Err(Error::WrongAccount)
    );
    let future = SignOut::new(account(), UnixTime::from_secs(NOW + 301))
        .sign(&device())
        .unwrap();
    assert_eq!(verify_sign_out(future.as_bytes()), Err(Error::NotYetValid));

    let device = device();
    let envelope = |p: Vec<u8>| EnvelopeSpec::new(StructureType::SignOut, p, &device).build();
    let base = SignOut::new(account(), now()).to_payload_bytes().unwrap();
    let mut version = base.clone();
    version[0] = 0;
    assert_eq!(
        verify_sign_out(&envelope(version)).map(|_| ()),
        Err(Error::UnknownVersion)
    );
    for len in 1..base.len() {
        assert_eq!(
            verify_sign_out(&envelope(base[..len].to_vec())).map(|_| ()),
            Err(Error::Malformed),
            "length {len}"
        );
    }
    let mut long = base.clone();
    long.push(0);
    assert_eq!(
        verify_sign_out(&envelope(long)).map(|_| ()),
        Err(Error::Malformed)
    );
}

// Root key change. The vectors hold the refusals of a verifier.

fn sign_change(
    devices: Vec<(KeyId, DeviceState)>,
    old: &str,
    new: &str,
) -> Result<SignedRootKeyChange, Error> {
    let fields = RootKeyChangeFields {
        account: account(),
        audience: hub_audience(),
        previous_change: None,
        signed_at: now(),
        devices,
        extensions: Vec::new(),
    };
    RootKeyChange::sign(fields, &identity_key(old), &identity_key(new))
}

#[test]
fn a_root_key_change_is_signed_only_if_a_verifier_accepts_it() {
    let device = |i: u16, state| {
        let mut id = [0; 32];
        id[..2].copy_from_slice(&i.to_be_bytes());
        (KeyId::from_bytes(id), state)
    };
    let descending = |count| {
        (0..count)
            .rev()
            .map(|i| device(i, DeviceState::GoesOn))
            .collect()
    };
    let signed = sign_change(descending(1024), "root", "other-root").unwrap();
    let verified = signed
        .verify(root().verifying_key(), &account(), &hub_audience(), now())
        .unwrap();
    assert_eq!(
        verified.contents().fields().devices.len(),
        MAX_ROOT_KEY_CHANGE_DEVICES
    );

    let (goes_on, ended) = (
        device(1, DeviceState::GoesOn),
        device(1, DeviceState::Ended),
    );
    for (devices, old, new, error) in [
        (descending(1025), "root", "other-root", Error::OverLimit),
        (vec![], "root", "other-root", Error::Malformed),
        (vec![ended], "root", "other-root", Error::Malformed),
        (vec![goes_on, ended], "root", "other-root", Error::Malformed),
        (vec![goes_on], "root", "root", Error::Malformed),
        (vec![goes_on], "device", "root", Error::UnsupportedAlgorithm),
        (vec![goes_on], "root", "device", Error::UnsupportedAlgorithm),
    ] {
        assert_eq!(sign_change(devices, old, new), Err(error));
    }

    // It would read back as the first change of the account.
    let mut fields = verified.contents().fields().clone();
    fields.previous_change = Some(ContentHash::from_bytes(&[0; 32]).unwrap());
    let signed = RootKeyChange::sign(fields, &identity_key("root"), &identity_key("other-root"));
    assert_eq!(signed, Err(Error::Malformed));
}

// Account deletion.

fn verify_deletion(bytes: &[u8]) -> Result<ws_protocol::identity::VerifiedAccountDeletion, Error> {
    SignedAccountDeletion::from_bytes(bytes)?.verify(
        root().verifying_key(),
        &account(),
        &hub_audience(),
        now(),
    )
}

#[test]
fn account_deletion_verifies_with_the_root_key() {
    let d = AccountDeletion::new(account(), hub_audience(), now())
        .with_extensions(vec![Extension::new(1, b"").unwrap()])
        .unwrap();
    let signed = d.sign(&root()).unwrap();
    let verified = verify_deletion(signed.as_bytes()).unwrap();
    assert_eq!(verified.contents(), &d);
    assert_eq!(verified.signer(), KeyId::of(root().verifying_key()));
    assert_eq!(verified.contents().audience(), hub_audience());
    assert_eq!(
        AccountDeletion::new(account(), hub_audience(), now())
            .to_payload_bytes()
            .unwrap()
            .len(),
        58
    );
}

#[test]
fn account_deletion_rules() {
    // A device key cannot delete the account, by algorithm or by key.
    assert_eq!(
        AccountDeletion::new(account(), hub_audience(), now()).sign(&device()),
        Err(Error::UnsupportedAlgorithm)
    );
    let other_root = AccountDeletion::new(account(), hub_audience(), now())
        .sign(&identity_key("other-root"))
        .unwrap();
    assert_eq!(
        verify_deletion(other_root.as_bytes()).map(|_| ()),
        Err(Error::WrongSigner)
    );
    let signed = AccountDeletion::new(account(), hub_audience(), now())
        .sign(&root())
        .unwrap();
    assert_eq!(
        signed
            .verify(
                root().verifying_key(),
                &other_account(),
                &hub_audience(),
                now()
            )
            .map(|_| ()),
        Err(Error::WrongAccount)
    );
    let elsewhere = Audience::of(identity_key("other-root").verifying_key());
    assert_eq!(
        signed
            .verify(root().verifying_key(), &account(), &elsewhere, now())
            .map(|_| ()),
        Err(Error::WrongAudience)
    );
    let at = |secs: u64| {
        let s = AccountDeletion::new(account(), hub_audience(), UnixTime::from_secs(secs))
            .sign(&root())
            .unwrap();
        verify_deletion(s.as_bytes()).map(|_| ())
    };
    assert_eq!(at(NOW + 300), Ok(()));
    assert_eq!(at(NOW + 301), Err(Error::NotYetValid));
    assert_eq!(at(NOW - 300), Ok(()));
    assert_eq!(at(NOW - 301), Err(Error::Expired));
    let d = AccountDeletion::new(account(), hub_audience(), now());
    assert_eq!(d.check_not_expired(UnixTime::from_secs(NOW + 300)), Ok(()));
    assert_eq!(
        d.check_not_expired(UnixTime::from_secs(NOW + 301)),
        Err(Error::Expired)
    );

    let root = root();
    let envelope = |p: Vec<u8>| EnvelopeSpec::new(StructureType::AccountDeletion, p, &root).build();
    let base = AccountDeletion::new(account(), hub_audience(), now())
        .to_payload_bytes()
        .unwrap();
    let mut version = base.clone();
    version[0] = 2;
    assert_eq!(
        verify_deletion(&envelope(version)).map(|_| ()),
        Err(Error::UnknownVersion)
    );
    for len in 1..base.len() {
        assert_eq!(
            verify_deletion(&envelope(base[..len].to_vec())).map(|_| ()),
            Err(Error::Malformed),
            "length {len}"
        );
    }
    let mut long = base.clone();
    long.push(0);
    assert_eq!(
        verify_deletion(&envelope(long)).map(|_| ()),
        Err(Error::Malformed)
    );
}

// Signed requests.

fn hub_audience() -> Audience {
    Audience::of(identity_key("hub").verifying_key())
}

fn block(signer: &SigningKey, message: Vec<u8>, context: SigningContext) -> BlockSpec<'_> {
    BlockSpec {
        version: 1,
        account: *account().as_bytes(),
        key_id: *KeyId::of(signer.verifying_key()).as_bytes(),
        time: NOW,
        nonce: [9; 16],
        message,
        signer,
        context,
    }
}

fn verify_request(
    header: &str,
    request: &HttpRequest<'_>,
    key: &SigningKey,
) -> Result<VerifiedRequest, Error> {
    verify_request_at(header, request, key, NOW)
}

fn verify_request_at(
    header: &str,
    request: &HttpRequest<'_>,
    key: &SigningKey,
    at: u64,
) -> Result<VerifiedRequest, Error> {
    RequestSignature::from_header(header)?.verify(
        key.verifying_key(),
        &account(),
        &hub_audience(),
        request,
        UnixTime::from_secs(at),
    )
}

fn sign_request(request: &HttpRequest<'_>, time: u64) -> String {
    RequestSignature::sign_with_nonce(
        &device(),
        account(),
        &hub_audience(),
        request,
        UnixTime::from_secs(time),
        RequestNonce::from_bytes([9; 16]),
    )
    .unwrap()
    .to_header_value()
}

fn sample_request() -> HttpRequest<'static> {
    HttpRequest::new(
        "POST",
        "/v1/posts",
        "draft=1&tag=a&tag=b",
        b"{\"text\":\"hi\"}",
    )
}

#[test]
fn request_round_trip() {
    let request = sample_request();
    let device = device();
    let signature =
        RequestSignature::sign(&device, account(), &hub_audience(), &request, now()).unwrap();
    let header = signature.to_header_value();
    // 73 bytes of fields and 3310 of signature, in base64url.
    assert_eq!(
        signature.as_bytes().len(),
        SIGNATURE_BLOCK_HEADER_LEN + 3310
    );
    assert_eq!(header.len(), 4511);
    let parsed = RequestSignature::from_header(&header).unwrap();
    assert_eq!(parsed, signature);
    assert_eq!(parsed.signer_key_id(), KeyId::of(device.verifying_key()));
    assert_eq!(parsed.claimed_account(), account());
    let verified = verify_request(&header, &request, &device).unwrap();
    assert_eq!(verified.account(), account());
    assert_eq!(verified.key_id(), KeyId::of(device.verifying_key()));
    assert_eq!(verified.time(), now());
    assert_eq!(
        verified.replay_record_expires_at(),
        UnixTime::from_secs(NOW + 300)
    );
    // Two signatures of the same request differ in nonce and signature.
    let again = RequestSignature::sign(&device, account(), &hub_audience(), &request, now())
        .unwrap()
        .to_header_value();
    let second = verify_request(&again, &request, &device).unwrap();
    assert_ne!(second.nonce(), verified.nonce());
    assert!(format!("{parsed:?}").starts_with("RequestSignature"));
}

#[test]
fn library_block_and_canonical_form_match_independent_builders() {
    let device = device();
    let request = sample_request();
    let nonce = RequestNonce::from_bytes([9; 16]);
    let message = canonical_request(
        &hub_audience(),
        &account(),
        &KeyId::of(device.verifying_key()),
        now(),
        &nonce,
        &request,
    )
    .unwrap();
    let header = sign_request(&request, NOW);
    let parsed = RequestSignature::from_header(&header).unwrap();
    let spec = block(&device, message.clone(), REQUEST_CONTEXT);
    let expected = spec.build();
    assert_eq!(
        &parsed.as_bytes()[..SIGNATURE_BLOCK_HEADER_LEN],
        &expected[..SIGNATURE_BLOCK_HEADER_LEN]
    );
    // The crate's base64url matches the independent encoder.
    assert_eq!(header, base64url(parsed.as_bytes()));
    // The deterministic block verifies too.
    assert!(verify_request(&spec.header(), &request, &device).is_ok());
}

#[test]
fn any_changed_request_part_fails() {
    let request = sample_request();
    let header = sign_request(&request, NOW);
    let device = device();
    assert!(verify_request(&header, &request, &device).is_ok());
    let changed = [
        HttpRequest {
            method: "PUT",
            ..request
        },
        HttpRequest {
            path: "/v1/post",
            ..request
        },
        HttpRequest {
            path: "/v1/posts/",
            ..request
        },
        HttpRequest {
            path: "/v1/%70osts",
            ..request
        },
        HttpRequest {
            query: "draft=0&tag=a&tag=b",
            ..request
        },
        HttpRequest {
            query: "draft=1&tag=b&tag=a",
            ..request
        },
        HttpRequest {
            query: "draft=1&tag=a",
            ..request
        },
        HttpRequest {
            query: "draft=1&tag=a&tag=b&x",
            ..request
        },
        HttpRequest {
            body_hash: ContentHash::of(b"{\"text\":\"ho\"}"),
            ..request
        },
        HttpRequest {
            body_hash: ContentHash::of(b""),
            ..request
        },
    ];
    for other in changed {
        assert_eq!(
            verify_request(&header, &other, &device).map(|_| ()),
            Err(Error::BadSignature),
            "{other:?}"
        );
    }
    // Another audience.
    let other_audience = Audience::from(ProviderId::of(support::key("provider").verifying_key()));
    assert_eq!(
        RequestSignature::from_header(&header).unwrap().verify(
            device.verifying_key(),
            &account(),
            &other_audience,
            &request,
            now(),
        ),
        Err(Error::BadSignature)
    );
}

#[test]
fn equivalent_queries_verify() {
    let request = sample_request();
    let header = sign_request(&request, NOW);
    let device = device();
    for query in [
        "tag=a&draft=1&tag=b",
        "tag=a&tag=b&draft=1",
        "draft=%31&tag=%61&tag=b",
        "&draft=1&&tag=a&tag=b&",
        "%64raft=1&tag=a&tag=b",
    ] {
        let other = HttpRequest { query, ..request };
        assert!(verify_request(&header, &other, &device).is_ok(), "{query}");
    }
    // Empty values, spaces and plus signs.
    let signed = HttpRequest::new("GET", "/v1/search", "q=a+b&flag", b"");
    let header = sign_request(&signed, NOW);
    for (query, ok) in [
        ("q=a%20b&flag=", true),
        ("flag&q=a+b", true),
        ("q=a%2Bb&flag", false),
        ("q=a+b", false),
        ("q=a+b&flag=1", false),
    ] {
        let other = HttpRequest { query, ..signed };
        assert_eq!(
            verify_request(&header, &other, &device).is_ok(),
            ok,
            "{query}"
        );
    }
}

/// Rebuilds a signed block with one field changed and re-signs nothing.
fn tampered_header(header: &str, offset: usize, value: &[u8]) -> String {
    let mut block = RequestSignature::from_header(header)
        .unwrap()
        .as_bytes()
        .to_vec();
    block[offset..offset + value.len()].copy_from_slice(value);
    base64url(&block)
}

#[test]
fn any_changed_block_field_fails() {
    let request = sample_request();
    let header = sign_request(&request, NOW);
    let device = device();
    // Time.
    let t = tampered_header(&header, 49, &(NOW + 1).to_be_bytes());
    assert_eq!(
        verify_request(&t, &request, &device).map(|_| ()),
        Err(Error::BadSignature)
    );
    // Nonce.
    let t = tampered_header(&header, 57, &[8; 16]);
    assert_eq!(
        verify_request(&t, &request, &device).map(|_| ()),
        Err(Error::BadSignature)
    );
    // Key id: verified with the key it now names.
    let other = identity_key("other-device");
    let t = tampered_header(&header, 17, KeyId::of(other.verifying_key()).as_bytes());
    assert_eq!(
        verify_request(&t, &request, &device).map(|_| ()),
        Err(Error::WrongSigner)
    );
    assert_eq!(
        verify_request(&t, &request, &other).map(|_| ()),
        Err(Error::BadSignature)
    );
    // Account: refused for the expected account, and a bad signature for
    // the account it now names.
    let t = tampered_header(&header, 1, other_account().as_bytes());
    assert_eq!(
        verify_request(&t, &request, &device).map(|_| ()),
        Err(Error::WrongAccount)
    );
    let as_other = RequestSignature::from_header(&t).unwrap().verify(
        device.verifying_key(),
        &other_account(),
        &hub_audience(),
        &request,
        now(),
    );
    assert_eq!(as_other.map(|_| ()), Err(Error::BadSignature));
    // A changed signature byte. The signature is randomized, so the test
    // flips bits of the byte it finds. A fixed value could equal that byte
    // and leave the block unchanged.
    let found = RequestSignature::from_header(&header).unwrap().as_bytes()[200];
    let t = tampered_header(&header, 200, &[found ^ 0x55]);
    assert_eq!(
        verify_request(&t, &request, &device).map(|_| ()),
        Err(Error::BadSignature)
    );
}

#[test]
fn request_time_window() {
    let request = sample_request();
    let device = device();
    let header = sign_request(&request, NOW);
    let at = |t: u64| verify_request_at(&header, &request, &device, t).map(|_| ());
    assert_eq!(at(NOW - 301), Err(Error::NotYetValid));
    assert_eq!(at(NOW - 300), Ok(()));
    assert_eq!(at(NOW + 300), Ok(()));
    assert_eq!(at(NOW + 301), Err(Error::Expired));
    assert_eq!(at(0), Err(Error::NotYetValid));
    assert_eq!(at(u64::MAX), Err(Error::Expired));
    // Times near the end of the range do not overflow.
    let late = sign_request(&request, u64::MAX);
    assert_eq!(
        verify_request_at(&late, &request, &device, u64::MAX).map(|_| ()),
        Ok(())
    );
    assert_eq!(
        verify_request_at(&late, &request, &device, u64::MAX - 300).map(|_| ()),
        Ok(())
    );
    assert_eq!(
        verify_request_at(&late, &request, &device, u64::MAX - 301).map(|_| ()),
        Err(Error::NotYetValid)
    );
}

#[test]
fn replay_clock_check() {
    let request = sample_request();
    let device = device();
    let verified = verify_request(&sign_request(&request, NOW), &request, &device).unwrap();
    let at = |t: u64| verified.check_not_expired(UnixTime::from_secs(t));
    assert_eq!(at(NOW + 300), Ok(()));
    assert_eq!(at(NOW + 301), Err(Error::Expired));
    assert_eq!(at(0), Ok(()));
}

#[test]
fn request_parameter_sets() {
    let request = sample_request();
    let key87 = identity_key("device-ml-dsa-87");
    assert_eq!(
        RequestSignature::sign(&key87, account(), &hub_audience(), &request, now()),
        Err(Error::UnsupportedAlgorithm)
    );
    let message = canonical_request(
        &hub_audience(),
        &account(),
        &KeyId::of(key87.verifying_key()),
        now(),
        &RequestNonce::from_bytes([9; 16]),
        &request,
    )
    .unwrap();
    let header = block(&key87, message, REQUEST_CONTEXT).header();
    // The block parses: the parser accepts both ML-DSA tags.
    assert!(RequestSignature::from_header(&header).is_ok());
    assert_eq!(
        verify_request(&header, &request, &key87).map(|_| ()),
        Err(Error::UnsupportedAlgorithm)
    );
    assert_eq!(
        verify_request(&header, &request, &device()).map(|_| ()),
        Err(Error::UnsupportedAlgorithm)
    );
    let good = sign_request(&request, NOW);
    assert_eq!(
        verify_request(&good, &request, &key87).map(|_| ()),
        Err(Error::UnsupportedAlgorithm)
    );
}

#[test]
fn request_parts_are_checked_before_the_signature() {
    let request = sample_request();
    let header = sign_request(&request, NOW);
    let device = device();
    let cases = [
        (
            HttpRequest {
                method: "",
                ..request
            },
            Error::Malformed,
        ),
        (
            HttpRequest {
                method: "post",
                ..request
            },
            Error::Malformed,
        ),
        (
            HttpRequest {
                method: "ABCDEFGHIJKLMNOPQ",
                ..request
            },
            Error::OverLimit,
        ),
        (
            HttpRequest {
                path: "v1/posts",
                ..request
            },
            Error::Malformed,
        ),
        (
            HttpRequest {
                path: "/v1/posts?x",
                ..request
            },
            Error::Malformed,
        ),
        (
            HttpRequest {
                query: "a=%2",
                ..request
            },
            Error::Malformed,
        ),
        (
            HttpRequest {
                query: "a=1#x",
                ..request
            },
            Error::Malformed,
        ),
    ];
    for (other, expected) in cases {
        assert_eq!(
            verify_request(&header, &other, &device).map(|_| ()),
            Err(expected),
            "{other:?}"
        );
        assert_eq!(
            RequestSignature::sign(&device, account(), &hub_audience(), &other, now()),
            Err(expected),
            "{other:?}"
        );
    }
    let long_path = format!("/{}", "a".repeat(2048));
    let other = HttpRequest {
        path: &long_path,
        ..request
    };
    assert_eq!(
        verify_request(&header, &other, &device).map(|_| ()),
        Err(Error::OverLimit)
    );
}

#[test]
fn header_parsing_rules() {
    let request = sample_request();
    let header = sign_request(&request, NOW);
    let block = RequestSignature::from_header(&header)
        .unwrap()
        .as_bytes()
        .to_vec();
    // Too long, checked before decoding.
    assert_eq!(
        RequestSignature::from_header(&"!".repeat(MAX_SIGNATURE_HEADER_LEN + 1)),
        Err(Error::OverLimit)
    );
    // Not strict base64url.
    for bad in [
        format!("{header}="),
        format!(" {header}"),
        header.replace('-', "+"),
        format!("{header}A"),
    ] {
        if bad != header {
            assert_eq!(RequestSignature::from_header(&bad), Err(Error::Malformed));
        }
    }
    // Too short for the fields.
    assert_eq!(
        RequestSignature::from_header(&base64url(&block[..SIGNATURE_BLOCK_HEADER_LEN - 1])),
        Err(Error::Malformed)
    );
    assert_eq!(RequestSignature::from_header(""), Err(Error::Malformed));
    // No signature.
    assert_eq!(
        RequestSignature::from_header(&base64url(&block[..SIGNATURE_BLOCK_HEADER_LEN])),
        Err(Error::Malformed)
    );
    // Version.
    let mut v2 = block.clone();
    v2[0] = 2;
    assert_eq!(
        RequestSignature::from_header(&base64url(&v2)),
        Err(Error::UnknownVersion)
    );
    // Signature tag and length.
    let mut short = block.clone();
    short.pop();
    assert_eq!(
        RequestSignature::from_header(&base64url(&short)),
        Err(Error::Malformed)
    );
    let mut long = block.clone();
    long.push(0);
    assert_eq!(
        RequestSignature::from_header(&base64url(&long)),
        Err(Error::Malformed)
    );
    let mut tag = block.clone();
    tag[SIGNATURE_BLOCK_HEADER_LEN] = 0x31;
    assert_eq!(
        RequestSignature::from_header(&base64url(&tag)),
        Err(Error::UnsupportedAlgorithm)
    );
}

#[test]
fn header_values() {
    let header = sign_request(&sample_request(), NOW);
    let parsed = RequestSignature::from_header(&header).unwrap();
    assert_eq!(
        RequestSignature::from_header_values([header.as_bytes()]),
        Ok(parsed)
    );
    assert_eq!(
        RequestSignature::from_header_values(std::iter::empty()),
        Err(Error::MissingSignature)
    );
    assert_eq!(
        RequestSignature::from_header_values([header.as_bytes(), header.as_bytes()]),
        Err(Error::Malformed)
    );
    assert_eq!(
        RequestSignature::from_header_values([&[0xff, 0xfe][..]]),
        Err(Error::Malformed)
    );
    assert_eq!(
        RequestSignature::from_header_values([&[b'A'; MAX_SIGNATURE_HEADER_LEN + 1][..]]),
        Err(Error::OverLimit)
    );
}

#[test]
fn canonical_query_is_public_and_matches_request_signing() {
    let q = CanonicalQuery::parse("b=2&a=1").unwrap();
    assert_eq!(
        q.pairs(),
        &[
            (b"a".to_vec(), b"1".to_vec()),
            (b"b".to_vec(), b"2".to_vec())
        ]
    );
}

#[test]
fn private_keys_never_show_in_debug_output() {
    for k in IDENTITY_KEYS {
        let key = identity_key(k.name);
        let text = format!("{key:?}");
        let seed_hex = hex(&k.seed);
        assert!(!text.contains(&seed_hex));
        assert!(!text.contains(&format!("{:?}", k.seed)));
    }
    let err = certificate(now())
        .sign(&identity_key("root-ml-dsa-65"))
        .unwrap_err();
    assert_eq!(format!("{err:?}"), "UnsupportedAlgorithm");
    assert_eq!(Error::WrongAccount.code(), "wrong_account");
    assert_eq!(Error::Replayed.code(), "replayed");
    assert_eq!(Error::MissingSignature.code(), "missing_signature");
}

#[test]
fn audiences() {
    let hub = identity_key("hub");
    assert_eq!(
        Audience::of(hub.verifying_key()).as_bytes(),
        KeyId::of(hub.verifying_key()).as_bytes()
    );
    let provider = ProviderId::from_bytes([3; 32]);
    assert_eq!(Audience::from(provider).as_bytes(), &[3; 32]);
    assert_eq!(Audience::from_bytes([4; 32]).as_bytes(), &[4; 32]);
    assert_eq!(AccountId::from_bytes([1; 16]).as_bytes(), &[1; 16]);
}
