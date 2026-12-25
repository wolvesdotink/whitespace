//! Unit tests against the protocol's test vectors and the reference
//! verifiers of `ws-protocol`, which the hub runs.
//!
//! Signing in this crate is hedged, as FIPS 204 recommends, so no
//! signature here equals a vector byte for byte. Each test instead checks
//! the signed bytes against the vector (the envelope up to its signature,
//! or the signature header block up to its signature) and verifies the
//! signature with the reference verifier.

mod clean;
mod stories;

use serde_json::Value;
use ws_crypto::{SignatureAlgorithm, VerifyingKey};
use ws_protocol::identity::{
    Audience, HttpRequest, RequestSignature, SignedAccountDeletion, SignedDeviceCertificate,
    SignedDeviceRevocation, SignedSignOut, canonical_request,
};
use ws_protocol::post::{DirectoryAnswers, KeyStatus, Receipts, SignedPost as ProtocolPost};
use ws_protocol::{AccountId, ENVELOPE_HEADER_LEN, KeyId, UnixTime};

use crate::stored::{self, Kind};
use crate::{
    DraftImage, ErrorCode, PostDraft, RootKey, Session, StaffKey, StoryDraft, StoryWords,
    story_words_fault,
};

const IDENTITY: &str = include_str!("../../ws-protocol/tests/vectors/identity-v1.json");
const POSTS: &str = include_str!("../../ws-protocol/tests/vectors/posts-v1.json");
/// The posts vectors have no hub root key. Posts do not name an audience,
/// so any ML-DSA-87 key serves to make a session.
const POSTS_HUB: &str = "creator-ml-dsa-87";
const COMMENTS: &str = include_str!("../../ws-protocol/tests/vectors/comments-v1.json");
const COLLABORATIONS: &str = include_str!("../../ws-protocol/tests/vectors/collaborations-v1.json");
const STORIES: &str = include_str!("../../ws-protocol/tests/vectors/stories-v1.json");
const STORAGE: &str = include_str!("../../ws-protocol/tests/vectors/storage-v1.json");

fn json(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn unhex(text: &str) -> Vec<u8> {
    assert!(text.len().is_multiple_of(2), "odd hex: {text}");
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

fn s<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key]
        .as_str()
        .unwrap_or_else(|| panic!("{key} in {value}"))
}

fn u(value: &Value, key: &str) -> u64 {
    value[key]
        .as_u64()
        .unwrap_or_else(|| panic!("{key} in {value}"))
}

fn seed(vectors: &Value, name: &str) -> [u8; 32] {
    unhex(s(&vectors["keys"][name], "seed")).try_into().unwrap()
}

fn verifying_key(vectors: &Value, name: &str) -> Vec<u8> {
    unhex(s(&vectors["keys"][name], "verifying_key"))
}

fn account(vectors: &Value, name: &str) -> Vec<u8> {
    unhex(vectors["accounts"][name].as_str().unwrap())
}

fn root_key(vectors: &Value, name: &str) -> RootKey {
    RootKey::restore(&stored::write(Kind::Root, &[], &seed(vectors, name))).unwrap()
}

/// The session of the vector key `name` for `account` on the hub whose
/// root key is the vector key `hub`.
fn session(vectors: &Value, name: &str, account: &[u8], hub: &str) -> Session {
    let audience = Audience::of(&VerifyingKey::from_bytes(&verifying_key(vectors, hub)).unwrap());
    let mut prefix = account.to_vec();
    prefix.extend_from_slice(audience.as_bytes());
    let stored = stored::write(Kind::Session, &prefix, &seed(vectors, name));
    Session::restore(&stored, &verifying_key(vectors, hub)).unwrap()
}

/// The signed part of an envelope: everything before the signature.
fn signed_part(envelope: &[u8]) -> &[u8] {
    let len = u32::from_be_bytes(envelope[38..42].try_into().unwrap()) as usize;
    &envelope[..ENVELOPE_HEADER_LEN + len]
}

fn code<T: core::fmt::Debug>(result: crate::Result<T>) -> ErrorCode {
    result.unwrap_err().code()
}

#[test]
fn keys_derive_as_in_the_vectors() {
    let v = json(IDENTITY);
    let root = root_key(&v, "root");
    assert_eq!(root.verifying_key(), verifying_key(&v, "root"));
    assert_eq!(root.key_id(), unhex(s(&v["keys"]["root"], "key_id")));
    let account = account(&v, "account");
    let device = session(&v, "device", &account, "hub");
    assert_eq!(device.device_key(), verifying_key(&v, "device"));
    assert_eq!(
        device.device_key_id(),
        unhex(s(&v["keys"]["device"], "key_id"))
    );
    assert_eq!(device.audience(), unhex(s(&v["keys"]["hub"], "key_id")));
    assert_eq!(device.account(), account);
}

