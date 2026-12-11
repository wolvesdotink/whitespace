//! One test per validation rule and error case in the specification, run
//! through the public API.

mod support;

use support::*;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::{
    AccountId, ContentId, Derivation, Error, Extension, GrantId, KeyId, Manifest, MediaType,
    ObjectEntry, ObjectRole, ObjectVerifier, ProviderId, SignedDerivation, SignedGrant,
    SignedManifest, StructureType, UnixTime, UploadGrant, UploadGrantFields,
    limits::{
        MAX_DERIVED_OBJECTS, MAX_ENVELOPE_LEN, MAX_EXTENSION_LEN, MAX_MANIFEST_OBJECTS,
        MAX_OBJECT_SIZE, MAX_PAYLOAD_LEN,
    },
};

fn verify_manifest(bytes: &[u8]) -> Result<ws_protocol::VerifiedManifest, Error> {
    SignedManifest::from_bytes(bytes)?.verify(key("creator").verifying_key(), now())
}

fn manifest_envelope(payload: Vec<u8>) -> Vec<u8> {
    let creator = key("creator");
    EnvelopeSpec::new(StructureType::MediaManifest, payload, &creator).build()
}

fn verify_grant_at(bytes: &[u8], at: u64) -> Result<ws_protocol::VerifiedGrant, Error> {
    SignedGrant::from_bytes(bytes)?.verify(
        key("hub-grant").verifying_key(),
        &provider_id("provider"),
        UnixTime::from_secs(at),
    )
}

fn grant_envelope(payload: Vec<u8>) -> Vec<u8> {
    let hub = key("hub-grant");
    EnvelopeSpec::new(StructureType::UploadGrant, payload, &hub).build()
}

fn entry(data: &[u8], role: ObjectRole) -> ObjectEntry {
    ObjectEntry::new(
        ContentId::of(data),
        data.len() as u64,
        MediaType::Png,
        role,
        vec![],
    )
    .unwrap()
}

// Signing and the envelope layout.

#[test]
fn library_envelope_matches_independent_builder() {
    let creator = key("creator");
    let manifest = simple_manifest(now());
    let signed = manifest.sign(&creator).unwrap();
    let spec = EnvelopeSpec::new(
        StructureType::MediaManifest,
        manifest.to_payload_bytes().unwrap(),
        &creator,
    );
    let expected = spec.signed_part();
    assert_eq!(&signed.as_bytes()[..expected.len()], expected.as_slice());
    assert_eq!(signed.as_bytes().len(), expected.len() + 3310);
    assert_eq!(signed.signer_key_id(), KeyId::of(creator.verifying_key()));
    assert_eq!(signed.structure_type_code(), 1);
}

#[test]
fn signed_manifest_verifies_and_exposes_contents() {
    let creator = key("creator");
    let manifest = simple_manifest(now());
    let bytes = manifest.sign(&creator).unwrap().as_bytes().to_vec();
    let verified = verify_manifest(&bytes).unwrap();
    assert_eq!(verified.contents(), &manifest);
    assert_eq!(verified.signer(), KeyId::of(creator.verifying_key()));
    assert_eq!(verified.as_bytes(), bytes.as_slice());
    assert_eq!(verified.id(), ContentId::of(&bytes));
    assert_eq!(verified.signed().as_bytes(), bytes.as_slice());
}

#[test]
fn signing_requires_ml_dsa_65() {
    let key87 = key("creator-ml-dsa-87");
    assert_eq!(
        simple_manifest(now()).sign(&key87),
        Err(Error::UnsupportedAlgorithm)
    );
    assert_eq!(
        simple_grant().sign(&key87),
        Err(Error::UnsupportedAlgorithm)
    );
}

// Envelope parsing.

#[test]
fn envelope_too_long() {
    let mut bytes = simple_manifest(now())
        .sign(&key("creator"))
        .unwrap()
        .as_bytes()
        .to_vec();
    bytes.resize(MAX_ENVELOPE_LEN + 1, 0);
    assert_eq!(SignedManifest::from_bytes(&bytes), Err(Error::OverLimit));
}

