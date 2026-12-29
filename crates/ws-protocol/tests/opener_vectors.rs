//! Test vectors for section 21 of the identity protocol: openers, the list
//! that the root key signs, the request of a device, and what a device that
//! signs in accepts and refuses.
//!
//! The committed file `tests/vectors/identity-openers-v1.json` is generated
//! by this test, with deterministic signatures. Sealing a share draws fresh
//! randomness, so the generator keeps the shares it finds in the committed
//! file while each gives its intended outcome, and makes new ones otherwise.
//! To regenerate after a deliberate format change, run:
//!
//! ```sh
//! WS_PROTOCOL_WRITE_VECTORS=1 cargo test -p ws-protocol --test opener_vectors
//! ```

mod support;

use serde_json::{Map, Value, json};
use support::{directory::*, *};
use ws_crypto::{
    ContentHash, DecapsulationKey, KemAlgorithm, SymmetricKey, derive_key, keyed_hash,
};
use ws_protocol::{
    AccountId, Error, KeyId, StructureType, UnixTime,
    directory::{
        DirectoryState, HubKeyring, RootKeyPins, SignInAnswer, SignedRootKeyStatement, open_account,
    },
    identity::{
        Audience, Opener, OpenerEntry, OpenerKind, OpenerRequest, OpenerShare, Openers,
        SignedOpenerRequest, SignedOpeners,
    },
    post::KeyStatus,
};

const VECTOR_FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/vectors/identity-openers-v1.json"
);
const REGENERATE: &str =
    "WS_PROTOCOL_WRITE_VECTORS=1 cargo test -p ws-protocol --test opener_vectors";

/// The openers of the file: name, secret, and the root key that was the
/// account's when each was added.
const OPENERS: [(&str, u8, &str); 3] = [
    ("passkey", 0xe1, "root"),
    ("key-file", 0xe2, "second-root"),
    ("later-passkey", 0xe3, "second-root"),
];
/// The day the entries say, 2027-01-15.
const TODAY: u32 = (NOW / DAY) as u32;

fn opener(name: &str) -> Opener {
    Opener::from_secret(&secret(name))
}

fn secret(name: &str) -> [u8; 32] {
    [OPENERS.iter().find(|(n, ..)| *n == name).unwrap().1; 32]
}

/// The key pair by the formula of section 21.1, without the crate.
fn hand_pair(name: &str) -> DecapsulationKey {
    let half = |half: u8| {
        *derive_key(
            "whitespace/identity/v1/opener-key",
            &[&secret(name), &[half]],
        )
        .export_bytes()
    };
    let seed = [half(1), half(2)].concat().try_into().unwrap();
    DecapsulationKey::from_random_seed(KemAlgorithm::MlKem1024, &seed)
}

fn hand_tag_key(name: &str) -> SymmetricKey {
    derive_key("whitespace/identity/v1/opener-tag", &[&secret(name)])
}

fn hand_tag(name: &str, hub: &str, account: [u8; 16], root_key: &str) -> [u8; 32] {
    let data = [&dkey_id(hub)[..], &account, &dkey_id(root_key)].concat();
    keyed_hash(&hand_tag_key(name), &data)
}

fn public_key(name: &str) -> Vec<u8> {
    hand_pair(name).encapsulation_key().as_bytes().to_vec()
}

fn credential_id(name: &str) -> Vec<u8> {
    match name {
        "key-file" => Vec::new(),
        _ => vec![secret(name)[0]; 16],
    }
}

/// An entry by the table of section 21.2, field by field so that a case can
/// change one.
#[derive(Clone)]
struct HandEntry {
    kind: u8,
    public_key: Vec<u8>,
    credential_id: Vec<u8>,
    name: Vec<u8>,
    tag: [u8; 32],
    root_key: [u8; 32],
}

impl HandEntry {
    fn bytes(&self) -> Vec<u8> {
        let mut e = vec![self.kind];
        e.extend(&self.public_key);
        e.extend((self.credential_id.len() as u16).to_be_bytes());
        e.extend(&self.credential_id);
        e.extend(TODAY.to_be_bytes());
        e.push(self.name.len() as u8);
        e.extend(&self.name);
        e.extend(self.tag);
        e.extend(self.root_key);
        e
    }
}

fn hand_entry(name: &str) -> HandEntry {
    let root_key = OPENERS.iter().find(|(n, ..)| *n == name).unwrap().2;
    HandEntry {
        kind: if name == "key-file" { 2 } else { 1 },
        public_key: public_key(name),
        credential_id: credential_id(name),
        name: name.into(),
        tag: hand_tag(name, "hub-root", ACCOUNT, root_key),
        root_key: dkey_id(root_key),
    }
}

