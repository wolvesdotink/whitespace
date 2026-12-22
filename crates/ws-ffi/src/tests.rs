//! Unit tests against the protocol's test vectors and the reference
//! verifiers of `ws-protocol`, which the hub runs.
//!
//! Signing in this crate is hedged, as FIPS 204 recommends, so no
//! signature here equals a vector byte for byte. Each test instead checks
//! the signed bytes against the vector (the envelope up to its signature,
//! or the signature header block up to its signature) and verifies the
//! signature with the reference verifier.

use serde_json::Value;
use ws_crypto::{SignatureAlgorithm, VerifyingKey};
use ws_protocol::directory::{
    HubKeyCertificate, HubKeyRole, HubKeyState, KeyStanding, RootKeyStatement,
};
use ws_protocol::identity::{
    Audience, DeviceCertificate, HttpRequest, RequestSignature, SignedAccountDeletion,
    SignedDeviceCertificate, SignedDeviceRevocation, SignedSignOut, canonical_request,
};
use ws_protocol::post::{DirectoryAnswers, KeyStatus, Receipts, SignedPost as ProtocolPost};
use ws_protocol::{AccountId, ENVELOPE_HEADER_LEN, KeyId, UnixTime};

use crate::stored::{self, Kind};
use crate::{DraftImage, ErrorCode, PostDraft, RootKey, Session, StaffKey, ViewerState};

const IDENTITY: &str = include_str!("../../ws-protocol/tests/vectors/identity-v1.json");
const POSTS: &str = include_str!("../../ws-protocol/tests/vectors/posts-v1.json");
/// The posts vectors have no hub root key. Posts do not name an audience,
/// so any ML-DSA-87 key serves to make a session.
const POSTS_HUB: &str = "creator-ml-dsa-87";
const COMMENTS: &str = include_str!("../../ws-protocol/tests/vectors/comments-v1.json");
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
        let opened = device
            .open_own_comment(&mine.envelope, u(case, "now"))
            .unwrap();
        assert_eq!(opened.text, s(contents, "text"), "{name}");
        assert_eq!(opened.post_id_text, s(contents, "post"), "{name}");
        assert_eq!(opened.received_at, None, "{name}");
        signed += 1;
    }
    assert!(signed >= 5, "{signed}");
    // A comment of another device of the account: this session cannot
    // check it.
    let account = account(&v, "account");
    let device = session(&v, "creator", &account, "creator-ml-dsa-87");
    let other = v["comments"].as_array().unwrap().iter();
    let other = other
        .clone()
        .find(|c| c["name"] == "second-device")
        .unwrap();
    assert_eq!(
        code(device.open_own_comment(&unhex(s(other, "envelope")), u(other, "now"))),
        ErrorCode::WrongSigner
    );
}

#[test]
fn a_text_story_matches_the_vector_and_only_a_publishable_one_is_signed() {
    let v = json(STORIES);
    let case = v["stories"].as_array().unwrap().iter();
    let case = case.clone().find(|c| c["name"] == "text").unwrap();
    let contents = &case["expected"]["contents"];
    // The stories vectors share the creator's seed with the posts vectors,
    // which hold an ML-DSA-87 key to make a session with.
    let device = session(
        &json(POSTS),
        "creator",
        &unhex(s(contents, "account")),
        POSTS_HUB,
    );
    let text = s(&contents["content"], "text");
    let language = contents["language"].as_str().map(str::to_owned);
    let mine = device
        .sign_story(text, language.clone(), false, u(contents, "created_at"))
        .unwrap();
    assert_eq!(
        signed_part(&mine.envelope),
        signed_part(&unhex(s(case, "story")))
    );
    assert_eq!(mine.story_id_text, crate::content_id_text(&mine.envelope));
    assert_eq!(mine.story_id, crate::content_id(&mine.envelope));
    assert_eq!(
        mine.body,
        format!(
            "{{\"story\":\"{}\"}}",
            crate::encoding::base64url(&mine.envelope)
        )
    );
    // The label is the payload's byte after the version, the account, the
    // created at and the language "en" (stories section 7).
    let label = ENVELOPE_HEADER_LEN + 1 + 16 + 8 + 1 + 2;
    let paid = device
        .sign_story(text, language.clone(), true, u(contents, "created_at"))
        .unwrap();
    assert_eq!((mine.envelope[label], paid.envelope[label]), (0, 1));
    // The hub's publish rule refuses a text that ends in a space.
    assert_eq!(
        code(device.sign_story("Off to the lake. ", language, false, 0)),
        ErrorCode::InvalidFormat
    );
}

