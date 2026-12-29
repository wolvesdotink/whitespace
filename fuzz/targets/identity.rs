//! What people and their devices sign about an account, before the hub or
//! another device trusts it. A payload comes after its structure code. The
//! parser runs behind the signature, so each payload is signed first. The
//! codes below 6 are bytes that carry no envelope, and what a hub answers to
//! a sign-in, and the text of an approval code.

#![no_main]

use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use ws_crypto::{DecapsulationKey, KEM_SEED_LEN, KemAlgorithm, SigningKey};
use ws_fuzz::check;
use ws_fuzz::protocol::directory::{
    ACCOUNT, ANSWERED, CERT_ISSUED, CERT_UNTIL, CERTIFIED_AT, dkey, dkey_bytes, envelope,
    hub_cert_payload, root_payload,
};
use ws_fuzz::protocol::{EnvelopeSpec, account, identity_key, now, other_account};
use ws_protocol::directory::{HubKeyring, RootKeyChain, SignInAnswer, open_account};
use ws_protocol::identity::{
    ApprovalCode, Audience, CanonicalQuery, EarlierBackups, HttpRequest, KeyShare, Opener, OpenerShare,
    ROOT_KEY_ACCEPTANCE_CONTEXT, RequestSignature, RootKeyChangeFields, RootKeyRecovery, RootKeyReplacement, SignedAccountDeletion,
    SignedDeviceCertificate, SignedDeviceRevocation, SignedMlsKeyCertificate, SignedOpenerRequest,
    SignedOpeners, SignedReceivingKey, SignedRecoveryConsent, SignedRootKeyChange,
    SignedRootKeyRecovery, SignedRootKeyReplacement, SignedSignOut,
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

/// The passkey of the vectors, which knows the account's true root key.
static OPENER: LazyLock<Opener> = LazyLock::new(|| Opener::from_secret(&[0xe1; 32]));

struct DishonestHub {
    keyring: HubKeyring,
    root: SigningKey,
    share: Vec<u8>,
    statement: Vec<u8>,
}

static DISHONEST_HUB: LazyLock<DishonestHub> = LazyLock::new(|| {
    let mut keyring = HubKeyring::new(dkey("hub-root").verifying_key()).expect("a root key");
    let key = dkey_bytes("hub-directory");
    let payload = hub_cert_payload(3, &key, CERT_ISSUED, CERT_UNTIL, 1, 0);
    let certificate = envelope(StructureType::HubKeyCertificate, payload, "hub-root");
    keyring.add(&certificate, now()).expect("a certificate");
    let root = dkey("other-root");
    let share = OpenerShare::seal(account(), &root, OPENER.public_key()).expect("a share");
    let payload = root_payload(ACCOUNT, &dkey_bytes("other-root"), CERTIFIED_AT, ANSWERED);
    DishonestHub {
        keyring,
        root,
        share: share.as_bytes().to_vec(),
        statement: envelope(StructureType::RootKeyStatement, payload, "hub-directory"),
    }
});

/// Where the root keys of a change lie in its payload, and where its devices
/// begin.
const OLD_KEY: usize = 1 + 32 + 16;
const KEY_LEN: usize = 1 + 2592;
const DEVICES: usize = OLD_KEY + 2 * KEY_LEN + 32 + 8;

/// The payload of a change, a replacement or a recovery with the keys of this target, and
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

/// A client reads a change once more, as the only step of the account's chain:
/// it takes what the hub took, `fields`, if that names no step before it.
fn check_chain(envelope: &[u8], fields: Option<&RootKeyChangeFields>) {
    let next = NEXT_ROOT.verifying_key();
    let chain = RootKeyChain::verify(&account(), next, &[envelope], &HUB, now());
    assert!(chain.is_ok() == fields.is_some_and(|fields| fields.previous_change.is_none()));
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
        3 => {
            if let Ok(share) = OpenerShare::from_bytes(payload) {
                assert!(share.as_bytes() == payload);
                let _ = OPENER.open_share(&share, account, root);
            }
        }
        6 => {
            if let Ok(earlier) = EarlierBackups::from_bytes(payload) {
                assert!(earlier.as_bytes() == payload);
                let _ = earlier.open(account, &ROOT);
            }
        }
        // A hub that made a root secret of its own: no list that it signs with
        // it opens the account, whatever true entries stand in the list.
        4 => {
            let hub = &*DISHONEST_HUB;
            let list = EnvelopeSpec::new(StructureType::Openers, payload.to_vec(), &hub.root);
            let answer = SignInAnswer {
                share: &hub.share,
                openers: &list.build(),
                statement: &hub.statement,
                changes: &[],
            };
            assert!(open_account(&OPENER, &answer, &hub.keyring, now).is_err());
        }
        5 => {
            if let Some(code) = std::str::from_utf8(payload).ok()
                && let Ok(read) = ApprovalCode::from_text(code)
            {
                assert!(*read.to_text() == code);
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
        27 => check(StructureType::Openers, &ROOT, payload, |bytes| {
            let verified =
                SignedOpeners::from_bytes(bytes)?.verify(root, account, &HUB, None, now)?;
            Ok(verified.contents().to_payload_bytes())
        }),
        28 => check(StructureType::RecoveryConsent, &ROOT, payload, |bytes| {
            let signed = SignedRecoveryConsent::from_bytes(bytes)?;
            let verified = signed.verify(root, account, &HUB, None, now)?;
            Ok(verified.contents().to_payload_bytes())
        }),
        // The consent inside is signed: only the one of the vectors gets
        // through its check, and all others stop there.
        29 => {
            let Some((payload, _)) = between_own_keys(payload) else {
                return;
            };
            let structure = StructureType::RootKeyRecovery;
            check(structure, &NEXT_ROOT, &payload, |bytes| {
                let verified = SignedRootKeyRecovery::from_bytes(bytes)?;
                let verified = verified.verify(account, &HUB, now);
                check_chain(bytes, verified.as_ref().ok().map(|v| v.contents().fields()));
                let verified = verified?;
                let recovery = verified.contents();
                let (fields, consent) = (recovery.fields().clone(), recovery.consent().clone());
                let again = RootKeyRecovery::sign(fields, root, consent, &NEXT_ROOT);
                Ok(again.map(|again| again.as_bytes()[HEADER_LEN..][..payload.len()].to_vec()))
            })
        }
        30 => check(StructureType::OpenerRequest, &DEVICE, payload, |bytes| {
            let signed = SignedOpenerRequest::from_bytes(bytes)?;
            let verified = signed.verify(device, account, &HUB, KeyStatus::Active, root, now)?;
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
                    let verified = SignedRootKeyReplacement::from_bytes(bytes)?;
                    let verified = verified.verify(account, &HUB, now);
                    check_chain(bytes, verified.as_ref().ok().map(|v| v.contents().fields()));
                    let verified = verified?;
                    let fields = verified.contents().fields().clone();
                    let again = RootKeyReplacement::sign(fields, root, &NEXT_ROOT);
                    Ok(again.map(|again| again.as_bytes()[HEADER_LEN..][..payload.len()].to_vec()))
                })
            } else {
                let accepted = NEXT_ROOT.sign_deterministic(&ROOT_KEY_ACCEPTANCE_CONTEXT, &payload);
                let accepted = accepted.expect("sign").as_bytes().to_vec();
                payload.splice(extensions..extensions, accepted);
                check(StructureType::RootKeyChange, &ROOT, &payload, |bytes| {
                    let verified = SignedRootKeyChange::from_bytes(bytes)?;
                    let verified = verified.verify(root, account, &HUB, now);
                    check_chain(bytes, verified.as_ref().ok().map(|v| v.contents().fields()));
                    let verified = verified?;
                    Ok(verified.contents().to_payload_bytes())
                })
            }
        }
        _ => {}
    }
});
