//! Behaviour of the public API: parameter set confusion, secret hygiene in
//! `Debug`, and the limits the types promise.

use ws_crypto::{
    ContentHash, DecapsulationKey, EncapsulationKey, Error, KemAlgorithm, KemCiphertext,
    MAX_CONTEXT_LEN, SEAL_OVERHEAD, SharedSecret, Signature, SignatureAlgorithm, SigningContext,
    SigningKey, SymmetricKey, VerifyingKey,
};

const CONTEXT: SigningContext = SigningContext::new(b"ws-crypto/test");

#[cfg(feature = "ml-kem-768")]
const KEM_ALGORITHMS: [KemAlgorithm; 2] = [KemAlgorithm::MlKem768, KemAlgorithm::MlKem1024];
#[cfg(not(feature = "ml-kem-768"))]
const KEM_ALGORITHMS: [KemAlgorithm; 1] = [KemAlgorithm::MlKem1024];
const SIGNATURE_ALGORITHMS: [SignatureAlgorithm; 2] =
    [SignatureAlgorithm::MlDsa65, SignatureAlgorithm::MlDsa87];

#[cfg(feature = "ml-kem-768")]
fn other_kem(algorithm: KemAlgorithm) -> KemAlgorithm {
    match algorithm {
        KemAlgorithm::MlKem768 => KemAlgorithm::MlKem1024,
        _ => KemAlgorithm::MlKem768,
    }
}