#[test]
fn certificates_match_the_vectors_and_verify_with_the_reference() {
    let v = json(IDENTITY);
    let root = root_key(&v, "root");
    let root_vk = VerifyingKey::from_bytes(&verifying_key(&v, "root")).unwrap();
    let mut checked = 0;
    for case in v["envelopes"].as_array().unwrap() {
        let expected = &case["expected"];
        if s(case, "verify_as") != "device-certificate"
            || s(expected, "result") != "ok"
            || !expected["contents"]["extensions"]
                .as_array()
                .unwrap()
                .is_empty()
        {
            continue;
        }
        let contents = &expected["contents"];
        let account = unhex(s(contents, "account"));
        let mine = root
            .certify_device(
                &account,
                &unhex(s(contents, "device_key")),
                u(contents, "issued_at"),
            )
            .unwrap();
        let theirs = unhex(s(case, "envelope"));
        assert_eq!(
            signed_part(&mine),
            signed_part(&theirs),
            "{}",
            s(case, "name")
        );
        let verified = SignedDeviceCertificate::from_bytes(&mine)
            .unwrap()
            .verify(
                &root_vk,
                &AccountId::from_bytes(account.try_into().unwrap()),
                UnixTime::from_secs(u(case, "now")),
            )
            .unwrap();
        assert_eq!(
            verified.contents().device_key_id().as_bytes().as_slice(),
            unhex(s(contents, "device_key_id"))
        );
        checked += 1;
    }
    assert!(checked > 0);
}

#[test]
fn revocations_match_the_vectors_and_verify_with_the_reference() {
    let v = json(IDENTITY);
    let root = root_key(&v, "root");
    let root_vk = VerifyingKey::from_bytes(&verifying_key(&v, "root")).unwrap();
    let mut checked = 0;
    for case in v["envelopes"].as_array().unwrap() {
        let expected = &case["expected"];
        if s(case, "verify_as") != "device-revocation" || s(expected, "result") != "ok" {
            continue;
        }
        let contents = &expected["contents"];
        let account = unhex(s(contents, "account"));
        let mine = root
            .revoke_device(
                &account,
                &unhex(s(contents, "device_key")),
                u(contents, "signed_at"),
            )
            .unwrap();
        let theirs = unhex(s(case, "envelope"));
        assert_eq!(signed_part(&mine.envelope), signed_part(&theirs));
        SignedDeviceRevocation::from_bytes(&mine.envelope)
            .unwrap()
            .verify(
                &root_vk,
                &AccountId::from_bytes(account.try_into().unwrap()),
                UnixTime::from_secs(u(case, "now")),
            )
            .unwrap();
        assert_eq!(
            mine.body,
            format!(
                "{{\"revocation\":\"{}\"}}",
                crate::encoding::base64url(&mine.envelope)
            )
        );
        checked += 1;
    }
    assert!(checked > 0);
}

#[test]
fn deletions_match_the_vectors_and_verify_with_the_reference() {
    let v = json(IDENTITY);
    let hub = verifying_key(&v, "hub");
    let audience = Audience::of(&VerifyingKey::from_bytes(&hub).unwrap());
    let mut checked = 0;
    for case in v["envelopes"].as_array().unwrap() {
        let expected = &case["expected"];
        if s(case, "verify_as") != "account-deletion" || s(expected, "result") != "ok" {
            continue;
        }
        let contents = &expected["contents"];
        let account = unhex(s(contents, "account"));
        let root = root_key(&v, s(case, "key"));
        let mine = root
            .delete_account(&account, &hub, u(contents, "signed_at"))
            .unwrap();
        let theirs = unhex(s(case, "envelope"));
        assert_eq!(signed_part(&mine.envelope), signed_part(&theirs));
        let body: Value = serde_json::from_str(&mine.body).unwrap();
        assert_eq!(body.as_object().unwrap().len(), 1);
        assert_eq!(
            s(&body, "deletion"),
            crate::encoding::base64url(&mine.envelope)
        );
        let root_vk = VerifyingKey::from_bytes(&verifying_key(&v, s(case, "key"))).unwrap();
        let account = AccountId::from_bytes(account.try_into().unwrap());
        let signed = SignedAccountDeletion::from_bytes(&mine.envelope).unwrap();
        signed
            .verify(
                &root_vk,
                &account,
                &audience,
                UnixTime::from_secs(u(case, "now")),
            )
            .unwrap();
        // The deletion names its hub: another hub refuses it.
        let other =
            Audience::of(&VerifyingKey::from_bytes(&verifying_key(&v, "other-root")).unwrap());
        assert!(
            signed
                .verify(
                    &root_vk,
                    &account,
                    &other,
                    UnixTime::from_secs(u(case, "now"))
                )
                .is_err()
        );
        checked += 1;
    }
    assert!(checked > 0);
}

#[test]
fn a_deletion_needs_an_account_and_a_hub_root_key() {
    let v = json(IDENTITY);
    let root = root_key(&v, "root");
    let hub = verifying_key(&v, "hub");
    assert_eq!(
        code(root.delete_account(&[0; 15], &hub, 1)),
        ErrorCode::InvalidInput
    );
    assert_eq!(
        code(root.delete_account(&[0; 16], &verifying_key(&v, "device"), 1)),
        ErrorCode::UnsupportedAlgorithm
    );
}

