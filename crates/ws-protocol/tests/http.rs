//! The wire types of the HTTP binding, `docs/protocol/storage-http.md`:
//! round trips, each rejection in the documented order, and properties.

mod support;

use proptest::prelude::*;
use support::*;
use ws_protocol::{
    ContentId, Error, Extension, LeaseAcknowledgement, ObjectState, SignedLease, VerifiedLease,
    http::{
        LeaseBatch, LeaseBatchAnswer, LeaseResult, ProblemCode, ProviderDescription,
        decode_grant_header, encode_grant_header,
    },
    limits::{
        MAX_ACKNOWLEDGEMENT_LEN, MAX_ENVELOPE_LEN, MAX_GRANT_EXTENSION_LIST_LEN,
        MAX_GRANT_HEADER_ENVELOPE_LEN, MAX_GRANT_HEADER_LEN, MAX_LEASE_BATCH, MAX_LEASE_BATCH_LEN,
        MAX_OBJECT_SIZE,
    },
};

fn signed_lease(retain_days: u64) -> SignedLease {
    simple_lease(
        ContentId::of(b"manifest"),
        now().saturating_add(retain_days * DAY),
    )
    .sign(&key("hub-grant"))
    .unwrap()
}

fn verified(lease: &SignedLease) -> VerifiedLease {
    SignedLease::from_bytes(lease.as_bytes())
        .unwrap()
        .verify(
            key("hub-grant").verifying_key(),
            &provider_id("provider"),
            now(),
        )
        .unwrap()
}

fn extension() -> Extension {
    Extension::new(7, b"x").unwrap()
}

// Lease batches.

#[test]
fn lease_batch_round_trips() {
    let a = signed_lease(1);
    let b = signed_lease(2);
    let batch = LeaseBatch::new(vec![a.as_bytes().to_vec(), b.as_bytes().to_vec()])
        .unwrap()
        .with_extensions(vec![extension()])
        .unwrap();
    let bytes = batch.to_bytes().unwrap();
    let parsed = LeaseBatch::from_bytes(&bytes).unwrap();
    assert_eq!(parsed, batch);
    assert_eq!(parsed.to_bytes().unwrap(), bytes);
    assert_eq!(parsed.lease_ids(), vec![a.content_id(), b.content_id()]);
    assert_eq!(parsed.leases()[1], b.as_bytes());
    assert_eq!(parsed.extensions(), &[extension()]);
}

#[test]
fn lease_batch_layout() {
    let bytes = LeaseBatch::new(vec![vec![0xaa, 0xbb]])
        .unwrap()
        .to_bytes()
        .unwrap();
    assert_eq!(bytes, [1, 0, 1, 0, 0, 0, 2, 0xaa, 0xbb, 0]);
}

#[test]
fn lease_batch_constructor_limits() {
    assert_eq!(LeaseBatch::new(vec![]), Err(Error::Malformed));
    assert_eq!(LeaseBatch::new(vec![vec![]]), Err(Error::Malformed));
    assert_eq!(
        LeaseBatch::new(vec![vec![1]; MAX_LEASE_BATCH + 1]),
        Err(Error::OverLimit)
    );
    assert_eq!(
        LeaseBatch::new(vec![vec![0; MAX_ENVELOPE_LEN + 1]]),
        Err(Error::OverLimit)
    );
    assert!(LeaseBatch::new(vec![vec![1]; MAX_LEASE_BATCH]).is_ok());
}

#[test]
fn largest_lease_batch_fits_its_limit() {
    let batch = LeaseBatch::new(vec![vec![7; MAX_ENVELOPE_LEN]; MAX_LEASE_BATCH])
        .unwrap()
        .with_extensions(
            (0..8)
                .map(|i| Extension::new(2 * i + 1, &[0; 1024]).unwrap())
                .collect(),
        )
        .unwrap();
    assert_eq!(batch.to_bytes().unwrap().len(), MAX_LEASE_BATCH_LEN);
}