/// The payload of a list by the table of section 21.4, with the entries in
/// the order given.
fn list_payload(hub: &str, account: [u8; 16], number: u32, entries: &[HandEntry]) -> Vec<u8> {
    let mut p = vec![1];
    p.extend(dkey_id(hub));
    p.extend(account);
    p.extend(number.to_be_bytes());
    p.extend(u64b(NOW));
    p.push(entries.len() as u8);
    entries.iter().for_each(|entry| p.extend(entry.bytes()));
    p.push(0);
    p
}

fn sorted(names: &[&str]) -> Vec<HandEntry> {
    let mut entries: Vec<_> = names.iter().map(|name| hand_entry(name)).collect();
    entries.sort_by_key(|entry| *ContentHash::of(&entry.public_key).as_bytes());
    entries
}

/// The list of the account at its own hub, signed by `root_key`.
fn list(root_key: &str, names: &[&str]) -> Vec<u8> {
    list_of(root_key, &sorted(names))
}

fn list_of(root_key: &str, entries: &[HandEntry]) -> Vec<u8> {
    let payload = list_payload("hub-root", ACCOUNT, 2, entries);
    envelope(StructureType::Openers, payload, root_key)
}

fn hub() -> Audience {
    Audience::of(dkey("hub-root").verifying_key())
}

fn made_by_the_crate(name: &str) -> OpenerEntry {
    let kind = match name {
        "key-file" => OpenerKind::KeyFile,
        _ => OpenerKind::Passkey {
            credential_id: credential_id(name).into(),
        },
    };
    let root_key = OPENERS.iter().find(|(n, ..)| *n == name).unwrap().2;
    let root_key = dkey(root_key);
    let root_key = root_key.verifying_key();
    opener(name)
        .entry(&hub(), account(), root_key, kind, name, now())
        .unwrap()
}

fn entry_json(entry: &OpenerEntry) -> Value {
    let (kind, credential_id) = match entry.kind() {
        OpenerKind::Passkey { credential_id } => ("passkey", hex(credential_id)),
        OpenerKind::KeyFile => ("key-file", String::new()),
    };
    json!({
        "kind": kind,
        "public_key": hex(entry.public_key().as_bytes()),
        "credential_id": credential_id,
        "made_on": entry.made_on(),
        "name": entry.name(),
        "tagged_root_key": hex(entry.tagged_root_key().as_bytes()),
    })
}

fn account_named(name: &str) -> AccountId {
    AccountId::from_bytes(match name {
        "account" => ACCOUNT,
        _ => OTHER_ACCOUNT,
    })
}

type Cases = Vec<(Value, Option<Error>)>;

fn list_outcome(case: &Value) -> Result<Value, Error> {
    let text = |name: &str| case[name].as_str().unwrap();
    // The held list has the same root key, its own number and one entry.
    let held = case["held"].as_object().map(|held| {
        let number = u32::try_from(held["number"].as_u64().unwrap()).unwrap();
        let entries = held["entries"].as_array().unwrap().iter();
        let entries = entries.map(|name| made_by_the_crate(name.as_str().unwrap()));
        Openers::new(hub(), account(), entries.collect(), number, now()).unwrap()
    });
    let verified = SignedOpeners::from_bytes(&unhex(text("envelope")))?.verify(
        dkey(text("root_key")).verifying_key(),
        &account_named(text("account")),
        &Audience::of(dkey(text("audience_key")).verifying_key()),
        held.as_ref(),
        now(),
    )?;
    let c = verified.contents();
    Ok(json!({
        "account": hex(c.account().as_bytes()),
        "number": c.number(),
        "signed_at": c.signed_at().as_secs(),
        "entries": c.entries().iter().map(entry_json).collect::<Vec<_>>(),
        "extensions": c.extensions().len(),
    }))
}

