//! Delist pages, structure type 5 of `docs/protocol/storage.md` section
//! 16: layout, each rejection in the documented order, the checks after
//! parsing, and properties.

mod support;

use proptest::prelude::*;
use support::*;
use ws_protocol::{
    ContentId, DelistPage, Error, Extension, SignedDelistPage, SignedLease, StructureType,
    UnixTime,
    limits::{
        MAX_CLOCK_SKEW_SECS, MAX_DELIST_PAGE, MAX_DELIST_PAGE_AGE_SECS, MAX_ENVELOPE_LEN,
        MAX_EXTENSION_LEN, MAX_EXTENSIONS, MAX_PAYLOAD_LEN,
    },
};

fn ids(n: usize) -> Vec<ContentId> {
    (0..n)
        .map(|i| ContentId::of(&(i as u64).to_be_bytes()))
        .collect()
}

/// A page for "provider" after cursor 7: two entries, next 9, more to
/// come, issued now.
fn page() -> DelistPage {
    DelistPage::new(provider_id("provider"), 7, 9, now(), true, ids(2)).unwrap()
}

/// The payload of [`page`], written by hand from the table of section 16.
fn hand_payload() -> Vec<u8> {
    let mut p = vec![1];
    p.extend_from_slice(provider_id("provider").as_bytes());
    p.extend_from_slice(&7u64.to_be_bytes());
    p.extend_from_slice(&9u64.to_be_bytes());
    p.extend_from_slice(&NOW.to_be_bytes());
    p.push(1);
    p.extend_from_slice(&2u16.to_be_bytes());
    for id in ids(2) {
        p.extend_from_slice(&id.to_bytes());
    }
    p.push(0);
    p
}

// Payload offsets: version 0, provider 1, after 33, next 41, issued at
// 49, more 57, count 58, first content id 60.
const AFTER: usize = 33;
const NEXT: usize = 41;
const MORE: usize = 57;
const COUNT: usize = 58;
const FIRST_ID: usize = 60;

fn sign_payload(payload: Vec<u8>) -> Vec<u8> {
    EnvelopeSpec::new(StructureType::DelistPage, payload, &key("hub-grant")).build()
}

fn verify(bytes: &[u8], after: u64, now: u64) -> Result<DelistPage, Error> {
    SignedDelistPage::from_bytes(bytes)?
        .verify(
            key("hub-grant").verifying_key(),
            &provider_id("provider"),
            after,
            UnixTime::from_secs(now),
        )
        .map(|v| v.contents().clone())
}

fn patch(mut bytes: Vec<u8>, offset: usize, value: &[u8]) -> Vec<u8> {
    bytes[offset..offset + value.len()].copy_from_slice(value);
    bytes
}

#[test]
fn encoder_writes_the_table_layout() {
    assert_eq!(page().to_payload_bytes().unwrap(), hand_payload());
}

#[test]
fn signed_page_verifies_and_reads_back() {
    let page = page()
        .with_extensions(vec![Extension::new(7, b"x").unwrap()])
        .unwrap();
    let signed = page.sign(&key("hub-grant")).unwrap();
    assert_eq!(signed.structure_type_code(), 5);
    let verified = verify(signed.as_bytes(), 7, NOW).unwrap();
    assert_eq!(verified, page);
    assert_eq!(verified.provider(), provider_id("provider"));
    assert_eq!(verified.after(), 7);
    assert_eq!(verified.next(), 9);
    assert_eq!(verified.issued_at(), now());
    assert!(verified.more());
    assert_eq!(verified.content_ids(), ids(2));
    assert_eq!(verified.extensions(), &[Extension::new(7, b"x").unwrap()]);
    // The hand-written payload, signed by an independent envelope builder,
    // verifies to the same page.
    assert_eq!(
        verify(&sign_payload(hand_payload()), 7, NOW).unwrap(),
        self::page()
    );
}