#[test]
fn sign_outs_match_the_vectors_and_verify_with_the_reference() {
    let v = json(IDENTITY);
    let mut checked = 0;
    for case in v["envelopes"].as_array().unwrap() {
        let expected = &case["expected"];
        if s(case, "verify_as") != "sign-out" || s(expected, "result") != "ok" {
            continue;
        }
        let contents = &expected["contents"];
        let account = unhex(s(contents, "account"));
        let device = session(&v, s(case, "key"), &account, "hub");
        let mine = device.sign_out(u(contents, "signed_at")).unwrap();
        let theirs = unhex(s(case, "envelope"));
        assert_eq!(signed_part(&mine.envelope), signed_part(&theirs));
        let device_vk = VerifyingKey::from_bytes(&verifying_key(&v, s(case, "key"))).unwrap();
        SignedSignOut::from_bytes(&mine.envelope)
            .unwrap()
            .verify(
                &device_vk,
                &AccountId::from_bytes(account.try_into().unwrap()),
                UnixTime::from_secs(u(case, "now")),
            )
            .unwrap();
        // The key is gone after the sign-out.
        assert!(device.is_signed_out());
        assert_eq!(
            code(device.sign_request("GET", "/", "", b"", 1)),
            ErrorCode::SignedOut
        );
        assert_eq!(code(device.sign_out(1)), ErrorCode::SignedOut);
        assert_eq!(
            code(device.export_for_device_storage()),
            ErrorCode::SignedOut
        );
        assert_eq!(
            code(device.sign_post(&PostDraft::text("x", None), None, 1)),
            ErrorCode::SignedOut
        );
        checked += 1;
    }
    assert!(checked > 0);
}

#[test]
fn requests_match_the_vectors_and_verify_with_the_reference() {
    let v = json(IDENTITY);
    let mut checked = 0;
    for case in v["requests"].as_array().unwrap() {
        let expected = &case["expected"];
        if s(expected, "result") != "ok" {
            continue;
        }
        let account = account(&v, s(case, "account"));
        let hub = s(case, "audience_key");
        let device = session(&v, s(case, "key"), &account, hub);
        let body = unhex(s(case, "body"));
        let request = HttpRequest::new(s(case, "method"), s(case, "path"), s(case, "query"), &body);
        let time = u(expected, "time");
        let nonce: [u8; 16] = unhex(s(expected, "nonce")).try_into().unwrap();
        let mine = device
            .sign_request_with_nonce(&request, time, nonce)
            .unwrap();
        // The block up to the signature equals the vector's: version,
        // account, key id, time and nonce.
        let block = |header: &str| -> Vec<u8> {
            RequestSignature::from_header(header).unwrap().as_bytes()
                [..ws_protocol::identity::SIGNATURE_BLOCK_HEADER_LEN]
                .to_vec()
        };
        let theirs = case["headers"][0].as_str().unwrap();
        assert_eq!(block(&mine), block(theirs), "{}", s(case, "name"));
        // The reference verifier accepts it, at the vector's time.
        let device_vk = VerifyingKey::from_bytes(&verifying_key(&v, s(case, "key"))).unwrap();
        let audience = Audience::of(&VerifyingKey::from_bytes(&verifying_key(&v, hub)).unwrap());
        let account_id = AccountId::from_bytes(account.clone().try_into().unwrap());
        let now = UnixTime::from_secs(u(case, "now"));
        let verified = RequestSignature::from_header(&mine)
            .unwrap()
            .verify(&device_vk, &account_id, &audience, &request, now)
            .unwrap();
        // And what it signed is the vector's canonical form.
        let canonical = canonical_request(
            &audience,
            &account_id,
            &verified.key_id(),
            verified.time(),
            &verified.nonce(),
            &request,
        )
        .unwrap();
        assert_eq!(canonical, unhex(s(expected, "canonical_request")));
        // The public method draws its own nonce, and the reference
        // verifier accepts that too.
        let fresh = device
            .sign_request(request.method, request.path, request.query, &body, time)
            .unwrap();
        let verified_fresh = RequestSignature::from_header(&fresh)
            .unwrap()
            .verify(&device_vk, &account_id, &audience, &request, now)
            .unwrap();
        assert_ne!(verified_fresh.nonce(), verified.nonce());
        checked += 1;
    }
    assert!(checked > 0);
}

