//! NIST ACVP known-answer tests that the public API cannot express.
//!
//! These cases fix the randomness that the public API always draws from the
//! operating system, or start from an expanded private key where the public
//! API only accepts seeds. They use the crate-private hooks in the
//! `testing` modules. Everything else runs through the public API in
//! `tests/acvp.rs`.

#[path = "../tests/support/acvp.rs"]
mod acvp;

use acvp::{Tally, hex, hex_array, load, tagged};

use crate::{
    DecapsulationKey, EncapsulationKey, KemAlgorithm, KemCiphertext, SignatureAlgorithm,
    SigningContext, SigningKey, kem, sign,
};

fn kem_parameters(parameter_set: &str) -> (KemAlgorithm, u8, u8) {
    match parameter_set {
        "ML-KEM-768" => (KemAlgorithm::MlKem768, 0x11, 0x12),
        "ML-KEM-1024" => (KemAlgorithm::MlKem1024, 0x21, 0x22),
        other => panic!("unexpected parameter set {other}"),
    }
}

fn dsa_parameters(parameter_set: &str) -> (SignatureAlgorithm, u8) {
    match parameter_set {
        "ML-DSA-65" => (SignatureAlgorithm::MlDsa65, 0x32),
        "ML-DSA-87" => (SignatureAlgorithm::MlDsa87, 0x42),
        other => panic!("unexpected parameter set {other}"),
    }
}

#[test]
fn ml_kem_key_generation_expands_to_vector_key() {
    let set = load(acvp::ML_KEM_KEYGEN);
    for group in &set.test_groups {
        let (algorithm, _, _) = kem_parameters(&group.parameter_set);
        for case in &group.tests {
            let mut seed = [0u8; 64];
            seed[..32].copy_from_slice(&hex(&case.d));
            seed[32..].copy_from_slice(&hex(&case.z));
            let key = DecapsulationKey::from_random_seed(algorithm, &seed);
            assert_eq!(key.expanded_bytes(), hex(&case.dk), "tcId {}", case.tc_id);
        }
    }
}

#[test]
fn ml_kem_encapsulation() {
    let set = load(acvp::ML_KEM_ENCAP_DECAP);
    let mut tally = Tally::default();
    for group in &set.test_groups {
        if group.function.as_deref() != Some("encapsulation") {
            continue;
        }
        let (_, ek_tag, ct_tag) = kem_parameters(&group.parameter_set);
        for case in &group.tests {
            let key = EncapsulationKey::from_bytes(&tagged(ek_tag, &hex(&case.ek)))
                .expect("vector key is valid");
            let (ciphertext, secret) =
                kem::testing::encapsulate_with_randomness(&key, &hex_array(&case.m));
            assert_eq!(
                ciphertext.as_bytes(),
                tagged(ct_tag, &hex(&case.c)),
                "tcId {}",
                case.tc_id
            );
            assert_eq!(
                secret.as_bytes().as_slice(),
                hex(&case.k),
                "tcId {}",
                case.tc_id
            );
            tally.cases += 1;
        }
    }
    assert_eq!(tally.cases, 10, "{tally:?}");
}

#[test]
fn ml_kem_decapsulation_including_invalid_ciphertexts() {
    let set = load(acvp::ML_KEM_ENCAP_DECAP);
    let mut tally = Tally::default();
    for group in &set.test_groups {
        if group.function.as_deref() != Some("decapsulation") {
            continue;
        }
        let (_, _, ct_tag) = kem_parameters(&group.parameter_set);
        for case in &group.tests {
            // For a modified ciphertext the vector's k is the implicit
            // rejection secret. Getting it right shows the rejection path
            // matches FIPS 203.
            let ciphertext =
                KemCiphertext::from_bytes(&tagged(ct_tag, &hex(&case.c))).expect("valid length");
            let secret = kem::testing::decapsulate_expanded(&hex(&case.dk), &ciphertext)
                .expect("vector key has the right length");
            assert_eq!(
                secret.as_bytes().as_slice(),
                hex(&case.k),
                "tcId {}",
                case.tc_id
            );
            tally.cases += 1;
            tally.failing_cases += usize::from(!case.test_passed.expect("testPassed present"));
        }
    }
    assert_eq!(tally.cases, 20, "{tally:?}");
    assert_eq!(tally.failing_cases, 10, "{tally:?}");
}

#[test]
fn ml_dsa_key_generation_expands_to_vector_key() {
    let set = load(acvp::ML_DSA_KEYGEN);
    for group in &set.test_groups {
        let (algorithm, _) = dsa_parameters(&group.parameter_set);
        for case in &group.tests {
            let key = SigningKey::from_random_seed(algorithm, &hex_array(&case.seed));
            assert_eq!(key.expanded_bytes(), hex(&case.sk), "tcId {}", case.tc_id);
        }
    }
}

#[test]
fn ml_dsa_signature_generation() {
    let set = load(acvp::ML_DSA_SIGGEN);
    let mut deterministic = 0;
    let mut hedged = 0;
    for group in &set.test_groups {
        let (algorithm, sig_tag) = dsa_parameters(&group.parameter_set);
        let is_deterministic = group.deterministic.expect("deterministic present");
        for case in &group.tests {
            // Deterministic signing is hedged signing with rnd = 0.
            let randomness = if is_deterministic {
                [0u8; 32]
            } else {
                hex_array(&case.rnd)
            };
            let signature = sign::testing::sign_expanded(
                algorithm,
                &hex(&case.sk),
                &hex(&case.context),
                &hex(&case.message),
                &randomness,
            )
            .expect("signing succeeds");
            assert_eq!(
                signature.as_bytes(),
                tagged(sig_tag, &hex(&case.signature)),
                "tcId {}",
                case.tc_id
            );
            if is_deterministic {
                deterministic += 1;
            } else {
                hedged += 1;
            }
        }
    }
    assert_eq!((deterministic, hedged), (6, 6));
}

/// The private signing path used by `SigningKey::sign` matches the backend
/// called directly, so the expanded-key test above covers it.
#[test]
fn ml_dsa_signing_path_matches_expanded_key_path() {
    const CONTEXT: SigningContext = SigningContext::new(b"ws-crypto/test");
    for algorithm in [SignatureAlgorithm::MlDsa65, SignatureAlgorithm::MlDsa87] {
        let key = SigningKey::from_random_seed(algorithm, &[7u8; 32]);
        let randomness = [9u8; 32];
        let via_key =
            sign::testing::sign_with_randomness(&key, &CONTEXT, b"message", &randomness).unwrap();
        let via_expanded = sign::testing::sign_expanded(
            algorithm,
            key.expanded_bytes(),
            CONTEXT.as_bytes(),
            b"message",
            &randomness,
        )
        .unwrap();
        assert_eq!(via_key, via_expanded);
    }
}