#[test]
fn an_image_story_signs_and_verifies_through_the_client_core() {
    let v = json(STORIES);
    let pv = json(POSTS);
    let account_bytes = account(&v, "account");
    let device = session(&pv, "creator", &account_bytes, POSTS_HUB);
    let created_at: u64 = 1_800_000_000;
    let image = DraftImage {
        content_id: crate::content_id(b"test-image-bytes-for-story"),
        size: 1024,
        media_type: 1,
        width: 1080,
        height: 1920,
        aspect_ratio: 4,
        alt_text: "A lake at dawn".to_owned(),
    };
    let provider = [0xaa; 32];
    let manifest = device
        .sign_story_manifest(&image, &provider, created_at)
        .unwrap();
    let device_vk = VerifyingKey::from_bytes(&verifying_key(&pv, "creator")).unwrap();
    let manifest_verified = ws_protocol::SignedManifest::from_bytes(&manifest.envelope)
        .unwrap()
        .verify(&device_vk, UnixTime::from_secs(created_at))
        .unwrap();
    assert_eq!(
        manifest_verified.contents().expires_at(),
        Some(UnixTime::from_secs(created_at + 86_400))
    );
    let story = device
        .sign_image_story(
            &image,
            &manifest.envelope,
            Some("en".to_owned()),
            false,
            created_at,
        )
        .unwrap();
    assert_eq!(story.story_id_text, crate::content_id_text(&story.envelope));
    // Verify through ViewerState::verify_story with a publication record.
    let hub_root_key =
        ws_crypto::SigningKey::from_random_seed(SignatureAlgorithm::MlDsa87, &[0xa1; 32]);
    let hub_media_key = ws_crypto::SigningKey::from_random_seed(
        SignatureAlgorithm::MlDsa65,
        &seed(&v, "hub-media"),
    );
    let hub_directory_key =
        ws_crypto::SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &[0xa2; 32]);
    let account_root_key =
        ws_crypto::SigningKey::from_random_seed(SignatureAlgorithm::MlDsa87, &[0xb1; 32]);
    let account_id = AccountId::from_bytes(account_bytes.clone().try_into().unwrap());
    let pub_time = UnixTime::from_secs(created_at);
    let manifest_id = ws_protocol::ContentId::from_bytes(&manifest.manifest_id).unwrap();
    let receipts = Receipts::new(pub_time, Some((manifest_id, pub_time)));
    let record = ws_protocol::post::Publication::new(
        ws_protocol::ContentId::from_bytes(&story.story_id).unwrap(),
        account_id,
        receipts,
        pub_time,
    )
    .unwrap()
    .sign(&hub_media_key)
    .unwrap();
    let media_cert = HubKeyCertificate::new(
        HubKeyRole::Media,
        hub_media_key.verifying_key(),
        UnixTime::from_secs(created_at - 86_400),
        UnixTime::from_secs(created_at + 30 * 86_400),
        HubKeyState::Active,
    )
    .unwrap()
    .sign(&hub_root_key)
    .unwrap();
    let directory_cert = HubKeyCertificate::new(
        HubKeyRole::Directory,
        hub_directory_key.verifying_key(),
        UnixTime::from_secs(created_at - 86_400),
        UnixTime::from_secs(created_at + 30 * 86_400),
        HubKeyState::Active,
    )
    .unwrap()
    .sign(&hub_root_key)
    .unwrap();
    let root_statement = RootKeyStatement::new(
        account_id,
        account_root_key.verifying_key(),
        UnixTime::from_secs(created_at - 3_600),
        UnixTime::from_secs(created_at - 60),
    )
    .unwrap()
    .sign(&hub_directory_key)
    .unwrap();
    let device_cert = DeviceCertificate::new(
        account_id,
        &device_vk,
        UnixTime::from_secs(created_at - 3_000),
    )
    .unwrap()
    .sign(&account_root_key)
    .unwrap();
    let standing = KeyStanding::new(
        account_id,
        UnixTime::from_secs(created_at - 60),
        UnixTime::from_secs(created_at - 2_900),
        device_cert,
        None,
    )
    .unwrap()
    .sign(&hub_directory_key)
    .unwrap();
    let viewer = ViewerState::new(hub_root_key.verifying_key().as_bytes()).unwrap();
    viewer
        .add_hub_key_certificate(directory_cert.as_bytes(), created_at)
        .unwrap();
    viewer
        .add_hub_key_certificate(media_cert.as_bytes(), created_at)
        .unwrap();
    viewer
        .pin_root_key(&account_bytes, root_statement.as_bytes(), created_at)
        .unwrap();
    let verified = viewer
        .verify_story(
            record.as_bytes(),
            &story.envelope,
            Some(manifest.envelope.clone()),
            vec![standing.as_bytes().to_vec()],
            &account_bytes,
            created_at,
        )
        .unwrap();
    assert_eq!(verified.story_id_text, story.story_id_text);
    assert_eq!(verified.published_at + 86_400, verified.expires_at);
    match &verified.content {
        crate::VerifiedStoryContent::Image {
            manifest_id_text,
            image_original,
            aspect_ratio,
            alt_text,
            image_size,
            image_media_type,
            image_locations,
        } => {
            assert_eq!(*manifest_id_text, manifest.manifest_id_text);
            assert!(!image_original.is_empty());
            assert_eq!(*aspect_ratio, 4);
            assert_eq!(alt_text.as_deref(), Some("A lake at dawn"));
            assert_eq!(*image_size, 1024);
            assert_eq!(*image_media_type, 1);
            assert!(!image_locations.is_empty());
        }
        crate::VerifiedStoryContent::Text { .. } => panic!("expected Image, got Text"),
    }
    // Also verify through the reference verifier, as before.
    let directory = DirectoryAnswers::from_hub_records()
        .with_device_key(&device_vk, account_id, KeyStatus::Active)
        .with_hub_media_key(hub_media_key.verifying_key(), KeyStatus::Active);
    let published = ws_protocol::story::PublishedStory::verify_bytes(
        record.as_bytes(),
        story.envelope.as_slice(),
        Some(&manifest.envelope),
        &directory,
        None,
        Some(&account_id),
        pub_time,
    )
    .unwrap();
    assert!(published.manifest().is_some());
    assert_eq!(published.expires_at(), pub_time.saturating_add(86_400));
}