#[test]
fn a_request_for_another_hub_or_part_fails_the_reference_verifier() {
    let v = json(IDENTITY);
    let account = account(&v, "account");
    let device = session(&v, "device", &account, "hub");
    let device_vk = VerifyingKey::from_bytes(&verifying_key(&v, "device")).unwrap();
    let account_id = AccountId::from_bytes(account.try_into().unwrap());
    let hub = Audience::of(&VerifyingKey::from_bytes(&verifying_key(&v, "hub")).unwrap());
    let other_hub = Audience::of(&VerifyingKey::from_bytes(&verifying_key(&v, "root")).unwrap());
    let now = UnixTime::from_secs(1_800_000_000);
    let header = device
        .sign_request("PUT", "/profiles/me", "a=1", b"{}", now.as_secs())
        .unwrap();
    let parsed = RequestSignature::from_header(&header).unwrap();
    let request = HttpRequest::new("PUT", "/profiles/me", "a=1", b"{}");
    assert!(
        parsed
            .verify(&device_vk, &account_id, &hub, &request, now)
            .is_ok()
    );
    for (audience, request) in [
        (other_hub, request),
        (hub, HttpRequest::new("POST", "/profiles/me", "a=1", b"{}")),
        (hub, HttpRequest::new("PUT", "/profiles/you", "a=1", b"{}")),
        (hub, HttpRequest::new("PUT", "/profiles/me", "a=2", b"{}")),
        (hub, HttpRequest::new("PUT", "/profiles/me", "a=1", b"{ }")),
    ] {
        assert_eq!(
            parsed.verify(&device_vk, &account_id, &audience, &request, now),
            Err(ws_protocol::Error::BadSignature)
        );
    }
    // The device clock decides the time window.
    assert_eq!(
        parsed
            .verify(
                &device_vk,
                &account_id,
                &hub,
                &request,
                now.saturating_add(301)
            )
            .map(|_| ()),
        Err(ws_protocol::Error::Expired)
    );
}

#[test]
fn query_vectors_decide_what_can_be_signed() {
    let v = json(IDENTITY);
    let account = account(&v, "account");
    let device = session(&v, "device", &account, "hub");
    for case in v["queries"].as_array().unwrap() {
        let raw = s(case, "raw");
        let result = device.sign_request("GET", "/v1/posts", raw, b"", 1_800_000_000);
        match s(&case["expected"], "result") {
            "ok" => assert!(result.is_ok(), "{raw}"),
            _ => assert_eq!(code(result).as_str(), s(&case["expected"], "code"), "{raw}"),
        }
    }
    assert_eq!(
        code(device.sign_request("get", "/", "", b"", 1)),
        ErrorCode::Malformed
    );
    assert_eq!(
        code(device.sign_request("GET", "v1", "", b"", 1)),
        ErrorCode::Malformed
    );
}

#[test]
fn text_posts_match_the_vectors_and_verify_with_the_reference() {
    let v = json(POSTS);
    let mut checked = 0;
    for case in v["posts"].as_array().unwrap() {
        let expected = &case["expected"];
        if s(expected, "result") != "ok" {
            continue;
        }
        let contents = &expected["contents"];
        let blocks = contents["blocks"].as_array().unwrap();
        let plain = contents["manifest"].is_null()
            && contents["extensions"].as_array().unwrap().is_empty()
            && contents["paid_partnership"] == Value::Bool(false)
            && blocks.len() == 1
            && blocks[0]["type"] == 1
            && blocks[0]["unsupported"].is_null()
            && blocks[0]["extensions"].as_array().unwrap().is_empty();
        if !plain {
            continue;
        }
        let text = s(&blocks[0], "text");
        let language = contents["language"].as_str().map(str::to_owned);
        let account = unhex(s(contents, "account"));
        let device = session(&v, "creator", &account, POSTS_HUB);
        let result = device.sign_post(
            &PostDraft::text(text, language),
            None,
            u(contents, "created_at"),
        );
        // The vectors hold posts that verify. Some break the publish rule,
        // and this crate refuses to sign those, as the hub refuses to
        // publish them.
        let mine = match ws_protocol::post::Post::new(
            AccountId::from_bytes(account.clone().try_into().unwrap()),
            UnixTime::from_secs(u(contents, "created_at")),
            None,
            vec![ws_protocol::post::Block::Text(
                ws_protocol::post::TextBlock::new(text).unwrap(),
            )],
        )
        .unwrap()
        .check_publishable(None)
        {
            Ok(()) => result.unwrap(),
            Err(refusal) => {
                assert_eq!(code(result).as_str(), refusal.code().code());
                continue;
            }
        };
        let theirs = unhex(s(case, "envelope"));
        assert_eq!(
            signed_part(&mine.envelope),
            signed_part(&theirs),
            "{}",
            s(case, "name")
        );
        let device_vk = VerifyingKey::from_bytes(&verifying_key(&v, "creator")).unwrap();
        let account_id = AccountId::from_bytes(account.try_into().unwrap());
        let now = UnixTime::from_secs(u(case, "now"));
        let directory = DirectoryAnswers::from_hub_records().with_device_key(
            &device_vk,
            account_id,
            KeyStatus::Active,
        );
        let (verified, _) = ProtocolPost::from_bytes(&mine.envelope)
            .unwrap()
            .verify(
                &directory,
                &account_id,
                &Receipts::new(now, None),
                None,
                now,
            )
            .unwrap();
        assert_eq!(verified.id().to_text(), mine.post_id_text);
        assert_eq!(verified.id().to_bytes().as_slice(), mine.post_id);
        assert_eq!(
            crate::post_id_text(&mine.envelope).unwrap(),
            mine.post_id_text
        );
        assert_eq!(crate::content_id_text(&mine.envelope), mine.post_id_text);
        assert_eq!(
            mine.body,
            format!(
                "{{\"post\":\"{}\"}}",
                crate::encoding::base64url(&mine.envelope)
            )
        );
        checked += 1;
    }
    assert!(checked >= 3, "{checked}");
}