#[rustfmt::skip]
fn list_cases() -> Cases {
    use Error::*;
    const T: StructureType = StructureType::Openers;
    let both = sorted(&["passkey", "key-file"]);
    let payload = |entries: &[HandEntry]| list_payload("hub-root", ACCOUNT, 2, entries);
    let valid = payload(&both);
    let entries = vec![made_by_the_crate("key-file"), made_by_the_crate("passkey")];
    assert_eq!(
        valid,
        Openers::new(hub(), account(), entries, 2, now()).unwrap().to_payload_bytes().unwrap(),
        "the encoder disagrees with the hand-encoded payload"
    );
    let sealed = |payload: &[u8]| envelope(T, payload.to_vec(), "root");
    // Payload offsets: version 0, audience 1, account 33, number 49, signed
    // at 53, count 61.
    let patched = |offset: usize, value: &[u8]| {
        let mut payload = valid.clone();
        payload[offset..offset + value.len()].copy_from_slice(value);
        sealed(&payload)
    };
    let with = |change: &dyn Fn(&mut HandEntry)| {
        let mut entry = hand_entry("passkey");
        change(&mut entry);
        sealed(&payload(&[entry]))
    };
    let case = |name: &str, envelope: Vec<u8>, [root, account, hub]: [&str; 3], held: Value, intended| {
        let case = json!({
            "name": name, "envelope": hex(&envelope), "root_key": root,
            "account": account, "audience_key": hub, "held": held, "now": NOW,
        });
        (case, intended)
    };
    const OWN: [&str; 3] = ["root", "account", "hub-root"];
    let plain = |name: &str, envelope, intended| case(name, envelope, OWN, Value::Null, intended);
    let after = |name: &str, number: u32, entries: &[&str], intended| {
        case(name, sealed(&valid), OWN, json!({ "number": number, "entries": entries }), intended)
    };
    let root = dkey("root");
    let mut backup_key = EnvelopeSpec::new(T, valid.clone(), &root);
    backup_key.context = StructureType::BackupKey.context();
    let backwards: Vec<_> = both.iter().rev().cloned().collect();
    let twice = [both[0].clone(), both[0].clone()];
    vec![
        plain("valid", sealed(&valid), None),
        plain("without-an-opener", sealed(&payload(&[])), None),
        plain("of-a-backup-key-context", backup_key.build(), Some(BadSignature)),
        plain("version-2", patched(0, &[2]), Some(UnknownVersion)),
        plain("number-0", patched(49, &[0; 4]), Some(Malformed)),
        plain("seventeen-openers", patched(61, &[17]), Some(OverLimit)),
        plain("an-opener-less-than-counted", patched(61, &[3]), Some(Malformed)),
        plain("out-of-order", sealed(&payload(&backwards)), Some(Malformed)),
        plain("one-opener-twice", sealed(&payload(&twice)), Some(Malformed)),
        plain("with-a-trailing-byte", sealed(&[&valid[..], &[0]].concat()), Some(Malformed)),
        plain("kind-3", with(&|e| e.kind = 3), Some(Malformed)),
        plain("passkey-without-a-credential-id", with(&|e| e.credential_id.clear()), Some(Malformed)),
        plain("key-file-with-a-credential-id", with(&|e| e.kind = 2), Some(Malformed)),
        plain("credential-id-of-1023-bytes", with(&|e| e.credential_id = vec![7; 1023]), None),
        plain("credential-id-of-1024-bytes", with(&|e| e.credential_id = vec![7; 1024]), Some(OverLimit)),
        plain("public-key-of-ml-kem-768", with(&|e| e.public_key[0] = 0x11), Some(UnsupportedAlgorithm)),
        plain("public-key-not-reduced", with(&|e| e.public_key[1..1537].fill(0xff)), Some(Malformed)),
        plain("name-of-64-bytes", with(&|e| e.name = vec![b'a'; 64]), None),
        plain("name-of-65-bytes", with(&|e| e.name = vec![b'a'; 65]), Some(OverLimit)),
        plain("without-a-name", with(&|e| e.name.clear()), Some(Malformed)),
        plain("name-with-a-line-break", with(&|e| e.name = b"a\nb".to_vec()), Some(Malformed)),
        plain("name-that-turns-the-text-around", with(&|e| e.name = "a\u{202e}b".into()), Some(Malformed)),
        plain("name-that-is-no-text", with(&|e| e.name = vec![0xff]), Some(Malformed)),
        plain("in-future", patched(53, &(NOW + 301).to_be_bytes()), Some(NotYetValid)),
        case("of-another-hub", sealed(&valid), ["root", "account", "other-hub-root"], Value::Null, Some(WrongAudience)),
        case("of-another-account", sealed(&valid), ["root", "other-account", "hub-root"], Value::Null, Some(WrongAccount)),
        case("after-the-root-key-was-replaced", sealed(&valid), ["second-root", "account", "hub-root"], Value::Null, Some(WrongSigner)),
        after("after-number-1", 1, &["later-passkey"], None),
        after("held-already", 2, &["passkey", "key-file"], None),
        after("same-number-with-other-openers", 2, &["passkey"], Some(BrokenChain)),
        after("after-number-3", 3, &["passkey", "key-file"], Some(BrokenChain)),
    ]
}

