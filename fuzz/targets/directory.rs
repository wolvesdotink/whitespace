//! What a client reads of the key directory: a payload after its structure
//! code, signed first, since the parser runs behind the signature. And the
//! export of an account, which the directory key signs too.

#![no_main]

use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use serde_json::Value;
use ws_crypto::{ContentHash, DecapsulationKey, KEM_SEED_LEN, KemAlgorithm, SigningKey};
use ws_fuzz::check;
use ws_fuzz::protocol::directory::{
    ACCOUNT, CERT_ISSUED, CERT_UNTIL, dkey, dkey_bytes, dkey_id, hub_cert_payload,
};
use ws_fuzz::protocol::{EnvelopeSpec, now, unhex};
use ws_protocol::directory::{
    DirectoryState, HubKeyring, RootKeyPins, SignedHubKeyCertificate, SignedProviderEntry,
    SignedRootKeyStatement,
};
use ws_protocol::identity::{
    ExpectedExport, SEALED_EXPORT_MAGIC, SignedExportHeader, open_sealed_export,
};
use ws_protocol::{AccountId, ENVELOPE_HEADER_LEN as HEADER_LEN, ProviderId, StructureType};

static HUB_ROOT: LazyLock<SigningKey> = LazyLock::new(|| dkey("hub-root"));
static DIRECTORY: LazyLock<SigningKey> = LazyLock::new(|| dkey("hub-directory"));
const PINNED: AccountId = AccountId::from_bytes(ACCOUNT);
static PROVIDER: LazyLock<ProviderId> =
    LazyLock::new(|| ProviderId::from_bytes(dkey_id("provider")));

/// The stored export of the vectors, for the key that opens it.
static RECIPIENT: LazyLock<DecapsulationKey> = LazyLock::new(|| {
    DecapsulationKey::from_random_seed(KemAlgorithm::MlKem1024, &[0x73; KEM_SEED_LEN])
});
static REQUEST: LazyLock<ContentHash> = LazyLock::new(|| {
    let vector: Value = serde_json::from_str(include_str!(
        "../../crates/ws-protocol/tests/vectors/identity-export-v1.json"
    ))
    .expect("JSON");
    let id = unhex(vector["request_id"].as_str().expect("a request id"));
    ContentHash::from_bytes(&id).expect("a hash")
});

/// What a client holds before the answer: the hub's directory key, and the
/// root key of one account.
static HELD: LazyLock<DirectoryState> = LazyLock::new(|| {
    let mut keyring = HubKeyring::new(HUB_ROOT.verifying_key()).expect("a root key");
    let key = dkey_bytes("hub-directory");
    let certificate = hub_cert_payload(3, &key, CERT_ISSUED, CERT_UNTIL, 1, 0);
    let certificate = EnvelopeSpec::new(StructureType::HubKeyCertificate, certificate, &HUB_ROOT);
    let added = keyring.add(&certificate.build(), now());
    added.expect("a certificate");
    let mut pins = RootKeyPins::new();
    let pinned = pins.insert(PINNED, dkey("root").verifying_key());
    pinned.expect("a root key");
    DirectoryState::new(keyring, pins)
});

fuzz_target!(|data: &[u8]| {
    let Some((&code, payload)) = data.split_first() else {
        return;
    };
    let now = now();
    let keyring = HELD.keyring();
    match code {
        22 => check(StructureType::ExportHeader, &DIRECTORY, payload, |bytes| {
            let header = SignedExportHeader::from_bytes(bytes)?;
            let verified = header.verify(keyring, now)?;
            let again = verified.contents().sign(&DIRECTORY);
            Ok(again.map(|again| again.as_bytes()[HEADER_LEN..][..payload.len()].to_vec()))
        }),
        48 => check(
            StructureType::HubKeyCertificate,
            &HUB_ROOT,
            payload,
            |bytes| {
                let _ = keyring.clone().add(bytes, now);
                let certificate = SignedHubKeyCertificate::from_bytes(bytes)?;
                let verified = certificate.verify(HUB_ROOT.verifying_key(), now)?;
                Ok(verified.contents().to_payload_bytes())
            },
        ),
        49 => check(StructureType::KeyStanding, &DIRECTORY, payload, |bytes| {
            let mut state = HELD.clone();
            let _ = state.resolve([bytes], now);
            // What a client stores of a revocation is what it reads again.
            for record in state.revocation_evidence() {
                let restored = HELD.clone().restore_revocation(&record, now);
                restored.expect("the evidence of a state");
            }
            let verified = HELD.clone().verify_standing(bytes, now)?;
            Ok(verified.contents().to_payload_bytes())
        }),
        50 => check(
            StructureType::RootKeyStatement,
            &DIRECTORY,
            payload,
            |bytes| {
                let statement = SignedRootKeyStatement::from_bytes(bytes)?;
                let verified = HELD.clone().pin(&PINNED, &statement, &[], now)?;
                Ok(verified.contents().to_payload_bytes())
            },
        ),
        51 => check(StructureType::ProviderEntry, &DIRECTORY, payload, |bytes| {
            let entry = SignedProviderEntry::from_bytes(bytes)?;
            let verified = entry.verify(keyring, &PROVIDER, now)?;
            Ok(verified.contents().to_payload_bytes())
        }),
        // A whole export as the hub sends it. Its header is one of the above.
        _ if data.starts_with(&SEALED_EXPORT_MAGIC) => {
            let expected = ExpectedExport {
                account: PINNED,
                request: *REQUEST,
                recipient: RECIPIENT.encapsulation_key(),
            };
            let _ = open_sealed_export(data, &RECIPIENT, keyring.clone(), expected, now);
        }
        // Stored evidence, as it is.
        _ => drop(HELD.clone().restore_revocation(data, now)),
    }
});