#[test]
fn envelope_too_short() {
    for len in 0..42 {
        assert_eq!(
            SignedManifest::from_bytes(&vec![0; len]),
            Err(Error::Malformed)
        );
    }
}

#[test]
fn envelope_bad_magic() {
    let creator = key("creator");
    let mut spec = EnvelopeSpec::new(
        StructureType::MediaManifest,
        simple_manifest(now()).to_payload_bytes().unwrap(),
        &creator,
    );
    spec.magic = *b"wssq";
    assert_eq!(
        SignedManifest::from_bytes(&spec.build()),
        Err(Error::Malformed)
    );
}

#[test]
fn envelope_unknown_version() {
    let creator = key("creator");
    let mut spec = EnvelopeSpec::new(
        StructureType::MediaManifest,
        simple_manifest(now()).to_payload_bytes().unwrap(),
        &creator,
    );
    spec.version = 2;
    assert_eq!(
        SignedManifest::from_bytes(&spec.build()),
        Err(Error::UnknownVersion)
    );
    spec.version = 0;
    assert_eq!(
        SignedManifest::from_bytes(&spec.build()),
        Err(Error::UnknownVersion)
    );
}

#[test]
fn envelope_payload_length_rules() {
    let creator = key("creator");
    let payload = simple_manifest(now()).to_payload_bytes().unwrap();
    let mut spec = EnvelopeSpec::new(StructureType::MediaManifest, payload.clone(), &creator);
    spec.payload_len = Some(0);
    assert_eq!(
        SignedManifest::from_bytes(&spec.build()),
        Err(Error::Malformed)
    );
    spec.payload_len = Some(MAX_PAYLOAD_LEN as u32 + 1);
    assert_eq!(
        SignedManifest::from_bytes(&spec.build()),
        Err(Error::OverLimit)
    );
    spec.payload_len = Some(u32::MAX);
    assert_eq!(
        SignedManifest::from_bytes(&spec.build()),
        Err(Error::OverLimit)
    );
    // A length that points past the end leaves no room for the signature.
    spec.payload_len = Some(payload.len() as u32 + 4000);
    assert_eq!(
        SignedManifest::from_bytes(&spec.build()),
        Err(Error::Malformed)
    );
    // A length that is one short moves a payload byte into the signature.
    spec.payload_len = Some(payload.len() as u32 - 1);
    assert_eq!(
        SignedManifest::from_bytes(&spec.build()),
        Err(Error::UnsupportedAlgorithm)
    );
}

#[test]
fn envelope_signature_rules() {
    let creator = key("creator");
    let spec = EnvelopeSpec::new(
        StructureType::MediaManifest,
        simple_manifest(now()).to_payload_bytes().unwrap(),
        &creator,
    );
    let signed_part = spec.signed_part();
    // No signature.
    assert_eq!(
        SignedManifest::from_bytes(&signed_part),
        Err(Error::Malformed)
    );
    // Unknown signature tag, including the tag of a verifying key.
    for tag in [0x00, 0x31, 0x99] {
        let mut bytes = signed_part.clone();
        bytes.push(tag);
        bytes.extend_from_slice(&[0; 3309]);
        assert_eq!(
            SignedManifest::from_bytes(&bytes),
            Err(Error::UnsupportedAlgorithm)
        );
    }
    // Known tag with the wrong length.
    let full = spec.build();
    assert_eq!(
        SignedManifest::from_bytes(&full[..full.len() - 1]),
        Err(Error::Malformed)
    );
    let mut long = full.clone();
    long.push(0);
    assert_eq!(SignedManifest::from_bytes(&long), Err(Error::Malformed));
}

// Verification of the envelope.