fn request_outcome(case: &Value) -> Result<Value, Error> {
    let text = |name: &str| case[name].as_str().unwrap();
    let status = match text("status") {
        "active" => KeyStatus::Active,
        _ => KeyStatus::RevokedAt(now()),
    };
    let verified = SignedOpenerRequest::from_bytes(&unhex(text("envelope")))?.verify(
        dkey("device").verifying_key(),
        &account_named(text("account")),
        &Audience::of(dkey(text("audience_key")).verifying_key()),
        status,
        dkey(text("root_key")).verifying_key(),
        now(),
    )?;
    let c = verified.contents();
    Ok(json!({
        "account": hex(c.account().as_bytes()),
        "entry": entry_json(c.entry()),
        "signed_at": c.signed_at().as_secs(),
        "extensions": c.extensions().len(),
    }))
}

#[rustfmt::skip]
fn request_cases() -> Cases {
    use Error::*;
    const T: StructureType = StructureType::OpenerRequest;
    let device = dkey("device");
    let mut valid = vec![1];
    valid.extend(dkey_id("hub-root"));
    valid.extend(ACCOUNT);
    valid.extend(u64b(NOW));
    valid.extend(hand_entry("passkey").bytes());
    valid.push(0);
    assert_eq!(
        valid,
        OpenerRequest::new(hub(), account(), made_by_the_crate("passkey"), now()).to_payload_bytes().unwrap(),
        "the encoder disagrees with the hand-encoded payload"
    );
    let sealed = |payload: &[u8]| envelope(T, payload.to_vec(), "device");
    // Payload offsets: version 0, audience 1, account 33, signed at 49,
    // entry 57.
    let patched = |offset: usize, value: &[u8]| {
        let mut payload = valid.clone();
        payload[offset..offset + value.len()].copy_from_slice(value);
        sealed(&payload)
    };
    let mut receiving_key = EnvelopeSpec::new(T, valid.clone(), &device);
    receiving_key.context = StructureType::ReceivingKey.context();
    let case = |name: &str, envelope: &[u8], [root, account, hub, status]: [&str; 4], intended| {
        let case = json!({
            "name": name, "envelope": hex(envelope), "device_key": "device", "status": status,
            "root_key": root, "account": account, "audience_key": hub, "now": NOW,
        });
        (case, intended)
    };
    const OWN: [&str; 4] = ["root", "account", "hub-root", "active"];
    let plain = |name: &str, envelope: Vec<u8>, intended| case(name, &envelope, OWN, intended);
    let valid_envelope = sealed(&valid);
    vec![
        plain("valid", valid_envelope.clone(), None),
        plain("of-a-receiving-key-context", receiving_key.build(), Some(BadSignature)),
        plain("version-2", patched(0, &[2]), Some(UnknownVersion)),
        plain("truncated", sealed(&valid[..1000]), Some(Malformed)),
        plain("in-future", patched(49, &(NOW + 301).to_be_bytes()), Some(NotYetValid)),
        plain("of-almost-seven-days-ago", patched(49, &(NOW - 7 * DAY - 299).to_be_bytes()), None),
        plain("of-seven-days-ago", patched(49, &(NOW - 7 * DAY - 300).to_be_bytes()), Some(Expired)),
        case("of-another-hub", &valid_envelope, ["root", "account", "other-hub-root", "active"], Some(WrongAudience)),
        case("of-another-account", &valid_envelope, ["root", "other-account", "hub-root", "active"], Some(WrongAccount)),
        case("of-a-revoked-device", &valid_envelope, ["root", "account", "hub-root", "revoked"], Some(WrongSigner)),
        case("after-a-new-root-key", &valid_envelope, ["second-root", "account", "hub-root", "active"], Some(OpenerMismatch)),
    ]
}

/// The shares that hold randomness: name, account, the root key they name,
/// the root key whose seed they hold, and the opener.
const STORED: [(&str, [u8; 16], &str, &str, &str); 8] = [
    ("true", ACCOUNT, "root", "root", "passkey"),
    ("second", ACCOUNT, "second-root", "second-root", "passkey"),
    ("third", ACCOUNT, "third-root", "third-root", "key-file"),
    ("false", ACCOUNT, "other-root", "other-root", "passkey"),
    (
        "false-to-later",
        ACCOUNT,
        "other-root",
        "other-root",
        "later-passkey",
    ),
    (
        "false-account",
        OTHER_ACCOUNT,
        "other-root",
        "other-root",
        "passkey",
    ),
    ("false-seed", ACCOUNT, "root", "other-root", "passkey"),
    (
        "second-to-key-file",
        ACCOUNT,
        "second-root",
        "second-root",
        "key-file",
    ),
];