fn other_signature(algorithm: SignatureAlgorithm) -> SignatureAlgorithm {
    match algorithm {
        SignatureAlgorithm::MlDsa65 => SignatureAlgorithm::MlDsa87,
        _ => SignatureAlgorithm::MlDsa65,
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

// Parameter set confusion.

#[cfg(feature = "ml-kem-768")]
#[test]
fn kem_ciphertext_of_other_parameter_set_is_rejected() {
    for algorithm in KEM_ALGORITHMS {
        let key = DecapsulationKey::generate(algorithm).unwrap();
        let other = DecapsulationKey::generate(other_kem(algorithm)).unwrap();
        let (ciphertext, _) = other.encapsulation_key().encapsulate().unwrap();
        assert_eq!(
            key.decapsulate(&ciphertext).unwrap_err(),
            Error::AlgorithmMismatch
        );
    }
}

#[test]
fn kem_material_with_swapped_tag_is_rejected() {
    // Give the bytes of one parameter set the tag of the other.
    let pairs = [(0x11u8, 0x21u8), (0x21, 0x11), (0x12, 0x22), (0x22, 0x12)];
    for algorithm in KEM_ALGORITHMS {
        let key = DecapsulationKey::generate(algorithm).unwrap();
        let (ciphertext, _) = key.encapsulation_key().encapsulate().unwrap();
        for encoded in [key.encapsulation_key().as_bytes(), ciphertext.as_bytes()] {
            let mut bytes = encoded.to_vec();
            let (_, swapped) = pairs.iter().find(|(from, _)| *from == bytes[0]).unwrap();
            bytes[0] = *swapped;
            assert_eq!(
                EncapsulationKey::from_bytes(&bytes).unwrap_err(),
                Error::InvalidEncoding
            );
            assert_eq!(
                KemCiphertext::from_bytes(&bytes).unwrap_err(),
                Error::InvalidEncoding
            );
        }
    }
}

/// The WebAssembly client core leaves ML-KEM-768 out. A key or a
/// ciphertext of it, well formed, is then refused like any unknown tag,
/// with an error and not a panic.
#[cfg(not(feature = "ml-kem-768"))]
#[test]
fn ml_kem_768_material_is_refused_without_its_feature() {
    let mut key = vec![0x11u8];
    key.resize(1 + 1184, 0);
    let mut ciphertext = vec![0x12u8];
    ciphertext.resize(1 + 1088, 0);
    for bytes in [&key, &ciphertext] {
        assert_eq!(
            EncapsulationKey::from_bytes(bytes).unwrap_err(),
            Error::InvalidEncoding
        );
        assert_eq!(
            KemCiphertext::from_bytes(bytes).unwrap_err(),
            Error::InvalidEncoding
        );
    }
}

#[test]
fn ml_kem_1024_key_and_ciphertext_have_equal_length_but_do_not_mix() {
    let key = DecapsulationKey::generate(KemAlgorithm::MlKem1024).unwrap();
    let (ciphertext, _) = key.encapsulation_key().encapsulate().unwrap();
    assert_eq!(
        key.encapsulation_key().as_bytes().len(),
        ciphertext.as_bytes().len()
    );
    assert_eq!(
        KemCiphertext::from_bytes(key.encapsulation_key().as_bytes()).unwrap_err(),
        Error::InvalidEncoding
    );
    assert_eq!(
        EncapsulationKey::from_bytes(ciphertext.as_bytes()).unwrap_err(),
        Error::InvalidEncoding
    );
}

#[test]
fn signature_of_other_parameter_set_is_rejected() {
    for algorithm in SIGNATURE_ALGORITHMS {
        let key = SigningKey::generate(algorithm).unwrap();
        let other = SigningKey::generate(other_signature(algorithm)).unwrap();
        let signature = other.sign(&CONTEXT, b"message").unwrap();
        assert_eq!(
            key.verifying_key().verify(&CONTEXT, b"message", &signature),
            Err(Error::InvalidSignature)
        );
    }
}

#[test]
fn signature_material_with_swapped_tag_is_rejected() {
    let pairs = [(0x31u8, 0x41u8), (0x41, 0x31), (0x32, 0x42), (0x42, 0x32)];
    for algorithm in SIGNATURE_ALGORITHMS {
        let key = SigningKey::generate(algorithm).unwrap();
        let signature = key.sign(&CONTEXT, b"message").unwrap();
        for encoded in [key.verifying_key().as_bytes(), signature.as_bytes()] {
            let mut bytes = encoded.to_vec();
            let (_, swapped) = pairs.iter().find(|(from, _)| *from == bytes[0]).unwrap();
            bytes[0] = *swapped;
            assert_eq!(
                VerifyingKey::from_bytes(&bytes).unwrap_err(),
                Error::InvalidEncoding
            );
            assert_eq!(
                Signature::from_bytes(&bytes).unwrap_err(),
                Error::InvalidEncoding
            );
        }
    }
}

#[test]
fn kem_and_signature_material_do_not_mix() {
    let kem = DecapsulationKey::generate(KemAlgorithm::MlKem1024).unwrap();
    let sig = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    assert!(VerifyingKey::from_bytes(kem.encapsulation_key().as_bytes()).is_err());
    assert!(Signature::from_bytes(kem.encapsulation_key().as_bytes()).is_err());
    assert!(EncapsulationKey::from_bytes(sig.verifying_key().as_bytes()).is_err());
    assert!(KemCiphertext::from_bytes(sig.verifying_key().as_bytes()).is_err());
}

// Secrets do not leak through Debug.

fn assert_no_leak(debug: &str, secret: &[u8]) {
    assert!(!debug.contains(&hex(secret)), "{debug}");
    assert!(!debug.contains(&format!("{secret:?}")), "{debug}");
    // No run of digits long enough to hold even two decimal byte values.
    let longest_digit_run = debug
        .split(|c: char| !c.is_ascii_digit())
        .map(str::len)
        .max()
        .unwrap_or(0);
    assert!(longest_digit_run < 6, "{debug}");
}

#[test]
fn secret_types_do_not_leak_through_debug() {
    let kem = DecapsulationKey::generate(KemAlgorithm::MlKem1024).unwrap();
    let signing = SigningKey::generate(SignatureAlgorithm::MlDsa87).unwrap();
    let symmetric = SymmetricKey::generate().unwrap();
    let (_, shared): (_, SharedSecret) = kem.encapsulation_key().encapsulate().unwrap();

    for (debug, secret) in [
        (format!("{kem:?}"), kem.export_seed().as_slice()),
        (format!("{kem:#?}"), kem.export_seed().as_slice()),
        (format!("{signing:?}"), signing.export_seed().as_slice()),
        (format!("{signing:#?}"), signing.export_seed().as_slice()),
        (
            format!("{symmetric:?}"),
            symmetric.export_bytes().as_slice(),
        ),
        (format!("{shared:?}"), shared.as_bytes().as_slice()),
    ] {
        assert_no_leak(&debug, secret);
    }
    assert_eq!(
        format!("{kem:?}"),
        "DecapsulationKey { algorithm: MlKem1024, .. }"
    );
    assert_eq!(
        format!("{signing:?}"),
        "SigningKey { algorithm: MlDsa87, .. }"
    );
    assert_eq!(format!("{symmetric:?}"), "SymmetricKey(..)");
    assert_eq!(format!("{shared:?}"), "SharedSecret(..)");
}

// Seeds.

#[test]
fn seed_round_trip_restores_the_same_key() {
    for algorithm in KEM_ALGORITHMS {
        let key = DecapsulationKey::generate(algorithm).unwrap();
        let restored = DecapsulationKey::from_random_seed(algorithm, key.export_seed());
        assert_eq!(restored.encapsulation_key(), key.encapsulation_key());
        let (ciphertext, sent) = key.encapsulation_key().encapsulate().unwrap();
        assert!(restored.decapsulate(&ciphertext).unwrap().ct_eq(&sent));
    }
    for algorithm in SIGNATURE_ALGORITHMS {
        let key = SigningKey::generate(algorithm).unwrap();
        let restored = SigningKey::from_random_seed(algorithm, key.export_seed());
        assert_eq!(restored.verifying_key(), key.verifying_key());
        let signature = restored.sign(&CONTEXT, b"message").unwrap();
        assert_eq!(
            key.verifying_key().verify(&CONTEXT, b"message", &signature),
            Ok(())
        );
    }
    let key = SymmetricKey::generate().unwrap();
    let restored = SymmetricKey::from_random_bytes(key.export_bytes());
    let sealed = key.seal(b"hello", b"").unwrap();
    assert_eq!(restored.open(&sealed, b"").unwrap(), b"hello");
}

#[test]
fn generated_keys_differ() {
    let a = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let b = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    assert_ne!(a.export_seed(), b.export_seed());
    assert_ne!(a.verifying_key(), b.verifying_key());
}

// Signing.

#[test]
fn signing_is_hedged() {
    let key = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let first = key.sign(&CONTEXT, b"same message").unwrap();
    let second = key.sign(&CONTEXT, b"same message").unwrap();
    assert_ne!(first, second);
    for signature in [first, second] {
        assert_eq!(
            key.verifying_key()
                .verify(&CONTEXT, b"same message", &signature),
            Ok(())
        );
    }
}

#[test]
fn signature_for_one_context_does_not_verify_for_another() {
    const POSTS: SigningContext = SigningContext::new(b"whitespace/post/v1");
    const GRANTS: SigningContext = SigningContext::new(b"whitespace/grant/v1");
    let key = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let signature = key.sign(&POSTS, b"payload").unwrap();
    assert_eq!(
        key.verifying_key().verify(&GRANTS, b"payload", &signature),
        Err(Error::InvalidSignature)
    );
}

#[test]
fn context_of_maximum_length_works() {
    const LONGEST: SigningContext = SigningContext::new(&[b'x'; MAX_CONTEXT_LEN]);
    let key = SigningKey::generate(SignatureAlgorithm::MlDsa87).unwrap();
    let signature = key.sign(&LONGEST, b"message").unwrap();
    assert_eq!(
        key.verifying_key().verify(&LONGEST, b"message", &signature),
        Ok(())
    );
}

// On targets that abort on panic, such as wasm32-wasip1, the test harness
// cannot catch the panic and would skip this test without saying why.
#[test]
#[should_panic(expected = "at most 255 bytes")]
#[cfg_attr(
    panic = "abort",
    ignore = "a test cannot catch a panic when the target aborts on panic"
)]
fn context_longer_than_255_bytes_panics() {
    static TOO_LONG: [u8; MAX_CONTEXT_LEN + 1] = [b'x'; MAX_CONTEXT_LEN + 1];
    let _ = SigningContext::new(&TOO_LONG);
}