#[test]
fn lease_batch_rejections_in_order() {
    let cases: [(&[u8], Error); 9] = [
        (&[], Error::Malformed),
        (&[2, 0, 1, 0, 0, 0, 1, 9, 0], Error::UnknownVersion),
        (&[1, 0, 0, 0], Error::Malformed),
        (&[1, 0, 17], Error::OverLimit),
        (&[1, 0, 1, 0, 0, 0, 0], Error::Malformed),
        // 540673 bytes, refused before the bytes are read.
        (&[1, 0, 1, 0, 0x08, 0x40, 0x01], Error::OverLimit),
        (&[1, 0, 1, 0, 0, 0, 2, 9], Error::Malformed),
        (
            &[1, 0, 1, 0, 0, 0, 1, 9, 1, 0, 2, 0, 0],
            Error::UnknownCriticalExtension,
        ),
        (&[1, 0, 1, 0, 0, 0, 1, 9, 0, 0], Error::Malformed),
    ];
    for (bytes, error) in cases {
        assert_eq!(LeaseBatch::from_bytes(bytes), Err(error), "{bytes:?}");
    }
    // The largest envelope length passes the length check.
    assert_eq!(
        LeaseBatch::from_bytes(&[1, 0, 1, 0, 0x08, 0x40, 0x00]),
        Err(Error::Malformed)
    );
}

/// Section 6.1: every body of a lease batch request has exactly one
/// outcome. The byte cap comes before parsing, the parser's codes come
/// next, and the advertised maximum comes after a successful parse.
#[test]
fn lease_batch_request_body_has_one_outcome() {
    let code = |c: &str| ProblemCode::new(c).unwrap();
    let three = LeaseBatch::new(vec![vec![1], vec![2], vec![3]]).unwrap();
    let bytes = three.to_bytes().unwrap();
    // Within the advertised maximum, the batch.
    assert_eq!(LeaseBatch::from_request_body(&bytes, 3), Ok(three.clone()));
    assert_eq!(LeaseBatch::from_request_body(&bytes, 16), Ok(three));
    // A valid batch above the advertised maximum: too_large.
    assert_eq!(
        LeaseBatch::from_request_body(&bytes, 2),
        Err(code("too_large"))
    );
    // A count of 17 is a framing error, whatever the provider advertises.
    for max in [1, 16] {
        assert_eq!(
            LeaseBatch::from_request_body(&[1, 0, 17], max),
            Err(code("over_limit"))
        );
    }
    // Other framing errors keep their parser codes.
    assert_eq!(
        LeaseBatch::from_request_body(&[1, 0, 0, 0], 16),
        Err(code("malformed"))
    );
    assert_eq!(
        LeaseBatch::from_request_body(&[2, 0, 1, 0, 0, 0, 1, 9, 0], 16),
        Err(code("unknown_version"))
    );
    // A body above the byte cap: too_large, before parsing. The same
    // bytes alone parse to another error, so the order is visible.
    let mut over = vec![1, 0, 17];
    over.resize(MAX_LEASE_BATCH_LEN + 1, 0);
    assert_eq!(LeaseBatch::from_bytes(&over), Err(Error::OverLimit));
    assert_eq!(
        LeaseBatch::from_request_body(&over, 16),
        Err(code("too_large"))
    );
    // A body of exactly the cap is parsed.
    let mut at_cap = vec![1, 0, 17];
    at_cap.resize(MAX_LEASE_BATCH_LEN, 0);
    assert_eq!(
        LeaseBatch::from_request_body(&at_cap, 16),
        Err(code("over_limit"))
    );
}

// Lease batch answers.

fn answer_for(a: &SignedLease) -> (LeaseBatch, LeaseBatchAnswer) {
    let batch = LeaseBatch::new(vec![a.as_bytes().to_vec(), vec![1, 2, 3]]).unwrap();
    let acknowledgement =
        LeaseAcknowledgement::new(&verified(a), vec![ObjectState::Present]).unwrap();
    let answer = LeaseBatchAnswer::new(vec![
        LeaseResult::Acknowledged(acknowledgement),
        LeaseResult::Refused(Error::Malformed.into()),
    ])
    .unwrap();
    (batch, answer)
}

