//! Property tests: round trips, tamper detection and panic-free parsing.

use std::sync::OnceLock;

use proptest::prelude::*;
use proptest::sample::Index;
use ws_crypto::{
    ContentHash, ContentHasher, DecapsulationKey, EncapsulationKey, Error, KemAlgorithm,
    KemCiphertext, NONCE_LEN, SEAL_OVERHEAD, Signature, SignatureAlgorithm, SigningContext,
    SigningKey, SymmetricKey, TAG_LEN, VerifyingKey,
};

// Signing is the slow part, so these properties run fewer cases.
const SIGNATURE_CASES: u32 = 64;

fn kem_algorithm() -> impl Strategy<Value = KemAlgorithm> {
    prop_oneof![Just(KemAlgorithm::MlKem768), Just(KemAlgorithm::MlKem1024)]
}

fn signature_algorithm() -> impl Strategy<Value = SignatureAlgorithm> {
    prop_oneof![
        Just(SignatureAlgorithm::MlDsa65),
        Just(SignatureAlgorithm::MlDsa87)
    ]
}

/// One signing key per parameter set, shared by the tamper properties.
fn signing_key(algorithm: SignatureAlgorithm) -> &'static SigningKey {
    static ML_DSA_65: OnceLock<SigningKey> = OnceLock::new();
    static ML_DSA_87: OnceLock<SigningKey> = OnceLock::new();
    let cell = match algorithm {
        SignatureAlgorithm::MlDsa65 => &ML_DSA_65,
        SignatureAlgorithm::MlDsa87 => &ML_DSA_87,
        _ => unreachable!("only the two parameter sets above exist"),
    };
    cell.get_or_init(|| SigningKey::generate(algorithm).unwrap())
}

/// `SigningContext` takes static strings because real contexts are
/// constants. Generated contexts are leaked so they live long enough.
fn context(bytes: Vec<u8>) -> SigningContext {
    SigningContext::new(Box::leak(bytes.into_boxed_slice()))
}

fn flip_bit(bytes: &mut [u8], index: Index, bit: u8) {
    let i = index.index(bytes.len());
    bytes[i] ^= 1 << bit;
}

fn symmetric_key() -> &'static SymmetricKey {
    static KEY: OnceLock<SymmetricKey> = OnceLock::new();
    KEY.get_or_init(|| SymmetricKey::generate().unwrap())
}