#[test]
#[should_panic(expected = "use SigningContext::mls()")]
#[cfg_attr(
    panic = "abort",
    ignore = "a test cannot catch a panic when the target aborts on panic"
)]
fn empty_context_panics() {
    let _ = SigningContext::new(b"");
}

#[test]
fn mls_context_does_not_verify_under_nonempty_and_the_reverse() {
    assert!(SigningContext::mls().as_bytes().is_empty());
    const NONEMPTY: SigningContext = SigningContext::new(b"whitespace/test/v1");
    let key = SigningKey::generate(SignatureAlgorithm::MlDsa87).unwrap();
    let mls_sig = key.sign(&SigningContext::mls(), b"payload").unwrap();
    assert_eq!(
        key.verifying_key()
            .verify(&SigningContext::mls(), b"payload", &mls_sig),
        Ok(())
    );
    assert_eq!(
        key.verifying_key().verify(&NONEMPTY, b"payload", &mls_sig),
        Err(Error::InvalidSignature)
    );
    let nonempty_sig = key.sign(&NONEMPTY, b"payload").unwrap();
    assert_eq!(
        key.verifying_key()
            .verify(&SigningContext::mls(), b"payload", &nonempty_sig),
        Err(Error::InvalidSignature)
    );
}

// Symmetric encryption.

