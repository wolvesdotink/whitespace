//! A published post with everything a viewer needs to verify it, built
//! deterministically from test seeds: the hub's keys, its key directory
//! answers and its publication record.
//!
//! The hub does not serve signed directory answers yet (see the posts
//! module README), so the tests play the hub's directory role here with
//! keys they generate.

#![allow(dead_code)] // Each test target uses part of it.

use serde_json::{Value, json};
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::directory::{
    HubKeyCertificate, HubKeyRole, HubKeyState, KeyStanding, Revocation, RootKeyStatement,
    SignedKeyStanding,
};
use ws_protocol::identity::{
    DeviceCertificate, DeviceRevocation, SignedDeviceCertificate, SignedDeviceRevocation,
};
use ws_protocol::post::{Block, LanguageTag, Post, Publication, Receipts, TextBlock};
use ws_protocol::{
    AccountId, ContentId, ENVELOPE_MAGIC, ENVELOPE_VERSION, KeyId, StructureType, UnixTime,
};

/// The time the fixture is made for.
pub const NOW: u64 = 1_800_000_000;

/// An obvious test seed.
fn key(algorithm: SignatureAlgorithm, byte: u8) -> SigningKey {
    SigningKey::from_random_seed(algorithm, &[byte; 32])
}

/// An envelope of `structure` around `payload`, signed deterministically.
pub fn envelope(structure: StructureType, payload: &[u8], signer: &SigningKey) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&ENVELOPE_MAGIC);
    out.push(ENVELOPE_VERSION);
    out.push(structure.code());
    out.extend_from_slice(KeyId::of(signer.verifying_key()).as_bytes());
    out.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_be_bytes());
    out.extend_from_slice(payload);
    let signature = signer
        .sign_deterministic(&structure.context(), &out)
        .unwrap();
    out.extend_from_slice(signature.as_bytes());
    out
}

