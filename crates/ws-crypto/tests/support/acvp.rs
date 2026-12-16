//! Loader for the vendored NIST ACVP vectors in `tests/vectors/acvp`.
//!
//! Shared by the integration tests in `tests/acvp.rs` and the unit tests in
//! `src/acvp_tests.rs`. Each field that a test file lacks stays `None`.

#![allow(dead_code, reason = "each test target uses part of these helpers")]

use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VectorSet {
    pub algorithm: String,
    pub mode: String,
    pub revision: String,
    pub test_groups: Vec<TestGroup>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestGroup {
    pub tg_id: u32,
    pub parameter_set: String,
    pub function: Option<String>,
    pub deterministic: Option<bool>,
    pub tests: Vec<TestCase>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestCase {
    pub tc_id: u32,
    pub test_passed: Option<bool>,
    pub reason: Option<String>,
    // ML-KEM
    pub d: Option<String>,
    pub z: Option<String>,
    pub ek: Option<String>,
    pub dk: Option<String>,
    pub m: Option<String>,
    pub c: Option<String>,
    pub k: Option<String>,
    // ML-DSA
    pub seed: Option<String>,
    pub pk: Option<String>,
    pub sk: Option<String>,
    pub message: Option<String>,
    pub context: Option<String>,
    pub rnd: Option<String>,
    pub signature: Option<String>,
}

pub const ML_KEM_KEYGEN: &str = include_str!("../vectors/acvp/ML-KEM-keyGen-FIPS203.json");
pub const ML_KEM_ENCAP_DECAP: &str = include_str!("../vectors/acvp/ML-KEM-encapDecap-FIPS203.json");
pub const ML_DSA_KEYGEN: &str = include_str!("../vectors/acvp/ML-DSA-keyGen-FIPS204.json");
pub const ML_DSA_SIGGEN: &str = include_str!("../vectors/acvp/ML-DSA-sigGen-FIPS204.json");
pub const ML_DSA_SIGVER: &str = include_str!("../vectors/acvp/ML-DSA-sigVer-FIPS204.json");

pub fn load(json: &str) -> VectorSet {
    serde_json::from_str(json).expect("vendored vector file parses")
}

/// Decodes a hex field that the test needs.
pub fn hex(field: &Option<String>) -> Vec<u8> {
    let text = field.as_deref().expect("field present in vector");
    assert!(text.len().is_multiple_of(2), "odd hex length");
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("valid hex"))
        .collect()
}

/// Decodes a hex field into a fixed-size array.
pub fn hex_array<const N: usize>(field: &Option<String>) -> [u8; N] {
    hex(field)
        .try_into()
        .expect("field has the expected length")
}

/// Puts the ws-crypto tag byte in front of a raw FIPS encoding.
pub fn tagged(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    out.extend_from_slice(body);
    out
}

/// The context of a test case as a static byte string.
///
/// `SigningContext` only takes static strings, because real contexts are
/// constants. Test contexts come from a file, so we leak them. Tests run
/// once and exit.
pub fn leak(bytes: Vec<u8>) -> &'static [u8] {
    Box::leak(bytes.into_boxed_slice())
}

/// Counts what a test covered, so a broken filter cannot pass silently.
#[derive(Default, Debug)]
pub struct Tally {
    pub cases: usize,
    pub failing_cases: usize,
}
