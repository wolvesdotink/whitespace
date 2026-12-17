//! A fixed wire vector of a sealed account export (section 10.9 of the
//! identity protocol), for an independent implementation of the opener.
//!
//! The committed file `tests/vectors/identity-export-v1.json` holds one
//! stored sealed export with everything a device needs to open it: the
//! hub root key, the decapsulation key, the expected account and request
//! id, the verification time and the expected plaintext. Every key in it
//! is a test-only value made for this vector from a fixed seed.
//!
//! Sealing draws a fresh KEM encapsulation and fresh chunk nonces, so a new
//! run makes other sealed bytes. The generator therefore keeps the
//! committed stream while it still opens to what the fixed inputs say, and
//! writes a new one only when they changed. To regenerate after a
//! deliberate format change, run:
//!
//! ```sh
//! WS_PROTOCOL_WRITE_VECTORS=1 cargo test -p ws-protocol --test identity_export_vectors
//! ```

mod support;

use serde_json::{Value, json};
use support::{hex, unhex};
use ws_crypto::{
    ContentHash, DecapsulationKey, KEM_SEED_LEN, KemAlgorithm, SignatureAlgorithm, SigningKey,
};
use ws_protocol::directory::{HubKeyCertificate, HubKeyRole, HubKeyState, HubKeyring};
use ws_protocol::identity::{
    Audience, ExpectedExport, ExportHeader, ExportOpenError, ExportSealer, open_sealed_export,
};
use ws_protocol::{AccountId, KeyId, UnixTime};
use zeroize::Zeroizing;

const VECTOR_FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/vectors/identity-export-v1.json"
);
const REGENERATE: &str =
    "WS_PROTOCOL_WRITE_VECTORS=1 cargo test -p ws-protocol --test identity_export_vectors";

/// The hub clock reading the header carries, and the verification time of
/// the complete case.
const EXPORTED_AT: u64 = 1_800_000_000;
/// The certified time of the directory key.
const ISSUED_AT: u64 = EXPORTED_AT - 3600;
const VALID_UNTIL: u64 = EXPORTED_AT + 30 * 86_400;
/// The largest plaintext of one chunk in this vector, so the bundle spans
/// several chunks.
const CHUNK_LEN: usize = 64;

// Test-only seeds, made for this vector and used nowhere else.
const HUB_ROOT_SEED: [u8; 32] = [0x71; 32];
const DIRECTORY_SEED: [u8; 32] = [0x72; 32];
const RECIPIENT_SEED: [u8; KEM_SEED_LEN] = [0x73; KEM_SEED_LEN];

fn hub_root() -> SigningKey {
    SigningKey::from_random_seed(SignatureAlgorithm::MlDsa87, &HUB_ROOT_SEED)
}

fn directory() -> SigningKey {
    SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &DIRECTORY_SEED)
}

fn recipient() -> DecapsulationKey {
    DecapsulationKey::from_random_seed(KemAlgorithm::MlKem1024, &RECIPIENT_SEED)
}

fn account() -> AccountId {
    AccountId::from_bytes([0xac; 16])
}

/// The request id the device expects. The vector does not carry the
/// request itself, only the id that the header must name.
fn request() -> ContentHash {
    ContentHash::of(b"whitespace identity export vector v1: request")
}

/// The bundle, a small JSON Lines file that spans several chunks.
fn plaintext() -> Vec<u8> {
    let account = hex(account().as_bytes());
    let hub = hex(Audience::of(hub_root().verifying_key()).as_bytes());
    format!(
        "{}\n{}\n{}\n",
        json!({"type": "header", "format": "whitespace-account-export", "version": 1,
               "account": account, "hub": hub, "exported_at": EXPORTED_AT,
               "sections": ["identity"]}),
        json!({"type": "record", "section": "identity", "kind": "account",
               "data": {"account": account}}),
        json!({"type": "end", "records": 1}),
    )
    .into_bytes()
}

fn signing_key_json(key: &SigningKey, seed: &[u8]) -> Value {
    let algorithm = if key.verifying_key().algorithm() == SignatureAlgorithm::MlDsa65 {
        "ML-DSA-65"
    } else {
        "ML-DSA-87"
    };
    json!({
        "algorithm": algorithm,
        "seed": hex(seed),
        "verifying_key": hex(key.verifying_key().as_bytes()),
        "key_id": hex(KeyId::of(key.verifying_key()).as_bytes()),
    })
}

