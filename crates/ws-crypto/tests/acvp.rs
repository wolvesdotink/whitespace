//! NIST ACVP known-answer tests that the public API can express.
//!
//! Cases that need the vector's own randomness or an expanded private key
//! live in `src/acvp_tests.rs`. See `tests/vectors/README.md` for the source
//! of the vectors and how the subset was cut.

#[path = "support/acvp.rs"]
mod acvp;

use acvp::{Tally, hex, hex_array, leak, load, tagged};
use ws_crypto::{
    DecapsulationKey, EncapsulationKey, KemAlgorithm, Signature, SignatureAlgorithm,
    SigningContext, SigningKey, VerifyingKey,
};

/// ACVP vectors may carry an empty context, which `SigningContext::new`
/// now refuses. Use `mls()` for the empty case.
fn acvp_context(ctx: &Option<String>) -> SigningContext {
    let bytes = hex(ctx);
    if bytes.is_empty() {
        SigningContext::mls()
    } else {
        SigningContext::new(leak(bytes))
    }
}

// Tags from the table in the crate docs. Spelled out here so that a change
// to the wire format breaks these tests.
fn kem_tags(parameter_set: &str) -> (KemAlgorithm, u8, u8) {
    match parameter_set {
        "ML-KEM-768" => (KemAlgorithm::MlKem768, 0x11, 0x12),
        "ML-KEM-1024" => (KemAlgorithm::MlKem1024, 0x21, 0x22),
        other => panic!("unexpected parameter set {other}"),
    }
}

fn dsa_tags(parameter_set: &str) -> (SignatureAlgorithm, u8, u8) {
    match parameter_set {
        "ML-DSA-65" => (SignatureAlgorithm::MlDsa65, 0x31, 0x32),
        "ML-DSA-87" => (SignatureAlgorithm::MlDsa87, 0x41, 0x42),
        other => panic!("unexpected parameter set {other}"),
    }
}

#[test]
fn ml_kem_key_generation_from_seed() {
    let set = load(acvp::ML_KEM_KEYGEN);
    assert_eq!(
        (set.mode.as_str(), set.revision.as_str()),
        ("keyGen", "FIPS203")
    );
    let mut seen = Vec::new();
    for group in &set.test_groups {
        let (algorithm, ek_tag, _) = kem_tags(&group.parameter_set);
        seen.push(algorithm);
        for case in &group.tests {
            // The FIPS 203 seed is d || z.
            let mut seed = [0u8; 64];
            seed[..32].copy_from_slice(&hex(&case.d));
            seed[32..].copy_from_slice(&hex(&case.z));
            let key = DecapsulationKey::from_random_seed(algorithm, &seed);
            assert_eq!(key.algorithm(), algorithm);
            assert_eq!(
                key.encapsulation_key().as_bytes(),
                tagged(ek_tag, &hex(&case.ek)),
                "tcId {}",
                case.tc_id
            );
            assert_eq!(key.export_seed(), &seed);
        }
    }
    assert_eq!(seen, [KemAlgorithm::MlKem768, KemAlgorithm::MlKem1024]);
}

#[test]
fn ml_kem_encapsulation_key_check() {
    let set = load(acvp::ML_KEM_ENCAP_DECAP);
    let mut tally = Tally::default();
    for group in &set.test_groups {
        if group.function.as_deref() != Some("encapsulationKeyCheck") {
            continue;
        }
        let (_, ek_tag, _) = kem_tags(&group.parameter_set);
        for case in &group.tests {
            let expected = case.test_passed.expect("testPassed present");
            let parsed = EncapsulationKey::from_bytes(&tagged(ek_tag, &hex(&case.ek)));
            assert_eq!(parsed.is_ok(), expected, "tcId {}", case.tc_id);
            tally.cases += 1;
            tally.failing_cases += usize::from(!expected);
        }
    }
    assert_eq!(tally.cases, 20, "{tally:?}");
    assert!(tally.failing_cases > 0, "{tally:?}");
}

#[test]
fn ml_dsa_key_generation_from_seed() {
    let set = load(acvp::ML_DSA_KEYGEN);
    assert_eq!(
        (set.mode.as_str(), set.revision.as_str()),
        ("keyGen", "FIPS204")
    );
    let mut seen = Vec::new();
    for group in &set.test_groups {
        let (algorithm, vk_tag, _) = dsa_tags(&group.parameter_set);
        seen.push(algorithm);
        for case in &group.tests {
            let seed: [u8; 32] = hex_array(&case.seed);
            let key = SigningKey::from_random_seed(algorithm, &seed);
            assert_eq!(
                key.verifying_key().as_bytes(),
                tagged(vk_tag, &hex(&case.pk)),
                "tcId {}",
                case.tc_id
            );
            assert_eq!(key.export_seed(), &seed);
        }
    }
    assert_eq!(
        seen,
        [SignatureAlgorithm::MlDsa65, SignatureAlgorithm::MlDsa87]
    );
}

#[test]
fn ml_dsa_signature_verification() {
    let set = load(acvp::ML_DSA_SIGVER);
    let mut tally = Tally::default();
    for group in &set.test_groups {
        let (_, vk_tag, sig_tag) = dsa_tags(&group.parameter_set);
        for case in &group.tests {
            let expected = case.test_passed.expect("testPassed present");
            let key = VerifyingKey::from_bytes(&tagged(vk_tag, &hex(&case.pk))).expect("valid key");
            let context = acvp_context(&case.context);
            let verified = Signature::from_bytes(&tagged(sig_tag, &hex(&case.signature)))
                .and_then(|sig| key.verify(&context, &hex(&case.message), &sig));
            assert_eq!(
                verified.is_ok(),
                expected,
                "tcId {} ({:?})",
                case.tc_id,
                case.reason
            );
            tally.cases += 1;
            tally.failing_cases += usize::from(!expected);
        }
    }
    assert_eq!(tally.cases, 12, "{tally:?}");
    assert_eq!(tally.failing_cases, 8, "{tally:?}");
}

#[test]
fn ml_dsa_generated_signatures_verify() {
    let set = load(acvp::ML_DSA_SIGGEN);
    let mut tally = Tally::default();
    for group in &set.test_groups {
        let (_, vk_tag, sig_tag) = dsa_tags(&group.parameter_set);
        for case in &group.tests {
            let key = VerifyingKey::from_bytes(&tagged(vk_tag, &hex(&case.pk))).expect("valid key");
            let sig = Signature::from_bytes(&tagged(sig_tag, &hex(&case.signature)))
                .expect("valid signature encoding");
            let context = acvp_context(&case.context);
            key.verify(&context, &hex(&case.message), &sig)
                .unwrap_or_else(|e| panic!("tcId {}: {e}", case.tc_id));
            tally.cases += 1;
        }
    }
    assert_eq!(tally.cases, 12, "{tally:?}");
}