#[test]
fn wrong_structure_type() {
    let grant = simple_grant().sign(&key("hub-grant")).unwrap();
    let as_manifest = SignedManifest::from_bytes(grant.as_bytes()).unwrap();
    assert_eq!(
        as_manifest.verify(key("hub-grant").verifying_key(), now()),
        Err(Error::WrongStructureType)
    );
    let manifest = simple_manifest(now()).sign(&key("creator")).unwrap();
    let as_grant = SignedGrant::from_bytes(manifest.as_bytes()).unwrap();
    assert_eq!(
        as_grant.verify(
            key("creator").verifying_key(),
            &provider_id("provider"),
            now()
        ),
        Err(Error::WrongStructureType)
    );
    let as_derivation = SignedDerivation::from_bytes(manifest.as_bytes()).unwrap();
    let verified = verify_manifest(manifest.as_bytes()).unwrap();
    assert_eq!(
        as_derivation.verify(key("creator").verifying_key(), &verified, now()),
        Err(Error::WrongStructureType)
    );
}

#[test]
fn changed_structure_type_byte_breaks_the_signature() {
    let creator = key("creator");
    let mut bytes = simple_manifest(now())
        .sign(&creator)
        .unwrap()
        .as_bytes()
        .to_vec();
    bytes[5] = StructureType::UploadGrant.code();
    let as_grant = SignedGrant::from_bytes(&bytes).unwrap();
    assert_eq!(
        as_grant.verify(creator.verifying_key(), &provider_id("provider"), now()),
        Err(Error::BadSignature)
    );
}

#[test]
fn signature_for_one_context_fails_under_another() {
    // A manifest payload signed with the grant context, labelled as a
    // manifest.
    let creator = key("creator");
    let mut spec = EnvelopeSpec::new(
        StructureType::MediaManifest,
        simple_manifest(now()).to_payload_bytes().unwrap(),
        &creator,
    );
    spec.context = StructureType::UploadGrant.context();
    assert_eq!(verify_manifest(&spec.build()), Err(Error::BadSignature));
}

#[test]
fn unsupported_parameter_sets() {
    let key87 = key("creator-ml-dsa-87");
    let spec = EnvelopeSpec::new(
        StructureType::MediaManifest,
        simple_manifest(now()).to_payload_bytes().unwrap(),
        &key87,
    );
    let signed = SignedManifest::from_bytes(&spec.build()).unwrap();
    assert_eq!(
        signed.verify(key87.verifying_key(), now()),
        Err(Error::UnsupportedAlgorithm)
    );
    // A 65 key with an 87 signature.
    assert_eq!(
        signed.verify(key("creator").verifying_key(), now()),
        Err(Error::UnsupportedAlgorithm)
    );
    // An 87 key with a 65 signature.
    let good = simple_manifest(now()).sign(&key("creator")).unwrap();
    assert_eq!(
        good.verify(key87.verifying_key(), now()),
        Err(Error::UnsupportedAlgorithm)
    );
}

#[test]
fn wrong_signer() {
    let bytes = simple_manifest(now()).sign(&key("other-creator")).unwrap();
    assert_eq!(verify_manifest(bytes.as_bytes()), Err(Error::WrongSigner));
}

#[test]
fn key_id_claiming_the_expected_key_does_not_help() {
    let other = key("other-creator");
    let mut spec = EnvelopeSpec::new(
        StructureType::MediaManifest,
        simple_manifest(now()).to_payload_bytes().unwrap(),
        &other,
    );
    spec.key_id = *KeyId::of(key("creator").verifying_key()).as_bytes();
    assert_eq!(verify_manifest(&spec.build()), Err(Error::BadSignature));
}