#[test]
fn comments_match_the_vectors_and_only_publishable_ones_are_signed() {
    let v = json(COMMENTS);
    let mut signed = 0;
    for case in v["comments"].as_array().unwrap() {
        let (name, expected) = (s(case, "name"), &case["expected"]);
        let contents = &expected["contents"];
        if s(expected, "result") != "ok" || !contents["extensions"].as_array().unwrap().is_empty() {
            continue;
        }
        let account = unhex(s(contents, "account"));
        let device = session(
            &v,
            s(&case["directory"][0], "key"),
            &account,
            "creator-ml-dsa-87",
        );
        let result = device.sign_comment(
            &unhex(s(contents, "post")),
            s(contents, "text"),
            contents["language"].as_str().map(str::to_owned),
            u(contents, "created_at"),
        );
        let receive = &case["receive"];
        if s(receive, "result") == "error" {
            assert_eq!(code(result).as_str(), s(receive, "code"), "{name}");
            continue;
        }
        let mine = result.unwrap();
        let theirs = unhex(s(case, "envelope"));
        assert_eq!(signed_part(&mine.envelope), signed_part(&theirs), "{name}");
        assert_eq!(mine.comment_id_text, crate::content_id_text(&mine.envelope));
        assert_eq!(mine.comment_id, crate::content_id(&mine.envelope));
        assert_eq!(
            mine.body,
            format!(
                "{{\"comment\":\"{}\"}}",
                crate::encoding::base64url(&mine.envelope)
            )
        );
        signed += 1;
    }
    assert!(signed >= 5, "{signed}");
}

#[test]
fn terms_read_and_sign_as_the_vectors_say() {
    let v = json(COLLABORATIONS);
    let (mut signed, mut refused) = (0, 0);
    for case in v["signatures"].as_array().unwrap() {
        let (name, expected) = (s(case, "name"), &case["expected"]);
        if s(expected, "result") != "ok" {
            continue;
        }
        let contents = &expected["contents"];
        let theirs = unhex(s(case, "envelope"));
        // The terms stand in the payload behind the fields of fixed length,
        // before the count of extensions.
        let terms = &signed_part(&theirs)[42 + 30..];
        let terms = &terms[..terms.len() - 1];
        let read = crate::read_terms(terms).unwrap();
        let fields = &contents["terms"];
        let parts: Vec<Value> = read
            .parts
            .iter()
            .map(|p| {
                serde_json::json!({
                    "kind": p.kind, "by": p.by, "last_day": p.last_day, "shows": p.shows,
                    "price": p.price,
                })
            })
            .collect();
        let shown = serde_json::json!({
            "request": read.request_text,
            "number": read.number,
            "sides": [read.first_text, read.second_text],
            "owner": read.owner,
            "answer_days": read.answer_days,
            "change_rounds": read.change_rounds,
            "public_days": read.public_days,
            "shares_figures": read.shares_figures,
            "title": read.title,
            "agreed": read.agreed,
            "parts": parts,
            "payment": read.payer.zip(read.commission_rate).map(|(payer, rate)| {
                serde_json::json!({ "payer": payer, "commission_rate": rate })
            }),
            "extensions": fields["extensions"],
        });
        assert_eq!(&shown, fields, "{name}");
        assert_eq!(read.terms_id_text, s(case, "terms"), "{name}");

        let key = s(&case["directory"], "key");
        let device = session(&v, key, &unhex(s(contents, "account")), "creator-ml-dsa-87");
        let side = u8::try_from(u(contents, "side")).unwrap();
        let mine = device.sign_terms(terms, side, u(contents, "signed_at"));
        let agreeable = s(expected, "agreeable");
        if agreeable != "ok" {
            assert_eq!(code(mine).as_str(), agreeable, "{name}");
            refused += 1;
            continue;
        }
        assert_eq!(signed_part(&mine.unwrap()), signed_part(&theirs), "{name}");
        for side in [0, 3] {
            let odd = device.sign_terms(terms, side, 1);
            assert_eq!(code(odd), ErrorCode::InvalidInput, "{name}");
        }
        signed += 1;
    }
    assert!(signed >= 5 && refused >= 5, "{signed} {refused}");
}

