//! A published post with everything a viewer needs to verify it, built
//! deterministically from test seeds: the hub's keys, its key directory
//! answers and its publication record.
//!
//! The hub does not serve signed directory answers yet (see the posts
//! module README), so the tests play the hub's directory role here with
//! keys they generate.

#![allow(dead_code, reason = "each test target uses part of these helpers")]

use serde_json::{Value, json};
use ws_crypto::{SignatureAlgorithm, SigningKey, VerifyingKey};
use ws_protocol::directory::{
    HubKeyCertificate, HubKeyRole, HubKeyState, KeyStanding, ProviderEntry, Revocation,
    RootKeyStatement, SignedKeyStanding,
};
use ws_protocol::identity::{
    DeviceCertificate, DeviceRevocation, SignedDeviceCertificate, SignedDeviceRevocation,
};
use ws_protocol::post::{
    AspectRatio, Block, ImageBlock, LanguageTag, Post, Publication, Receipts, TextBlock,
};
use ws_protocol::story::{Story, StoryContent};
use ws_protocol::{
    AccountId, ContentId, ENVELOPE_MAGIC, ENVELOPE_VERSION, KeyId, Manifest, MediaType,
    ObjectEntry, ObjectRole, ProviderId, StructureType, UnixTime,
};

/// The time the fixture is made for.
pub const NOW: u64 = 1_800_000_000;

/// An obvious test seed.
fn key(algorithm: SignatureAlgorithm, byte: u8) -> SigningKey {
    SigningKey::from_random_seed(algorithm, &[byte; 32])
}

/// The stored form of the root key made from the seed byte `byte`.
pub fn stored_root_key(byte: u8) -> Vec<u8> {
    [b"wsks\x01\x01".as_slice(), &[byte; 32]].concat()
}