#[test]
fn lease_batch_answer_round_trips_and_matches() {
    let lease = signed_lease(1);
    let (batch, answer) = answer_for(&lease);
    let answer = answer.with_extensions(vec![extension()]).unwrap();
    let bytes = answer.to_bytes().unwrap();
    let parsed = LeaseBatchAnswer::from_bytes(&bytes).unwrap();
    assert_eq!(parsed, answer);
    assert_eq!(parsed.to_bytes().unwrap(), bytes);
    assert_eq!(parsed.check_answers(&batch), Ok(()));
    let LeaseResult::Acknowledged(acknowledgement) = &parsed.results()[0] else {
        panic!("first result is an acknowledgement");
    };
    assert_eq!(acknowledgement.absent(&verified(&lease)), Ok(vec![]));
    assert_eq!(
        parsed.results()[1],
        LeaseResult::Refused(ProblemCode::new("malformed").unwrap())
    );
}

#[test]
fn lease_batch_answer_must_match_its_batch() {
    let lease = signed_lease(1);
    let (batch, answer) = answer_for(&lease);
    // Another number of results.
    let short = LeaseBatch::new(vec![lease.as_bytes().to_vec()]).unwrap();
    assert_eq!(answer.check_answers(&short), Err(Error::LeaseMismatch));
    // An acknowledgement at the wrong position.
    let swapped = LeaseBatch::new(vec![vec![1, 2, 3], lease.as_bytes().to_vec()]).unwrap();
    assert_eq!(answer.check_answers(&swapped), Err(Error::LeaseMismatch));
    // A refusal names no lease, so it matches any position.
    let refusals = LeaseBatchAnswer::new(vec![
        LeaseResult::Refused(ProblemCode::new("expired").unwrap()),
        LeaseResult::Refused(ProblemCode::new("provider_failure").unwrap()),
    ])
    .unwrap();
    assert_eq!(refusals.check_answers(&batch), Ok(()));
}

#[test]
fn lease_batch_answer_constructor_limits() {
    assert_eq!(LeaseBatchAnswer::new(vec![]), Err(Error::Malformed));
    let refused = LeaseResult::Refused(ProblemCode::new("expired").unwrap());
    assert_eq!(
        LeaseBatchAnswer::new(vec![refused.clone(); MAX_LEASE_BATCH + 1]),
        Err(Error::OverLimit)
    );
    assert!(LeaseBatchAnswer::new(vec![refused; MAX_LEASE_BATCH]).is_ok());
}