#[test]
fn constructor_limits() {
    let p = provider_id("provider");
    let new = |after, next, more, ids| DelistPage::new(p, after, next, now(), more, ids);
    assert!(new(0, MAX_DELIST_PAGE as u64, true, ids(MAX_DELIST_PAGE)).is_ok());
    assert_eq!(
        new(0, 2000, false, ids(MAX_DELIST_PAGE + 1)),
        Err(Error::OverLimit)
    );
    assert_eq!(new(5, 5, true, vec![]), Err(Error::Malformed));
    let twice = vec![ids(1)[0], ids(1)[0]];
    assert_eq!(new(0, 2, false, twice), Err(Error::Malformed));
}

/// The cursor rules of section 16: an empty page leaves the cursor where
/// it was, a page with entries moves it on by at least their number. Each
/// case fails only on that rule: the rest of the page is valid.
#[test]
fn cursor_must_move_on_by_the_entries() {
    let p = provider_id("provider");
    let new = |after, next, n| DelistPage::new(p, after, next, now(), false, ids(n));
    // An empty page.
    assert!(new(7, 7, 0).is_ok());
    assert_eq!(
        new(7, 9, 0),
        Err(Error::Malformed),
        "an empty page moved on"
    );
    assert_eq!(
        new(7, 6, 0),
        Err(Error::Malformed),
        "an empty page went back"
    );
    // A page with entries.
    assert!(new(7, 9, 2).is_ok());
    assert!(new(7, 100, 2).is_ok(), "sequence numbers may have gaps");
    assert_eq!(
        new(7, 7, 1),
        Err(Error::Malformed),
        "entries without moving on"
    );
    assert_eq!(
        new(7, 8, 2),
        Err(Error::Malformed),
        "two entries in one step"
    );
    assert_eq!(new(7, 6, 1), Err(Error::Malformed), "the cursor went back");
    assert_eq!(
        new(u64::MAX, u64::MAX, 1),
        Err(Error::Malformed),
        "no sequence number above the largest u64"
    );
    assert!(new(u64::MAX - 1, u64::MAX, 1).is_ok());

    // The same rules hold when parsing signed bytes.
    let empty_forward = {
        let mut p = hand_payload();
        p[MORE] = 0;
        p[COUNT..COUNT + 2].copy_from_slice(&0u16.to_be_bytes());
        p.truncate(FIRST_ID);
        p.push(0);
        p
    };
    assert_eq!(
        verify(&sign_payload(empty_forward.clone()), 7, NOW),
        Err(Error::Malformed)
    );
    let empty_in_place = patch(empty_forward, NEXT, &7u64.to_be_bytes());
    assert!(verify(&sign_payload(empty_in_place), 7, NOW).is_ok());
    let stuck = patch(hand_payload(), NEXT, &8u64.to_be_bytes());
    assert_eq!(verify(&sign_payload(stuck), 7, NOW), Err(Error::Malformed));
}