#[test]
fn text_vectors_decide_what_a_post_may_say() {
    let v = json(POSTS);
    let account = [0xac; 16];
    let device = session(&v, "creator", &account, POSTS_HUB);
    let mut checked = 0;
    for case in v["texts"].as_array().unwrap() {
        let Ok(text) = String::from_utf8(unhex(s(case, "text"))) else {
            continue;
        };
        let result = device.sign_post(&PostDraft::text(&text, None), None, 1_800_000_000);
        let format = &case["format"];
        let publish = &case["publish"];
        if s(format, "result") != "ok" {
            assert_eq!(code(result).as_str(), s(format, "code"), "{text:?}");
        } else if s(publish, "result") != "ok" {
            assert_eq!(code(result).as_str(), s(publish, "code"), "{text:?}");
        } else {
            assert!(result.is_ok(), "{text:?}");
        }
        checked += 1;
    }
    assert!(checked > 20);
    assert_eq!(
        code(device.sign_post(&PostDraft::text("x", Some("EN".into())), None, 1)),
        ErrorCode::Malformed
    );
}

#[test]
fn sha256_text_matches_the_example_of_fips_180() {
    assert_eq!(
        crate::sha256_text(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn content_ids_match_the_storage_vectors() {
    let v = json(STORAGE);
    let mut checked = 0;
    for case in v["content_ids"].as_array().unwrap() {
        if s(&case["expected"], "result") != "ok" || case["input_pattern_len"].is_null() {
            continue;
        }
        let len = u(case, "input_pattern_len") as usize;
        let data: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
        assert_eq!(crate::content_id_text(&data), s(case, "text"));
        assert_eq!(crate::content_id(&data), unhex(s(case, "text")));
        checked += 1;
    }
    assert!(checked > 0);
    // A request envelope is not a post.
    let root = RootKey::generate().unwrap();
    let certificate = root
        .certify_device(
            &[1; 16],
            &Session::generate(&[1; 16], &verifying_key(&json(IDENTITY), "hub"))
                .unwrap()
                .device_key(),
            1,
        )
        .unwrap();
    assert_eq!(
        code(crate::post_id_text(&certificate)),
        ErrorCode::WrongStructureType
    );
}

#[test]
fn stored_keys_keep_their_kind_and_hub() {
    let v = json(IDENTITY);
    let hub = verifying_key(&v, "hub");
    let other_hub = verifying_key(&v, "other-root");
    let root = RootKey::generate().unwrap();
    let stored_root = root.export_for_device_storage();
    assert_eq!(
        RootKey::restore(&stored_root).unwrap().verifying_key(),
        root.verifying_key()
    );
    assert_eq!(
        code(Session::restore(&stored_root, &hub)),
        ErrorCode::WrongKeyKind
    );
    let session = Session::generate(&[7; 16], &hub).unwrap();
    let stored_session = session.export_for_device_storage().unwrap();
    let restored = Session::restore(&stored_session, &hub).unwrap();
    assert_eq!(restored.device_key(), session.device_key());
    assert_eq!(restored.account(), vec![7; 16]);
    assert_eq!(
        code(RootKey::restore(&stored_session)),
        ErrorCode::WrongKeyKind
    );
    assert_eq!(
        code(Session::restore(&stored_session, &other_hub)),
        ErrorCode::WrongHub
    );
    // A device key is not a hub root key.
    assert_eq!(
        code(Session::generate(&[7; 16], &session.device_key())),
        ErrorCode::UnsupportedAlgorithm
    );
    assert_eq!(
        code(Session::generate(&[7; 15], &hub)),
        ErrorCode::InvalidInput
    );
    assert_eq!(
        code(Session::generate(&[7; 16], &[0x41])),
        ErrorCode::InvalidInput
    );
}

#[test]
fn a_staff_request_verifies_only_as_staff_and_a_restored_staff_key_signs_as_before() {
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use ws_protocol::identity::RequestDomain::{Account, Staff};

    let v = json(IDENTITY);
    let hub = verifying_key(&v, "hub");
    let audience = Audience::of(&VerifyingKey::from_bytes(&hub).unwrap());
    let staff_id = [5; 16];
    let now = UnixTime::from_secs(1_800_000_000);
    let request = HttpRequest::new("PUT", "/staff/members/ab/roles", "a=1", b"{}");
    // One key both a staff key and an account's device key, and the staff id
    // equal to the account id: the canonical forms differ only in the nonce.
    let staff = StaffKey::restore(&stored::write(Kind::Staff, &[], &seed(&v, "device"))).unwrap();
    let device = session(&v, "device", &staff_id, "hub");
    let key =
        VerifyingKey::from_bytes(&URL_SAFE_NO_PAD.decode(staff.verifying_key_text()).unwrap())
            .unwrap();
    assert_eq!(key.as_bytes(), device.device_key());
    assert_eq!(staff.key_id(), KeyId::of(&key).as_bytes());
    let verify = |header: &str, domain| {
        RequestSignature::from_header(header)
            .unwrap()
            .verify_in(
                domain,
                &key,
                &AccountId::from_bytes(staff_id),
                &audience,
                &request,
                now,
            )
            .map(|_| ())
    };
    let sign = |staff: &StaffKey| {
        staff
            .sign_request(
                &hub,
                &staff_id,
                "PUT",
                "/staff/members/ab/roles",
                "a=1",
                b"{}",
                now.as_secs(),
            )
            .unwrap()
    };
    let for_staff = sign(&staff);
    let for_account = device
        .sign_request(
            "PUT",
            "/staff/members/ab/roles",
            "a=1",
            b"{}",
            now.as_secs(),
        )
        .unwrap();
    for (label, header, domain, expected) in [
        ("staff as staff", &for_staff, Staff, Ok(())),
        (
            "staff as account",
            &for_staff,
            Account,
            Err(ws_protocol::Error::BadSignature),
        ),
        ("account as account", &for_account, Account, Ok(())),
        (
            "account as staff",
            &for_account,
            Staff,
            Err(ws_protocol::Error::BadSignature),
        ),
    ] {
        assert_eq!(verify(header, domain), expected, "{label}");
    }

    let generated = StaffKey::generate().unwrap();
    let stored_staff = generated.export_for_device_storage();
    let restored = StaffKey::restore(&stored_staff).unwrap();
    assert_eq!(
        restored.verifying_key_text(),
        generated.verifying_key_text()
    );
    let key = VerifyingKey::from_bytes(
        &URL_SAFE_NO_PAD
            .decode(generated.verifying_key_text())
            .unwrap(),
    )
    .unwrap();
    RequestSignature::from_header(&sign(&restored))
        .unwrap()
        .verify_in(
            Staff,
            &key,
            &AccountId::from_bytes(staff_id),
            &audience,
            &request,
            now,
        )
        .unwrap();
    // A staff key does not load as a session or a root key, nor they as one.
    assert_eq!(
        code(Session::restore(&stored_staff, &hub)),
        ErrorCode::WrongKeyKind
    );
    assert_eq!(
        code(RootKey::restore(&stored_staff)),
        ErrorCode::WrongKeyKind
    );
    let stored_session = device.export_for_device_storage().unwrap();
    assert_eq!(
        code(StaffKey::restore(&stored_session)),
        ErrorCode::WrongKeyKind
    );
    assert_eq!(
        code(staff.sign_request(&hub, &[5; 15], "GET", "/staff/me", "", b"", 1)),
        ErrorCode::InvalidInput
    );
}

#[test]
fn a_root_key_cannot_certify_a_root_key() {
    let root = RootKey::generate().unwrap();
    assert_eq!(
        code(root.certify_device(&[1; 16], &root.verifying_key(), 1)),
        ErrorCode::UnsupportedAlgorithm
    );
    assert_eq!(
        code(root.revoke_device(&[1; 16], &[0; 31], 1)),
        ErrorCode::InvalidInput
    );
}

#[test]
fn enrolment_bodies_check_the_certificate_first() {
    let v = json(IDENTITY);
    let hub = verifying_key(&v, "hub");
    let root = RootKey::generate().unwrap();
    let other_root = RootKey::generate().unwrap();
    let account = [3; 16];
    let session = Session::generate(&account, &hub).unwrap();
    let other = Session::generate(&account, &hub).unwrap();
    let now = 1_800_000_000;
    let certificate = root
        .certify_device(&account, &session.device_key(), now)
        .unwrap();
    let body = session
        .create_account_body(&certificate, &root.verifying_key(), now)
        .unwrap();
    assert_eq!(
        body,
        format!(
            "{{\"account\":\"{}\",\"certificate\":\"{}\"}}",
            "03".repeat(16),
            crate::encoding::base64url(&certificate)
        )
    );
    assert_eq!(
        session
            .add_device_body(&certificate, &root.verifying_key(), now)
            .unwrap(),
        format!(
            "{{\"certificate\":\"{}\"}}",
            crate::encoding::base64url(&certificate)
        )
    );
    // Another device's certificate, another root key, another account,
    // a certificate from the future, and a session key as root key.
    assert_eq!(
        code(other.create_account_body(&certificate, &root.verifying_key(), now)),
        ErrorCode::WrongSigner
    );
    assert_eq!(
        code(session.create_account_body(&certificate, &other_root.verifying_key(), now)),
        ErrorCode::WrongSigner
    );
    let elsewhere = Session::generate(&[4; 16], &hub).unwrap();
    assert_eq!(
        code(elsewhere.add_device_body(&certificate, &root.verifying_key(), now)),
        ErrorCode::WrongAccount
    );
    assert_eq!(
        code(session.create_account_body(&certificate, &root.verifying_key(), now - 301)),
        ErrorCode::NotYetValid
    );
    assert_eq!(
        code(session.create_account_body(&certificate, &session.device_key(), now)),
        ErrorCode::UnsupportedAlgorithm
    );
}

#[test]
fn reservation_body_names_the_root_key() {
    let root = RootKey::generate().unwrap();
    let body = root.reservation_body();
    let parsed: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        parsed,
        serde_json::json!({ "root_key": crate::encoding::base64url(&root.verifying_key()) })
    );
    assert_eq!(
        root.key_id(),
        KeyId::of(&VerifyingKey::from_bytes(&root.verifying_key()).unwrap())
            .as_bytes()
            .to_vec()
    );
    assert_eq!(
        VerifyingKey::from_bytes(&root.verifying_key())
            .unwrap()
            .algorithm(),
        SignatureAlgorithm::MlDsa87
    );
}

/// Every form in which ordinary formatting could show `secret`: hex in
/// either case, standard base64 and base64url, the `Debug` form of a byte
/// slice in decimal and hex (compact and pretty), and a JSON number array.
/// Each form is made from 24-byte windows at three offsets, so a secret
/// embedded at any base64 alignment is found, and 24 bytes are too many to
/// match by chance.
fn secret_forms(secret: &[u8]) -> Vec<String> {
    use base64::Engine;
    use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
    let inner = |text: String| {
        text.trim_start_matches('[')
            .trim_end_matches(']')
            .trim()
            .trim_end_matches(',')
            .to_owned()
    };
    let mut forms = Vec::new();
    for offset in 0..3 {
        let window = &secret[offset..offset + 24];
        let hex = crate::encoding::hex(window);
        forms.push(hex.to_uppercase());
        forms.push(hex);
        // The middle of an encoding does not depend on what comes before
        // the window.
        forms.push(STANDARD.encode(window)[4..28].to_owned());
        forms.push(URL_SAFE_NO_PAD.encode(window)[4..28].to_owned());
        forms.push(inner(format!("{window:?}")));
        forms.push(inner(format!("{window:x?}")));
        forms.push(inner(format!("{window:X?}")));
        // The pretty form puts one byte on each line: find a run of lines.
        let pretty = format!("{window:#?}");
        let lines: Vec<&str> = pretty.lines().collect();
        forms.push(lines[1..lines.len() - 1].join("\n"));
        forms.push(inner(serde_json::to_string(window).unwrap()));
    }
    forms
}

fn shows_secret(text: &str, secret: &[u8]) -> bool {
    secret_forms(secret)
        .iter()
        .any(|form| text.contains(form.as_str()))
}

#[test]
fn the_secret_detector_finds_every_form() {
    let secret: Vec<u8> = (0u8..32)
        .map(|i| i.wrapping_mul(37).wrapping_add(11))
        .collect();
    // A positive control for each form, embedded in other text the way a
    // log line would hold it.
    for form in secret_forms(&secret) {
        assert!(shows_secret(&format!("x {form} y"), &secret), "{form}");
    }
    assert!(shows_secret(&format!("{secret:?}"), &secret));
    assert!(shows_secret(&format!("{:#?}", secret.as_slice()), &secret));
    assert!(shows_secret(&format!("{secret:x?}"), &secret));
    assert!(shows_secret(
        &serde_json::to_string(&secret).unwrap(),
        &secret
    ));
    assert!(shows_secret(&format!("Seed({secret:?})"), &secret));
    assert!(!shows_secret("RootKey { key_id: \"00\" }", &secret));
}

#[test]
fn debug_output_holds_no_secret() {
    let v = json(IDENTITY);
    let root = RootKey::generate().unwrap();
    let session = Session::generate(&[5; 16], &verifying_key(&v, "hub")).unwrap();
    let root_seed = &root.export_for_device_storage()[6..];
    let session_seed = &session.export_for_device_storage().unwrap()[54..];
    assert_eq!(root_seed.len(), 32);
    assert_eq!(session_seed.len(), 32);
    for (text, secret) in [
        (format!("{root:?}"), root_seed),
        (format!("{root:#?}"), root_seed),
        (format!("{session:?}"), session_seed),
        (format!("{session:#?}"), session_seed),
    ] {
        assert!(!shows_secret(&text, secret), "{text}");
    }
    assert!(format!("{root:?}").starts_with("RootKey { key_id: "));
    assert!(format!("{session:?}").contains("signed_out: false"));
}

#[test]
fn errors_hold_no_secret() {
    use std::error::Error as _;
    let v = json(IDENTITY);
    let hub = verifying_key(&v, "hub");
    let root = RootKey::generate().unwrap();
    let session = Session::generate(&[5; 16], &hub).unwrap();
    let root_stored = root.export_for_device_storage();
    let session_stored = session.export_for_device_storage().unwrap();
    let mut damaged = root_stored.clone();
    damaged[0] ^= 1;
    let other_hub = RootKey::generate().unwrap().verifying_key();
    let failures = [
        (RootKey::restore(&damaged).map(|_| ()), &root_stored[6..]),
        (
            RootKey::restore(&session_stored).map(|_| ()),
            &session_stored[54..],
        ),
        (
            Session::restore(&root_stored, &hub).map(|_| ()),
            &root_stored[6..],
        ),
        (
            Session::restore(&session_stored, &other_hub).map(|_| ()),
            &session_stored[54..],
        ),
    ];
    for (result, secret) in failures {
        let error = result.unwrap_err();
        assert!(error.source().is_none());
        for text in [
            format!("{error}"),
            format!("{error:?}"),
            format!("{error:#?}"),
            format!("{:?}", error.code()),
        ] {
            assert!(!shows_secret(&text, secret), "{text}");
            assert!(text.len() < 64, "{text}");
        }
    }
}
