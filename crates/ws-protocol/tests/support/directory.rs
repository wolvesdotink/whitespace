//! Keys, times and hand-encoded payloads that the directory tests and
//! vectors share. The payload builders follow the layout tables of
//! `docs/protocol/directory.md` and do not use the crate's encoder.

use ws_crypto::{ContentHash, SignatureAlgorithm, SigningKey};
use ws_protocol::{KeyId, StructureType, identity::ROOT_KEY_ACCEPTANCE_CONTEXT};

use super::{DAY, EnvelopeSpec, NOW, TestKey};

/// The freshness bound plus the clock skew.
pub const FRESH: u64 = DAY + 300;
/// When the hub root key signed the certificates of the keyring.
pub const CERT_ISSUED: u64 = NOW - DAY;
/// Their valid until: 90 days later.
pub const CERT_UNTIL: u64 = CERT_ISSUED + 90 * DAY;
/// When the retired directory key was retired.
pub const RETIRED_AT: u64 = NOW - 3600;
/// When the revoked keys were revoked.
pub const REVOKED_AT: u64 = NOW - 7200;
/// When the hub recorded the device certificates.
pub const CERTIFIED_AT: u64 = NOW - 10 * DAY;
/// When the hub recorded the revocations, R.
pub const R: u64 = NOW - 3000;
/// The answered at of the answers that do not change it.
pub const ANSWERED: u64 = NOW - 60;
/// When the two retired media keys were retired.
pub const MEDIA_RETIRED_AT: u64 = NOW - 70 * DAY;
/// When the first certificates of the two retired media keys end.
pub const MEDIA_FIRST_UNTIL: u64 = NOW + 10 * DAY;
/// When the hub root key certified the newest directory key.
pub const NEW_ISSUED: u64 = NOW - 1000;

/// Every key the directory tests and vectors use. Separate from the other
/// key lists, so the other vector files stay as they are.
pub const DIRECTORY_KEYS: [TestKey; 26] = [
    k("hub-root", SignatureAlgorithm::MlDsa87, 0x71),
    k("other-hub-root", SignatureAlgorithm::MlDsa87, 0x72),
    k("hub-directory", SignatureAlgorithm::MlDsa65, 0x73),
    k("hub-directory-retired", SignatureAlgorithm::MlDsa65, 0x74),
    k("hub-directory-revoked", SignatureAlgorithm::MlDsa65, 0x75),
    k("hub-directory-expired", SignatureAlgorithm::MlDsa65, 0x76),
    k("hub-media", SignatureAlgorithm::MlDsa65, 0x77),
    k("hub-media-revoked", SignatureAlgorithm::MlDsa65, 0x78),
    k("hub-grant-retired", SignatureAlgorithm::MlDsa65, 0x79),
    k("unknown", SignatureAlgorithm::MlDsa65, 0x7a),
    k("hub-directory-new", SignatureAlgorithm::MlDsa65, 0x7b),
    k("hub-media-retired", SignatureAlgorithm::MlDsa65, 0x7c),
    k("hub-media-lapsed", SignatureAlgorithm::MlDsa65, 0x7d),
    k("hub-directory-tie-1", SignatureAlgorithm::MlDsa65, 0x7e),
    k("hub-directory-tie-2", SignatureAlgorithm::MlDsa65, 0x7f),
    k("hub-directory-tie-3", SignatureAlgorithm::MlDsa65, 0x80),
    k("hub-directory-tie-4", SignatureAlgorithm::MlDsa65, 0x83),
    k("hub-directory-tie-5", SignatureAlgorithm::MlDsa65, 0x84),
    k("root", SignatureAlgorithm::MlDsa87, 0x81),
    k("other-root", SignatureAlgorithm::MlDsa87, 0x82),
    k("second-root", SignatureAlgorithm::MlDsa87, 0x85),
    k("third-root", SignatureAlgorithm::MlDsa87, 0x86),
    k("device", SignatureAlgorithm::MlDsa65, 0x91),
    k("other-device", SignatureAlgorithm::MlDsa65, 0x92),
    k("new-device", SignatureAlgorithm::MlDsa65, 0x93),
    k("provider", SignatureAlgorithm::MlDsa65, 0xa1),
];