#[test]
fn lease_batch_answer_rejections_in_order() {
    let ack = {
        let lease = signed_lease(1);
        LeaseAcknowledgement::new(&verified(&lease), vec![ObjectState::Absent])
            .unwrap()
            .to_bytes()
            .unwrap()
    };
    let with_ack = |len: u16, body: &[u8]| {
        let mut bytes = vec![1, 0, 1, 1];
        bytes.extend_from_slice(&len.to_be_bytes());
        bytes.extend_from_slice(body);
        bytes.push(0);
        bytes
    };
    let mut bad_state = ack.clone();
    bad_state[36] = 3;
    let over = u16::try_from(MAX_ACKNOWLEDGEMENT_LEN + 1).unwrap();
    let cases: Vec<(Vec<u8>, Error)> = vec![
        (vec![], Error::Malformed),
        (vec![2, 0, 1, 2, 1, b'a', 0], Error::UnknownVersion),
        (vec![1, 0, 0, 0], Error::Malformed),
        (vec![1, 0, 17], Error::OverLimit),
        // Tag 3 in front of a complete, valid refusal and in front of a
        // complete, valid acknowledgement: only the tag check can refuse
        // these.
        (vec![1, 0, 1, 3, 1, b'a', 0], Error::Malformed),
        (
            {
                let mut bytes = with_ack(ack.len() as u16, &ack);
                bytes[3] = 3;
                bytes
            },
            Error::Malformed,
        ),
        // An acknowledgement length of 0. Without the explicit check the
        // acknowledgement parser refuses the empty bytes with the same
        // code, so this case verifies the observable rejection, not which
        // of the two checks gives it.
        (with_ack(0, &[]), Error::Malformed),
        (with_ack(over, &[]), Error::OverLimit),
        (with_ack(ack.len() as u16, &bad_state), Error::Malformed),
        // A length one short of the acknowledgement cuts it off.
        (with_ack(ack.len() as u16 - 1, &ack), Error::Malformed),
        (vec![1, 0, 1, 2, 0, 0], Error::Malformed),
        (vec![1, 0, 1, 2, 33], Error::OverLimit),
        (vec![1, 0, 1, 2, 1, b'A', 0], Error::Malformed),
        (vec![1, 0, 1, 2, 2, b'a', 0], Error::Malformed),
        (
            vec![1, 0, 1, 2, 1, b'a', 1, 0, 4, 0, 0],
            Error::UnknownCriticalExtension,
        ),
        (vec![1, 0, 1, 2, 1, b'a', 0, 0], Error::Malformed),
    ];
    for (bytes, error) in cases {
        assert_eq!(
            LeaseBatchAnswer::from_bytes(&bytes),
            Err(error),
            "{bytes:?}"
        );
    }
    assert!(LeaseBatchAnswer::from_bytes(&with_ack(ack.len() as u16, &ack)).is_ok());
}

// Provider descriptions.

fn description() -> ProviderDescription {
    ProviderDescription::new(provider_id("provider"), vec![3, 1], MAX_OBJECT_SIZE, 16).unwrap()
}

#[test]
fn provider_description_round_trips() {
    let d = description().with_extensions(vec![extension()]).unwrap();
    let bytes = d.to_bytes().unwrap();
    let parsed = ProviderDescription::from_bytes(&bytes).unwrap();
    assert_eq!(parsed, d);
    assert_eq!(parsed.to_bytes().unwrap(), bytes);
    assert_eq!(parsed.versions(), &[1, 3]);
    assert_eq!(parsed.provider(), provider_id("provider"));
    assert_eq!(parsed.max_object_size(), MAX_OBJECT_SIZE);
    assert_eq!(parsed.max_lease_batch(), 16);
    assert_eq!(parsed.best_version(&[1, 2]), Some(1));
    assert_eq!(parsed.best_version(&[1, 3]), Some(3));
    assert_eq!(parsed.best_version(&[2]), None);
}

#[test]
fn provider_description_constructor_limits() {
    let p = provider_id("provider");
    let new = ProviderDescription::new;
    assert_eq!(new(p, vec![], 1, 1), Err(Error::Malformed));
    assert_eq!(new(p, (1..=9).collect(), 1, 1), Err(Error::OverLimit));
    assert_eq!(new(p, vec![0, 1], 1, 1), Err(Error::Malformed));
    assert_eq!(new(p, vec![1, 1], 1, 1), Err(Error::Malformed));
    assert_eq!(new(p, vec![1], 0, 1), Err(Error::Malformed));
    assert_eq!(
        new(p, vec![1], MAX_OBJECT_SIZE + 1, 1),
        Err(Error::OverLimit)
    );
    assert_eq!(new(p, vec![1], 1, 0), Err(Error::Malformed));
    assert_eq!(new(p, vec![1], 1, 17), Err(Error::OverLimit));
    assert!(new(p, (1..=8).collect(), 1, 1).is_ok());
}