/// Everything in the file except the sealed bytes and the cases that
/// depend on them: what the fixed seeds and inputs give on every run.
fn fixed_part() -> Value {
    json!({
        "about": "A stored sealed account export, section 10.9 of docs/protocol/identity.md. \
                  Every key and seed here is a test-only value generated for this vector. \
                  Never use them for anything else.",
        "regenerate": REGENERATE,
        "hub_root_key": signing_key_json(&hub_root(), &HUB_ROOT_SEED),
        "directory_key": signing_key_json(&directory(), &DIRECTORY_SEED),
        "directory_certificate": {"issued_at": ISSUED_AT, "valid_until": VALID_UNTIL},
        "recipient": {
            "algorithm": "ML-KEM-1024",
            "seed": hex(&RECIPIENT_SEED),
            "encapsulation_key": hex(recipient().encapsulation_key().as_bytes()),
        },
        "account": hex(account().as_bytes()),
        "request_id": hex(request().as_bytes()),
        "exported_at": EXPORTED_AT,
        "chunk_len": CHUNK_LEN,
        "plaintext": hex(&plaintext()),
    })
}

/// A new sealed export of [`plaintext`], and where its last frame starts.
fn seal() -> (Vec<u8>, usize) {
    let root = hub_root();
    let directory = directory();
    let recipient = recipient();
    let certificate = HubKeyCertificate::new(
        HubKeyRole::Directory,
        directory.verifying_key(),
        UnixTime::from_secs(ISSUED_AT),
        UnixTime::from_secs(VALID_UNTIL),
        HubKeyState::Active,
    )
    .and_then(|c| c.sign(&root))
    .unwrap()
    .as_bytes()
    .to_vec();
    let (ciphertext, shared) = ExportSealer::encapsulate(recipient.encapsulation_key()).unwrap();
    let header = ExportHeader::new(
        Audience::of(root.verifying_key()),
        account(),
        request(),
        recipient.encapsulation_key(),
        ciphertext,
        UnixTime::from_secs(EXPORTED_AT),
    )
    .and_then(|h| h.sign(&directory))
    .unwrap();
    let (mut sealer, mut bytes) = ExportSealer::start(&header, &shared, &[certificate]).unwrap();
    let text = plaintext();
    let chunks: Vec<&[u8]> = text.chunks(CHUNK_LEN).collect();
    let mut last_frame = 0;
    for (i, chunk) in chunks.iter().enumerate() {
        last_frame = bytes.len();
        bytes.extend_from_slice(&sealer.seal(chunk, i + 1 == chunks.len()).unwrap());
    }
    (bytes, last_frame)
}

fn file_with(sealed: &[u8], last_frame: usize) -> Value {
    let mut file = fixed_part();
    let plaintext = hex(&plaintext());
    file["sealed_export"] = json!(hex(sealed));
    file["cases"] = json!([
        {
            "name": "the whole stream, read at the time of the export",
            "length": sealed.len(),
            "now": EXPORTED_AT,
            "expected": {"result": "ok", "plaintext": plaintext},
        },
        {
            "name": "cut right before the last chunk",
            "length": last_frame,
            "now": EXPORTED_AT,
            "expected": {"result": "error", "error": "incomplete"},
        },
        {
            "name": "read once the certificate and the clock skew ended",
            "length": sealed.len(),
            "now": VALID_UNTIL + 300,
            "expected": {"result": "error", "error": "header", "code": "wrong_signer"},
        },
        {
            "name": "read more than 300 seconds before the export time",
            "length": sealed.len(),
            "now": EXPORTED_AT - 301,
            "expected": {"result": "error", "error": "header", "code": "not_yet_valid"},
        },
    ]);
    file
}

fn text_of(file: &Value) -> String {
    let mut text = serde_json::to_string_pretty(file).unwrap();
    text.push('\n');
    text
}

