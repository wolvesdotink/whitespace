//! Property tests: round trips, tamper detection, panic-free parsing, type
//! separation and expiry boundaries.

mod support;

use std::sync::OnceLock;

use proptest::prelude::*;
use proptest::sample::Index;
use support::*;
use ws_crypto::SigningKey;
use ws_protocol::{
    AccountId, ContentId, Derivation, Error, Extension, GrantId, KeyId, Lease, Manifest, MediaType,
    ObjectEntry, ObjectRole, ObjectVerifier, ProviderId, SignedConnectionStatement,
    SignedDelistPage, SignedDerivation, SignedGrant, SignedLease, SignedManifest, StructureType,
    UnixTime, UploadGrant, UploadGrantFields,
    limits::{
        MAX_CLOCK_SKEW_SECS, MAX_GRANT_LIFETIME_SECS, MAX_LEASE_DELIVERY_SECS,
        MAX_MANIFEST_LIFETIME_SECS, MAX_OBJECT_SIZE,
    },
};

// Signing is the slow part, so properties that sign run fewer cases.
const SIGNING_CASES: u32 = 48;

fn cached(name: &'static str) -> &'static SigningKey {
    static KEYS: OnceLock<Vec<(&'static str, SigningKey)>> = OnceLock::new();
    let keys = KEYS.get_or_init(|| {
        ["creator", "hub-grant", "hub-media", "provider"]
            .into_iter()
            .map(|n| (n, key(n)))
            .collect()
    });
    &keys.iter().find(|(n, _)| *n == name).expect("cached key").1
}

fn extensions() -> impl Strategy<Value = Vec<Extension>> {
    prop::collection::btree_map(0u16..200, prop::collection::vec(any::<u8>(), 0..16), 0..3)
        .prop_map(|map| {
            map.into_iter()
                .map(|(k, v)| Extension::new(2 * k + 1, &v).unwrap())
                .collect()
        })
}

fn media_type() -> impl Strategy<Value = MediaType> {
    (1u16..=u16::MAX).prop_map(|code| MediaType::from_code(code).unwrap())
}

fn role(allow_original: bool) -> impl Strategy<Value = ObjectRole> {
    (1u8..=u8::MAX)
        .prop_filter("no original", move |code| allow_original || *code != 1)
        .prop_map(|code| ObjectRole::from_code(code).unwrap())
}

fn entry(allow_original: bool) -> impl Strategy<Value = ObjectEntry> {
    (
        any::<[u8; 32]>(),
        role(allow_original),
        any::<u64>(),
        media_type(),
        prop::collection::btree_set(any::<[u8; 32]>(), 0..=4),
        extensions(),
    )
        .prop_map(|(hash, role, size, media_type, locations, extensions)| {
            let id = ContentId::of(&hash);
            let size = 1 + size % role.max_size();
            let locations = locations.into_iter().map(ProviderId::from_bytes).collect();
            ObjectEntry::new(id, size, media_type, role, locations)
                .unwrap()
                .with_extensions(extensions)
                .unwrap()
        })
}

fn unique(entries: Vec<ObjectEntry>) -> Vec<ObjectEntry> {
    let mut seen = std::collections::BTreeSet::new();
    entries
        .into_iter()
        .filter(|e| seen.insert(e.id()))
        .collect()
}

/// A manifest, half of them stories. Verify it at its created at, where
/// it has neither a future creation time nor an expiry in the past.
fn manifest() -> impl Strategy<Value = Manifest> {
    (
        any::<[u8; 16]>(),
        0..=NOW + 300,
        prop::option::of(1..=MAX_MANIFEST_LIFETIME_SECS),
        prop::collection::vec(entry(true), 1..8),
        extensions(),
    )
        .prop_map(|(account, created, lifetime, objects, extensions)| {
            let manifest = Manifest::new(
                AccountId::from_bytes(account),
                UnixTime::from_secs(created),
                unique(objects),
            )
            .unwrap()
            .with_extensions(extensions)
            .unwrap();
            match lifetime {
                Some(l) => manifest
                    .with_expiry(UnixTime::from_secs(created + l))
                    .unwrap(),
                None => manifest,
            }
        })
}

/// A lease for the provider "provider", verifiable at its issued at.
fn lease() -> impl Strategy<Value = Lease> {
    (
        any::<[u8; 16]>(),
        any::<[u8; 8]>(),
        0..u64::MAX / 2,
        prop::option::of(1..u64::MAX / 2),
        prop::collection::btree_set(any::<[u8; 8]>(), 1..40),
        extensions(),
    )
        .prop_map(
            |(account, reference, issued, lifetime, objects, extensions)| {
                let retain = lifetime.map_or(UnixTime::NEVER, |l| UnixTime::from_secs(issued + l));
                Lease::new(
                    AccountId::from_bytes(account),
                    provider_id("provider"),
                    ContentId::of(&reference),
                    UnixTime::from_secs(issued),
                    retain,
                    objects.iter().map(|o| ContentId::of(o)).collect(),
                )
                .unwrap()
                .with_extensions(extensions)
                .unwrap()
            },
        )
}

fn grant() -> impl Strategy<Value = UploadGrant> {
    (
        any::<[u8; 16]>(),
        any::<[u8; 16]>(),
        any::<[u8; 32]>(),
        any::<[u8; 32]>(),
        1..=MAX_OBJECT_SIZE,
        prop::sample::select(vec![
            MediaType::Jpeg,
            MediaType::Avif,
            MediaType::Mp4,
            MediaType::HlsPlaylist,
        ]),
        0..u64::MAX - MAX_GRANT_LIFETIME_SECS,
        1..=MAX_GRANT_LIFETIME_SECS,
        extensions(),
    )
        .prop_map(
            |(id, account, device, hash, size, media_type, issued, lifetime, extensions)| {
                UploadGrant::new(UploadGrantFields {
                    id: GrantId::from_bytes(id),
                    account: AccountId::from_bytes(account),
                    device_key: KeyId::from_bytes(device),
                    provider: provider_id("provider"),
                    object: ContentId::of(&hash),
                    size,
                    media_type,
                    issued_at: UnixTime::from_secs(issued),
                    expires_at: UnixTime::from_secs(issued + lifetime),
                })
                .unwrap()
                .with_extensions(extensions)
                .unwrap()
            },
        )
}

fn derivation() -> impl Strategy<Value = Derivation> {
    (
        any::<[u8; 8]>(),
        any::<[u8; 8]>(),
        0..=NOW + 300,
        prop::collection::vec(entry(false), 1..8),
    )
        .prop_map(|(m, s, created, objects)| {
            Derivation::new(
                ContentId::of(&m),
                ContentId::of(&s),
                UnixTime::from_secs(created),
                unique(objects),
            )
            .unwrap()
        })
}

fn flip_bit(bytes: &mut [u8], index: Index, bit: u8) {
    let i = index.index(bytes.len());
    bytes[i] ^= 1 << bit;
}

/// The structures a single envelope can be opened as, run all at once.
/// Returns whether any of them succeeded.
fn opens_as_anything(bytes: &[u8]) -> bool {
    opens_as_anything_at(bytes, now())
}

fn opens_as_anything_at(bytes: &[u8], at: UnixTime) -> bool {
    let creator = cached("creator").verifying_key();
    let hub_grant = cached("hub-grant").verifying_key();
    let hub_media = cached("hub-media").verifying_key();
    let manifest = SignedManifest::from_bytes(bytes).and_then(|s| s.verify(creator, at));
    let retained = SignedManifest::from_bytes(bytes).and_then(|s| s.verify_retained(creator, at));
    let grant = SignedGrant::from_bytes(bytes)
        .and_then(|s| s.verify(hub_grant, &provider_id("provider"), at));
    let lease = SignedLease::from_bytes(bytes)
        .and_then(|s| s.verify(hub_grant, &provider_id("provider"), at));
    // A page answers the cursor in its own payload, if the bytes reach it.
    let after = bytes
        .get(42 + 33..42 + 41)
        .map_or(0, |b| u64::from_be_bytes(b.try_into().unwrap()));
    let page = SignedDelistPage::from_bytes(bytes)
        .and_then(|s| s.verify(hub_grant, &provider_id("provider"), after, at));
    let derivation_ok = manifest.as_ref().ok().is_some_and(|m| {
        SignedDerivation::from_bytes(bytes)
            .and_then(|s| s.verify(hub_media, m, at))
            .is_ok()
    });
    manifest.is_ok()
        || retained.is_ok()
        || grant.is_ok()
        || lease.is_ok()
        || page.is_ok()
        || derivation_ok
}

/// A change to a byte string: flip a bit, cut it short, insert a byte, or
/// overwrite a byte.
#[derive(Debug, Clone)]
enum Mutation {
    Flip(Index, u8),
    Truncate(Index),
    Insert(Index, u8),
    Set(Index, u8),
}

fn mutation() -> impl Strategy<Value = Mutation> {
    prop_oneof![
        (any::<Index>(), 0u8..8).prop_map(|(i, b)| Mutation::Flip(i, b)),
        any::<Index>().prop_map(Mutation::Truncate),
        (any::<Index>(), any::<u8>()).prop_map(|(i, v)| Mutation::Insert(i, v)),
        (any::<Index>(), any::<u8>()).prop_map(|(i, v)| Mutation::Set(i, v)),
    ]
}

fn mutate(bytes: &mut Vec<u8>, mutations: &[Mutation]) {
    for m in mutations {
        match *m {
            Mutation::Flip(i, bit) if !bytes.is_empty() => flip_bit(bytes, i, bit),
            Mutation::Truncate(i) => bytes.truncate(i.index(bytes.len() + 1)),
            Mutation::Insert(i, v) => bytes.insert(i.index(bytes.len() + 1), v),
            Mutation::Set(i, v) if !bytes.is_empty() => {
                let at = i.index(bytes.len());
                bytes[at] = v;
            }
            _ => {}
        }
    }
}

fn signed_envelope(structure: StructureType, payload: Vec<u8>, key: &SigningKey) -> Vec<u8> {
    EnvelopeSpec::new(structure, payload, key).build()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    // Validly signed but mutated payloads reach the payload parser. It never
    // panics, and whatever it accepts re-encodes to exactly the same bytes:
    // each value has one encoding.
    #[test]
    fn mutated_manifest_payloads(m in manifest(), mutations in prop::collection::vec(mutation(), 1..4)) {
        let creator = cached("creator");
        let mut payload = m.to_payload_bytes().unwrap();
        mutate(&mut payload, &mutations);
        if !payload.is_empty() {
            // The retained check skips expiry, so every payload that parses
            // reaches the comparison.
            let bytes = signed_envelope(StructureType::MediaManifest, payload.clone(), creator);
            let result = SignedManifest::from_bytes(&bytes)
                .and_then(|s| s.verify_retained(creator.verifying_key(), now()));
            if let Ok(verified) = result {
                prop_assert_eq!(verified.contents().to_payload_bytes().unwrap(), payload);
            }
        }
    }

    #[test]
    fn mutated_lease_payloads(l in lease(), mutations in prop::collection::vec(mutation(), 1..4)) {
        let hub = cached("hub-grant");
        let mut payload = l.to_payload_bytes().unwrap();
        mutate(&mut payload, &mutations);
        if !payload.is_empty() {
            let bytes = signed_envelope(StructureType::Lease, payload.clone(), hub);
            let result = SignedLease::from_bytes(&bytes)
                .and_then(|s| s.verify(hub.verifying_key(), &provider_id("provider"), l.issued_at()));
            if let Ok(verified) = result {
                prop_assert_eq!(verified.contents().to_payload_bytes().unwrap(), payload);
            }
        }
    }

    #[test]
    fn mutated_grant_payloads(g in grant(), mutations in prop::collection::vec(mutation(), 1..4)) {
        let hub = cached("hub-grant");
        let mut payload = g.to_payload_bytes().unwrap();
        mutate(&mut payload, &mutations);
        if !payload.is_empty() {
            let bytes = signed_envelope(StructureType::UploadGrant, payload.clone(), hub);
            let result = SignedGrant::from_bytes(&bytes)
                .and_then(|s| s.verify(hub.verifying_key(), &provider_id("provider"), g.fields().issued_at));
            if let Ok(verified) = result {
                prop_assert_eq!(verified.contents().to_payload_bytes().unwrap(), payload);
            }
        }
    }

    #[test]
    fn mutated_derivation_payloads(d in derivation(), mutations in prop::collection::vec(mutation(), 1..4)) {
        let creator = cached("creator");
        let hub = cached("hub-media");
        let source = ObjectEntry::new(d.source(), 10, MediaType::Png, ObjectRole::Original, vec![]).unwrap();
        let manifest = Manifest::new(account(), now(), vec![source]).unwrap().sign(creator).unwrap();
        let manifest = manifest.verify(creator.verifying_key(), now()).unwrap();
        let d = Derivation::new(manifest.id(), d.source(), d.created_at(), d.objects().to_vec()).unwrap();
        let mut payload = d.to_payload_bytes().unwrap();
        mutate(&mut payload, &mutations);
        if !payload.is_empty() {
            let bytes = signed_envelope(StructureType::Derivation, payload.clone(), hub);
            let result = SignedDerivation::from_bytes(&bytes)
                .and_then(|s| s.verify(hub.verifying_key(), &manifest, now()));
            if let Ok(verified) = result {
                prop_assert_eq!(verified.contents().to_payload_bytes().unwrap(), payload);
            }
        }
    }

    // Arbitrary payload bytes, validly signed, never panic the parsers.
    #[test]
    fn arbitrary_signed_payloads_never_panic(
        structure in prop::sample::select(vec![
            StructureType::MediaManifest,
            StructureType::UploadGrant,
            StructureType::Derivation,
            StructureType::Lease,
            StructureType::ConnectionStatement,
        ]),
        mut payload in prop::collection::vec(any::<u8>(), 1..300),
        version_one in any::<bool>(),
    ) {
        if version_one {
            payload[0] = 1;
        }
        // The payload parser runs after the signature check and before the
        // manifest binding, so any verified manifest will do here.
        static MANIFEST: OnceLock<ws_protocol::VerifiedManifest> = OnceLock::new();
        let manifest = MANIFEST.get_or_init(|| {
            let signed = simple_manifest(now()).sign(cached("creator")).unwrap();
            signed.verify(cached("creator").verifying_key(), now()).unwrap()
        });
        let _ = match structure {
            StructureType::MediaManifest => {
                let bytes = signed_envelope(structure, payload, cached("creator"));
                SignedManifest::from_bytes(&bytes)
                    .and_then(|s| s.verify(cached("creator").verifying_key(), now()))
                    .map(|_| ())
            }
            StructureType::UploadGrant => {
                let bytes = signed_envelope(structure, payload, cached("hub-grant"));
                SignedGrant::from_bytes(&bytes)
                    .and_then(|s| s.verify(cached("hub-grant").verifying_key(), &provider_id("provider"), now()))
                    .map(|_| ())
            }
            StructureType::Lease => {
                let bytes = signed_envelope(structure, payload, cached("hub-grant"));
                SignedLease::from_bytes(&bytes)
                    .and_then(|s| s.verify(cached("hub-grant").verifying_key(), &provider_id("provider"), now()))
                    .map(|_| ())
            }
            StructureType::ConnectionStatement => {
                let bytes = signed_envelope(structure, payload, cached("provider"));
                static HUB_ROOT: OnceLock<KeyId> = OnceLock::new();
                let hub_root = HUB_ROOT.get_or_init(|| KeyId::of(identity_key("hub").verifying_key()));
                SignedConnectionStatement::from_bytes(&bytes)
                    .and_then(|s| s.verify(cached("provider").verifying_key(), &account(), hub_root, now(), None))
                    .map(|_| ())
            }
            _ => {
                let bytes = signed_envelope(structure, payload, cached("hub-media"));
                SignedDerivation::from_bytes(&bytes)
                    .and_then(|s| s.verify(cached("hub-media").verifying_key(), manifest, now()))
                    .map(|_| ())
            }
        };
    }
}

proptest! {

    // Parsing arbitrary bytes as an envelope never panics.
    #[test]
    fn arbitrary_envelopes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..6000)) {
        let _ = SignedManifest::from_bytes(&bytes);
        let _ = SignedGrant::from_bytes(&bytes);
        let _ = SignedDerivation::from_bytes(&bytes);
        let _ = SignedLease::from_bytes(&bytes);
        let _ = SignedDelistPage::from_bytes(&bytes);
    }

    // Arbitrary bytes after a valid header never panic, at any stage.
    #[test]
    fn arbitrary_envelopes_with_valid_header_never_panic(
        structure in 1u8..=5,
        payload in prop::collection::vec(any::<u8>(), 1..400),
        tail in prop::collection::vec(any::<u8>(), 0..64),
        tag in prop::sample::select(vec![0x32u8, 0x42, 0x31, 0x00]),
    ) {
        let mut bytes = b"wssp\x01".to_vec();
        bytes.push(structure);
        bytes.extend_from_slice(KeyId::of(cached("creator").verifying_key()).as_bytes());
        bytes.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        bytes.extend_from_slice(&payload);
        bytes.push(tag);
        bytes.extend_from_slice(&vec![0; if tag == 0x42 { 4627 } else { 3309 }]);
        bytes.extend_from_slice(&tail);
        prop_assert!(!opens_as_anything(&bytes));
    }

    #[test]
    fn content_id_text_never_panics(text in ".{0,80}") {
        let _ = ContentId::from_text(&text);
    }

    #[test]
    fn content_id_bytes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..40)) {
        if let Ok(id) = ContentId::from_bytes(&bytes) {
            prop_assert_eq!(id.to_bytes().to_vec(), bytes);
        }
    }

    // A download verifier accepts exactly the declared bytes, however they
    // are split.
    #[test]
    fn object_verifier_accepts_only_the_object(
        data in prop::collection::vec(any::<u8>(), 1..3000),
        split in any::<Index>(),
        index in any::<Index>(),
        bit in 0u8..8,
    ) {
        let id = ContentId::of(&data);
        let at = split.index(data.len());
        let mut verifier = ObjectVerifier::new(id, data.len() as u64);
        verifier.update(&data[..at]).unwrap();
        verifier.update(&data[at..]).unwrap();
        prop_assert_eq!(verifier.finish(), Ok(()));

        let mut altered = data.clone();
        flip_bit(&mut altered, index, bit);
        prop_assert_eq!(
            ws_protocol::verify_object(&id, data.len() as u64, &altered),
            Err(Error::HashMismatch)
        );
        prop_assert_eq!(
            ws_protocol::verify_object(&id, data.len() as u64, &data[..data.len() - 1]),
            Err(Error::SizeMismatch)
        );
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(SIGNING_CASES))]

    #[test]
    fn manifest_round_trips_and_resists_bit_flips(m in manifest(), index in any::<Index>(), bit in 0u8..8) {
        let creator = cached("creator");
        let signed = m.sign(creator).unwrap();
        let at = m.created_at();
        let verified = SignedManifest::from_bytes(signed.as_bytes()).unwrap().verify(creator.verifying_key(), at).unwrap();
        prop_assert_eq!(verified.contents(), &m);

        let mut altered = signed.as_bytes().to_vec();
        flip_bit(&mut altered, index, bit);
        prop_assert!(!opens_as_anything_at(&altered, at));
    }

    #[test]
    fn lease_round_trips_and_resists_bit_flips(l in lease(), index in any::<Index>(), bit in 0u8..8) {
        let hub = cached("hub-grant");
        let signed = l.sign(hub).unwrap();
        let at = l.issued_at();
        let verified = SignedLease::from_bytes(signed.as_bytes()).unwrap()
            .verify(hub.verifying_key(), &provider_id("provider"), at).unwrap();
        prop_assert_eq!(verified.contents(), &l);

        let mut altered = signed.as_bytes().to_vec();
        flip_bit(&mut altered, index, bit);
        prop_assert!(!opens_as_anything_at(&altered, at));
    }

    #[test]
    fn grant_round_trips_and_resists_bit_flips(g in grant(), index in any::<Index>(), bit in 0u8..8) {
        let hub = cached("hub-grant");
        let signed = g.sign(hub).unwrap();
        let at = g.fields().issued_at;
        let verified = SignedGrant::from_bytes(signed.as_bytes()).unwrap()
            .verify(hub.verifying_key(), &provider_id("provider"), at).unwrap();
        prop_assert_eq!(verified.contents(), &g);

        let mut altered = signed.as_bytes().to_vec();
        flip_bit(&mut altered, index, bit);
        let result = SignedGrant::from_bytes(&altered)
            .and_then(|s| s.verify(hub.verifying_key(), &provider_id("provider"), at));
        prop_assert!(result.is_err());
    }

    #[test]
    fn derivation_round_trips_and_resists_bit_flips(d in derivation(), index in any::<Index>(), bit in 0u8..8) {
        // Bind the derivation to a real manifest whose original is the source.
        let creator = cached("creator");
        let hub = cached("hub-media");
        let source = ObjectEntry::new(d.source(), 10, MediaType::Png, ObjectRole::Original, vec![]).unwrap();
        let manifest = Manifest::new(account(), now(), vec![source]).unwrap().sign(creator).unwrap();
        let manifest = manifest.verify(creator.verifying_key(), now()).unwrap();
        let d = Derivation::new(manifest.id(), d.source(), d.created_at(), d.objects().to_vec()).unwrap();

        let signed = d.sign(hub).unwrap();
        let verified = SignedDerivation::from_bytes(signed.as_bytes()).unwrap()
            .verify(hub.verifying_key(), &manifest, now()).unwrap();
        prop_assert_eq!(verified.contents(), &d);

        let mut altered = signed.as_bytes().to_vec();
        flip_bit(&mut altered, index, bit);
        let result = SignedDerivation::from_bytes(&altered)
            .and_then(|s| s.verify(hub.verifying_key(), &manifest, now()));
        prop_assert!(result.is_err());
    }

    // A structure signed for one purpose never verifies as another, even
    // with the same key and the type byte rewritten to match.
    // A lease and a grant, both signed by the hub grant key, never verify
    // as each other, nor as a manifest.
    #[test]
    fn leases_do_not_cross(l in lease(), g in grant(), rewrite in any::<bool>()) {
        let key = cached("hub-grant");
        let vk = key.verifying_key();
        let mut lease_bytes = l.sign(key).unwrap().as_bytes().to_vec();
        let mut grant_bytes = g.sign(key).unwrap().as_bytes().to_vec();
        if rewrite {
            lease_bytes[5] = StructureType::UploadGrant.code();
            grant_bytes[5] = StructureType::Lease.code();
        }
        let expected = if rewrite { Error::BadSignature } else { Error::WrongStructureType };
        let at = g.fields().issued_at;
        let lease_as_grant = SignedGrant::from_bytes(&lease_bytes)
            .and_then(|s| s.verify(vk, &provider_id("provider"), at));
        prop_assert_eq!(lease_as_grant.map(|_| ()), Err(expected));
        let grant_as_lease = SignedLease::from_bytes(&grant_bytes)
            .and_then(|s| s.verify(vk, &provider_id("provider"), at));
        prop_assert_eq!(grant_as_lease.map(|_| ()), Err(expected));
        let lease_as_manifest = SignedManifest::from_bytes(&lease_bytes)
            .and_then(|s| s.verify_retained(vk, at));
        prop_assert!(lease_as_manifest.is_err());
    }

    #[test]
    fn structures_do_not_cross(m in manifest(), g in grant(), rewrite in any::<bool>()) {
        let key = cached("creator");
        let vk = key.verifying_key();
        let mut manifest_bytes = m.sign(key).unwrap().as_bytes().to_vec();
        let mut grant_bytes = g.sign(key).unwrap().as_bytes().to_vec();
        if rewrite {
            manifest_bytes[5] = StructureType::UploadGrant.code();
            grant_bytes[5] = StructureType::MediaManifest.code();
        }
        let expected = if rewrite { Error::BadSignature } else { Error::WrongStructureType };
        let at = g.fields().issued_at;
        let manifest_as_grant = SignedGrant::from_bytes(&manifest_bytes)
            .and_then(|s| s.verify(vk, &provider_id("provider"), at));
        prop_assert_eq!(manifest_as_grant.map(|_| ()), Err(expected));
        let grant_as_manifest = SignedManifest::from_bytes(&grant_bytes)
            .and_then(|s| s.verify(vk, at));
        prop_assert_eq!(grant_as_manifest.map(|_| ()), Err(expected));
    }

    // The grant is valid exactly while
    // issued_at - skew <= now < expires_at + skew.
    #[test]
    fn grant_expiry_boundaries(
        issued in MAX_CLOCK_SKEW_SECS..u64::MAX / 2,
        lifetime in 1..=MAX_GRANT_LIFETIME_SECS,
        offset in -1000i64..5000,
    ) {
        let hub = cached("hub-grant");
        let mut fields = grant_fields();
        fields.issued_at = UnixTime::from_secs(issued);
        fields.expires_at = UnixTime::from_secs(issued + lifetime);
        let signed = UploadGrant::new(fields).unwrap().sign(hub).unwrap();
        let now = issued.checked_add_signed(offset).unwrap();
        let result = signed
            .verify(hub.verifying_key(), &provider_id("provider"), UnixTime::from_secs(now))
            .map(|_| ());
        let expected = if now + MAX_CLOCK_SKEW_SECS < issued {
            Err(Error::NotYetValid)
        } else if now >= issued + lifetime + MAX_CLOCK_SKEW_SECS {
            Err(Error::Expired)
        } else {
            Ok(())
        };
        prop_assert_eq!(result, expected);
    }

    // A story verifies exactly while
    // created_at - skew <= now < expires_at + skew, and a derivation of it
    // ends at the same time. The retained check ignores the expiry.
    #[test]
    fn story_expiry_boundaries(
        created in MAX_CLOCK_SKEW_SECS..u64::MAX / 2,
        lifetime in 1..=MAX_MANIFEST_LIFETIME_SECS,
        offset in -1000i64..(MAX_MANIFEST_LIFETIME_SECS as i64 + 1000),
    ) {
        let creator = cached("creator");
        let created_at = UnixTime::from_secs(created);
        let story = simple_manifest(created_at)
            .with_expiry(UnixTime::from_secs(created + lifetime))
            .unwrap()
            .sign(creator)
            .unwrap();
        let now = created.checked_add_signed(offset).unwrap();
        let result = story.verify(creator.verifying_key(), UnixTime::from_secs(now)).map(|_| ());
        let expected = if now + MAX_CLOCK_SKEW_SECS < created {
            Err(Error::NotYetValid)
        } else if now >= created + lifetime + MAX_CLOCK_SKEW_SECS {
            Err(Error::Expired)
        } else {
            Ok(())
        };
        prop_assert_eq!(result, expected);
        let retained = story.verify_retained(creator.verifying_key(), UnixTime::from_secs(now)).map(|_| ());
        let retained_expected = if expected == Err(Error::Expired) { Ok(()) } else { expected };
        prop_assert_eq!(retained, retained_expected);

        // The derivation, made at creation and kept with a manifest verified
        // at creation, ends with the story.
        let manifest = story.verify(creator.verifying_key(), created_at).unwrap();
        let hub = cached("hub-media");
        let derivation = simple_derivation(manifest.id());
        let derivation = Derivation::new(
            manifest.id(),
            derivation.source(),
            created_at,
            derivation.objects().to_vec(),
        )
        .unwrap()
        .sign(hub)
        .unwrap();
        let derived = derivation
            .verify(hub.verifying_key(), &manifest, UnixTime::from_secs(now))
            .map(|_| ());
        prop_assert_eq!(derived, expected);
    }

    // A lease is accepted exactly while
    // issued_at - skew <= now < issued_at + delivery + skew and
    // now < retain_until + skew.
    #[test]
    fn lease_timing_boundaries(
        issued in MAX_CLOCK_SKEW_SECS..u64::MAX / 2,
        lifetime in prop::option::of(1..2 * MAX_LEASE_DELIVERY_SECS),
        offset in -1000i64..(3 * MAX_LEASE_DELIVERY_SECS as i64),
    ) {
        let hub = cached("hub-grant");
        let retain = lifetime.map_or(UnixTime::NEVER, |l| UnixTime::from_secs(issued + l));
        let signed = Lease::new(
            account(),
            provider_id("provider"),
            ContentId::of(b"m"),
            UnixTime::from_secs(issued),
            retain,
            vec![ContentId::of(&photo())],
        )
        .unwrap()
        .sign(hub)
        .unwrap();
        let now = issued.checked_add_signed(offset).unwrap();
        let result = signed
            .verify(hub.verifying_key(), &provider_id("provider"), UnixTime::from_secs(now))
            .map(|_| ());
        let ended = lifetime.is_some_and(|l| now >= issued + l + MAX_CLOCK_SKEW_SECS);
        let expected = if now + MAX_CLOCK_SKEW_SECS < issued {
            Err(Error::NotYetValid)
        } else if now >= issued + MAX_LEASE_DELIVERY_SECS + MAX_CLOCK_SKEW_SECS || ended {
            Err(Error::Expired)
        } else {
            Ok(())
        };
        prop_assert_eq!(result, expected);
    }
}
