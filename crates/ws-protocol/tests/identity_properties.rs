//! Property tests for the identity formats: round trips, tamper detection,
//! panic-free parsing, truncation and the canonical query.

mod support;

use std::sync::OnceLock;

use proptest::prelude::*;
use proptest::sample::Index;
use support::*;
use ws_crypto::{ContentHash, DecapsulationKey, KemAlgorithm, SigningKey};
use ws_protocol::{
    AccountId, Error, Extension, KeyId, StructureType, UnixTime,
    backup::SignedBackupIndex,
    identity::{
        AccountDeletion, Audience, CanonicalQuery, DeviceCertificate, DeviceRevocation,
        DeviceState, HttpRequest, KeyShare, RequestNonce, RequestSignature, RootKeyChange,
        RootKeyChangeFields, SignOut, SignedAccountDeletion, SignedBackupKey,
        SignedDeviceCertificate, SignedDeviceRevocation, SignedMlsKeyCertificate,
        SignedReceivingKey, SignedRootKeyChange, SignedSignOut,
    },
    post::KeyStatus,
};

// Signing is the slow part, ML-DSA-87 most of all, so properties that sign
// run fewer cases.
const SIGNING_CASES: u32 = 24;

fn cached(name: &'static str) -> &'static SigningKey {
    static KEYS: OnceLock<Vec<(&'static str, SigningKey)>> = OnceLock::new();
    let keys = KEYS.get_or_init(|| {
        ["root", "other-root", "device", "other-device", "hub"]
            .into_iter()
            .map(|n| (n, identity_key(n)))
            .collect()
    });
    &keys.iter().find(|(n, _)| *n == name).expect("cached key").1
}

fn hub() -> Audience {
    Audience::of(cached("hub").verifying_key())
}

fn extensions() -> impl Strategy<Value = Vec<Extension>> {
    prop::collection::btree_map(0u16..200, prop::collection::vec(any::<u8>(), 0..16), 0..3)
        .prop_map(|map| {
            map.into_iter()
                .map(|(k, v)| Extension::new(2 * k + 1, &v).unwrap())
                .collect()
        })
}

fn time() -> impl Strategy<Value = UnixTime> {
    (0..=NOW + 300).prop_map(UnixTime::from_secs)
}

fn certificate() -> impl Strategy<Value = DeviceCertificate> {
    (any::<[u8; 16]>(), time(), extensions()).prop_map(|(account, issued, ext)| {
        DeviceCertificate::new(
            AccountId::from_bytes(account),
            cached("device").verifying_key(),
            issued,
        )
        .unwrap()
        .with_extensions(ext)
        .unwrap()
    })
}

fn revocation() -> impl Strategy<Value = DeviceRevocation> {
    (any::<[u8; 16]>(), any::<[u8; 32]>(), time(), extensions()).prop_map(
        |(account, key, signed, ext)| {
            DeviceRevocation::new(
                AccountId::from_bytes(account),
                KeyId::from_bytes(key),
                signed,
            )
            .with_extensions(ext)
            .unwrap()
        },
    )
}

fn sign_out() -> impl Strategy<Value = SignOut> {
    (any::<[u8; 16]>(), time(), extensions()).prop_map(|(account, signed, ext)| {
        SignOut::new(AccountId::from_bytes(account), signed)
            .with_extensions(ext)
            .unwrap()
    })
}

/// The audience every generated account deletion names.
fn audience() -> Audience {
    Audience::of(cached("hub").verifying_key())
}

/// An account deletion that is still valid at `now()`: its time lies within
/// the clock skew on either side.
fn account_deletion() -> impl Strategy<Value = AccountDeletion> {
    (any::<[u8; 16]>(), NOW - 300..=NOW + 300, extensions()).prop_map(|(account, signed, ext)| {
        AccountDeletion::new(
            AccountId::from_bytes(account),
            audience(),
            UnixTime::from_secs(signed),
        )
        .with_extensions(ext)
        .unwrap()
    })
}

/// What a root key change states, with its devices in the order of a
/// payload.
fn root_key_change() -> impl Strategy<Value = RootKeyChangeFields> {
    let state = any::<bool>().prop_map(|on| {
        if on {
            DeviceState::GoesOn
        } else {
            DeviceState::Ended
        }
    });
    let devices = prop::collection::btree_map(any::<[u8; 32]>(), state, 0..6);
    let previous = any::<Option<[u8; 32]>>();
    (any::<[u8; 16]>(), previous, time(), devices, extensions()).prop_map(
        |(account, previous, signed_at, mut devices, extensions)| {
            devices.insert([0x77; 32], DeviceState::GoesOn);
            RootKeyChangeFields {
                account: AccountId::from_bytes(account),
                audience: audience(),
                previous_change: previous.map(|hash| ContentHash::from_bytes(&hash).unwrap()),
                signed_at,
                devices: devices
                    .into_iter()
                    .map(|(id, s)| (KeyId::from_bytes(id), s))
                    .collect(),
                extensions,
            }
        },
    )
}

fn flip_bit(bytes: &mut [u8], index: Index, bit: u8) {
    let i = index.index(bytes.len());
    bytes[i] ^= 1 << bit;
}

/// Opens `bytes` as every identity structure with every plausible key.
fn opens_as_anything(bytes: &[u8], account: &AccountId) -> bool {
    let root = cached("root").verifying_key();
    let device = cached("device").verifying_key();
    let cert =
        SignedDeviceCertificate::from_bytes(bytes).and_then(|s| s.verify(root, account, now()));
    let mls_cert = SignedMlsKeyCertificate::from_bytes(bytes)
        .and_then(|s| s.verify(device, account, KeyStatus::Active, now()));
    let rev =
        SignedDeviceRevocation::from_bytes(bytes).and_then(|s| s.verify(root, account, now()));
    let out = SignedSignOut::from_bytes(bytes).and_then(|s| s.verify(device, account, now()));
    let deletion = SignedAccountDeletion::from_bytes(bytes)
        .and_then(|s| s.verify(root, account, &audience(), now()));
    let receiving = SignedReceivingKey::from_bytes(bytes)
        .and_then(|s| s.verify(device, account, KeyStatus::Active, now()));
    let backup =
        SignedBackupKey::from_bytes(bytes).and_then(|s| s.verify(root, account, None, now()));
    receiving.is_ok()
        || backup.is_ok()
        || cert.is_ok()
        || mls_cert.is_ok()
        || rev.is_ok()
        || out.is_ok()
        || deletion.is_ok()
}

/// A query string built from characters that need every decoding rule.
fn raw_query() -> impl Strategy<Value = String> {
    "[a-c=&+%0-9A-F]{0,40}"
}

/// Name and value pairs with names drawn from a small set, so that names
/// repeat.
fn pairs() -> impl Strategy<Value = Vec<(String, String)>> {
    prop::collection::vec(("[abc]{0,2}", "[ -~]{0,6}"), 0..8)
}

/// Encodes a pair list as a query string. Each byte is written plain or
/// escaped as chosen by `escape`, a space as `+` or `%20`.
fn encode(pairs: &[(String, String)], escape: &[bool]) -> String {
    let mut flags = escape.iter().copied().cycle();
    let mut part = |text: &str| {
        let mut out = String::new();
        for b in text.bytes() {
            let plain_ok = b.is_ascii_alphanumeric() || b"-._~".contains(&b);
            let force = flags.next().unwrap_or(false);
            if b == b' ' && !force {
                out.push('+');
            } else if plain_ok && !force {
                out.push(char::from(b));
            } else if force && b.is_ascii_lowercase() {
                out.push_str(&format!("%{b:02x}"));
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        out
    };
    pairs
        .iter()
        .map(|(n, v)| format!("{}={}", part(n), part(v)))
        .collect::<Vec<_>>()
        .join("&")
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(SIGNING_CASES))]

    #[test]
    fn certificate_round_trips_and_resists_bit_flips(
        c in certificate(), index in any::<Index>(), bit in 0u8..8,
    ) {
        let signed = c.sign(cached("root")).unwrap();
        let verified = signed.verify(cached("root").verifying_key(), &c.account(), now()).unwrap();
        prop_assert_eq!(verified.contents(), &c);
        let mut bytes = signed.as_bytes().to_vec();
        flip_bit(&mut bytes, index, bit);
        prop_assert!(!opens_as_anything(&bytes, &c.account()));
    }

    #[test]
    fn revocation_round_trips_and_resists_bit_flips(
        r in revocation(), index in any::<Index>(), bit in 0u8..8,
    ) {
        let signed = r.sign(cached("root")).unwrap();
        let verified = signed.verify(cached("root").verifying_key(), &r.account(), now()).unwrap();
        prop_assert_eq!(verified.contents(), &r);
        let mut bytes = signed.as_bytes().to_vec();
        flip_bit(&mut bytes, index, bit);
        prop_assert!(!opens_as_anything(&bytes, &r.account()));
    }

    #[test]
    fn sign_out_round_trips_and_resists_bit_flips(
        s in sign_out(), index in any::<Index>(), bit in 0u8..8,
    ) {
        let signed = s.sign(cached("device")).unwrap();
        let verified = signed.verify(cached("device").verifying_key(), &s.account(), now()).unwrap();
        prop_assert_eq!(verified.contents(), &s);
        let mut bytes = signed.as_bytes().to_vec();
        flip_bit(&mut bytes, index, bit);
        prop_assert!(!opens_as_anything(&bytes, &s.account()));
    }

    #[test]
    fn account_deletion_round_trips_and_resists_bit_flips(
        d in account_deletion(), index in any::<Index>(), bit in 0u8..8,
    ) {
        let signed = d.sign(cached("root")).unwrap();
        let verified = signed
            .verify(cached("root").verifying_key(), &d.account(), &audience(), now())
            .unwrap();
        prop_assert_eq!(verified.contents(), &d);
        let mut bytes = signed.as_bytes().to_vec();
        flip_bit(&mut bytes, index, bit);
        prop_assert!(!opens_as_anything(&bytes, &d.account()));
    }

    /// The old root key signs the changed payloads again, so only the
    /// parser and the new root key's acceptance stand against them.
    #[test]
    fn root_key_change_round_trips_and_its_payload_resists_the_old_root_key(
        fields in root_key_change(), index in any::<Index>(), bit in 0u8..8,
    ) {
        let old = cached("root");
        let verify = |signed: &SignedRootKeyChange| {
            signed.verify(old.verifying_key(), &fields.account, &audience(), now())
        };
        let signed = RootKeyChange::sign(fields.clone(), old, cached("other-root")).unwrap();
        let verified = verify(&signed).unwrap();
        prop_assert_eq!(verified.contents().fields(), &fields);
        let payload = verified.contents().to_payload_bytes().unwrap();
        let again = |payload: Vec<u8>| {
            let bytes = EnvelopeSpec::new(StructureType::RootKeyChange, payload, old).build();
            SignedRootKeyChange::from_bytes(&bytes).and_then(|s| verify(&s)).map(|_| ())
        };
        prop_assert_eq!(again(payload.clone()), Ok(()));
        prop_assert_eq!(again([&payload[..], &[0]].concat()), Err(Error::Malformed));
        let cut = payload[..index.index(payload.len()).max(1)].to_vec();
        prop_assert_eq!(again(cut), Err(Error::Malformed));
        let mut flipped = payload;
        flip_bit(&mut flipped, index, bit);
        prop_assert!(again(flipped).is_err());
    }

    #[test]
    fn truncated_payloads_are_malformed(c in certificate(), cut in any::<Index>()) {
        let payload = c.to_payload_bytes().unwrap();
        let len = cut.index(payload.len());
        let root = cached("root");
        let bytes = EnvelopeSpec::new(
            StructureType::DeviceCertificate,
            payload[..len.max(1)].to_vec(),
            root,
        )
        .build();
        let result = SignedDeviceCertificate::from_bytes(&bytes)
            .and_then(|s| s.verify(root.verifying_key(), &c.account(), now()));
        prop_assert_eq!(result.map(|_| ()), Err(Error::Malformed));
    }

    #[test]
    fn signed_payloads_of_random_bytes_never_panic(
        payload in prop::collection::vec(any::<u8>(), 1..2700),
        structure in prop::sample::select(vec![
            StructureType::DeviceCertificate,
            StructureType::DeviceRevocation,
            StructureType::SignOut,
            StructureType::AccountDeletion,
            StructureType::MlsKeyCertificate,
            StructureType::ReceivingKey,
            StructureType::BackupKey,
            StructureType::BackupIndex,
        ]),
    ) {
        let key = match structure {
            StructureType::SignOut
            | StructureType::MlsKeyCertificate
            | StructureType::ReceivingKey
            | StructureType::BackupIndex => cached("device"),
            _ => cached("root"),
        };
        let bytes = EnvelopeSpec::new(structure, payload.clone(), key).build();
        let account = AccountId::from_bytes([0; 16]);
        // Anything that verifies encodes back to the same payload.
        match structure {
            StructureType::DeviceCertificate => {
                if let Ok(v) = SignedDeviceCertificate::from_bytes(&bytes)
                    .and_then(|s| s.verify(key.verifying_key(), &account, now()))
                {
                    prop_assert_eq!(v.contents().to_payload_bytes().unwrap(), payload);
                }
            }
            StructureType::DeviceRevocation => {
                if let Ok(v) = SignedDeviceRevocation::from_bytes(&bytes)
                    .and_then(|s| s.verify(key.verifying_key(), &account, now()))
                {
                    prop_assert_eq!(v.contents().to_payload_bytes().unwrap(), payload);
                }
            }
            StructureType::AccountDeletion => {
                if let Ok(v) = SignedAccountDeletion::from_bytes(&bytes)
                    .and_then(|s| s.verify(key.verifying_key(), &account, &audience(), now()))
                {
                    prop_assert_eq!(v.contents().to_payload_bytes().unwrap(), payload);
                }
            }
            StructureType::MlsKeyCertificate => {
                if let Ok(v) = SignedMlsKeyCertificate::from_bytes(&bytes)
                    .and_then(|s| s.verify(key.verifying_key(), &account, KeyStatus::Active, now()))
                {
                    prop_assert_eq!(v.contents().to_payload_bytes().unwrap(), payload);
                }
            }
            StructureType::ReceivingKey => {
                if let Ok(v) = SignedReceivingKey::from_bytes(&bytes)
                    .and_then(|s| s.verify(key.verifying_key(), &account, KeyStatus::Active, now()))
                {
                    prop_assert_eq!(v.contents().to_payload_bytes().unwrap(), payload);
                }
            }
            StructureType::BackupKey => {
                if let Ok(v) = SignedBackupKey::from_bytes(&bytes)
                    .and_then(|s| s.verify(key.verifying_key(), &account, None, now()))
                {
                    prop_assert_eq!(v.contents().to_payload_bytes().unwrap(), payload);
                }
            }
            StructureType::BackupIndex => {
                // It drops the extensions it reads, so it may encode to less.
                let _ = SignedBackupIndex::from_bytes(&bytes)
                    .and_then(|s| s.verify(key.verifying_key(), &account, now()));
            }
            _ => {
                if let Ok(v) = SignedSignOut::from_bytes(&bytes)
                    .and_then(|s| s.verify(key.verifying_key(), &account, now()))
                {
                    prop_assert_eq!(v.contents().to_payload_bytes().unwrap(), payload);
                }
            }
        }
    }

    #[test]
    fn request_round_trips_and_resists_block_bit_flips(
        method in "[A-Z]{1,16}",
        path in "/[!-~&&[^?#]]{0,40}",
        query in raw_query().prop_filter("valid", |q| CanonicalQuery::parse(q).is_ok()),
        body in prop::collection::vec(any::<u8>(), 0..64),
        t in 0..u64::MAX,
        index in any::<Index>(),
        bit in 0u8..8,
    ) {
        let device = cached("device");
        let request = HttpRequest::new(&method, &path, &query, &body);
        let time = UnixTime::from_secs(t);
        let signature = RequestSignature::sign(device, account(), &hub(), &request, time).unwrap();
        let header = signature.to_header_value();
        let verified = RequestSignature::from_header(&header)
            .unwrap()
            .verify(device.verifying_key(), &account(), &hub(), &request, time)
            .unwrap();
        prop_assert_eq!(verified.time(), time);
        let mut block = signature.as_bytes().to_vec();
        flip_bit(&mut block, index, bit);
        let tampered = base64url(&block);
        let result = RequestSignature::from_header(&tampered)
            .and_then(|s| s.verify(device.verifying_key(), &account(), &hub(), &request, time));
        prop_assert!(result.is_err());
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn a_key_share_resists_bit_flips(index in any::<Index>(), bit in 0u8..8) {
        static SHARE: OnceLock<(DecapsulationKey, KeyShare)> = OnceLock::new();
        let voice_key = cached("other-device");
        let (recipient, share) = SHARE.get_or_init(|| {
            let recipient = DecapsulationKey::from_random_seed(KemAlgorithm::MlKem1024, &[7; 64]);
            let share = KeyShare::seal(account(), voice_key, recipient.encapsulation_key());
            (recipient, share.unwrap())
        });
        let mut bytes = share.as_bytes().to_vec();
        flip_bit(&mut bytes, index, bit);
        let opened = KeyShare::from_bytes(&bytes)
            .and_then(|s| s.open(&account(), voice_key.verifying_key(), recipient));
        prop_assert!(opened.is_err());
    }

    #[test]
    fn identity_envelopes_of_random_bytes_never_panic(
        bytes in prop::collection::vec(any::<u8>(), 0..6000),
    ) {
        let account = AccountId::from_bytes([0; 16]);
        let _ = opens_as_anything(&bytes, &account);
    }

    #[test]
    fn header_values_never_panic(value in "[A-Za-z0-9_=+/ -]{0,200}") {
        let device = cached("device");
        let request = HttpRequest::new("GET", "/", "", b"");
        let _ = RequestSignature::from_header(&value)
            .and_then(|s| s.verify(device.verifying_key(), &account(), &hub(), &request, now()));
    }

    #[test]
    fn header_blocks_of_random_bytes_never_panic(
        mut block in prop::collection::vec(any::<u8>(), 0..3500),
        tag in prop::sample::select(vec![0x32u8, 0x42, 0x31, 0x00]),
    ) {
        if block.len() > 73 {
            block[0] = 1;
            block[73] = tag;
        }
        let device = cached("device");
        let request = HttpRequest::new("GET", "/", "", b"");
        let _ = RequestSignature::from_header(&base64url(&block))
            .and_then(|s| s.verify(device.verifying_key(), &account(), &hub(), &request, now()));
    }

    #[test]
    fn query_parsing_never_panics(raw in "\\PC{0,60}") {
        let _ = CanonicalQuery::parse(&raw);
    }

    #[test]
    fn query_parsing_of_form_characters_never_panics(raw in raw_query()) {
        if let Ok(q) = CanonicalQuery::parse(&raw) {
            prop_assert!(q.pairs().windows(2).all(|w| w[0].0 <= w[1].0));
        }
    }

    #[test]
    fn query_encoding_does_not_matter(
        pairs in pairs(),
        escape_a in prop::collection::vec(any::<bool>(), 1..16),
        escape_b in prop::collection::vec(any::<bool>(), 1..16),
    ) {
        let a = CanonicalQuery::parse(&encode(&pairs, &escape_a)).unwrap();
        let b = CanonicalQuery::parse(&encode(&pairs, &escape_b)).unwrap();
        prop_assert_eq!(&a, &b);
        // The canonical pairs are the input pairs, ordered by name, with
        // repeated names in input order.
        let mut expected: Vec<(Vec<u8>, Vec<u8>)> = pairs
            .iter()
            .map(|(n, v)| (n.as_bytes().to_vec(), v.as_bytes().to_vec()))
            .collect();
        expected.sort_by(|x, y| x.0.cmp(&y.0));
        prop_assert_eq!(a.pairs(), expected.as_slice());
    }

    #[test]
    fn order_of_different_names_does_not_matter_but_order_within_a_name_does(
        pairs in pairs(),
        seed in any::<u64>(),
    ) {
        let original = CanonicalQuery::parse(&encode(&pairs, &[false])).unwrap();
        // Shuffle, then restore the relative order of each name's values.
        let mut shuffled = pairs.clone();
        let mut state = seed | 1;
        for i in (1..shuffled.len()).rev() {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            shuffled.swap(i, (state % (i as u64 + 1)) as usize);
        }
        let mut by_name: std::collections::BTreeMap<String, Vec<String>> = Default::default();
        for (n, v) in &pairs {
            by_name.entry(n.clone()).or_default().push(v.clone());
        }
        for (n, v) in shuffled.iter_mut() {
            *v = by_name.get_mut(n).unwrap().remove(0);
        }
        let reordered = CanonicalQuery::parse(&encode(&shuffled, &[false])).unwrap();
        prop_assert_eq!(&original, &reordered);
        // Swapping two different values of one name changes the result.
        let name_with_two = pairs.iter().enumerate().find_map(|(i, (n, v))| {
            pairs[i + 1..]
                .iter()
                .position(|(m, w)| m == n && w != v)
                .map(|j| (i, i + 1 + j))
        });
        if let Some((i, j)) = name_with_two {
            let mut swapped = pairs.clone();
            let (vi, vj) = (swapped[i].1.clone(), swapped[j].1.clone());
            swapped[i].1 = vj;
            swapped[j].1 = vi;
            let changed = CanonicalQuery::parse(&encode(&swapped, &[false])).unwrap();
            prop_assert_ne!(&original, &changed);
        }
    }

    #[test]
    fn nonces_from_bytes_round_trip(bytes in any::<[u8; 16]>()) {
        let nonce = RequestNonce::from_bytes(bytes);
        prop_assert_eq!(nonce.as_bytes(), &bytes);
    }
}