#[test]
fn provider_description_rejections_in_order() {
    let head = |versions: &[u8]| {
        let mut bytes = vec![1];
        bytes.extend_from_slice(&[0x5a; 32]);
        bytes.push(versions.len() as u8);
        bytes.extend_from_slice(versions);
        bytes
    };
    let tail = |size: u64, batch: u16, rest: &[u8]| {
        let mut bytes = head(&[1]);
        bytes.extend_from_slice(&size.to_be_bytes());
        bytes.extend_from_slice(&batch.to_be_bytes());
        bytes.extend_from_slice(rest);
        bytes
    };
    let mut wrong_version = tail(1, 1, &[0]);
    wrong_version[0] = 2;
    let mut nine = head(&[]);
    nine[33] = 9;
    let cases: Vec<(Vec<u8>, Error)> = vec![
        (vec![], Error::Malformed),
        (wrong_version, Error::UnknownVersion),
        (head(&[]), Error::Malformed),
        (nine, Error::OverLimit),
        (head(&[0]), Error::Malformed),
        (head(&[2, 2]), Error::Malformed),
        (head(&[2, 1]), Error::Malformed),
        (tail(0, 1, &[0]), Error::Malformed),
        (tail(MAX_OBJECT_SIZE + 1, 1, &[0]), Error::OverLimit),
        (tail(1, 0, &[0]), Error::Malformed),
        (tail(1, 17, &[0]), Error::OverLimit),
        (
            tail(1, 1, &[1, 0, 2, 0, 0]),
            Error::UnknownCriticalExtension,
        ),
        (tail(1, 1, &[]), Error::Malformed),
        (tail(1, 1, &[0, 0]), Error::Malformed),
    ];
    for (bytes, error) in cases {
        assert_eq!(
            ProviderDescription::from_bytes(&bytes),
            Err(error),
            "{bytes:?}"
        );
    }
    assert!(ProviderDescription::from_bytes(&tail(1, 1, &[0])).is_ok());
}

// The grant header.

#[test]
fn grant_header_carries_a_grant() {
    let signed = simple_grant().sign(&key("hub-grant")).unwrap();
    let value = encode_grant_header(signed.as_bytes()).unwrap();
    assert!(value.len() < 5000, "a grant without extensions is small");
    let bytes = decode_grant_header(&value).unwrap();
    assert_eq!(bytes, signed.as_bytes());
    assert!(ws_protocol::SignedGrant::from_bytes(&bytes).is_ok());
}

/// Section 5.2: the largest header value carries the largest grant
/// envelope, and its field line fits 8000 bytes.
#[test]
fn largest_grant_header_fits_one_header_line() {
    assert_eq!(MAX_GRANT_HEADER_LEN, 7680);
    assert_eq!(MAX_GRANT_HEADER_ENVELOPE_LEN, 5760);
    let value = encode_grant_header(&vec![0; MAX_GRANT_HEADER_ENVELOPE_LEN]).unwrap();
    let field_line = format!("Whitespace-Grant: {value}\r\n");
    assert_eq!(field_line.len(), 7700);
    assert!(field_line.len() <= 8000);
    // A grant without extensions leaves room for two extensions with the
    // largest values: 2057 bytes of extension list in 2252.
    let grant = simple_grant().sign(&key("hub-grant")).unwrap();
    assert_eq!(grant.as_bytes().len(), 3509);
    assert!(grant.as_bytes().len() - 1 + (1 + 2 * (4 + 1024)) <= MAX_GRANT_HEADER_ENVELOPE_LEN);
}

/// Three optional extensions whose encoded list, with the count byte and
/// each type and length, is `list_len` bytes.
fn grant_extensions(list_len: usize) -> Vec<Extension> {
    let last = list_len - 1 - 3 * 4 - 2 * 1024;
    vec![
        Extension::new(1, &[0x11; 1024]).unwrap(),
        Extension::new(3, &[0x33; 1024]).unwrap(),
        Extension::new(5, &vec![0x55; last]).unwrap(),
    ]
}