#[test]
fn image_story_signing_refuses_wrong_drafts() {
    let pv = json(POSTS);
    let account = [0xac; 16];
    let device = session(&pv, "creator", &account, POSTS_HUB);
    let created_at: u64 = 1_800_000_000;
    let original = crate::content_id(b"test-image-bytes");
    let image = DraftImage {
        content_id: original.clone(),
        size: 1024,
        media_type: 1,
        width: 1080,
        height: 1920,
        aspect_ratio: 4,
        alt_text: String::new(),
    };
    let draft = PostDraft {
        blocks: vec![crate::DraftBlock::Image {
            image: image.clone(),
        }],
        language: None,
    };
    let provider = [0xaa; 32];
    let manifest = device
        .sign_story_manifest(&image, &provider, created_at)
        .unwrap();
    // A manifest without an expiry time (from sign_manifest, not sign_story_manifest).
    let lasting_manifest = device.sign_manifest(&draft, &provider, created_at).unwrap();
    // Lasting manifest.
    assert_eq!(
        code(device.sign_image_story(&image, &lasting_manifest.envelope, None, false, created_at)),
        ErrorCode::LastingManifest,
        "lasting manifest"
    );
    // Manifest of another original.
    let other = DraftImage {
        content_id: crate::content_id(b"other-image-bytes"),
        ..image.clone()
    };
    assert_eq!(
        code(device.sign_image_story(&other, &manifest.envelope, None, false, created_at)),
        ErrorCode::ManifestMismatch,
        "manifest of another original"
    );
    // Aspect ratio other than 9:16.
    let square = DraftImage {
        content_id: original,
        width: 1000,
        height: 1000,
        aspect_ratio: 1,
        ..image.clone()
    };
    assert_eq!(
        code(device.sign_image_story(&square, &manifest.envelope, None, false, created_at)),
        ErrorCode::Malformed,
        "aspect ratio other than 9:16 in sign_image_story"
    );
    assert_eq!(
        code(device.sign_story_manifest(&square, &provider, created_at)),
        ErrorCode::Malformed,
        "aspect ratio other than 9:16 in sign_story_manifest"
    );
    // created_at at the top of the range.
    assert_eq!(
        code(device.sign_story_manifest(&image, &provider, u64::MAX - 86_400)),
        ErrorCode::InvalidInput,
        "created_at at the top of the range"
    );
    // Expiring manifest to sign_post.
    assert_eq!(
        code(device.sign_post(&draft, Some(&manifest.envelope), created_at)),
        ErrorCode::ExpiringManifest,
        "expiring manifest to sign_post"
    );
    // Manifest too old at created_at.
    let old = device
        .sign_story_manifest(&image, &provider, created_at - 400)
        .unwrap();
    assert_eq!(
        code(device.sign_image_story(&image, &old.envelope, None, false, created_at)),
        ErrorCode::Expired,
        "manifest too old at created_at"
    );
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