/// A share by sections 20.4 and 21.3, without the crate's encoder.
fn hand_share(account: [u8; 16], named: &str, held: &str, opener: &str) -> Vec<u8> {
    let pair = hand_pair(opener);
    let (ciphertext, secret) = pair.encapsulation_key().encapsulate().unwrap();
    let mut s = b"wsks".to_vec();
    s.extend([1, 3]);
    s.extend(account);
    s.extend(dkey_id(named));
    s.extend_from_slice(ContentHash::of(&public_key(opener)).as_bytes());
    s.extend_from_slice(ciphertext.as_bytes());
    let key = derive_key(
        "whitespace/identity/v1/key-share",
        &[secret.as_bytes(), ContentHash::of(&s).as_bytes()],
    );
    s.extend(key.seal(dkey(held).export_seed(), b"").unwrap());
    s
}

fn statement_of(account: [u8; 16], root_key: &str, answered: u64) -> Vec<u8> {
    let payload = root_payload(account, &dkey_bytes(root_key), CERTIFIED_AT, answered);
    envelope(StructureType::RootKeyStatement, payload, "hub-directory")
}

fn directory_certificate() -> Vec<u8> {
    let key = dkey_bytes("hub-directory");
    let payload = hub_cert_payload(3, &key, CERT_ISSUED, CERT_UNTIL, 1, 0);
    envelope(StructureType::HubKeyCertificate, payload, "hub-root")
}

fn sign_in_outcome(case: &Value) -> Result<Value, Error> {
    let text = |name: &str| case[name].as_str().unwrap();
    let bytes = |name: &str| unhex(text(name));
    let mut keyring = HubKeyring::new(dkey("hub-root").verifying_key()).unwrap();
    keyring.add(&directory_certificate(), now()).unwrap();
    let mut state = DirectoryState::new(keyring, RootKeyPins::new());
    let changes = case["changes"].as_array().unwrap().iter();
    let changes: Vec<_> = changes.map(|c| unhex(c.as_str().unwrap())).collect();
    let changes: Vec<&[u8]> = changes.iter().map(Vec::as_slice).collect();
    let now = UnixTime::from_secs(case["now"].as_u64().unwrap());
    let statement = bytes("statement");
    let opened = open_account(
        &opener(text("opener")),
        &SignInAnswer {
            share: &bytes("share"),
            openers: &bytes("openers"),
            statement: &statement,
            changes: &changes,
        },
        state.keyring(),
        now,
    )?;
    // Not with `?`: what `open_account` lets through has to be right alone.
    let statement = SignedRootKeyStatement::from_bytes(&statement).unwrap();
    let (account, root_key) = (&opened.account, opened.root_key.verifying_key());
    state
        .pin_recovered(account, &statement, &changes, now, root_key)
        .unwrap();
    assert!(state.pins().root_key(account) == Some(root_key));
    Ok(json!({
        "account": hex(opened.account.as_bytes()),
        "root_secret": hex(opened.root_key.export_seed()),
        "openers_number": opened.openers.contents().number(),
    }))
}

