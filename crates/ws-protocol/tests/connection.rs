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

// --- Constructor refusals ---

#[test]
fn constructor_refusals() {
    let cases: &[(&str, &[u8], Error)] = &[
        ("empty url", b"", Error::Malformed),
        ("url of 256 bytes", b"https://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.example.com", Error::OverLimit),
        ("not a url", b"javascript:alert(1)", Error::Malformed),
        ("url with userinfo", b"https://user@node.example.com", Error::Malformed),
    ];
    for (label, url, expected) in cases {
        let result = ConnectionStatement::new(hub_root_key_id(), account(), url, now());
        assert_eq!(result.err(), Some(*expected), "case: {label}");
    }
}

#[test]
fn sign_refuses_ml_dsa_87() {
    let root = identity_key("root");
    let stmt = ConnectionStatement::new(hub_root_key_id(), account(), BASE_URL, now()).unwrap();
    assert_eq!(stmt.sign(&root).err(), Some(Error::UnsupportedAlgorithm));
}

// --- Round trip ---

#[test]
fn a_statement_issued_by_a_provider_key_verifies() {
    let pk = provider_key();
    let stmt = ConnectionStatement::new(hub_root_key_id(), account(), BASE_URL, now())
        .unwrap()
        .sign(&pk)
        .unwrap();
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

// --- Time extremes ---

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
        let stmt = ConnectionStatement::new(
            hub_root_key_id(),
            account(),
            BASE_URL,
            UnixTime::from_secs(issued_at),
        )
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

// --- Cross-type refusal ---

#[test]
fn cross_type_refusal() {
    let pk = provider_key();
    let stmt = ConnectionStatement::new(hub_root_key_id(), account(), BASE_URL, now())
        .unwrap()
        .sign(&pk)
        .unwrap();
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

// --- Connect code ---

#[test]
fn connect_code_round_trip() {
    let pk = provider_key();
    let stmt = ConnectionStatement::new(hub_root_key_id(), account(), BASE_URL, now())
        .unwrap()
        .sign(&pk)
        .unwrap();
    let code = encode_connect_code(&stmt, pk.verifying_key()).unwrap();
    let (decoded_stmt, decoded_key) = decode_connect_code(&code).unwrap();
    assert_eq!(decoded_stmt.as_bytes(), stmt.as_bytes());
    assert_eq!(decoded_key.as_bytes(), pk.verifying_key().as_bytes());

    // Whitespace is stripped: a wrapped code decodes to the same bytes.
    let wrapped = format!(
        " \t{}\r\n",
        code.chars()
            .enumerate()
            .map(|(i, c)| {
                if i > 0 && i % 76 == 0 {
                    format!("\n{c}")
                } else {
                    format!("{c}")
                }
            })
            .collect::<String>()
    );
    let (ws_stmt, ws_key) = decode_connect_code(&wrapped).unwrap();
    assert_eq!(ws_stmt.as_bytes(), stmt.as_bytes());
    assert_eq!(ws_key.as_bytes(), pk.verifying_key().as_bytes());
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
    let stmt = ConnectionStatement::new(hub_root_key_id(), account(), &url, now())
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
    // The largest code wrapped with line breaks decodes.
    let wrapped: String = code
        .chars()
        .enumerate()
        .map(|(i, c)| {
            if i > 0 && i % 76 == 0 {
                format!("\n{c}")
            } else {
                format!("{c}")
            }
        })
        .collect();
    let (wrap_decoded, _) = decode_connect_code(&wrapped).unwrap();
    assert_eq!(wrap_decoded.as_bytes(), stmt.as_bytes());
}

#[test]
fn connect_code_hostile_inputs() {
    let pk = provider_key();
    let stmt = ConnectionStatement::new(hub_root_key_id(), account(), BASE_URL, now())
        .unwrap()
        .sign(&pk)
        .unwrap();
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
    let stmt = ConnectionStatement::new(hub_root_key_id(), account(), BASE_URL, now())
        .unwrap()
        .sign(&pk)
        .unwrap();
    let root = identity_key("root");
    assert_eq!(
        encode_connect_code(&stmt, root.verifying_key()).err(),
        Some(Error::UnsupportedAlgorithm)
    );
}