#[test]
fn altered_payload_or_signature() {
    let bytes = simple_manifest(now())
        .sign(&key("creator"))
        .unwrap()
        .as_bytes()
        .to_vec();
    for index in [0, 5, 6, 40, 45, bytes.len() - 1, bytes.len() - 100] {
        let mut altered = bytes.clone();
        altered[index] ^= 0x01;
        assert!(verify_manifest(&altered).is_err(), "byte {index}");
    }
    let mut altered = bytes.clone();
    altered[50] ^= 0x80;
    assert_eq!(verify_manifest(&altered), Err(Error::BadSignature));
}

// Manifest payload.

const OBJECTS_OFFSET: usize = 27;

#[test]
fn manifest_payload_unknown_version() {
    let mut payload = simple_manifest(now()).to_payload_bytes().unwrap();
    payload[0] = 2;
    assert_eq!(
        verify_manifest(&manifest_envelope(payload)),
        Err(Error::UnknownVersion)
    );
}

#[test]
fn manifest_object_count() {
    let mut payload = simple_manifest(now()).to_payload_bytes().unwrap();
    payload[25..27].copy_from_slice(&0u16.to_be_bytes());
    payload.truncate(OBJECTS_OFFSET);
    payload.push(0);
    assert_eq!(
        verify_manifest(&manifest_envelope(payload.clone())),
        Err(Error::Malformed)
    );
    payload[25..27].copy_from_slice(&(MAX_MANIFEST_OBJECTS as u16 + 1).to_be_bytes());
    assert_eq!(
        verify_manifest(&manifest_envelope(payload)),
        Err(Error::OverLimit)
    );

    assert_eq!(
        Manifest::new(account(), now(), vec![]),
        Err(Error::Malformed)
    );
    let many: Vec<_> = (0..=MAX_MANIFEST_OBJECTS)
        .map(|i| entry(&(i as u32).to_be_bytes(), ObjectRole::Original))
        .collect();
    assert_eq!(
        Manifest::new(account(), now(), many.clone()),
        Err(Error::OverLimit)
    );
    let max = Manifest::new(account(), now(), many[..MAX_MANIFEST_OBJECTS].to_vec()).unwrap();
    let bytes = max.sign(&key("creator")).unwrap();
    assert_eq!(verify_manifest(bytes.as_bytes()).unwrap().contents(), &max);
}

#[test]
fn manifest_duplicate_object() {
    let e = entry(b"a", ObjectRole::Original);
    assert_eq!(
        Manifest::new(account(), now(), vec![e.clone(), e.clone()]),
        Err(Error::Malformed)
    );
    let one = Manifest::new(account(), now(), vec![e])
        .unwrap()
        .to_payload_bytes()
        .unwrap();
    let object = &one[OBJECTS_OFFSET..one.len() - 1];
    let mut payload = one[..OBJECTS_OFFSET].to_vec();
    payload[25..27].copy_from_slice(&2u16.to_be_bytes());
    payload.extend_from_slice(object);
    payload.extend_from_slice(object);
    payload.push(0);
    assert_eq!(
        verify_manifest(&manifest_envelope(payload)),
        Err(Error::Malformed)
    );
}

#[test]
fn manifest_trailing_and_truncated() {
    let payload = simple_manifest(now()).to_payload_bytes().unwrap();
    let mut long = payload.clone();
    long.push(0);
    assert_eq!(
        verify_manifest(&manifest_envelope(long)),
        Err(Error::Malformed)
    );
    for len in 1..payload.len() {
        assert_eq!(
            verify_manifest(&manifest_envelope(payload[..len].to_vec())),
            Err(Error::Malformed),
            "length {len}"
        );
    }
}

