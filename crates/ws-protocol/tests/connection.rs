//! Tests for the connection statement: what vectors cannot hold.
//!
//! Wire parsing and verification refusals live in the vectors
//! (`tests/connection_vectors.rs`). This file keeps the constructor's
//! refusals, a sign-and-verify round trip, the time arithmetic at the
//! `u64` extremes, a statement presented as another type (raw, and with
//! the type byte rewritten), and a table of hostile connect codes.

mod support;

use support::*;
use ws_crypto::SigningKey;
use ws_protocol::{
    ConnectionStatement, Error, KeyId, ProviderId, StructureType, UnixTime, decode_connect_code,
    encode_connect_code,
};

fn provider_key() -> SigningKey {
    key("provider")
}

fn hub_root_key_id() -> KeyId {
    KeyId::of(identity_key("hub").verifying_key())
}

const BASE_URL: &[u8] = b"https://node.example.com";

fn statement(url: &[u8], issued_at: UnixTime) -> Result<ConnectionStatement, Error> {
    ConnectionStatement::new(hub_root_key_id(), account(), url, issued_at)
}

/// `code` with a line break after every 76 characters.
fn wrapped(code: &str) -> String {
    let lines: Vec<_> = code.as_bytes().chunks(76).collect();
    String::from_utf8(lines.join(&b'\n')).unwrap()
}

#[test]
fn constructor_refusals() {
    let mut long = b"https://node.example.com/".to_vec();
    long.resize(256, b'a');
    let cases: &[(&str, &[u8], Error)] = &[
        ("empty url", b"", Error::Malformed),
        ("url of 256 bytes", &long, Error::OverLimit),
        ("not a url", b"javascript:alert(1)", Error::Malformed),
        (
            "url with userinfo",
            b"https://user@node.example.com",
            Error::Malformed,
        ),
    ];
    for (label, url, expected) in cases {
        let result = statement(url, now());
        assert_eq!(result.err(), Some(*expected), "case: {label}");
    }
}

#[test]
fn sign_refuses_ml_dsa_87() {
    let root = identity_key("root");
    let stmt = statement(BASE_URL, now()).unwrap();
    assert_eq!(stmt.sign(&root).err(), Some(Error::UnsupportedAlgorithm));
}

#[test]
fn a_statement_issued_by_a_provider_key_verifies() {
    let pk = provider_key();
    let stmt = statement(BASE_URL, now()).unwrap().sign(&pk).unwrap();
    let verified = stmt
        .verify(
            pk.verifying_key(),
            &account(),
            &hub_root_key_id(),
            now(),
            None,
        )
        .unwrap();
    assert_eq!(verified.provider_id(), ProviderId::of(pk.verifying_key()));
    assert_eq!(verified.contents().account(), account());
    assert_eq!(verified.contents().base_url(), BASE_URL);
    assert_eq!(verified.contents().issued_at(), now());
    assert_eq!(verified.contents().hub_root_key_id(), hub_root_key_id());
}

#[test]
fn time_extremes() {
    let pk = provider_key();
    let cases: &[(u64, u64, bool)] = &[
        (0, 3600, true),                        // earliest issued_at, within window
        (0, 3601, false),                       // earliest, one second past the window
        (u64::MAX - 300, u64::MAX - 300, true), // near u64::MAX, no wrap-around
        (u64::MAX - 300, u64::MAX, true),       // near u64::MAX, now at the edge
    ];
    for &(issued_at, now_secs, should_pass) in cases {
        let stmt = statement(BASE_URL, UnixTime::from_secs(issued_at))
            .unwrap()
            .sign(&pk)
            .unwrap();
        let result = stmt.verify(
            pk.verifying_key(),
            &account(),
            &hub_root_key_id(),
            UnixTime::from_secs(now_secs),
            None,
        );
        assert_eq!(
            result.is_ok(),
            should_pass,
            "issued_at={issued_at}, now={now_secs}"
        );
    }
}