/// Storage section 10.2: a grant's extension list is at most 2252 bytes,
/// so the largest grant envelope fills the header's 5760 bytes exactly.
#[test]
fn largest_grant_extension_list_fills_the_header() {
    assert_eq!(MAX_GRANT_EXTENSION_LIST_LEN, 2252);
    assert_eq!(
        42 + 156 + 3310 + MAX_GRANT_EXTENSION_LIST_LEN,
        MAX_GRANT_HEADER_ENVELOPE_LEN
    );
    let grant = simple_grant()
        .with_extensions(grant_extensions(MAX_GRANT_EXTENSION_LIST_LEN))
        .unwrap();
    let signed = grant.sign(&key("hub-grant")).unwrap();
    assert_eq!(signed.as_bytes().len(), MAX_GRANT_HEADER_ENVELOPE_LEN);
    let value = encode_grant_header(signed.as_bytes()).unwrap();
    assert_eq!(value.len(), MAX_GRANT_HEADER_LEN);
    let bytes = decode_grant_header(&value).unwrap();
    let verified = ws_protocol::SignedGrant::from_bytes(&bytes)
        .unwrap()
        .verify(
            key("hub-grant").verifying_key(),
            &provider_id("provider"),
            now(),
        )
        .unwrap();
    assert_eq!(verified.contents(), &grant);
}

#[test]
fn grant_extension_list_above_the_limit_is_refused() {
    assert_eq!(
        simple_grant().with_extensions(grant_extensions(MAX_GRANT_EXTENSION_LIST_LEN + 1)),
        Err(Error::OverLimit)
    );
}

// Properties.

proptest! {
    #[test]
    fn parsers_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..600)) {
        let _ = LeaseBatch::from_bytes(&bytes);
        let _ = LeaseBatchAnswer::from_bytes(&bytes);
        let _ = ProviderDescription::from_bytes(&bytes);
        let _ = ProblemCode::new(&String::from_utf8_lossy(&bytes));
    }

    #[test]
    fn grant_header_decoder_never_panics(text in "\\PC{0,64}") {
        let _ = decode_grant_header(&text);
    }

    #[test]
    fn grant_header_round_trips(bytes in proptest::collection::vec(any::<u8>(), 1..2000)) {
        let value = encode_grant_header(&bytes).unwrap();
        prop_assert_eq!(decode_grant_header(&value).unwrap(), bytes);
    }

    #[test]
    fn lease_batch_round_trips_any_framing(
        leases in proptest::collection::vec(
            proptest::collection::vec(any::<u8>(), 1..64), 1..=MAX_LEASE_BATCH),
    ) {
        let batch = LeaseBatch::new(leases).unwrap();
        let bytes = batch.to_bytes().unwrap();
        prop_assert_eq!(LeaseBatch::from_bytes(&bytes).unwrap(), batch);
    }

    #[test]
    fn description_round_trips_any_value(
        versions in proptest::collection::btree_set(1u8.., 1..=8),
        size in 1..=MAX_OBJECT_SIZE,
        batch in 1u16..=16,
    ) {
        let d = ProviderDescription::new(
            provider_id("provider"), versions.into_iter().collect(), size, batch,
        ).unwrap();
        let bytes = d.to_bytes().unwrap();
        prop_assert_eq!(ProviderDescription::from_bytes(&bytes).unwrap(), d);
    }
}

#[test]
fn every_truncation_is_refused() {
    let lease = signed_lease(1);
    let (batch, answer) = answer_for(&lease);
    let check = |body: Vec<u8>, parse: &dyn Fn(&[u8]) -> bool| {
        for cut in 0..body.len() {
            assert!(!parse(&body[..cut]), "a cut at {cut} parsed");
        }
        assert!(parse(&body));
    };
    check(batch.to_bytes().unwrap(), &|b| {
        LeaseBatch::from_bytes(b).is_ok()
    });
    check(answer.to_bytes().unwrap(), &|b| {
        LeaseBatchAnswer::from_bytes(b).is_ok()
    });
    check(description().to_bytes().unwrap(), &|b| {
        ProviderDescription::from_bytes(b).is_ok()
    });
}