proptest! {
    // Key encapsulation.

    #[test]
    fn encapsulate_and_decapsulate_agree(
        algorithm in kem_algorithm(),
        seed in prop::array::uniform32(any::<u8>()),
        seed_tail in prop::array::uniform32(any::<u8>()),
    ) {
        let mut full_seed = [0u8; 64];
        full_seed[..32].copy_from_slice(&seed);
        full_seed[32..].copy_from_slice(&seed_tail);
        let key = DecapsulationKey::from_random_seed(algorithm, &full_seed);
        let (ciphertext, sent) = key.encapsulation_key().encapsulate().unwrap();
        prop_assert_eq!(ciphertext.algorithm(), algorithm);
        prop_assert_eq!(ciphertext.as_bytes().len(), algorithm.ciphertext_len());

        // The ciphertext survives encoding and parsing.
        let parsed = KemCiphertext::from_bytes(ciphertext.as_bytes()).unwrap();
        let received = key.decapsulate(&parsed).unwrap();
        prop_assert!(sent.ct_eq(&received));

        // The key survives encoding and parsing.
        let encoded = key.encapsulation_key().as_bytes();
        prop_assert_eq!(encoded.len(), algorithm.encapsulation_key_len());
        prop_assert_eq!(&EncapsulationKey::from_bytes(encoded).unwrap(), key.encapsulation_key());
    }

    #[test]
    fn altered_kem_ciphertext_gives_another_secret(
        algorithm in kem_algorithm(),
        index in any::<Index>(),
        bit in 0u8..8,
    ) {
        let key = DecapsulationKey::generate(algorithm).unwrap();
        let (ciphertext, sent) = key.encapsulation_key().encapsulate().unwrap();
        let mut bytes = ciphertext.as_bytes().to_vec();
        // Skip the tag byte: changing it is a parse error, tested elsewhere.
        flip_bit(&mut bytes[1..], index, bit);
        let altered = KemCiphertext::from_bytes(&bytes).unwrap();
        let received = key.decapsulate(&altered).unwrap();
        prop_assert!(!sent.ct_eq(&received));
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(SIGNATURE_CASES))]

    // Signatures.

    #[test]
    fn sign_and_verify_round_trip(
        algorithm in signature_algorithm(),
        seed in prop::array::uniform32(any::<u8>()),
        message in prop::collection::vec(any::<u8>(), 0..512),
        ctx in prop::collection::vec(any::<u8>(), 1..=255),
    ) {
        let key = SigningKey::from_random_seed(algorithm, &seed);
        let ctx = context(ctx);
        let signature = key.sign(&ctx, &message).unwrap();
        prop_assert_eq!(signature.as_bytes().len(), algorithm.signature_len());

        let verifying_key = VerifyingKey::from_bytes(key.verifying_key().as_bytes()).unwrap();
        let parsed = Signature::from_bytes(signature.as_bytes()).unwrap();
        prop_assert_eq!(verifying_key.verify(&ctx, &message, &parsed), Ok(()));
    }

    #[test]
    fn flipped_message_bit_fails_verification(
        algorithm in signature_algorithm(),
        message in prop::collection::vec(any::<u8>(), 1..512),
        index in any::<Index>(),
        bit in 0u8..8,
    ) {
        let key = signing_key(algorithm);
        let ctx = SigningContext::new(b"ws-crypto/property");
        let signature = key.sign(&ctx, &message).unwrap();
        let mut altered = message.clone();
        flip_bit(&mut altered, index, bit);
        prop_assert_eq!(
            key.verifying_key().verify(&ctx, &altered, &signature),
            Err(Error::InvalidSignature)
        );
    }

    #[test]
    fn flipped_signature_bit_fails_verification(
        algorithm in signature_algorithm(),
        message in prop::collection::vec(any::<u8>(), 0..512),
        index in any::<Index>(),
        bit in 0u8..8,
    ) {
        let key = signing_key(algorithm);
        let ctx = SigningContext::new(b"ws-crypto/property");
        let signature = key.sign(&ctx, &message).unwrap();
        let mut bytes = signature.as_bytes().to_vec();
        flip_bit(&mut bytes, index, bit);
        // A flipped tag bit is a parse error. Any other flip parses and
        // then fails verification.
        let result = Signature::from_bytes(&bytes)
            .and_then(|sig| key.verifying_key().verify(&ctx, &message, &sig));
        prop_assert!(result.is_err());
    }

    #[test]
    fn flipped_context_bit_fails_verification(
        algorithm in signature_algorithm(),
        message in prop::collection::vec(any::<u8>(), 0..512),
        ctx in prop::collection::vec(any::<u8>(), 1..=255),
        index in any::<Index>(),
        bit in 0u8..8,
    ) {
        let key = signing_key(algorithm);
        let mut altered = ctx.clone();
        flip_bit(&mut altered, index, bit);
        let signature = key.sign(&context(ctx), &message).unwrap();
        prop_assert_eq!(
            key.verifying_key().verify(&context(altered), &message, &signature),
            Err(Error::InvalidSignature)
        );
    }

    #[test]
    fn flipped_public_key_bit_fails_verification(
        algorithm in signature_algorithm(),
        message in prop::collection::vec(any::<u8>(), 0..512),
        index in any::<Index>(),
        bit in 0u8..8,
    ) {
        let key = signing_key(algorithm);
        let ctx = SigningContext::new(b"ws-crypto/property");
        let signature = key.sign(&ctx, &message).unwrap();
        let mut bytes = key.verifying_key().as_bytes().to_vec();
        flip_bit(&mut bytes, index, bit);
        let result = VerifyingKey::from_bytes(&bytes)
            .and_then(|vk| vk.verify(&ctx, &message, &signature));
        prop_assert!(result.is_err());
    }

    #[test]
    fn random_well_sized_signatures_never_verify_or_panic(
        algorithm in signature_algorithm(),
        body in prop::collection::vec(any::<u8>(), 4627),
    ) {
        let key = signing_key(algorithm);
        let (tag, len) = match algorithm {
            SignatureAlgorithm::MlDsa65 => (0x32, 3309),
            _ => (0x42, 4627),
        };
        let mut bytes = vec![tag];
        bytes.extend_from_slice(&body[..len]);
        let signature = Signature::from_bytes(&bytes).unwrap();
        let ctx = SigningContext::new(b"ws-crypto/property");
        prop_assert_eq!(
            key.verifying_key().verify(&ctx, b"message", &signature),
            Err(Error::InvalidSignature)
        );
    }
}

