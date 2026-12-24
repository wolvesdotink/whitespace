//! Test vectors for the backup key of section 11.2 of the messaging
//! protocol: what one recovery phrase gives, and the statement that the root
//! key signs.
//!
//! The committed file `tests/vectors/messaging-backup-v1.json` is generated
//! by this test, with deterministic signatures. To regenerate it after a
//! deliberate format change, run:
//!
//! ```sh
//! WS_PROTOCOL_WRITE_VECTORS=1 cargo test -p ws-protocol --test backup_key_vectors
//! ```

mod support;

use serde_json::{Value, json};
use support::*;
use ws_crypto::{DecapsulationKey, KemAlgorithm};
use ws_protocol::{
    Error, StructureType, UnixTime,
    identity::{BackupKey, SignedBackupKey, backup_key_pair},
};

const VECTOR_FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/vectors/messaging-backup-v1.json"
);
const REGENERATE: &str =
    "WS_PROTOCOL_WRITE_VECTORS=1 cargo test -p ws-protocol --test backup_key_vectors";

/// The phrase of the key `root`, as identity-phrase-v1.json spells it.
const PHRASE: &str = "donor anxiety expect little beef pass agree choice \
                      donor anxiety expect little beef pass agree choice \
                      donor anxiety expect little beef pass agree cattle";

fn pair(root: &str) -> DecapsulationKey {
    backup_key_pair(&identity_key(root)).unwrap()
}

/// The seed of the pair by the formula of section 11.2, without the crate.
fn hand_seed(root: &str) -> [u8; 64] {
    let half = |half: u8| {
        *ws_crypto::derive_key(
            "whitespace/messaging/v1/backup-key",
            &[identity_key(root).export_seed(), &[half]],
        )
        .export_bytes()
    };
    [half(1), half(2)].concat().try_into().unwrap()
}

/// The payload of a statement by the table of section 11.2.
fn hand_statement(root: &str, number: u32) -> Vec<u8> {
    let mut p = vec![1];
    p.extend([0xac; 16]);
    p.extend_from_slice(pair(root).encapsulation_key().as_bytes());
    p.extend(number.to_be_bytes());
    p.extend(NOW.to_be_bytes());
    p.push(0);
    p
}

fn verified(case: &Value) -> Result<Value, Error> {
    let text = |name: &str| case[name].as_str().unwrap();
    let held = case["held"].as_object().map(|held| {
        let key = pair(held["key_of"].as_str().unwrap());
        let number = u32::try_from(held["number"].as_u64().unwrap()).unwrap();
        BackupKey::new(account(), key.encapsulation_key(), number, now()).unwrap()
    });
    let expected_account = match text("account") {
        "account" => account(),
        _ => other_account(),
    };
    let statement = SignedBackupKey::from_bytes(&unhex(text("envelope")))?.verify(
        identity_key(text("root_key")).verifying_key(),
        &expected_account,
        held.as_ref(),
        UnixTime::from_secs(case["now"].as_u64().unwrap()),
    )?;
    let c = statement.contents();
    Ok(json!({
        "account": hex(c.account().as_bytes()),
        "backup_key": hex(c.key().as_bytes()),
        "number": c.number(),
        "signed_at": c.signed_at().as_secs(),
        "extensions": c.extensions().len(),
    }))
}