#[test]
fn payload_rejections_in_order() {
    let valid = hand_payload();
    let id = ids(1)[0].to_bytes();
    let mut other_algorithm = id;
    other_algorithm[0] = 2;
    // Each case changes one thing of the valid payload, so that only the
    // check it names can refuse it.
    let cases: Vec<(&str, Vec<u8>, Error)> = vec![
        (
            "version 2",
            patch(valid.clone(), 0, &[2]),
            Error::UnknownVersion,
        ),
        ("more 2", patch(valid.clone(), MORE, &[2]), Error::Malformed),
        (
            "count 1025",
            patch(valid.clone(), COUNT, &1025u16.to_be_bytes()),
            Error::OverLimit,
        ),
        (
            "count 0 with more set",
            {
                let mut p = patch(valid.clone(), COUNT, &0u16.to_be_bytes());
                p.truncate(FIRST_ID);
                p = patch(p, NEXT, &7u64.to_be_bytes());
                p.push(0);
                p
            },
            Error::Malformed,
        ),
        (
            "next below after plus count",
            patch(valid.clone(), NEXT, &8u64.to_be_bytes()),
            Error::Malformed,
        ),
        (
            "a content id with algorithm byte 2",
            patch(valid.clone(), FIRST_ID, &other_algorithm),
            Error::UnsupportedAlgorithm,
        ),
        (
            "the same content id twice",
            patch(valid.clone(), FIRST_ID + 33, &ids(2)[0].to_bytes()),
            Error::Malformed,
        ),
        (
            "a content id cut short",
            {
                let mut p = valid.clone();
                p.truncate(FIRST_ID + 33 + 20);
                p
            },
            Error::Malformed,
        ),
        (
            "a critical extension",
            {
                let mut p = valid.clone();
                p.pop();
                p.extend_from_slice(&[1, 0, 2, 0, 0]);
                p
            },
            Error::UnknownCriticalExtension,
        ),
        (
            "no extension list",
            valid[..valid.len() - 1].to_vec(),
            Error::Malformed,
        ),
        (
            "a trailing byte",
            [valid.as_slice(), &[0]].concat(),
            Error::Malformed,
        ),
    ];
    for (name, payload, error) in cases {
        assert_eq!(verify(&sign_payload(payload), 7, NOW), Err(error), "{name}");
    }
    assert!(verify(&sign_payload(valid), 7, NOW).is_ok());
}

#[test]
fn checks_after_parsing_in_order() {
    let signed = page().sign(&key("hub-grant")).unwrap();
    let bytes = signed.as_bytes();
    let fresh_until = NOW + MAX_DELIST_PAGE_AGE_SECS + MAX_CLOCK_SKEW_SECS;
    // Another provider: refused before the cursor and the time.
    let other = SignedDelistPage::from_bytes(bytes).unwrap().verify(
        key("hub-grant").verifying_key(),
        &provider_id("other-provider"),
        8,
        UnixTime::from_secs(fresh_until),
    );
    assert_eq!(other.map(|_| ()), Err(Error::WrongProvider));
    // Another cursor: refused before the time.
    assert_eq!(verify(bytes, 8, fresh_until), Err(Error::CursorMismatch));
    assert_eq!(verify(bytes, 0, NOW), Err(Error::CursorMismatch));
    assert_eq!(
        verify(bytes, 8, NOW - MAX_CLOCK_SKEW_SECS - 1),
        Err(Error::CursorMismatch)
    );
    // Too far in the future, and too old.
    assert_eq!(
        verify(bytes, 7, NOW - MAX_CLOCK_SKEW_SECS - 1),
        Err(Error::NotYetValid)
    );
    assert!(verify(bytes, 7, NOW - MAX_CLOCK_SKEW_SECS).is_ok());
    assert!(verify(bytes, 7, fresh_until - 1).is_ok());
    assert_eq!(verify(bytes, 7, fresh_until), Err(Error::Expired));
}

#[test]
fn envelope_checks_come_first() {
    let payload = hand_payload();
    // A key that is not the expected key.
    let by_media = EnvelopeSpec::new(
        StructureType::DelistPage,
        payload.clone(),
        &key("hub-media"),
    )
    .build();
    assert_eq!(verify(&by_media, 7, NOW), Err(Error::WrongSigner));
    // A page signed with the lease context does not verify as a page.
    let hub_grant = key("hub-grant");
    let mut spec = EnvelopeSpec::new(StructureType::DelistPage, payload.clone(), &hub_grant);
    spec.context = StructureType::Lease.context();
    assert_eq!(verify(&spec.build(), 7, NOW), Err(Error::BadSignature));
    // A lease envelope does not verify as a page, and a page does not
    // verify as a lease.
    let lease = simple_lease(ContentId::of(b"m"), UnixTime::NEVER)
        .sign(&key("hub-grant"))
        .unwrap();
    assert_eq!(
        verify(lease.as_bytes(), 7, NOW),
        Err(Error::WrongStructureType)
    );
    let page = sign_payload(payload);
    let as_lease = SignedLease::from_bytes(&page).unwrap().verify(
        key("hub-grant").verifying_key(),
        &provider_id("provider"),
        now(),
    );
    assert_eq!(as_lease.map(|_| ()), Err(Error::WrongStructureType));
    // An ML-DSA-87 key cannot sign a page.
    assert_eq!(
        self::page().sign(&key("creator-ml-dsa-87")).map(|_| ()),
        Err(Error::UnsupportedAlgorithm)
    );
}