#[test]
fn seal_uses_a_fresh_nonce_each_time() {
    let key = SymmetricKey::generate().unwrap();
    let first = key.seal(b"same", b"").unwrap();
    let second = key.seal(b"same", b"").unwrap();
    assert_ne!(first[..24], second[..24]);
    assert_ne!(first, second);
}

#[test]
fn open_with_wrong_key_fails() {
    let key = SymmetricKey::generate().unwrap();
    let other = SymmetricKey::generate().unwrap();
    let sealed = key.seal(b"secret", b"aad").unwrap();
    assert_eq!(other.open(&sealed, b"aad"), Err(Error::Decryption));
}

#[test]
fn open_rejects_input_shorter_than_overhead() {
    let key = SymmetricKey::generate().unwrap();
    for len in 0..SEAL_OVERHEAD {
        assert_eq!(key.open(&vec![0; len], b""), Err(Error::Decryption));
    }
    // Exactly the overhead is a sealed empty message, and a wrong tag fails.
    assert_eq!(key.open(&[0; SEAL_OVERHEAD], b""), Err(Error::Decryption));
    let empty = key.seal(b"", b"").unwrap();
    assert_eq!(empty.len(), SEAL_OVERHEAD);
    assert_eq!(key.open(&empty, b"").unwrap(), b"");
}

// Hashing.

#[test]
fn content_hash_parsing_validates() {
    let hash = ContentHash::of(b"abc");
    let text = hash.to_hex();
    assert_eq!(text.len(), 64);
    assert_eq!(ContentHash::from_hex(&text), Ok(hash));
    assert_eq!(
        ContentHash::from_hex(&text.to_uppercase()),
        Err(Error::InvalidEncoding)
    );
    assert_eq!(
        ContentHash::from_hex(&text[..63]),
        Err(Error::InvalidEncoding)
    );
    assert_eq!(
        ContentHash::from_hex(&format!("{text}0")),
        Err(Error::InvalidEncoding)
    );
    assert_eq!(
        ContentHash::from_hex(&format!("g{}", &text[1..])),
        Err(Error::InvalidEncoding)
    );
    // A multi-byte character must not split into a false pair of digits.
    assert_eq!(
        ContentHash::from_hex(&format!("é{}", &text[2..])),
        Err(Error::InvalidEncoding)
    );
    assert_eq!(
        ContentHash::from_bytes(&[0; 31]),
        Err(Error::InvalidEncoding)
    );
    assert_eq!(
        ContentHash::from_bytes(&[0; 33]),
        Err(Error::InvalidEncoding)
    );
    assert_eq!(format!("{hash}"), text);
    assert_eq!(format!("{hash:?}"), format!("ContentHash({text})"));
}