#[rustfmt::skip]
fn cases() -> Vec<(Value, Option<Error>)> {
    use Error::*;
    const T: StructureType = StructureType::BackupKey;
    let root = identity_key("root");
    let valid = hand_statement("root", 2);
    assert_eq!(
        valid,
        BackupKey::new(account(), pair("root").encapsulation_key(), 2, now())
            .unwrap()
            .to_payload_bytes()
            .unwrap(),
        "the encoder disagrees with the hand-encoded payload"
    );
    let sealed = |payload: &[u8]| EnvelopeSpec::new(T, payload.to_vec(), &root).build();
    // Payload offsets: version 0, account 1, backup key 17, number 1586,
    // signed at 1590, extension count 1598.
    let patched = |offset: usize, value: &[u8]| {
        let mut payload = valid.clone();
        payload[offset..offset + value.len()].copy_from_slice(value);
        sealed(&payload)
    };
    let mut change = EnvelopeSpec::new(T, valid.clone(), &root);
    change.context = StructureType::RootKeyChange.context();
    let case = |name: &str, envelope: Vec<u8>, root: &str, account: &str, held: Value, intended| {
        let case = json!({
            "name": name, "envelope": hex(&envelope), "root_key": root,
            "account": account, "held": held, "now": NOW,
        });
        (case, intended)
    };
    let plain = |name: &str, envelope, intended| case(name, envelope, "root", "account", Value::Null, intended);
    let after = |name: &str, number: u32, key_of: &str, intended| {
        let held = json!({ "number": number, "key_of": key_of });
        case(name, sealed(&valid), "root", "account", held, intended)
    };
    vec![
        plain("valid", sealed(&valid), None),
        plain("of-a-root-key-change-context", change.build(), Some(BadSignature)),
        plain("version-2", patched(0, &[2]), Some(UnknownVersion)),
        plain("tag-ml-kem-768", patched(17, &[0x11]), Some(UnsupportedAlgorithm)),
        plain("not-reduced", patched(18, &[0xff; 1536]), Some(Malformed)),
        plain("number-0", patched(1586, &[0; 4]), Some(Malformed)),
        plain("truncated", sealed(&valid[..1000]), Some(Malformed)),
        plain("in-future", patched(1590, &(NOW + 301).to_be_bytes()), Some(NotYetValid)),
        case("wrong-account", sealed(&valid), "root", "other-account", Value::Null, Some(WrongAccount)),
        case("after-the-root-key-was-replaced", sealed(&valid), "other-root", "account", Value::Null, Some(WrongSigner)),
        after("after-number-1", 1, "other-root", None),
        after("held-already", 2, "root", None),
        after("same-number-with-another-key", 2, "other-root", Some(BrokenChain)),
        after("after-number-3", 3, "root", Some(BrokenChain)),
    ]
}

fn generate() -> String {
    let statements: Vec<Value> = cases()
        .into_iter()
        .map(|(mut case, intended)| {
            let got = verified(&case);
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
        .collect();
    let roots = ["root", "other-root"].map(|name| {
        let root = identity_key(name);
        let seed = hand_seed(name);
        let by_hand = DecapsulationKey::from_random_seed(KemAlgorithm::MlKem1024, &seed);
        // The public key does not show the second half of the seed.
        assert_eq!(pair(name).export_seed(), &seed, "the pair of {name}");
        json!({
            "name": name,
            "phrase": (name == "root").then_some(PHRASE),
            "seed": hex(root.export_seed()),
            "root_key": hex(root.verifying_key().as_bytes()),
            "backup_seed": hex(&seed),
            "backup_key": hex(by_hand.encapsulation_key().as_bytes()),
        })
    });
    let file = json!({
        "about": "Test vectors for the backup key, section 11.2 of docs/protocol/messaging.md. \
                  Every key, seed and phrase here is a test-only value. Never use them for anything else.",
        "regenerate": REGENERATE,
        "phrases": roots,
        "accounts": {
            "account": hex(account().as_bytes()),
            "other-account": hex(other_account().as_bytes()),
        },
        "statements": statements,
    });
    serde_json::to_string_pretty(&file).unwrap() + "\n"
}

/// The committed file is what its generator gives, and every case in it has
/// the outcome the specification intends.
#[test]
fn committed_vectors_match_the_generator() {
    if std::env::var_os("WS_PROTOCOL_WRITE_VECTORS").is_some() {
        write_vector_file(VECTOR_FILE, &generate());
        return;
    }
    assert!(
        vector_text(VECTOR_FILE, String::new) == generate(),
        "{VECTOR_FILE} is out of date. Run: {REGENERATE}"
    );
}