#[test]
fn cross_type_refusal() {
    let pk = provider_key();
    let stmt = statement(BASE_URL, now()).unwrap().sign(&pk).unwrap();
    // Raw bytes as a lease: WrongStructureType.
    let err = ws_protocol::SignedLease::from_bytes(stmt.as_bytes())
        .and_then(|s| s.verify(pk.verifying_key(), &provider_id("provider"), now()))
        .err();
    assert_eq!(err, Some(Error::WrongStructureType));
    // Type byte rewritten to lease: BadSignature.
    let mut bytes = stmt.as_bytes().to_vec();
    bytes[5] = StructureType::Lease.code();
    let err = ws_protocol::SignedLease::from_bytes(&bytes)
        .and_then(|s| s.verify(pk.verifying_key(), &provider_id("provider"), now()))
        .err();
    assert_eq!(err, Some(Error::BadSignature));
}

#[test]
fn connect_code_round_trip() {
    let pk = provider_key();
    let stmt = statement(BASE_URL, now()).unwrap().sign(&pk).unwrap();
    let code = encode_connect_code(&stmt, pk.verifying_key()).unwrap();
    let (decoded_stmt, decoded_key) = decode_connect_code(&code).unwrap();
    assert_eq!(decoded_stmt.as_bytes(), stmt.as_bytes());
    assert_eq!(decoded_key.as_bytes(), pk.verifying_key().as_bytes());
}

#[test]
fn connect_code_at_the_bound() {
    let pk = provider_key();
    let mut url = b"http://a:1/".to_vec();
    url.resize(255, b'a');
    let ext_data = vec![0u8; 1024];
    let extensions: Vec<_> = (0..8u16)
        .map(|t| ws_protocol::Extension::new(t * 2 + 1, &ext_data).unwrap())
        .collect();
    let stmt = statement(&url, now())
        .unwrap()
        .with_extensions(extensions)
        .unwrap()
        .sign(&pk)
        .unwrap();
    let code = encode_connect_code(&stmt, pk.verifying_key()).unwrap();
    // The largest valid code decodes.
    let (decoded, _) = decode_connect_code(&code).unwrap();
    assert_eq!(decoded.as_bytes(), stmt.as_bytes());
    // One character more is over_limit.
    let too_long = format!("{code}A");
    assert_eq!(decode_connect_code(&too_long).err(), Some(Error::OverLimit));
    // White space does not count, so the same code in lines decodes.
    let in_lines = format!(" \t{}\r\n", wrapped(&code));
    let (decoded, _) = decode_connect_code(&in_lines).unwrap();
    assert_eq!(decoded.as_bytes(), stmt.as_bytes());
}

#[test]
fn connect_code_hostile_inputs() {
    let pk = provider_key();
    let stmt = statement(BASE_URL, now()).unwrap().sign(&pk).unwrap();
    let cases: Vec<(&str, String, Error)> = vec![
        ("empty", String::new(), Error::Malformed),
        ("not base64", "not!valid@base64".into(), Error::Malformed),
        ("over-long input", "A".repeat(40_000), Error::OverLimit),
        (
            "extra bytes between envelope and key",
            {
                let mut b = stmt.as_bytes().to_vec();
                b.extend_from_slice(&[0xAA, 0xBB, 0xCC]);
                b.extend_from_slice(pk.verifying_key().as_bytes());
                base64url(&b)
            },
            Error::Malformed,
        ),
        (
            "extra bytes after the key",
            {
                let mut b = stmt.as_bytes().to_vec();
                b.extend_from_slice(pk.verifying_key().as_bytes());
                b.extend_from_slice(&[0x00, 0x01, 0x02]);
                base64url(&b)
            },
            Error::Malformed,
        ),
        (
            "wrong key tag",
            {
                let mut b = stmt.as_bytes().to_vec();
                b.push(0x41); // ML-DSA-87 tag
                b.resize(b.len() + 1952, 0x00);
                base64url(&b)
            },
            Error::UnsupportedAlgorithm,
        ),
    ];
    for (label, text, expected) in &cases {
        assert_eq!(
            decode_connect_code(text).err(),
            Some(*expected),
            "case: {label}"
        );
    }
}

#[test]
fn encode_refuses_ml_dsa_87() {
    let pk = provider_key();
    let stmt = statement(BASE_URL, now()).unwrap().sign(&pk).unwrap();
    let root = identity_key("root");
    assert_eq!(
        encode_connect_code(&stmt, root.verifying_key()).err(),
        Some(Error::UnsupportedAlgorithm)
    );
}
