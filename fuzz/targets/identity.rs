//! What people and their devices sign about an account, before the hub or
//! another device trusts it. A payload comes after its structure code. The
//! parser runs behind the signature, so each payload is signed first. The
//! codes below 3 are bytes that carry no envelope.

#![no_main]

use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use ws_crypto::{DecapsulationKey, KEM_SEED_LEN, KemAlgorithm, SigningKey};
use ws_fuzz::check;
use ws_fuzz::protocol::{account, identity_key, now, other_account};
use ws_protocol::directory::RootKeyChain;
use ws_protocol::identity::{
    Audience, CanonicalQuery, HttpRequest, KeyShare, ROOT_KEY_ACCEPTANCE_CONTEXT, RequestSignature,
    RootKeyReplacement, SignedAccountDeletion, SignedDeviceCertificate, SignedDeviceRevocation,
    SignedMlsKeyCertificate, SignedReceivingKey, SignedRootKeyChange, SignedRootKeyReplacement,
    SignedSignOut,
};
use ws_protocol::post::KeyStatus;
use ws_protocol::{ENVELOPE_HEADER_LEN as HEADER_LEN, StructureType};

static ROOT: LazyLock<SigningKey> = LazyLock::new(|| identity_key("root"));
static NEXT_ROOT: LazyLock<SigningKey> = LazyLock::new(|| identity_key("other-root"));
static DEVICE: LazyLock<SigningKey> = LazyLock::new(|| identity_key("device"));
static HUB: LazyLock<Audience> =
    LazyLock::new(|| Audience::of(identity_key("hub").verifying_key()));

/// The key inside the shares of the vectors, and the member that opens them.
static OTHER_DEVICE: LazyLock<SigningKey> = LazyLock::new(|| identity_key("other-device"));
static RECIPIENT: LazyLock<DecapsulationKey> = LazyLock::new(|| {
    DecapsulationKey::from_random_seed(KemAlgorithm::MlKem1024, &[0x81; KEM_SEED_LEN])
});

/// Where the root keys of a change lie in its payload, and where its devices
/// begin.
const OLD_KEY: usize = 1 + 32 + 16;
const KEY_LEN: usize = 1 + 2592;
const DEVICES: usize = OLD_KEY + 2 * KEY_LEN + 32 + 8;

/// The payload of a change or a replacement with the keys of this target, and
/// where the extensions begin. `None` if it ends before.
fn between_own_keys(payload: &[u8]) -> Option<(Vec<u8>, usize)> {
    let mut payload = payload.to_vec();
    let count = payload.get(DEVICES..DEVICES + 2)?;
    let count = usize::from(u16::from_be_bytes([count[0], count[1]]));
    let extensions = DEVICES + 2 + count * 33;
    payload.get(extensions..)?;
    payload[OLD_KEY..][..KEY_LEN].copy_from_slice(ROOT.verifying_key().as_bytes());
    payload[OLD_KEY + KEY_LEN..][..KEY_LEN].copy_from_slice(NEXT_ROOT.verifying_key().as_bytes());
    Some((payload, extensions))
}

/// A client reads a change once more, as a step of the account's chain.
fn check_chain(envelope: &[u8]) {
    let chain = RootKeyChain::verify(&account(), ROOT.verifying_key(), &[envelope], &HUB, now());
    if let Ok(chain) = chain {
        assert!(chain.root_key() == NEXT_ROOT.verifying_key());
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&code, payload)) = data.split_first() else {
        return;
    };
    let (root, device) = (ROOT.verifying_key(), DEVICE.verifying_key());
    let (account, now) = (&account(), now());
    match code {
        0 => {
            if let Ok(query) = std::str::from_utf8(payload) {
                let _ = CanonicalQuery::parse(query);
            }
        }
        1 => {
            if let Ok(signature) = RequestSignature::from_header_values([payload]) {
                assert!(signature.to_header_value().as_bytes() == payload);
                let request = HttpRequest::new("GET", "/v1/feed", "", b"");
                let _ = signature.verify(device, account, &HUB, &request, now);
            }
        }
        2 => {
            if let Ok(share) = KeyShare::from_bytes(payload) {
                assert!(share.as_bytes() == payload);
                let _ = share.open(&other_account(), OTHER_DEVICE.verifying_key(), &RECIPIENT);
            }
        }
        16 => check(StructureType::DeviceCertificate, &ROOT, payload, |bytes| {
            let verified =
                SignedDeviceCertificate::from_bytes(bytes)?.verify(root, account, now)?;
            Ok(verified.contents().to_payload_bytes())
        }),
        17 => check(StructureType::DeviceRevocation, &ROOT, payload, |bytes| {
            let verified = SignedDeviceRevocation::from_bytes(bytes)?.verify(root, account, now)?;
            Ok(verified.contents().to_payload_bytes())
        }),
        18 => check(StructureType::SignOut, &DEVICE, payload, |bytes| {
            let verified = SignedSignOut::from_bytes(bytes)?.verify(device, account, now)?;
            Ok(verified.contents().to_payload_bytes())
        }),
        19 => check(
            StructureType::MlsKeyCertificate,
            &DEVICE,
            payload,
            |bytes| {
                let verified = SignedMlsKeyCertificate::from_bytes(bytes)?.verify(
                    device,
                    account,
                    KeyStatus::Active,
                    now,
                )?;
                Ok(verified.contents().to_payload_bytes())
            },
        ),
        21 => check(StructureType::AccountDeletion, &ROOT, payload, |bytes| {
            let verified =
                SignedAccountDeletion::from_bytes(bytes)?.verify(root, account, &HUB, now)?;
            Ok(verified.contents().to_payload_bytes())
        }),
        23 => check(StructureType::ReceivingKey, &DEVICE, payload, |bytes| {
            let verified = SignedReceivingKey::from_bytes(bytes)?.verify(
                device,
                account,
                KeyStatus::Active,
                now,
            )?;
            Ok(verified.contents().to_payload_bytes())
        }),
        // Both have the layout of a replacement here: a change has the new
        // key's signature before its extensions, over all the rest.
        20 | 24 => {
            let Some((mut payload, extensions)) = between_own_keys(payload) else {
                return;
            };
            if code == 24 {
                let structure = StructureType::RootKeyReplacement;
                check(structure, &NEXT_ROOT, &payload, |bytes| {
                    check_chain(bytes);
                    let verified = SignedRootKeyReplacement::from_bytes(bytes)?;
                    let verified = verified.verify(account, &HUB, now)?;
                    let fields = verified.contents().fields().clone();
                    let again = RootKeyReplacement::sign(fields, root, &NEXT_ROOT);
                    Ok(again.map(|again| again.as_bytes()[HEADER_LEN..][..payload.len()].to_vec()))
                })
            } else {
                let accepted = NEXT_ROOT.sign_deterministic(&ROOT_KEY_ACCEPTANCE_CONTEXT, &payload);
                let accepted = accepted.expect("sign").as_bytes().to_vec();
                payload.splice(extensions..extensions, accepted);
                check(StructureType::RootKeyChange, &ROOT, &payload, |bytes| {
                    check_chain(bytes);
                    let verified = SignedRootKeyChange::from_bytes(bytes)?;
                    let verified = verified.verify(root, account, &HUB, now)?;
                    Ok(verified.contents().to_payload_bytes())
                })
            }
        }
        _ => {}
    }
});
