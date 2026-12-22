//! Helpers shared by the integration tests: fixed keys, sample structures,
//! and an envelope builder that is independent of the crate's own encoder.

#![allow(dead_code, reason = "each test target uses part of these helpers")]

use ws_crypto::{SignatureAlgorithm, SigningContext, SigningKey};
use ws_protocol::{
    AccountId, ContentId, DelistPage, Derivation, GrantId, KeyId, Lease, Manifest, MediaType,
    ObjectEntry, ObjectRole, ProviderId, StructureType, UnixTime, UploadGrant, UploadGrantFields,
};

/// Writes a regenerated vector file: to a temporary file next to it, then
/// renamed over it, so a test that reads the file in the same run never
/// sees it half written.
pub fn write_vector_file(path: &str, text: &str) {
    let temporary = format!("{path}.tmp-{}", std::process::id());
    std::fs::write(&temporary, text).unwrap();
    std::fs::rename(&temporary, path).unwrap();
}

/// The vector file text a test checks. While the vectors are regenerated,
/// another test of the same run may be replacing the file, so the test
/// checks the text it generates itself, which is what the file will hold.
pub fn vector_text(path: &str, generate: impl FnOnce() -> String) -> String {
    if std::env::var_os("WS_PROTOCOL_WRITE_VECTORS").is_some() {
        generate()
    } else {
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"))
    }
}

/// A story's lifetime: 24 hours.
pub const DAY: u64 = 86_400;

/// The time every test and vector treats as now: 2027-01-15T08:00:00Z.
pub const NOW: u64 = 1_800_000_000;

pub fn now() -> UnixTime {
    UnixTime::from_secs(NOW)
}

/// A named key derived from a fixed seed.
pub struct TestKey {
    pub name: &'static str,
    pub algorithm: SignatureAlgorithm,
    pub seed: [u8; 32],
}

/// Every key the tests and vectors use. The seeds are fixed so that keys,
/// key ids and deterministic signatures are the same on every run.
pub const KEYS: [TestKey; 7] = [
    TestKey {
        name: "creator",
        algorithm: SignatureAlgorithm::MlDsa65,
        seed: [0x11; 32],
    },
    TestKey {
        name: "other-creator",
        algorithm: SignatureAlgorithm::MlDsa65,
        seed: [0x12; 32],
    },
    TestKey {
        name: "creator-ml-dsa-87",
        algorithm: SignatureAlgorithm::MlDsa87,
        seed: [0x13; 32],
    },
    TestKey {
        name: "hub-grant",
        algorithm: SignatureAlgorithm::MlDsa65,
        seed: [0x21; 32],
    },
    TestKey {
        name: "hub-media",
        algorithm: SignatureAlgorithm::MlDsa65,
        seed: [0x22; 32],
    },
    TestKey {
        name: "provider",
        algorithm: SignatureAlgorithm::MlDsa65,
        seed: [0x31; 32],
    },
    TestKey {
        name: "other-provider",
        algorithm: SignatureAlgorithm::MlDsa65,
        seed: [0x32; 32],
    },
];

pub fn key(name: &str) -> SigningKey {
    let k = KEYS
        .iter()
        .chain(&posts::POST_KEYS)
        .find(|k| k.name == name)
        .expect("known key name");
    SigningKey::from_random_seed(k.algorithm, &k.seed)
}

pub fn provider_id(name: &str) -> ProviderId {
    ProviderId::of(key(name).verifying_key())
}

pub fn account() -> AccountId {
    AccountId::from_bytes([0xac; 16])
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex(text: &str) -> Vec<u8> {
    assert!(text.len().is_multiple_of(2), "even number of hex digits");
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex digit"))
        .collect()
}

/// The repeating byte pattern 0, 1, ..., 250 that the BLAKE3 test vectors
/// use, of length `len`.
pub fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

pub fn photo() -> Vec<u8> {
    pattern(1000)
}

pub fn photo_preview() -> Vec<u8> {
    pattern(100)
}

pub fn simple_manifest(created_at: UnixTime) -> Manifest {
    let photo = photo();
    let entry = ObjectEntry::new(
        ContentId::of(&photo),
        photo.len() as u64,
        MediaType::Jpeg,
        ObjectRole::Original,
        vec![provider_id("provider")],
    )
    .unwrap();
    Manifest::new(account(), created_at, vec![entry]).unwrap()
}

/// The simple manifest as a story: created at `created_at`, expiring 24
/// hours later.
pub fn story_manifest(created_at: UnixTime) -> Manifest {
    simple_manifest(created_at)
        .with_expiry(created_at.saturating_add(DAY))
        .unwrap()
}

/// A lease for the photo at the provider "provider", issued now and
/// ending at `retain_until`, serving the manifest `reference`.
pub fn simple_lease(reference: ContentId, retain_until: UnixTime) -> Lease {
    Lease::new(
        account(),
        provider_id("provider"),
        reference,
        now(),
        retain_until,
        vec![ContentId::of(&photo())],
    )
    .unwrap()
}

/// An empty delist page for the provider "provider", answering cursor 0,
/// issued now.
pub fn simple_delist_page() -> DelistPage {
    DelistPage::new(provider_id("provider"), 0, 0, now(), false, vec![]).unwrap()
}

pub fn grant_fields() -> UploadGrantFields {
    let photo = photo();
    UploadGrantFields {
        id: GrantId::from_bytes([0x67; 16]),
        account: account(),
        device_key: KeyId::of(key("creator").verifying_key()),
        provider: provider_id("provider"),
        object: ContentId::of(&photo),
        size: photo.len() as u64,
        media_type: MediaType::Jpeg,
        issued_at: now(),
        expires_at: now().saturating_add(3600),
    }
}

pub fn simple_grant() -> UploadGrant {
    UploadGrant::new(grant_fields()).unwrap()
}

pub fn simple_derivation(manifest_id: ContentId) -> Derivation {
    let rendition = pattern(500);
    let entry = ObjectEntry::new(
        ContentId::of(&rendition),
        rendition.len() as u64,
        MediaType::Webp,
        ObjectRole::Rendition,
        vec![provider_id("provider")],
    )
    .unwrap();
    Derivation::new(manifest_id, ContentId::of(&photo()), now(), vec![entry]).unwrap()
}

/// The fields of an envelope, each of which a test may set to a wrong
/// value. Built and signed without the crate's encoder, so the tests also
/// check the envelope layout against a second implementation.
pub struct EnvelopeSpec<'a> {
    pub magic: [u8; 4],
    pub version: u8,
    pub structure_type: u8,
    pub key_id: [u8; 32],
    pub payload_len: Option<u32>,
    pub payload: Vec<u8>,
    pub signer: &'a SigningKey,
    pub context: SigningContext,
}