/// The recovery phrase of a stored root key: every build of the client core
/// opens it, while a phone opens only what it stored itself.
fn phrase(stored: &[u8]) -> String {
    ws_ffi::RootKey::restore(stored)
        .unwrap()
        .phrase()
        .to_string()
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

/// The latest time the WebAssembly adapter of `ws-ffi` takes and returns,
/// 9999-12-31T23:59:59Z. `packages/crypto` checks the conversion of
/// protocol times at this bound with the boundary fixture.
pub const MAX_JS_TIME: u64 = 253_402_300_799;

/// `now` moved by `offset` seconds.
fn at(now: u64, offset: i64) -> UnixTime {
    UnixTime::from_secs(now.checked_add_signed(offset).unwrap())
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
    /// The manifest the post names, for a post with images.
    pub manifest: Option<Vec<u8>>,
}

/// One published image story and the answers that let a viewer verify it.
pub struct PublishedStory {
    pub story: Vec<u8>,
    pub story_id_text: String,
    pub record: Vec<u8>,
    pub manifest: Vec<u8>,
    pub standing: Vec<u8>,
    pub image_original: String,
}

/// Everything the fixture holds.
pub struct Fixture {
    pub hub_root_key: Vec<u8>,
    pub hub_key_certificates: Vec<Vec<u8>>,
    pub account: AccountId,
    pub account_root_key: Vec<u8>,
    pub root_key_statement: Vec<u8>,
    /// The stored form of the root key that takes over in the tests of root
    /// key changes, and the statement that names it.
    pub successor_root_key: Vec<u8>,
    pub successor_statement: Vec<u8>,
    /// A post by a device key in good standing.
    pub active: Published,
    /// A post by a device key that the root key revoked before the hub
    /// received the post.
    pub revoked: Published,
    /// A post with text and an image, by the device key in good standing,
    /// with the manifest it names.
    pub image: Published,
    /// An image story by the device key in good standing, with its
    /// expiring manifest and publication record.
    pub image_story: PublishedStory,
    /// As `image_story`, with a manifest that expires at `NOW` plus 600
    /// seconds. Not in the JSON.
    pub short_story: PublishedStory,
}

/// The seed bytes of the account's root key and of its successor.
pub const ACCOUNT_ROOT: u8 = 0xb1;
const SUCCESSOR: u8 = 0xb4;

/// The seeded keys every fixture signs with.
struct Keys {
    hub_root: SigningKey,
    directory: SigningKey,
    media: SigningKey,
    account_root: SigningKey,
    device: SigningKey,
    lost_device: SigningKey,
    account: AccountId,
}

impl Keys {
    fn new() -> Self {
        Self {
            hub_root: key(SignatureAlgorithm::MlDsa87, 0xa1),
            directory: key(SignatureAlgorithm::MlDsa65, 0xa2),
            media: key(SignatureAlgorithm::MlDsa65, 0xa3),
            account_root: key(SignatureAlgorithm::MlDsa87, ACCOUNT_ROOT),
            device: key(SignatureAlgorithm::MlDsa65, 0xb2),
            lost_device: key(SignatureAlgorithm::MlDsa65, 0xb3),
            account: AccountId::from_bytes([0xac; 16]),
        }
    }

    /// The keys of another account on the same hub.
    fn other_account() -> Self {
        Self {
            account_root: key(SignatureAlgorithm::MlDsa87, 0xc1),
            device: key(SignatureAlgorithm::MlDsa65, 0xc2),
            lost_device: key(SignatureAlgorithm::MlDsa65, 0xc3),
            account: AccountId::from_bytes([0xbd; 16]),
            ..Self::new()
        }
    }

    /// The hub key certificates of the directory and media keys, valid
    /// from a day before `now` to 30 days after it.
    fn hub_key_certificates(&self, now: u64) -> Vec<Vec<u8>> {
        let certificate = |role, key: &SigningKey| {
            let certificate = HubKeyCertificate::new(
                role,
                key.verifying_key(),
                at(now, -86_400),
                at(now, 30 * 86_400),
                HubKeyState::Active,
            )
            .unwrap();
            envelope(
                StructureType::HubKeyCertificate,
                &certificate.to_payload_bytes().unwrap(),
                &self.hub_root,
            )
        };
        vec![
            certificate(HubKeyRole::Directory, &self.directory),
            certificate(HubKeyRole::Media, &self.media),
        ]
    }

    fn root_key_statement(&self, now: u64) -> Vec<u8> {
        self.statement_naming(self.account_root.verifying_key(), now)
    }

    fn statement_naming(&self, root_key: &VerifyingKey, now: u64) -> Vec<u8> {
        let statement =
            RootKeyStatement::new(self.account, root_key, at(now, -3_600), at(now, -60)).unwrap();
        envelope(
            StructureType::RootKeyStatement,
            &statement.to_payload_bytes().unwrap(),
            &self.directory,
        )
    }

    fn certificate(&self, now: u64, device: &SigningKey) -> SignedDeviceCertificate {
        let c =
            DeviceCertificate::new(self.account, device.verifying_key(), at(now, -3_000)).unwrap();
        let bytes = envelope(
            StructureType::DeviceCertificate,
            &c.to_payload_bytes().unwrap(),
            &self.account_root,
        );
        SignedDeviceCertificate::from_bytes(&bytes).unwrap()
    }

    fn standing(
        &self,
        now: u64,
        device: &SigningKey,
        revocation: Option<(UnixTime, Revocation)>,
    ) -> Vec<u8> {
        let answer = KeyStanding::new(
            self.account,
            at(now, -60),
            at(now, -2_900),
            self.certificate(now, device),
            revocation,
        )
        .unwrap();
        let bytes = envelope(
            StructureType::KeyStanding,
            &answer.to_payload_bytes().unwrap(),
            &self.directory,
        );
        SignedKeyStanding::from_bytes(&bytes).unwrap();
        bytes
    }

    /// A post of `text` by `device`, created, received and published at
    /// the offsets of `times` from `now`.
    fn publish(
        &self,
        now: u64,
        device: &SigningKey,
        text: &str,
        times: [i64; 3],
        standing: Vec<u8>,
    ) -> Published {
        let [created, received, published] = times;
        let post = Post::new(
            self.account,
            at(now, created),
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
        let record = Publication::new(
            post_id,
            self.account,
            Receipts::new(at(now, received), None),
            at(now, published),
        )
        .unwrap();
        let record = envelope(
            StructureType::Publication,
            &record.to_payload_bytes().unwrap(),
            &self.media,
        );
        Published {
            post,
            post_id,
            record,
            standing,
            device_key_id: KeyId::of(device.verifying_key()),
            manifest: None,
        }
    }

    /// A post of `text` and one square image with `alt_text` by `device`,
    /// naming a manifest of that image which `device` signed, created
    /// 700 seconds before `now` and received 650 seconds before it. The
    /// post is created, received and published at the offsets of `times`.
    fn publish_image(
        &self,
        now: u64,
        device: &SigningKey,
        text: &str,
        alt_text: &str,
        times: [i64; 3],
        standing: Vec<u8>,
    ) -> Published {
        let manifest = ManifestOf {
            signer: device,
            account: self.account,
            locations: Vec::new(),
        };
        self.publish_image_with(now, device, text, alt_text, times, standing, &manifest)
    }

    /// As [`publish_image`](Self::publish_image), with the manifest
    /// `manifest` describes.
    #[expect(clippy::too_many_arguments, reason = "a test helper")]
    fn publish_image_with(
        &self,
        now: u64,
        device: &SigningKey,
        text: &str,
        alt_text: &str,
        times: [i64; 3],
        standing: Vec<u8>,
        manifest: &ManifestOf<'_>,
    ) -> Published {
        let ManifestOf {
            signer: manifest_signer,
            account: manifest_account,
            locations,
        } = manifest;
        let [created, received, published] = times;
        let original = ContentId::of(b"the fixture's image");
        let entry = ObjectEntry::new(
            original,
            1000,
            MediaType::Jpeg,
            ObjectRole::Original,
            locations.clone(),
        )
        .unwrap();
        let manifest = Manifest::new(*manifest_account, at(now, -700), vec![entry]).unwrap();
        let manifest = envelope(
            StructureType::MediaManifest,
            &manifest.to_payload_bytes().unwrap(),
            manifest_signer,
        );
        let manifest_id = ContentId::of(&manifest);
        let post = Post::new(
            self.account,
            at(now, created),
            Some(manifest_id),
            vec![
                Block::Text(TextBlock::new(text).unwrap()),
                Block::Image(ImageBlock::new(original, AspectRatio::Square, alt_text).unwrap()),
            ],
        )
        .unwrap()
        .with_language(Some(LanguageTag::parse("en").unwrap()));
        let post = envelope(
            StructureType::Post,
            &post.to_payload_bytes().unwrap(),
            device,
        );
        let post_id = ContentId::of(&post);
        let record = Publication::new(
            post_id,
            self.account,
            Receipts::new(at(now, received), Some((manifest_id, at(now, -650)))),
            at(now, published),
        )
        .unwrap();
        let record = envelope(
            StructureType::Publication,
            &record.to_payload_bytes().unwrap(),
            &self.media,
        );
        Published {
            post,
            post_id,
            record,
            standing,
            device_key_id: KeyId::of(device.verifying_key()),
            manifest: Some(manifest),
        }
    }

    /// An image story by `device`, created 600 seconds before `now`, with
    /// a manifest that expires `lifetime` seconds later and a publication
    /// record.
    fn publish_story(&self, now: u64, lifetime: u64, standing: Vec<u8>) -> PublishedStory {
        let original = ContentId::of(b"the fixture's story image");
        let entry = ObjectEntry::new(
            original,
            500,
            MediaType::Jpeg,
            ObjectRole::Original,
            Vec::new(),
        )
        .unwrap();
        let created = at(now, -600);
        let manifest = Manifest::new(self.account, created, vec![entry])
            .unwrap()
            .with_expiry(created.saturating_add(lifetime))
            .unwrap();
        let manifest = envelope(
            StructureType::MediaManifest,
            &manifest.to_payload_bytes().unwrap(),
            &self.device,
        );
        let manifest_id = ContentId::of(&manifest);
        let image = ImageBlock::new(original, AspectRatio::Portrait9x16, "A story image.").unwrap();
        let content = StoryContent::Image {
            manifest: manifest_id,
            image,
        };
        let story = Story::new(self.account, created, content)
            .unwrap()
            .with_language(Some(LanguageTag::parse("en").unwrap()));
        let story = envelope(
            StructureType::Story,
            &story.to_payload_bytes().unwrap(),
            &self.device,
        );
        let story_id = ContentId::of(&story);
        let pub_time = at(now, -500);
        let record = Publication::new(
            story_id,
            self.account,
            Receipts::new(pub_time, Some((manifest_id, pub_time))),
            pub_time,
        )
        .unwrap();
        let record = envelope(
            StructureType::Publication,
            &record.to_payload_bytes().unwrap(),
            &self.media,
        );
        PublishedStory {
            story,
            story_id_text: story_id.to_text(),
            record,
            manifest,
            standing,
            image_original: original.to_text(),
        }
    }
}

/// Who signed the manifest of an image post, for which account, and where
/// it says the image is.
struct ManifestOf<'a> {
    signer: &'a SigningKey,
    account: AccountId,
    locations: Vec<ProviderId>,
}

impl Keys {
    /// The standing of the lost device key: revoked 900 seconds before
    /// `now`.
    fn revoked_standing(&self, now: u64) -> Vec<u8> {
        let revocation = DeviceRevocation::new(
            self.account,
            KeyId::of(self.lost_device.verifying_key()),
            at(now, -1_000),
        );
        let revocation = SignedDeviceRevocation::from_bytes(&envelope(
            StructureType::DeviceRevocation,
            &revocation.to_payload_bytes().unwrap(),
            &self.account_root,
        ))
        .unwrap();
        self.standing(
            now,
            &self.lost_device,
            Some((at(now, -900), Revocation::Device(revocation))),
        )
    }
}

/// Who signs the manifest of [`Fixture::image_post`].
pub enum ManifestSigner {
    /// The device key in good standing, which signs the post too.
    Device,
    /// The device key the root key revoked before the hub received the
    /// manifest.
    RevokedDevice,
    /// A device key in good standing of another account.
    OtherAccount,
}

/// A post of the device in good standing with text and one square image,
/// the standings of every device key involved, and the root key
/// statements to pin beyond the fixture's account.
pub struct ImagePost {
    pub published: Published,
    pub standings: Vec<Vec<u8>>,
    pub root_key_statements: Vec<([u8; 16], Vec<u8>)>,
}

/// The provider id the manifests of [`Fixture::image_post`] name.
pub const PROVIDER: [u8; 32] = [0x9e; 32];

impl Fixture {
    /// A post of the device in good standing with one image, whose
    /// manifest `signer` signed for its own account, listing the image at
    /// [`PROVIDER`]. Not in the committed fixture.
    pub fn image_post(signer: ManifestSigner) -> ImagePost {
        let k = Keys::new();
        let other = Keys::other_account();
        let (signer, account) = match signer {
            ManifestSigner::Device => (&k.device, k.account),
            ManifestSigner::RevokedDevice => (&k.lost_device, k.account),
            ManifestSigner::OtherAccount => (&other.device, other.account),
        };
        let manifest = ManifestOf {
            signer,
            account,
            locations: vec![ProviderId::from_bytes(PROVIDER)],
        };
        let published = k.publish_image_with(
            NOW,
            &k.device,
            "A photo.",
            "A grey square.",
            [-600, -500, -400],
            k.standing(NOW, &k.device, None),
            &manifest,
        );
        ImagePost {
            standings: vec![
                published.standing.clone(),
                k.revoked_standing(NOW),
                other.standing(NOW, &other.device, None),
            ],
            root_key_statements: vec![(*other.account.as_bytes(), other.root_key_statement(NOW))],
            published,
        }
    }

    /// A provider entry for the provider whose identity key is made from
    /// the seed byte `provider`, with `addresses`, answered `age` seconds
    /// before [`NOW`], signed by the hub directory key or, with
    /// `by_media_key`, by the hub media key. Returns the provider id and
    /// the envelope.
    pub fn provider_entry(
        provider: u8,
        addresses: &[&str],
        age: i64,
        by_media_key: bool,
    ) -> ([u8; 32], Vec<u8>) {
        let k = Keys::new();
        let identity = key(SignatureAlgorithm::MlDsa65, provider);
        let entry = ProviderEntry::new(
            identity.verifying_key(),
            at(NOW, -age),
            addresses.iter().map(|a| (*a).to_owned()).collect(),
        )
        .unwrap();
        let signer = if by_media_key { &k.media } else { &k.directory };
        let bytes = envelope(
            StructureType::ProviderEntry,
            &entry.to_payload_bytes().unwrap(),
            signer,
        );
        (*entry.provider().as_bytes(), bytes)
    }

    pub fn build() -> Self {
        let k = Keys::new();
        let active = k.publish(
            NOW,
            &k.device,
            "Hello from the fixture.",
            [-600, -500, -400],
            k.standing(NOW, &k.device, None),
        );

        // R is before the receipt time of the post: the post does not count.
        let revoked = k.publish(
            NOW,
            &k.lost_device,
            "Posted from a lost phone.",
            [-600, -500, -400],
            k.revoked_standing(NOW),
        );

        let image = k.publish_image(
            NOW,
            &k.device,
            "A photo from the fixture.",
            "A grey square.",
            [-600, -500, -400],
            k.standing(NOW, &k.device, None),
        );

        let successor = key(SignatureAlgorithm::MlDsa87, SUCCESSOR);
        let standing = k.standing(NOW, &k.device, None);
        let image_story = k.publish_story(NOW, 86_400, standing.clone());
        let short_story = k.publish_story(NOW, 1_200, standing);

        Self {
            hub_root_key: k.hub_root.verifying_key().as_bytes().to_vec(),
            hub_key_certificates: k.hub_key_certificates(NOW),
            account: k.account,
            account_root_key: k.account_root.verifying_key().as_bytes().to_vec(),
            root_key_statement: k.root_key_statement(NOW),
            successor_root_key: stored_root_key(SUCCESSOR),
            successor_statement: k.statement_naming(successor.verifying_key(), NOW),
            active,
            revoked,
            image,
            image_story,
            short_story,
        }
    }

    /// The fixture as JSON, every byte string in hex. `packages/crypto`
    /// runs its viewer tests on the committed copy.
    pub fn to_json(&self) -> Value {
        let boundary = Boundary::build();
        json!({
            "about": "A published post and the hub answers a viewer needs, signed deterministically from test seeds by crates/ws-ffi/tests/viewer.rs. Regenerate with WS_FFI_WRITE_FIXTURES=1 cargo test -p ws-ffi --test viewer.",
            "now": NOW,
            "hub_root_key": hex(&self.hub_root_key),
            "hub_key_certificates": self.hub_key_certificates.iter().map(|c| hex(c)).collect::<Vec<_>>(),
            "account": hex(self.account.as_bytes()),
            "account_root_key": hex(&self.account_root_key),
            "root_key_statement": hex(&self.root_key_statement),
            "account_phrase": phrase(&stored_root_key(ACCOUNT_ROOT)),
            "successor_phrase": phrase(&self.successor_root_key),
            "successor_statement": hex(&self.successor_statement),
            "active": published(&self.active),
            "revoked": published(&self.revoked),
            "image": published(&self.image),
            "image_story": {
                "story": hex(&self.image_story.story),
                "story_id": &self.image_story.story_id_text,
                "record": hex(&self.image_story.record),
                "manifest": hex(&self.image_story.manifest),
                "standing": hex(&self.image_story.standing),
                "image_original": &self.image_story.image_original,
            },
            "provider": provider_json(),
            "boundary": boundary.to_json(),
        })
    }
}

/// A provider entry for the provider [`PROVIDER_ADDRESSES`] names, answered
/// 60 seconds before [`NOW`].
fn provider_json() -> Value {
    let (id, entry) = Fixture::provider_entry(0x51, &PROVIDER_ADDRESSES, 60, false);
    json!({
        "id": hex(&id),
        "entry": hex(&entry),
        "addresses": PROVIDER_ADDRESSES,
    })
}

/// The addresses of the fixture's provider entry. Their line is longer
/// than Biome's line width, so Biome keeps the array of the generated
/// JSON on several lines, as `serde_json` writes it.
pub const PROVIDER_ADDRESSES: [&str; 2] = [
    "https://media.example/whitespace-objects",
    "https://backup.example/objects/second-copy",
];

fn published(p: &Published) -> Value {
    let mut value = json!({
        "post": hex(&p.post),
        "post_id": p.post_id.to_text(),
        "record": hex(&p.record),
        "standing": hex(&p.standing),
        "device_key_id": hex(p.device_key_id.as_bytes()),
    });
    if let Some(manifest) = &p.manifest {
        value["manifest"] = json!(hex(manifest));
    }
    value
}

/// Answers made for a viewer whose clock reads [`MAX_JS_TIME`], with the
/// keys and the hub of [`Fixture`]. Each post is valid for such a viewer,
/// and two of them carry a time just past the bound, within the allowed
/// clock skew.
pub struct Boundary {
    pub now: u64,
    pub hub_key_certificates: Vec<Vec<u8>>,
    pub root_key_statement: Vec<u8>,
    /// Created, received and published at the bound.
    pub at_bound: Published,
    /// Published one second past the bound.
    pub published_past_bound: Published,
    /// Created one second past the bound, by the author's clock.
    pub created_past_bound: Published,
    /// A stored viewer state whose floor is the bound.
    pub floor_at_bound: Vec<u8>,
    /// A stored viewer state whose floor is one second past the bound,
    /// which only a caller without the adapter's input check can make.
    pub floor_past_bound: Vec<u8>,
}

impl Boundary {
    pub fn build() -> Self {
        let k = Keys::new();
        let now = MAX_JS_TIME;
        let post = |text: &str, times| {
            k.publish(
                now,
                &k.device,
                text,
                times,
                k.standing(now, &k.device, None),
            )
        };
        let hub_key_certificates = k.hub_key_certificates(now);
        let stored = |floor: u64| {
            let hub_root_key = k.hub_root.verifying_key().as_bytes().to_vec();
            let state = ws_ffi::ViewerState::new(&hub_root_key).unwrap();
            for certificate in &hub_key_certificates {
                state.add_hub_key_certificate(certificate, floor).unwrap();
            }
            assert_eq!(state.clock_floor(), floor);
            state.export_for_device_storage()
        };
        Self {
            now,
            floor_at_bound: stored(now),
            floor_past_bound: stored(now + 1),
            hub_key_certificates,
            root_key_statement: k.root_key_statement(now),
            at_bound: post("At the bound.", [0, 0, 0]),
            published_past_bound: post("Published past the bound.", [0, 0, 1]),
            created_past_bound: post("Created past the bound.", [1, 0, 0]),
        }
    }
}

impl Boundary {
    fn to_json(&self) -> Value {
        json!({
            "now": self.now,
            "hub_key_certificates": self.hub_key_certificates.iter().map(|c| hex(c)).collect::<Vec<_>>(),
            "root_key_statement": hex(&self.root_key_statement),
            "at_bound": published(&self.at_bound),
            "published_past_bound": published(&self.published_past_bound),
            "created_past_bound": published(&self.created_past_bound),
            "floor_at_bound": hex(&self.floor_at_bound),
            "floor_past_bound": hex(&self.floor_past_bound),
        })
    }
}

/// The signed directory answers a viewer needs for one case of the
/// comments vectors, made around keys of those vectors: the hub's
/// certificates of its directory key and of `media`, revoked at
/// `media_revoked_at` if given, and a standing of `device` for the
/// fixture's account, revoked at `device_revoked_at` if given, answered at
/// `now`.
pub struct CommentAnswers {
    pub hub_root_key: Vec<u8>,
    pub hub_key_certificates: Vec<Vec<u8>>,
    pub account: AccountId,
    pub root_key_statement: Vec<u8>,
    pub standing: Vec<u8>,
}

impl CommentAnswers {
    pub fn build(
        media: &SigningKey,
        media_revoked_at: Option<u64>,
        device: &SigningKey,
        device_revoked_at: Option<u64>,
        now: u64,
    ) -> Self {
        let k = Keys::new();
        let certificate = |role, key: &SigningKey, state| {
            let certificate = HubKeyCertificate::new(
                role,
                key.verifying_key(),
                at(now, -86_400),
                at(now, 30 * 86_400),
                state,
            )
            .unwrap();
            envelope(
                StructureType::HubKeyCertificate,
                &certificate.to_payload_bytes().unwrap(),
                &k.hub_root,
            )
        };
        let media_state = media_revoked_at.map_or(HubKeyState::Active, |r| {
            HubKeyState::Revoked(UnixTime::from_secs(r))
        });
        let revocation = device_revoked_at.map(|r| {
            let revocation =
                DeviceRevocation::new(k.account, KeyId::of(device.verifying_key()), at(r, -10));
            let signed = SignedDeviceRevocation::from_bytes(&envelope(
                StructureType::DeviceRevocation,
                &revocation.to_payload_bytes().unwrap(),
                &k.account_root,
            ))
            .unwrap();
            (UnixTime::from_secs(r), Revocation::Device(signed))
        });
        let standing = KeyStanding::new(
            k.account,
            at(now, 0),
            at(now, -2_900),
            k.certificate(now, device),
            revocation,
        )
        .unwrap();
        Self {
            hub_root_key: k.hub_root.verifying_key().as_bytes().to_vec(),
            hub_key_certificates: vec![
                certificate(HubKeyRole::Directory, &k.directory, HubKeyState::Active),
                certificate(HubKeyRole::Media, media, media_state),
            ],
            account: k.account,
            root_key_statement: k.root_key_statement(now),
            standing: envelope(
                StructureType::KeyStanding,
                &standing.to_payload_bytes().unwrap(),
                &k.directory,
            ),
        }
    }
}
