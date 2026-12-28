//! What a device reads of a message backup that the hub kept for it, and the
//! messages in it, which another member wrote. A payload comes after its
//! structure code and is signed first, since the parser runs behind the
//! signature. The codes below 3 are bytes that carry no envelope.

#![no_main]

use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use ws_crypto::{DecapsulationKey, SigningKey, SymmetricKey};
use ws_fuzz::check;
use ws_fuzz::protocol::{account, identity_key, now};
use ws_protocol::backup::{
    BackupIndex, BackupLine, BackupPart, SealedBackupIndex, SignedBackupIndex, seal_backup_part,
};
use ws_protocol::identity::{SignedBackupKey, backup_key_pair};
use ws_protocol::{ContentId, StructureType, message};

static ROOT: LazyLock<SigningKey> = LazyLock::new(|| identity_key("root"));
static DEVICE: LazyLock<SigningKey> = LazyLock::new(|| identity_key("device"));
static PAIR: LazyLock<DecapsulationKey> =
    LazyLock::new(|| backup_key_pair(&ROOT).expect("a root key"));

/// The lines of a part with this plaintext. A device reads it behind the
/// seal, so it is sealed first.
fn lines_of(plaintext: &[u8]) -> Option<Vec<BackupLine>> {
    let key = SymmetricKey::from_random_bytes(&[0x40; 32]);
    let sealed = key.seal(plaintext, b"whitespace/messaging/v1/backup-part");
    let sealed = sealed.expect("seal");
    let size = u32::try_from(sealed.len()).expect("a short input");
    let part = BackupPart::new(ContentId::of(&sealed), key, size).ok()?;
    part.open(&sealed).ok()
}

/// A message that was read is read alike when it is written again.
fn read_message(plaintext: &[u8]) {
    if let Ok(message) = message::read(plaintext)
        && let Ok(again) = message.to_plaintext()
    {
        assert!(message::read(&again).as_ref() == Ok(&message));
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&code, payload)) = data.split_first() else {
        return;
    };
    let (account, now) = (&account(), now());
    match code {
        0 => {
            let Some(lines) = lines_of(payload) else {
                return;
            };
            lines.iter().for_each(|line| read_message(&line.plaintext));
            if !lines.is_empty() {
                let (part, sealed, taken) = seal_backup_part(&lines).expect("lines of a part");
                let again = part.open(&sealed).expect("a part");
                assert!(again == lines[..taken]);
            }
        }
        1 => {
            if let Ok(sealed) = SealedBackupIndex::from_bytes(payload) {
                assert!(sealed.as_bytes() == payload);
                let _ = sealed.open(&PAIR);
            }
        }
        2 => read_message(payload),
        25 => check(StructureType::BackupKey, &ROOT, payload, |bytes| {
            let signed = SignedBackupKey::from_bytes(bytes)?;
            let verified = signed.verify(ROOT.verifying_key(), account, None, now)?;
            Ok(verified.contents().to_payload_bytes())
        }),
        // Its bytes are not compared with the input, since a reader drops the
        // extensions that it does not know.
        26 => check(StructureType::BackupIndex, &DEVICE, payload, |bytes| {
            let signed = SignedBackupIndex::from_bytes(bytes)?;
            let verified = signed.verify(DEVICE.verifying_key(), account, now)?;
            let written = verified.contents().to_payload_bytes().expect("an index");
            let again = BackupIndex::from_payload_bytes(&written).expect("an index");
            assert!(again.to_payload_bytes() == Ok(written));
            Ok(Ok(payload.to_vec()))
        }),
        _ => {}
    }
});