proptest! {
    // Symmetric encryption.

    #[test]
    fn seal_and_open_round_trip(
        plaintext in prop::collection::vec(any::<u8>(), 0..1024),
        aad in prop::collection::vec(any::<u8>(), 0..64),
    ) {
        let key = symmetric_key();
        let sealed = key.seal(&plaintext, &aad).unwrap();
        prop_assert_eq!(sealed.len(), plaintext.len() + SEAL_OVERHEAD);
        prop_assert_eq!(key.open(&sealed, &aad).unwrap(), plaintext);
    }

    #[test]
    fn flipped_nonce_bit_fails_open(
        plaintext in prop::collection::vec(any::<u8>(), 0..256),
        index in any::<Index>(),
        bit in 0u8..8,
    ) {
        let key = symmetric_key();
        let mut sealed = key.seal(&plaintext, b"aad").unwrap();
        flip_bit(&mut sealed[..NONCE_LEN], index, bit);
        prop_assert_eq!(key.open(&sealed, b"aad"), Err(Error::Decryption));
    }

    #[test]
    fn flipped_ciphertext_bit_fails_open(
        plaintext in prop::collection::vec(any::<u8>(), 1..256),
        index in any::<Index>(),
        bit in 0u8..8,
    ) {
        let key = symmetric_key();
        let mut sealed = key.seal(&plaintext, b"aad").unwrap();
        let end = sealed.len() - TAG_LEN;
        flip_bit(&mut sealed[NONCE_LEN..end], index, bit);
        prop_assert_eq!(key.open(&sealed, b"aad"), Err(Error::Decryption));
    }

    #[test]
    fn flipped_tag_bit_fails_open(
        plaintext in prop::collection::vec(any::<u8>(), 0..256),
        index in any::<Index>(),
        bit in 0u8..8,
    ) {
        let key = symmetric_key();
        let mut sealed = key.seal(&plaintext, b"aad").unwrap();
        let start = sealed.len() - TAG_LEN;
        flip_bit(&mut sealed[start..], index, bit);
        prop_assert_eq!(key.open(&sealed, b"aad"), Err(Error::Decryption));
    }

    #[test]
    fn flipped_associated_data_bit_fails_open(
        plaintext in prop::collection::vec(any::<u8>(), 0..256),
        aad in prop::collection::vec(any::<u8>(), 1..64),
        index in any::<Index>(),
        bit in 0u8..8,
    ) {
        let key = symmetric_key();
        let sealed = key.seal(&plaintext, &aad).unwrap();
        let mut altered = aad.clone();
        flip_bit(&mut altered, index, bit);
        prop_assert_eq!(key.open(&sealed, &altered), Err(Error::Decryption));
    }

    #[test]
    fn truncated_or_extended_input_fails_open(
        plaintext in prop::collection::vec(any::<u8>(), 0..256),
        cut in any::<Index>(),
        extra in prop::collection::vec(any::<u8>(), 1..8),
    ) {
        let key = symmetric_key();
        let sealed = key.seal(&plaintext, b"").unwrap();
        let shorter = &sealed[..cut.index(sealed.len())];
        prop_assert_eq!(key.open(shorter, b""), Err(Error::Decryption));
        let mut longer = sealed.clone();
        longer.extend_from_slice(&extra);
        prop_assert_eq!(key.open(&longer, b""), Err(Error::Decryption));
    }

    // Hashing.

    #[test]
    fn content_hash_encodings_round_trip(data in prop::collection::vec(any::<u8>(), 0..2048)) {
        let hash = ContentHash::of(&data);
        prop_assert_eq!(ContentHash::from_bytes(hash.as_bytes()).unwrap(), hash);
        prop_assert_eq!(ContentHash::from_hex(&hash.to_hex()).unwrap(), hash);
        prop_assert_eq!(hash.to_string().parse::<ContentHash>().unwrap(), hash);
    }

    #[test]
    fn streaming_hash_matches_one_shot(
        data in prop::collection::vec(any::<u8>(), 0..4096),
        splits in prop::collection::vec(any::<Index>(), 0..8),
    ) {
        let mut points: Vec<usize> = splits.iter().map(|s| s.index(data.len() + 1)).collect();
        points.sort_unstable();
        let mut hasher = ContentHasher::new();
        let mut start = 0;
        for point in points {
            hasher.update(&data[start..point]);
            start = point;
        }
        hasher.update(&data[start..]);
        prop_assert_eq!(hasher.finalize(), ContentHash::of(&data));
    }

    // Parsing arbitrary input never panics.

    #[test]
    fn arbitrary_bytes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..5000)) {
        let _ = EncapsulationKey::from_bytes(&bytes);
        let _ = KemCiphertext::from_bytes(&bytes);
        let _ = VerifyingKey::from_bytes(&bytes);
        let _ = Signature::from_bytes(&bytes);
        let _ = ContentHash::from_bytes(&bytes);
        let _ = symmetric_key().open(&bytes, b"");
    }

    #[test]
    fn arbitrary_text_never_panics(text in any::<String>()) {
        let _ = ContentHash::from_hex(&text);
        let _ = text.parse::<ContentHash>();
    }

    #[test]
    fn arbitrary_hex_like_text_never_panics(text in "[0-9a-fA-F]{60,68}") {
        let parsed = ContentHash::from_hex(&text);
        let canonical = text.len() == 64 && !text.bytes().any(|c| c.is_ascii_uppercase());
        prop_assert_eq!(parsed.is_ok(), canonical);
    }

    /// Bodies of the exact length behind every valid tag, so parsing gets
    /// past the length check and into the structural checks.
    #[test]
    fn well_sized_bodies_never_panic(
        tag in prop::sample::select(vec![0x11u8, 0x12, 0x21, 0x22, 0x31, 0x32, 0x41, 0x42]),
        body in prop::collection::vec(any::<u8>(), 4627),
    ) {
        let len = match tag {
            0x11 => 1184,
            0x12 => 1088,
            0x21 | 0x22 => 1568,
            0x31 => 1952,
            0x32 => 3309,
            0x41 => 2592,
            _ => 4627,
        };
        let mut bytes = vec![tag];
        bytes.extend_from_slice(&body[..len]);
        let parsed = [
            EncapsulationKey::from_bytes(&bytes).is_ok(),
            KemCiphertext::from_bytes(&bytes).is_ok(),
            VerifyingKey::from_bytes(&bytes).is_ok(),
            Signature::from_bytes(&bytes).is_ok(),
        ];
        // At most one type accepts a given tag. A random encapsulation key
        // body almost always fails the FIPS 203 modulus check, so that type
        // may accept none.
        prop_assert!(parsed.iter().filter(|ok| **ok).count() <= 1);
        if tag != 0x11 && tag != 0x21 {
            prop_assert_eq!(parsed.iter().filter(|ok| **ok).count(), 1);
        }
    }
}