#[rustfmt::skip]
fn sign_in_cases(stored: &[Vec<u8>]) -> Cases {
    use Error::*;
    let share = |name: &str| {
        &stored[STORED.iter().position(|(n, ..)| *n == name).unwrap()][..]
    };
    // The devices do not matter here, but a change lists one that goes on.
    let devices = [("device", 1)];
    let change = |keys: [&str; 2], previous: Option<&[u8]>| {
        root_key_change(keys, previous, NOW - DAY, "hub-root", &devices)
    };
    let to_second = change(["root", "second-root"], None);
    let to_third = change(["second-root", "third-root"], Some(&to_second));
    let old_holder_and_hub = change(["root", "other-root"], None);
    // A signature that the holder of the root key did not make.
    let mut unsigned = old_holder_and_hub.clone();
    let end = unsigned.len() - 1;
    unsigned[end - 100] ^= 1;
    let from_nowhere = change(["third-root", "other-root"], None);
    // With a true consent of the root key before, which the hub has.
    let way_back = |keys: [&str; 2], previous: Option<&[u8]>| {
        root_key_recovery(keys, previous, NOW - DAY, &["device"], &recovery_consent(keys[0], 3))
    };
    let way_back_first = way_back(["root", "other-root"], None);
    let way_back_later = way_back(["second-root", "other-root"], Some(&to_second));
    // Before the key file got its tag.
    let way_back_before = way_back(["root", "second-root"], None);
    let third_after_it = change(["second-root", "third-root"], Some(&way_back_before));
    let replacement = root_key_replacement(["root", "other-root"], None, NOW - DAY, &devices);
    let changed = |change: &dyn Fn(&mut HandEntry)| {
        let mut entry = hand_entry("passkey");
        change(&mut entry);
        entry
    };
    let true_list = || list("root", &["passkey", "key-file"]);
    let false_list = || list("other-root", &["passkey", "key-file"]);
    let statement = |root_key: &str| statement_of(ACCOUNT, root_key, ANSWERED);
    let case = |name: &str, opener: &str, share: &[u8], openers: Vec<u8>, statement: Vec<u8>, changes: &[&[u8]], intended| {
        let changes: Vec<_> = changes.iter().map(|change| hex(change)).collect();
        let case = json!({
            "name": name, "opener": opener, "share": hex(share), "openers": hex(&openers),
            "statement": hex(&statement), "changes": changes, "now": NOW,
        });
        (case, intended)
    };
    let passkey = |name: &str, share: &[u8], openers, statement, changes: &[&[u8]], intended| {
        case(name, "passkey", share, openers, statement, changes, intended)
    };
    let other_hub = list_payload("other-hub-root", ACCOUNT, 2, &sorted(&["passkey"]));
    let other_hub = envelope(StructureType::Openers, other_hub, "root");
    let other_account = list_payload("hub-root", OTHER_ACCOUNT, 2, &sorted(&["passkey"]));
    let other_account = envelope(StructureType::Openers, other_account, "other-root");
    let mut kind_2 = share("true").to_vec();
    kind_2[5] = 2;
    let mut cases = vec![
        passkey("the-first-root-key", share("true"), true_list(), statement("root"), &[], None),
        passkey("after-a-new-root-key", share("second"), list("second-root", &["passkey", "key-file"]), statement("second-root"), &[&to_second], None),
        case("an-opener-added-between-two-new-root-keys", "key-file", share("third"), list("third-root", &["passkey", "key-file"]), statement("third-root"), &[&to_second, &to_third], None),
        case("an-opener-added-after-a-way-back", "key-file", share("second-to-key-file"), list("second-root", &["key-file"]), statement("second-root"), &[&way_back_before], None),
        case("a-new-root-key-after-a-way-back-and-an-opener", "key-file", share("third"), list("third-root", &["key-file"]), statement("third-root"), &[&way_back_before, &third_after_it], None),

        // A root secret of the hub's own, sealed to the opener's true public
        // key, with a statement that calls it the account's.
        passkey("a-false-root-with-the-true-list", share("false"), true_list(), statement("other-root"), &[], Some(WrongSigner)),
        passkey("a-false-root-with-a-false-list", share("false"), false_list(), statement("other-root"), &[], Some(RootKeyChanged)),
        passkey("a-false-root-without-a-list", share("false"), Vec::new(), statement("other-root"), &[], Some(Malformed)),
        passkey("a-false-root-with-a-list-without-the-opener", share("false"), list("other-root", &["key-file"]), statement("other-root"), &[], Some(OpenerMismatch)),
        passkey("an-entry-that-names-the-false-root", share("false"), list_of("other-root", &[changed(&|e| e.root_key = dkey_id("other-root"))]), statement("other-root"), &[], Some(OpenerMismatch)),
        passkey("an-entry-with-a-changed-tag", share("true"), list_of("root", &[changed(&|e| e.tag[31] ^= 1)]), statement("root"), &[], Some(OpenerMismatch)),
        passkey("a-tag-for-another-account", share("false-account"), other_account, statement_of(OTHER_ACCOUNT, "other-root", ANSWERED), &[], Some(OpenerMismatch)),

        // Changes that do not lead from the root key in the tag to the one
        // of the share.
        passkey("true-changes-that-lead-elsewhere", share("false"), false_list(), statement("other-root"), &[&to_second], Some(BrokenChain)),
        passkey("a-change-that-the-root-key-did-not-sign", share("false"), false_list(), statement("other-root"), &[&unsigned], Some(BadSignature)),
        passkey("changes-from-a-root-key-of-somebody-else", share("false"), false_list(), statement("other-root"), &[&from_nowhere], Some(RootKeyChanged)),
        passkey("a-way-back-in-place-of-a-change", share("false"), false_list(), statement("other-root"), &[&way_back_first], Some(RootKeyReplaced)),
        passkey("a-way-back-after-a-true-change", share("false"), false_list(), statement("other-root"), &[&to_second, &way_back_later], Some(RootKeyReplaced)),
        passkey("a-replacement-as-of-an-organisation", share("false"), false_list(), statement("other-root"), &[&replacement], Some(RootKeyReplaced)),
        passkey("a-new-root-key-without-its-change", share("second"), list("second-root", &["passkey"]), statement("second-root"), &[], Some(RootKeyChanged)),

        // Single parts that do not fit.
        passkey("a-statement-of-another-root-key", share("second"), list("second-root", &["passkey"]), statement("root"), &[&to_second], Some(RootKeyChanged)),
        passkey("a-statement-of-another-account", share("true"), true_list(), statement_of(OTHER_ACCOUNT, "root", ANSWERED), &[], Some(WrongAccount)),
        passkey("a-statement-that-is-too-old", share("true"), true_list(), statement_of(ACCOUNT, "root", NOW - FRESH), &[], Some(Expired)),
        passkey("a-list-of-another-hub", share("true"), other_hub, statement("root"), &[], Some(WrongAudience)),
        case("a-share-to-another-opener", "key-file", share("true"), true_list(), statement("root"), &[], Some(BadSignature)),
        passkey("a-share-with-another-secret", share("false-seed"), false_list(), statement("other-root"), &[], Some(WrongSigner)),
        passkey("a-share-of-an-organisation", &kind_2, true_list(), statement("root"), &[], Some(UnsupportedAlgorithm)),

        // An opener that was added after the new root key does not follow a
        // change from the root key before it.
        case("a-change-from-before-the-opener", "later-passkey", share("false-to-later"), list("other-root", &["later-passkey"]), statement("other-root"), &[&old_holder_and_hub], Some(RootKeyChanged)),
    ];
    let (mut passes, intended) = passkey("a-false-change-by-the-hub-and-the-holder-of-an-old-root-secret", share("false"), false_list(), statement("other-root"), &[&old_holder_and_hub], None);
    passes["note"] = json!(
        "NOT PREVENTED. The account's root key is second-root by now. The holder of the secret of root, \
         which the tag of this passkey names, signed a change to a root key of the hub's own. The device \
         signs in to a false account. Only a new passkey in place of this one ends that, section 21.7."
    );
    cases.push((passes, intended));
    cases
}