const fn k(name: &'static str, algorithm: SignatureAlgorithm, byte: u8) -> TestKey {
    TestKey {
        name,
        algorithm,
        seed: [byte; 32],
    }
}

pub fn dkey(name: &str) -> SigningKey {
    let k = DIRECTORY_KEYS
        .iter()
        .find(|k| k.name == name)
        .unwrap_or_else(|| panic!("unknown directory key {name}"));
    SigningKey::from_random_seed(k.algorithm, &k.seed)
}

pub fn dkey_bytes(name: &str) -> Vec<u8> {
    dkey(name).verifying_key().as_bytes().to_vec()
}

pub fn dkey_id(name: &str) -> [u8; 32] {
    *KeyId::of(dkey(name).verifying_key()).as_bytes()
}

pub const ACCOUNT: [u8; 16] = [0xac; 16];
pub const OTHER_ACCOUNT: [u8; 16] = [0xbd; 16];

pub fn u64b(v: u64) -> [u8; 8] {
    v.to_be_bytes()
}

/// An envelope of `structure` with `payload`, signed by the key `signer`.
pub fn envelope(structure: StructureType, payload: Vec<u8>, signer: &str) -> Vec<u8> {
    EnvelopeSpec::new(structure, payload, &dkey(signer)).build()
}

/// A hub key certificate payload by section 6.2, with no extensions.
pub fn hub_cert_payload(
    role: u8,
    key: &[u8],
    issued: u64,
    until: u64,
    state: u8,
    since: u64,
) -> Vec<u8> {
    let mut p = vec![1, role];
    p.extend_from_slice(key);
    p.extend(u64b(issued));
    p.extend(u64b(until));
    p.push(state);
    p.extend(u64b(since));
    p.push(0);
    p
}

/// A device certificate payload by identity section 8.
pub fn device_cert_payload(account: [u8; 16], device: &str, issued: u64) -> Vec<u8> {
    let mut p = vec![1];
    p.extend(account);
    p.extend(dkey_bytes(device));
    p.extend(u64b(issued));
    p.push(0);
    p
}

/// A device revocation payload by identity section 9.1.
pub fn revocation_payload(account: [u8; 16], device: &str, signed: u64) -> Vec<u8> {
    let mut p = vec![1];
    p.extend(account);
    p.extend(dkey_id(device));
    p.extend(u64b(signed));
    p.push(0);
    p
}

/// A sign-out payload by identity section 9.2.
pub fn sign_out_payload(account: [u8; 16], signed: u64) -> Vec<u8> {
    let mut p = vec![1];
    p.extend(account);
    p.extend(u64b(signed));
    p.push(0);
    p
}

/// The certificate of "device" for "account", signed by "root".
pub fn device_cert() -> Vec<u8> {
    envelope(
        StructureType::DeviceCertificate,
        device_cert_payload(ACCOUNT, "device", CERTIFIED_AT),
        "root",
    )
}

/// When the root key changes were signed: the first, and 1000 seconds later
/// the second.
pub const CHANGED: u64 = NOW - 2000;

/// A root key change envelope by identity section 9.6, with no extensions:
/// "account" goes from the root key `old` to `new` at the hub with the root
/// key `hub`. State 1 of a device goes on, 2 ended.
pub fn root_key_change(
    [old, new]: [&str; 2],
    previous: Option<&[u8]>,
    signed: u64,
    hub: &str,
    devices: &[(&str, u8)],
) -> Vec<u8> {
    let mut p = change_payload([old, new], previous, signed, hub, devices);
    let accepted = [p.as_slice(), &[0]].concat();
    let acceptance = dkey(new).sign_deterministic(&ROOT_KEY_ACCEPTANCE_CONTEXT, &accepted);
    p.extend(acceptance.unwrap().as_bytes());
    p.push(0);
    envelope(StructureType::RootKeyChange, p, old)
}

/// A root key replacement envelope by identity section 20.6, as
/// [`root_key_change`] and signed by `new` alone.
pub fn root_key_replacement(
    keys: [&str; 2],
    previous: Option<&[u8]>,
    signed: u64,
    devices: &[(&str, u8)],
) -> Vec<u8> {
    let mut p = change_payload(keys, previous, signed, "hub-root", devices);
    p.push(0);
    envelope(StructureType::RootKeyReplacement, p, keys[1])
}