impl<'a> EnvelopeSpec<'a> {
    /// A correct envelope of `structure` with `payload`, signed by `signer`.
    pub fn new(structure: StructureType, payload: Vec<u8>, signer: &'a SigningKey) -> Self {
        Self {
            magic: *b"wssp",
            version: 1,
            structure_type: structure.code(),
            key_id: *KeyId::of(signer.verifying_key()).as_bytes(),
            payload_len: None,
            payload,
            signer,
            context: structure.context(),
        }
    }

    /// The header and payload: the bytes the signature covers.
    pub fn signed_part(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&self.magic);
        out.push(self.version);
        out.push(self.structure_type);
        out.extend_from_slice(&self.key_id);
        let len = self.payload_len.unwrap_or(self.payload.len() as u32);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(&self.payload);
        out
    }

    /// The envelope, signed deterministically.
    pub fn build(&self) -> Vec<u8> {
        let mut out = self.signed_part();
        let signature = self.signer.sign_deterministic(&self.context, &out).unwrap();
        out.extend_from_slice(signature.as_bytes());
        out
    }
}

// Identity protocol helpers.

/// Every key the identity tests and vectors use. Separate from [`KEYS`], so
/// the storage vectors stay as they are.
pub const IDENTITY_KEYS: [TestKey; 8] = [
    TestKey {
        name: "root",
        algorithm: SignatureAlgorithm::MlDsa87,
        seed: [0x41; 32],
    },
    TestKey {
        name: "other-root",
        algorithm: SignatureAlgorithm::MlDsa87,
        seed: [0x42; 32],
    },
    TestKey {
        name: "third-root",
        algorithm: SignatureAlgorithm::MlDsa87,
        seed: [0x44; 32],
    },
    TestKey {
        name: "root-ml-dsa-65",
        algorithm: SignatureAlgorithm::MlDsa65,
        seed: [0x43; 32],
    },
    TestKey {
        name: "device",
        algorithm: SignatureAlgorithm::MlDsa65,
        seed: [0x51; 32],
    },
    TestKey {
        name: "other-device",
        algorithm: SignatureAlgorithm::MlDsa65,
        seed: [0x52; 32],
    },
    TestKey {
        name: "device-ml-dsa-87",
        algorithm: SignatureAlgorithm::MlDsa87,
        seed: [0x53; 32],
    },
    TestKey {
        name: "hub",
        algorithm: SignatureAlgorithm::MlDsa87,
        seed: [0x61; 32],
    },
];

pub fn identity_key(name: &str) -> SigningKey {
    let k = IDENTITY_KEYS
        .iter()
        .find(|k| k.name == name)
        .expect("known identity key name");
    SigningKey::from_random_seed(k.algorithm, &k.seed)
}

pub fn other_account() -> AccountId {
    AccountId::from_bytes([0xbd; 16])
}

/// Base64url without padding, written independently of the crate's
/// encoder: every 6 bits in turn, most significant first.
pub fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let bits = bytes.len() * 8;
    (0..bits.div_ceil(6))
        .map(|i| {
            let mut v = 0usize;
            for bit in i * 6..i * 6 + 6 {
                let set = bit < bits && bytes[bit / 8] & (0x80 >> (bit % 8)) != 0;
                v = (v << 1) | usize::from(set);
            }
            char::from(ALPHABET[v])
        })
        .collect()
}

/// The fields of a request signature header block, each of which a test
/// may set to a wrong value. Built and signed without the crate's encoder.
pub struct BlockSpec<'a> {
    pub version: u8,
    pub account: [u8; 16],
    pub key_id: [u8; 32],
    pub time: u64,
    pub nonce: [u8; 16],
    /// The bytes that are signed with the request context.
    pub message: Vec<u8>,
    pub signer: &'a SigningKey,
    pub context: SigningContext,
}

impl BlockSpec<'_> {
    /// The block, signed deterministically.
    pub fn build(&self) -> Vec<u8> {
        let mut out = vec![self.version];
        out.extend_from_slice(&self.account);
        out.extend_from_slice(&self.key_id);
        out.extend_from_slice(&self.time.to_be_bytes());
        out.extend_from_slice(&self.nonce);
        let signature = self
            .signer
            .sign_deterministic(&self.context, &self.message)
            .unwrap();
        out.extend_from_slice(signature.as_bytes());
        out
    }

    /// The header value of the block.
    pub fn header(&self) -> String {
        base64url(&self.build())
    }
}

// Posts protocol helpers.

pub mod posts;

// Directory protocol helpers.

pub mod directory;