fn generate(stored: &[Vec<u8>]) -> String {
    let finish = |cases: Cases, outcome: fn(&Value) -> Result<Value, Error>| {
        cases
            .into_iter()
            .map(|(mut case, intended)| {
                let got = outcome(&case);
                assert_eq!(
                    got.as_ref().err(),
                    intended.as_ref(),
                    "case {}",
                    case["name"]
                );
                case["expected"] = match got {
                    Ok(contents) => json!({ "result": "ok", "contents": contents }),
                    Err(e) => json!({ "result": "error", "code": e.code() }),
                };
                case
            })
            .collect::<Vec<_>>()
    };
    let openers = OPENERS.map(|(name, _, root_key)| {
        let by_hand = hand_pair(name);
        // The public key does not show the second half of the seed. A test in
        // opener.rs does.
        assert_eq!(opener(name).public_key(), by_hand.encapsulation_key());
        json!({
            "name": name,
            "secret": hex(&secret(name)),
            "key_pair_seed": hex(by_hand.export_seed()),
            "public_key": hex(by_hand.encapsulation_key().as_bytes()),
            "public_key_hash": hex(opener(name).public_key_hash().as_bytes()),
            "tag_key": hex(hand_tag_key(name).export_bytes()),
            "tagged_root_key": root_key,
            "tag": hex(&hand_tag(name, "hub-root", ACCOUNT, root_key)),
        })
    });
    let keys: Map<String, Value> = [
        "root",
        "second-root",
        "third-root",
        "other-root",
        "device",
        "hub-root",
        "other-hub-root",
        "hub-directory",
    ]
    .iter()
    .map(|name| {
        let key = dkey(name);
        let value = json!({
            "seed": hex(key.export_seed()),
            "verifying_key": hex(key.verifying_key().as_bytes()),
            "key_id": hex(KeyId::of(key.verifying_key()).as_bytes()),
        });
        (name.to_string(), value)
    })
    .collect();
    let shares: Map<String, Value> = STORED
        .iter()
        .zip(stored)
        .map(|((name, ..), share)| (name.to_string(), json!(hex(share))))
        .collect();
    let file = json!({
        "about": "Test vectors for openers and the sign-in with one, section 21 of docs/protocol/identity.md. \
                  Every key, seed and secret here is a test-only value. Never use them for anything else.",
        "regenerate": REGENERATE,
        "keys": keys,
        "accounts": { "account": hex(&ACCOUNT), "other-account": hex(&OTHER_ACCOUNT) },
        "hub_key_certificates": [hex(&directory_certificate())],
        "openers": openers,
        "lists": finish(list_cases(), list_outcome),
        "requests": finish(request_cases(), request_outcome),
        "shares": shares,
        "sign_ins": finish(sign_in_cases(stored), sign_in_outcome),
    });
    serde_json::to_string_pretty(&file).unwrap() + "\n"
}