/// The outcome of opening as JSON, as the cases name it.
fn outcome(result: Result<Zeroizing<Vec<u8>>, ExportOpenError>) -> Value {
    match result {
        Ok(plaintext) => json!({"result": "ok", "plaintext": hex(&plaintext)}),
        Err(ExportOpenError::Header(err)) => {
            json!({"result": "error", "error": "header", "code": err.code()})
        }
        Err(err) => {
            let name = match err {
                ExportOpenError::WrongRequest => "wrong_request",
                ExportOpenError::WrongRecipient => "wrong_recipient",
                ExportOpenError::Malformed => "malformed",
                ExportOpenError::Tampered => "tampered",
                ExportOpenError::Incomplete => "incomplete",
                ExportOpenError::TrailingBytes => "trailing_bytes",
                ExportOpenError::Header(_) => unreachable!("matched above"),
            };
            json!({"result": "error", "error": name})
        }
    }
}

/// Opens every case of `file` from the JSON alone, as an independent
/// implementation would, and returns the cases whose outcome differs.
fn failing_cases(file: &Value) -> Vec<String> {
    let root = ws_crypto::VerifyingKey::from_bytes(&unhex(
        file["hub_root_key"]["verifying_key"].as_str().unwrap(),
    ))
    .unwrap();
    let seed: [u8; KEM_SEED_LEN] = unhex(file["recipient"]["seed"].as_str().unwrap())
        .try_into()
        .unwrap();
    let recipient = DecapsulationKey::from_random_seed(KemAlgorithm::MlKem1024, &seed);
    let account =
        AccountId::from_bytes(unhex(file["account"].as_str().unwrap()).try_into().unwrap());
    let request: [u8; 32] = unhex(file["request_id"].as_str().unwrap())
        .try_into()
        .unwrap();
    let request = ContentHash::from_bytes(&request).unwrap();
    let sealed = unhex(file["sealed_export"].as_str().unwrap());
    let mut failing = Vec::new();
    for case in file["cases"].as_array().unwrap() {
        let length = usize::try_from(case["length"].as_u64().unwrap()).unwrap();
        let now = UnixTime::from_secs(case["now"].as_u64().unwrap());
        let got = outcome(open_sealed_export(
            &sealed[..length],
            &recipient,
            HubKeyring::new(&root).unwrap(),
            ExpectedExport {
                account,
                request,
                recipient: recipient.encapsulation_key(),
            },
            now,
        ));
        if got != case["expected"] {
            failing.push(format!("{}: {got}", case["name"]));
        }
    }
    failing
}

/// The committed file, if its fixed part is what the generator gives and
/// its stream opens as every case says.
fn committed_if_current() -> Option<Value> {
    let text = std::fs::read_to_string(VECTOR_FILE).ok()?;
    let file: Value = serde_json::from_str(&text).ok()?;
    let fixed = fixed_part();
    let current = fixed
        .as_object()?
        .iter()
        .all(|(name, value)| file.get(name) == Some(value));
    let sealed = unhex(file["sealed_export"].as_str()?);
    let rebuilt = text_of(&file_with(
        &sealed,
        file["cases"][1]["length"].as_u64()? as usize,
    ));
    (current && rebuilt == text && failing_cases(&file).is_empty()).then_some(file)
}

#[test]
fn committed_vector_is_current() {
    if committed_if_current().is_some() {
        return;
    }
    if std::env::var_os("WS_PROTOCOL_WRITE_VECTORS").is_some() {
        let (sealed, last_frame) = seal();
        support::write_vector_file(VECTOR_FILE, &text_of(&file_with(&sealed, last_frame)));
        return;
    }
    panic!("{VECTOR_FILE} is out of date or does not open. Run: {REGENERATE}");
}

/// Runs every committed case from the JSON alone, and checks that the keys
/// in the file are the ones their seeds give.
#[test]
fn committed_vector_opens() {
    let text = support::vector_text(VECTOR_FILE, || {
        committed_if_current().map_or_else(
            || {
                let (sealed, last_frame) = seal();
                text_of(&file_with(&sealed, last_frame))
            },
            |file| text_of(&file),
        )
    });
    let file: Value = serde_json::from_str(&text).unwrap();
    for (name, key) in [("hub_root_key", hub_root()), ("directory_key", directory())] {
        assert_eq!(
            file[name]["verifying_key"],
            hex(key.verifying_key().as_bytes()),
            "{name}"
        );
    }
    assert_eq!(
        file["recipient"]["encapsulation_key"],
        hex(recipient().encapsulation_key().as_bytes())
    );
    assert_eq!(failing_cases(&file), Vec::<String>::new());
}