#[test]
fn manifest_extensions() {
    let manifest = simple_manifest(now())
        .with_extensions(vec![Extension::new(5, b"later").unwrap()])
        .unwrap();
    let bytes = manifest.sign(&key("creator")).unwrap();
    let verified = verify_manifest(bytes.as_bytes()).unwrap();
    assert_eq!(verified.contents().extensions()[0].value(), b"later");

    let mut payload = simple_manifest(now()).to_payload_bytes().unwrap();
    payload.pop();
    // Critical extension type 4.
    let mut critical = payload.clone();
    critical.extend_from_slice(&[1, 0, 4, 0, 0]);
    assert_eq!(
        verify_manifest(&manifest_envelope(critical)),
        Err(Error::UnknownCriticalExtension)
    );
    // Out of order.
    let mut unordered = payload.clone();
    unordered.extend_from_slice(&[2, 0, 5, 0, 0, 0, 3, 0, 0]);
    assert_eq!(
        verify_manifest(&manifest_envelope(unordered)),
        Err(Error::Malformed)
    );
    // Too long a value.
    let mut long = payload.clone();
    long.extend_from_slice(&[1, 0, 5]);
    long.extend_from_slice(&(MAX_EXTENSION_LEN as u16 + 1).to_be_bytes());
    long.extend_from_slice(&vec![0; MAX_EXTENSION_LEN + 1]);
    assert_eq!(
        verify_manifest(&manifest_envelope(long)),
        Err(Error::OverLimit)
    );
}

#[test]
fn manifest_object_rules() {
    let base = simple_manifest(now()).to_payload_bytes().unwrap();
    let o = OBJECTS_OFFSET;
    let cases: [(usize, &[u8], Error); 6] = [
        (o, &[0x02], Error::UnsupportedAlgorithm),
        (o + 33, &0u64.to_be_bytes(), Error::Malformed),
        (
            o + 33,
            &(MAX_OBJECT_SIZE + 1).to_be_bytes(),
            Error::OverLimit,
        ),
        (o + 41, &[0, 0], Error::Malformed),
        (o + 43, &[0], Error::Malformed),
        (o + 44, &[5], Error::OverLimit),
    ];
    for (offset, value, expected) in cases {
        let mut payload = base.clone();
        payload[offset..offset + value.len()].copy_from_slice(value);
        assert_eq!(
            verify_manifest(&manifest_envelope(payload)),
            Err(expected),
            "offset {offset}"
        );
    }
}

#[test]
fn manifest_creation_time() {
    let at = |t: u64| {
        let bytes = simple_manifest(UnixTime::from_secs(t))
            .sign(&key("creator"))
            .unwrap();
        verify_manifest(bytes.as_bytes()).map(|_| ())
    };
    assert_eq!(at(NOW + 300), Ok(()));
    assert_eq!(at(NOW + 301), Err(Error::NotYetValid));
    assert_eq!(at(0), Ok(()));
}

// Upload grants.

#[test]
fn grant_verifies_for_its_provider() {
    let bytes = simple_grant().sign(&key("hub-grant")).unwrap();
    let verified = verify_grant_at(bytes.as_bytes(), NOW).unwrap();
    assert_eq!(verified.contents().fields(), &grant_fields());
    let other = SignedGrant::from_bytes(bytes.as_bytes()).unwrap().verify(
        key("hub-grant").verifying_key(),
        &provider_id("other-provider"),
        now(),
    );
    assert_eq!(other, Err(Error::WrongProvider));
}

#[test]
fn grant_validity_window_with_skew() {
    let bytes = simple_grant().sign(&key("hub-grant")).unwrap();
    let b = bytes.as_bytes();
    let expires = NOW + 3600;
    assert_eq!(
        verify_grant_at(b, NOW - 301).map(|_| ()),
        Err(Error::NotYetValid)
    );
    assert!(verify_grant_at(b, NOW - 300).is_ok());
    assert!(verify_grant_at(b, expires + 299).is_ok());
    assert_eq!(
        verify_grant_at(b, expires + 300).map(|_| ()),
        Err(Error::Expired)
    );
    assert_eq!(
        verify_grant_at(b, u64::MAX).map(|_| ()),
        Err(Error::Expired)
    );
    assert_eq!(verify_grant_at(b, 0).map(|_| ()), Err(Error::NotYetValid));
}