/// The stored shares of the committed file, if it holds all of them.
fn stored_shares() -> Option<Vec<Vec<u8>>> {
    let file: Value = serde_json::from_str(&std::fs::read_to_string(VECTOR_FILE).ok()?).ok()?;
    STORED
        .iter()
        .map(|(name, ..)| Some(unhex(file["shares"][name].as_str()?)))
        .collect()
}

/// The committed file is what its generator gives from the stored shares,
/// and every case in it has the outcome the specification intends.
#[test]
fn committed_vectors_match_the_generator() {
    if std::env::var_os("WS_PROTOCOL_WRITE_VECTORS").is_some() {
        let current =
            stored_shares().and_then(|stored| std::panic::catch_unwind(|| generate(&stored)).ok());
        let text =
            current.unwrap_or_else(|| {
                generate(&STORED.map(|(_, account, named, held, opener)| {
                    hand_share(account, named, held, opener)
                }))
            });
        write_vector_file(VECTOR_FILE, &text);
        return;
    }
    let stored = stored_shares().unwrap_or_else(|| panic!("no stored shares. Run: {REGENERATE}"));
    assert!(
        std::fs::read_to_string(VECTOR_FILE).unwrap() == generate(&stored),
        "{VECTOR_FILE} is out of date. Run: {REGENERATE}"
    );
}

#[test]
fn a_device_that_knows_the_root_key_opens_only_its_copy() {
    let (root, false_root) = (dkey("root"), dkey("other-root"));
    let passkey = opener("passkey");
    let share = OpenerShare::seal(account(), &root, passkey.public_key()).unwrap();
    let opened = passkey.open_share(&share, &account(), root.verifying_key());
    assert_eq!(opened.unwrap().export_seed(), root.export_seed());

    let other_account = account_named("other-account");
    let refused = |opener: &Opener, share: &OpenerShare, account: &AccountId| {
        opener
            .open_share(share, account, root.verifying_key())
            .err()
    };
    let from_the_hub = OpenerShare::seal(account(), &false_root, passkey.public_key()).unwrap();
    assert_eq!(
        refused(&passkey, &from_the_hub, &account()),
        Some(Error::WrongSigner)
    );
    assert_eq!(
        refused(&passkey, &share, &other_account),
        Some(Error::WrongAccount)
    );
    assert_eq!(
        refused(&opener("key-file"), &share, &account()),
        Some(Error::BadSignature)
    );
}

#[test]
fn a_list_that_only_adds_keeps_every_entry_as_it_was() {
    let list = |entries: Vec<OpenerEntry>| Openers::new(hub(), account(), entries, 1, now());
    let list = |entries| list(entries).unwrap();
    let [passkey, file, later] = OPENERS.map(|(name, ..)| made_by_the_crate(name));
    // The same passkey with a tag over another root key: one field differs.
    let kind = passkey.kind().clone();
    let second = dkey("second-root");
    let retagged = opener("passkey")
        .entry(
            &hub(),
            account(),
            second.verifying_key(),
            kind,
            passkey.name(),
            now(),
        )
        .unwrap();
    let before = list(vec![passkey.clone(), file.clone()]);

    let more = list(vec![later.clone(), passkey.clone(), file.clone()]);
    assert_eq!(more.added_since(&before), Some(vec![&later]));
    assert_eq!(before.added_since(&before), Some(vec![]));
    assert_eq!(list(vec![passkey, later]).added_since(&before), None);
    assert_eq!(list(vec![retagged, file]).added_since(&before), None);
}