/// A recovery consent by identity section 23.1: the first of the root key
/// `signer`, with an address in states 2 and 3.
pub fn recovery_consent(signer: &str, state: u8) -> Vec<u8> {
    let mut p = vec![1];
    p.extend(dkey_id("hub-root"));
    p.extend(ACCOUNT);
    p.extend([0, 0, 0, 1, state]);
    if state != 1 {
        p.extend([0x5b; 32]);
    }
    p.extend(u64b(CERTIFIED_AT));
    p.push(0);
    envelope(StructureType::RecoveryConsent, p, signer)
}

/// A root key recovery envelope by identity section 23.2, as
/// [`root_key_replacement`] with `consent` inside. Every device ended.
pub fn root_key_recovery(
    keys: [&str; 2],
    previous: Option<&[u8]>,
    signed: u64,
    devices: &[&str],
    consent: &[u8],
) -> Vec<u8> {
    let devices: Vec<_> = devices.iter().map(|device| (*device, 2)).collect();
    let mut p = change_payload(keys, previous, signed, "hub-root", &devices);
    p.extend((consent.len() as u32).to_be_bytes());
    p.extend(consent);
    p.push(0);
    envelope(StructureType::RootKeyRecovery, p, keys[1])
}

/// What the payloads of all three begin with.
fn change_payload(
    [old, new]: [&str; 2],
    previous: Option<&[u8]>,
    signed: u64,
    hub: &str,
    devices: &[(&str, u8)],
) -> Vec<u8> {
    let mut p = vec![1];
    p.extend(dkey_id(hub));
    p.extend(ACCOUNT);
    p.extend(dkey_bytes(old));
    p.extend(dkey_bytes(new));
    p.extend(previous.map_or([0; 32], |change| *ContentHash::of(change).as_bytes()));
    p.extend(u64b(signed));
    p.extend((devices.len() as u16).to_be_bytes());
    let mut listed: Vec<_> = devices.iter().map(|(d, s)| (dkey_id(d), *s)).collect();
    listed.sort_unstable();
    for (key_id, state) in listed {
        p.extend(key_id);
        p.push(state);
    }
    p
}

/// A key standing payload by section 7.2, with no extensions.
pub fn standing_payload(
    account: [u8; 16],
    answered: u64,
    certified: u64,
    certificate: &[u8],
    revocation: Option<(u64, &[u8])>,
) -> Vec<u8> {
    let mut p = vec![1];
    p.extend(account);
    p.extend(u64b(answered));
    p.extend(u64b(certified));
    p.extend((certificate.len() as u32).to_be_bytes());
    p.extend_from_slice(certificate);
    match revocation {
        None => p.push(0),
        Some((r, bytes)) => {
            p.push(1);
            p.extend(u64b(r));
            p.extend((bytes.len() as u32).to_be_bytes());
            p.extend_from_slice(bytes);
        }
    }
    p.push(0);
    p
}

/// A root key statement payload by section 8.1, with no extensions.
pub fn root_payload(account: [u8; 16], key: &[u8], recorded: u64, answered: u64) -> Vec<u8> {
    let mut p = vec![1];
    p.extend(account);
    p.extend_from_slice(key);
    p.extend(u64b(recorded));
    p.extend(u64b(answered));
    p.push(0);
    p
}

/// A provider entry payload by section 9.1, with no extensions.
pub fn provider_payload(
    provider: [u8; 32],
    key: &[u8],
    answered: u64,
    addresses: &[&[u8]],
) -> Vec<u8> {
    let mut p = vec![1];
    p.extend(provider);
    p.extend_from_slice(key);
    p.extend(u64b(answered));
    p.push(addresses.len() as u8);
    for a in addresses {
        p.extend((a.len() as u16).to_be_bytes());
        p.extend_from_slice(a);
    }
    p.push(0);
    p
}

/// Replaces the final empty extension list of `payload` with `tail`.
pub fn with_tail(mut payload: Vec<u8>, tail: &[u8]) -> Vec<u8> {
    assert_eq!(
        payload.pop(),
        Some(0),
        "payload ends with an empty extension list"
    );
    payload.extend_from_slice(tail);
    payload
}