#[test]
fn grant_construction_rules() {
    let with = |change: fn(&mut UploadGrantFields)| {
        let mut f = grant_fields();
        change(&mut f);
        UploadGrant::new(f).map(|_| ())
    };
    assert_eq!(with(|f| f.size = 0), Err(Error::Malformed));
    assert_eq!(
        with(|f| f.size = MAX_OBJECT_SIZE + 1),
        Err(Error::OverLimit)
    );
    assert_eq!(with(|f| f.size = MAX_OBJECT_SIZE), Ok(()));
    assert_eq!(
        with(|f| f.media_type = MediaType::Unknown(200)),
        Err(Error::UnknownMediaType)
    );
    assert_eq!(
        with(|f| f.media_type = MediaType::Unknown(0)),
        Err(Error::Malformed)
    );
    assert_eq!(with(|f| f.expires_at = f.issued_at), Err(Error::Malformed));
    assert_eq!(
        with(|f| f.expires_at = f.issued_at.saturating_add(3601)),
        Err(Error::OverLimit)
    );
    assert_eq!(
        with(|f| f.expires_at = f.issued_at.saturating_add(1)),
        Ok(())
    );
}

#[test]
fn grant_payload_rules() {
    let base = simple_grant().to_payload_bytes().unwrap();
    // Offsets: version 0, id 1, account 17, device key 33, provider 65,
    // object 97, size 130, media type 138, issued 140, expires 148.
    let cases: [(usize, Vec<u8>, Error); 8] = [
        (0, vec![2], Error::UnknownVersion),
        (97, vec![9], Error::UnsupportedAlgorithm),
        (130, 0u64.to_be_bytes().to_vec(), Error::Malformed),
        (
            130,
            (MAX_OBJECT_SIZE + 1).to_be_bytes().to_vec(),
            Error::OverLimit,
        ),
        (138, vec![0, 0], Error::Malformed),
        (138, vec![0, 200], Error::UnknownMediaType),
        (148, NOW.to_be_bytes().to_vec(), Error::Malformed),
        (148, (NOW + 3601).to_be_bytes().to_vec(), Error::OverLimit),
    ];
    for (offset, value, expected) in cases {
        let mut payload = base.clone();
        payload[offset..offset + value.len()].copy_from_slice(&value);
        assert_eq!(
            verify_grant_at(&grant_envelope(payload), NOW).map(|_| ()),
            Err(expected),
            "offset {offset}"
        );
    }
    let mut long = base.clone();
    long.push(0);
    assert_eq!(
        verify_grant_at(&grant_envelope(long), NOW).map(|_| ()),
        Err(Error::Malformed)
    );
}

#[test]
fn grant_object_verifier_checks_upload() {
    let grant = simple_grant();
    let mut verifier = grant.object_verifier();
    verifier.update(&photo()).unwrap();
    assert_eq!(verifier.finish(), Ok(()));
    let mut verifier = grant.object_verifier();
    verifier.update(&pattern(999)).unwrap();
    assert_eq!(verifier.finish(), Err(Error::SizeMismatch));
}

#[test]
fn grant_signed_by_wrong_key() {
    let bytes = simple_grant().sign(&key("hub-media")).unwrap();
    assert_eq!(
        verify_grant_at(bytes.as_bytes(), NOW).map(|_| ()),
        Err(Error::WrongSigner)
    );
}

// Derivations.

fn verified_simple_manifest() -> ws_protocol::VerifiedManifest {
    verify_manifest(
        simple_manifest(now())
            .sign(&key("creator"))
            .unwrap()
            .as_bytes(),
    )
    .unwrap()
}

fn verify_derivation(
    bytes: &[u8],
    manifest: &ws_protocol::VerifiedManifest,
) -> Result<ws_protocol::VerifiedDerivation, Error> {
    SignedDerivation::from_bytes(bytes)?.verify(key("hub-media").verifying_key(), manifest, now())
}