/// Section 16 states the arithmetic: the largest page fits the payload
/// limit with room to spare.
#[test]
fn largest_page_fits_the_payload_limit() {
    let extensions = (0..MAX_EXTENSIONS as u16)
        .map(|i| Extension::new(2 * i + 1, &[0; MAX_EXTENSION_LEN]).unwrap())
        .collect();
    let page = DelistPage::new(
        provider_id("provider"),
        0,
        MAX_DELIST_PAGE as u64,
        now(),
        true,
        ids(MAX_DELIST_PAGE),
    )
    .unwrap()
    .with_extensions(extensions)
    .unwrap();
    let payload = page.to_payload_bytes().unwrap();
    assert_eq!(payload.len(), 42_077);
    assert!(payload.len() <= MAX_PAYLOAD_LEN);
    let signed = page.sign(&key("hub-grant")).unwrap();
    assert_eq!(signed.as_bytes().len(), 45_429);
    assert!(signed.as_bytes().len() <= MAX_ENVELOPE_LEN);
    assert_eq!(verify(signed.as_bytes(), 0, NOW).unwrap(), page);
}

#[test]
fn every_truncation_is_refused() {
    let payload = hand_payload();
    for cut in 1..payload.len() {
        assert_eq!(
            verify(&sign_payload(payload[..cut].to_vec()), 7, NOW),
            Err(Error::Malformed),
            "a cut at {cut} parsed"
        );
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn any_valid_page_round_trips(
        after in any::<u64>(),
        gap in 0u64..1000,
        n in 0usize..40,
        more in any::<bool>(),
        issued in 0u64..u64::MAX,
    ) {
        let more = more && n > 0;
        let next = if n == 0 { after } else { after.saturating_add(n as u64 + gap) };
        let issued_at = UnixTime::from_secs(issued);
        let page = DelistPage::new(provider_id("provider"), after, next, issued_at, more, ids(n));
        if n > 0 && after.checked_add(n as u64).is_none_or(|least| next < least) {
            prop_assert_eq!(page, Err(Error::Malformed));
        } else {
            let page = page.unwrap();
            let signed = page.sign(&key("hub-grant")).unwrap();
            let verified = SignedDelistPage::from_bytes(signed.as_bytes())
                .unwrap()
                .verify(key("hub-grant").verifying_key(), &provider_id("provider"), after, issued_at)
                .unwrap();
            prop_assert_eq!(verified.contents(), &page);
            prop_assert_eq!(verified.contents().to_payload_bytes().unwrap(), page.to_payload_bytes().unwrap());
        }
    }

    // Arbitrary payload bytes, validly signed, never panic the parser, and
    // whatever verifies encodes back to the same bytes.
    #[test]
    fn arbitrary_signed_payloads_never_panic(
        mut payload in prop::collection::vec(any::<u8>(), 1..200),
        version_one in any::<bool>(),
    ) {
        if version_one {
            payload[0] = 1;
        }
        let bytes = sign_payload(payload.clone());
        if let Ok(signed) = SignedDelistPage::from_bytes(&bytes) {
            let after = payload.get(AFTER..AFTER + 8)
                .map_or(0, |b| u64::from_be_bytes(b.try_into().unwrap()));
            if let Ok(verified) = signed.verify(
                key("hub-grant").verifying_key(),
                &provider_id("provider"),
                after,
                now(),
            ) {
                prop_assert_eq!(verified.contents().to_payload_bytes().unwrap(), payload);
            }
        }
    }
}