fn t(offset: i64) -> UnixTime {
    UnixTime::from_secs(NOW.checked_add_signed(offset).unwrap())
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

/// One published post and the answers that let a viewer verify it.
pub struct Published {
    pub post: Vec<u8>,
    pub post_id: ContentId,
    pub record: Vec<u8>,
    pub standing: Vec<u8>,
    pub device_key_id: KeyId,
}

/// Everything the fixture holds.
pub struct Fixture {
    pub hub_root_key: Vec<u8>,
    pub hub_key_certificates: Vec<Vec<u8>>,
    pub account: AccountId,
    pub account_root_key: Vec<u8>,
    pub root_key_statement: Vec<u8>,
    /// A post by a device key in good standing.
    pub active: Published,
    /// A post by a device key that the root key revoked before the hub
    /// received the post.
    pub revoked: Published,
}

impl Fixture {
    pub fn build() -> Self {
        let hub_root = key(SignatureAlgorithm::MlDsa87, 0xa1);
        let directory = key(SignatureAlgorithm::MlDsa65, 0xa2);
        let media = key(SignatureAlgorithm::MlDsa65, 0xa3);
        let account_root = key(SignatureAlgorithm::MlDsa87, 0xb1);
        let device = key(SignatureAlgorithm::MlDsa65, 0xb2);
        let lost_device = key(SignatureAlgorithm::MlDsa65, 0xb3);
        let account = AccountId::from_bytes([0xac; 16]);

        let hub_key_certificate = |role, key: &SigningKey| {
            let certificate = HubKeyCertificate::new(
                role,
                key.verifying_key(),
                t(-86_400),
                t(30 * 86_400),
                HubKeyState::Active,
            )
            .unwrap();
            envelope(
                StructureType::HubKeyCertificate,
                &certificate.to_payload_bytes().unwrap(),
                &hub_root,
            )
        };
        let hub_key_certificates = vec![
            hub_key_certificate(HubKeyRole::Directory, &directory),
            hub_key_certificate(HubKeyRole::Media, &media),
        ];

        let statement =
            RootKeyStatement::new(account, account_root.verifying_key(), t(-3_600), t(-60))
                .unwrap();
        let root_key_statement = envelope(
            StructureType::RootKeyStatement,
            &statement.to_payload_bytes().unwrap(),
            &directory,
        );

        let certificate = |device: &SigningKey| {
            let c = DeviceCertificate::new(account, device.verifying_key(), t(-3_000)).unwrap();
            let bytes = envelope(
                StructureType::DeviceCertificate,
                &c.to_payload_bytes().unwrap(),
                &account_root,
            );
            SignedDeviceCertificate::from_bytes(&bytes).unwrap()
        };
        let standing = |device: &SigningKey, revocation: Option<(UnixTime, Revocation)>| {
            let answer =
                KeyStanding::new(account, t(-60), t(-2_900), certificate(device), revocation)
                    .unwrap();
            let bytes = envelope(
                StructureType::KeyStanding,
                &answer.to_payload_bytes().unwrap(),
                &directory,
            );
            SignedKeyStanding::from_bytes(&bytes).unwrap();
            bytes
        };
        let publish = |device: &SigningKey, text: &str, standing: Vec<u8>| {
            let post = Post::new(
                account,
                t(-600),
                None,
                vec![Block::Text(TextBlock::new(text).unwrap())],
            )
            .unwrap()
            .with_language(Some(LanguageTag::parse("en").unwrap()));
            let post = envelope(
                StructureType::Post,
                &post.to_payload_bytes().unwrap(),
                device,
            );
            let post_id = ContentId::of(&post);
            let record =
                Publication::new(post_id, account, Receipts::new(t(-500), None), t(-400)).unwrap();
            let record = envelope(
                StructureType::Publication,
                &record.to_payload_bytes().unwrap(),
                &media,
            );
            Published {
                post,
                post_id,
                record,
                standing,
                device_key_id: KeyId::of(device.verifying_key()),
            }
        };

        let active = publish(&device, "Hello from the fixture.", standing(&device, None));

        let revocation =
            DeviceRevocation::new(account, KeyId::of(lost_device.verifying_key()), t(-1_000));
        let revocation = SignedDeviceRevocation::from_bytes(&envelope(
            StructureType::DeviceRevocation,
            &revocation.to_payload_bytes().unwrap(),
            &account_root,
        ))
        .unwrap();
        // R is before the receipt time of the post: the post does not count.
        let revoked = publish(
            &lost_device,
            "Posted from a lost phone.",
            standing(
                &lost_device,
                Some((t(-900), Revocation::Device(revocation))),
            ),
        );

        Self {
            hub_root_key: hub_root.verifying_key().as_bytes().to_vec(),
            hub_key_certificates,
            account,
            account_root_key: account_root.verifying_key().as_bytes().to_vec(),
            root_key_statement,
            active,
            revoked,
        }
    }

    /// The fixture as JSON, every byte string in hex. `packages/crypto`
    /// runs its viewer tests on the committed copy.
    pub fn to_json(&self) -> Value {
        let published = |p: &Published| {
            json!({
                "post": hex(&p.post),
                "post_id": p.post_id.to_text(),
                "record": hex(&p.record),
                "standing": hex(&p.standing),
                "device_key_id": hex(p.device_key_id.as_bytes()),
            })
        };
        json!({
            "about": "A published post and the hub answers a viewer needs, signed deterministically from test seeds by crates/ws-ffi/tests/viewer.rs. Regenerate with WS_FFI_WRITE_FIXTURES=1 cargo test -p ws-ffi --test viewer.",
            "now": NOW,
            "hub_root_key": hex(&self.hub_root_key),
            "hub_key_certificates": self.hub_key_certificates.iter().map(|c| hex(c)).collect::<Vec<_>>(),
            "account": hex(self.account.as_bytes()),
            "account_root_key": hex(&self.account_root_key),
            "root_key_statement": hex(&self.root_key_statement),
            "active": published(&self.active),
            "revoked": published(&self.revoked),
        })
    }
}