#[test]
fn derivation_verifies_against_its_manifest() {
    let manifest = verified_simple_manifest();
    let derivation = simple_derivation(manifest.id());
    let bytes = derivation.sign(&key("hub-media")).unwrap();
    let verified = verify_derivation(bytes.as_bytes(), &manifest).unwrap();
    assert_eq!(verified.contents(), &derivation);
    assert_eq!(verified.contents().source(), ContentId::of(&photo()));
}

#[test]
fn derivation_of_another_manifest() {
    let manifest = verified_simple_manifest();
    let other = verify_manifest(
        simple_manifest(UnixTime::from_secs(NOW - 1))
            .sign(&key("creator"))
            .unwrap()
            .as_bytes(),
    )
    .unwrap();
    let bytes = simple_derivation(other.id())
        .sign(&key("hub-media"))
        .unwrap();
    assert_eq!(
        verify_derivation(bytes.as_bytes(), &manifest).map(|_| ()),
        Err(Error::ManifestMismatch)
    );
}

#[test]
fn derivation_source_must_be_an_original() {
    let preview = photo_preview();
    let manifest = Manifest::new(
        account(),
        now(),
        vec![
            entry(&photo(), ObjectRole::Original),
            entry(&preview, ObjectRole::Preview),
        ],
    )
    .unwrap();
    let manifest = verify_manifest(manifest.sign(&key("creator")).unwrap().as_bytes()).unwrap();
    let derived = vec![entry(b"derived", ObjectRole::Rendition)];
    for (source, expected) in [
        (ContentId::of(&preview), Err(Error::UnknownSource)),
        (ContentId::of(b"absent"), Err(Error::UnknownSource)),
        (ContentId::of(&photo()), Ok(())),
    ] {
        let d = Derivation::new(manifest.id(), source, now(), derived.clone()).unwrap();
        let bytes = d.sign(&key("hub-media")).unwrap();
        assert_eq!(
            verify_derivation(bytes.as_bytes(), &manifest).map(|_| ()),
            expected
        );
    }
}

#[test]
fn derivation_construction_rules() {
    let id = ContentId::of(b"m");
    let src = ContentId::of(b"s");
    assert_eq!(
        Derivation::new(id, src, now(), vec![]),
        Err(Error::Malformed)
    );
    let original = vec![entry(b"x", ObjectRole::Original)];
    assert_eq!(
        Derivation::new(id, src, now(), original),
        Err(Error::Malformed)
    );
    let dup = vec![
        entry(b"x", ObjectRole::HlsSegment),
        entry(b"x", ObjectRole::HlsSegment),
    ];
    assert_eq!(Derivation::new(id, src, now(), dup), Err(Error::Malformed));
    let many: Vec<_> = (0..=MAX_DERIVED_OBJECTS)
        .map(|i| entry(&(i as u32).to_be_bytes(), ObjectRole::HlsSegment))
        .collect();
    assert_eq!(
        Derivation::new(id, src, now(), many.clone()),
        Err(Error::OverLimit)
    );
    let max = Derivation::new(id, src, now(), many[..MAX_DERIVED_OBJECTS].to_vec()).unwrap();
    assert!(max.to_payload_bytes().unwrap().len() <= MAX_PAYLOAD_LEN);
}

#[test]
fn derivation_payload_rules() {
    let manifest = verified_simple_manifest();
    let base = simple_derivation(manifest.id()).to_payload_bytes().unwrap();
    let hub = key("hub-media");
    let envelope =
        |payload: Vec<u8>| EnvelopeSpec::new(StructureType::Derivation, payload, &hub).build();
    // Role byte of the first object: version 1, manifest 33, source 33,
    // created 8, count 2, then id 33, size 8, media type 2.
    let role_offset = 1 + 33 + 33 + 8 + 2 + 33 + 8 + 2;
    let mut original = base.clone();
    original[role_offset] = ObjectRole::Original.code();
    assert_eq!(
        verify_derivation(&envelope(original), &manifest).map(|_| ()),
        Err(Error::Malformed)
    );
    let mut version = base.clone();
    version[0] = 0;
    assert_eq!(
        verify_derivation(&envelope(version), &manifest).map(|_| ()),
        Err(Error::UnknownVersion)
    );
    let mut count = base.clone();
    count[75..77].copy_from_slice(&(MAX_DERIVED_OBJECTS as u16 + 1).to_be_bytes());
    assert_eq!(
        verify_derivation(&envelope(count), &manifest).map(|_| ()),
        Err(Error::OverLimit)
    );
}

#[test]
fn derivation_creation_time() {
    let manifest = verified_simple_manifest();
    let photo = photo();
    let make = |t: u64| {
        Derivation::new(
            manifest.id(),
            ContentId::of(&photo),
            UnixTime::from_secs(t),
            vec![entry(b"r", ObjectRole::Rendition)],
        )
        .unwrap()
        .sign(&key("hub-media"))
        .unwrap()
    };
    assert!(verify_derivation(make(NOW + 300).as_bytes(), &manifest).is_ok());
    assert_eq!(
        verify_derivation(make(NOW + 301).as_bytes(), &manifest).map(|_| ()),
        Err(Error::NotYetValid)
    );
}

#[test]
fn derivation_signed_by_creator_is_wrong_signer() {
    let manifest = verified_simple_manifest();
    let bytes = simple_derivation(manifest.id())
        .sign(&key("creator"))
        .unwrap();
    assert_eq!(
        verify_derivation(bytes.as_bytes(), &manifest).map(|_| ()),
        Err(Error::WrongSigner)
    );
}

// Downloads.

#[test]
fn download_through_manifest_entry() {
    let manifest = verified_simple_manifest();
    let entry = &manifest.contents().objects()[0];
    let mut verifier = ObjectVerifier::for_entry(entry);
    for piece in photo().chunks(77) {
        verifier.update(piece).unwrap();
    }
    assert_eq!(verifier.finish(), Ok(()));
    let mut tampered = photo();
    tampered[500] ^= 0x20;
    assert_eq!(
        ws_protocol::verify_object(&entry.id(), entry.size(), &tampered),
        Err(Error::HashMismatch)
    );
}

// Small API items.

#[test]
fn identifiers_and_debug_output() {
    let key = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &[9; 32]);
    assert_eq!(
        ProviderId::of(key.verifying_key()).as_bytes(),
        KeyId::of(key.verifying_key()).as_bytes()
    );
    assert_eq!(AccountId::from_bytes([1; 16]).as_bytes(), &[1; 16]);
    assert_eq!(GrantId::from_bytes([2; 16]).as_bytes(), &[2; 16]);
    let signed = simple_manifest(now()).sign(&key_creator()).unwrap();
    assert!(format!("{signed:?}").starts_with("Signed"));
    let verified = verify_manifest(signed.as_bytes()).unwrap();
    assert!(format!("{verified:?}").contains("Manifest"));
    assert_eq!(Error::BadSignature.code(), "bad_signature");
    assert_eq!(Error::BadSignature.to_string(), "bad signature");
}

fn key_creator() -> SigningKey {
    key("creator")
}

#[test]
fn context_strings_are_distinct_and_named() {
    let contexts = [
        StructureType::MediaManifest.context(),
        StructureType::UploadGrant.context(),
        StructureType::Derivation.context(),
    ];
    assert_eq!(
        contexts[0].as_bytes(),
        b"whitespace/storage/v1/media-manifest"
    );
    assert_eq!(
        contexts[1].as_bytes(),
        b"whitespace/storage/v1/upload-grant"
    );
    assert_eq!(contexts[2].as_bytes(), b"whitespace/storage/v1/derivation");
    assert_ne!(contexts[0], contexts[1]);
    assert_ne!(contexts[1], contexts[2]);
    assert_ne!(contexts[0], contexts[2]);
}
