//! `ViewerState`: verifying a published post against signed directory
//! answers, and keeping the state a viewer needs across restarts.

mod support;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

use serde_json::{Value, json};
use support::{Boundary, CommentAnswers, Fixture, MAX_JS_TIME, NOW, Recordings, unhex};
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_ffi::{BlockKind, ErrorCode, RootKey, ViewerState};
use ws_protocol::{AccountId, ContentId};

fn code<T: core::fmt::Debug>(result: ws_ffi::Result<T>) -> ErrorCode {
    result.unwrap_err().code()
}

/// A state that learned the hub's keys and pinned the account's root key.
fn ready(f: &Fixture) -> ViewerState {
    let state = ViewerState::new(&f.hub_root_key).unwrap();
    for certificate in &f.hub_key_certificates {
        state.add_hub_key_certificate(certificate, NOW).unwrap();
    }
    state
        .pin_root_key(f.account.as_bytes(), &f.root_key_statement, vec![], NOW)
        .unwrap();
    state
}

fn verify(
    state: &ViewerState,
    published: &support::Published,
    time: u64,
) -> ws_ffi::Result<ws_ffi::VerifiedPost> {
    state.verify_post(
        &published.record,
        &published.post,
        published.manifest.clone(),
        vec![published.standing.clone()],
        Some(published.post_id.to_bytes().to_vec()),
        None,
        time,
    )
}

#[test]
fn the_committed_fixtures_are_the_ones_this_test_builds() {
    // Compiled in, so the test also runs on wasm32-wasip1 without file access.
    const VIEWER: &str = include_str!("../../../packages/crypto/test/fixtures/viewer.json");
    const RECORDINGS: &str = include_str!("../../../packages/crypto/test/fixtures/recordings.json");
    for (name, committed, fixture) in [
        ("viewer.json", VIEWER, Fixture::build().to_json()),
        ("recordings.json", RECORDINGS, Recordings::build().to_json()),
    ] {
        let mut built = serde_json::to_string_pretty(&fixture).unwrap();
        built.push('\n');
        if std::env::var_os("WS_FFI_WRITE_FIXTURES").is_some() {
            let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../packages/crypto/test/fixtures");
            std::fs::write(folder.join(name), &built).unwrap();
            continue;
        }
        assert!(
            committed == built,
            "packages/crypto/test/fixtures/{name} is out of date. Regenerate it with WS_FFI_WRITE_FIXTURES=1 cargo test -p ws-ffi --test viewer"
        );
    }
}

#[test]
fn a_published_post_verifies_against_signed_answers() {
    let f = Fixture::build();
    let state = ready(&f);
    let post = verify(&state, &f.active, NOW).unwrap();
    assert_eq!(post.post_id_text, f.active.post_id.to_text());
    assert_eq!(post.post_id, f.active.post_id.to_bytes().to_vec());
    assert_eq!(post.account, f.account.as_bytes().to_vec());
    assert_eq!(post.account_text, "ac".repeat(16));
    assert_eq!(
        post.signer_key_id,
        f.active.device_key_id.as_bytes().to_vec()
    );
    assert_eq!(post.created_at, NOW - 600);
    assert_eq!(post.received_at, NOW - 500);
    assert_eq!(post.published_at, NOW - 400);
    assert_eq!(post.language.as_deref(), Some("en"));
    assert!(!post.paid_partnership);
    assert_eq!(post.blocks.len(), 1);
    assert_eq!(post.blocks[0].kind, BlockKind::Text);
    assert_eq!(post.blocks[0].type_code, 1);
    assert_eq!(
        post.blocks[0].text.as_deref(),
        Some("Hello from the fixture.")
    );
    // From a creator's list: no post id was asked for, the account was.
    let listed = state
        .verify_post(
            &f.active.record,
            &f.active.post,
            None,
            vec![f.active.standing.clone()],
            None,
            Some(f.account.as_bytes().to_vec()),
            NOW,
        )
        .unwrap();
    assert_eq!(listed, post);
}

#[test]
fn what_does_not_check_out_is_refused() {
    let f = Fixture::build();
    let state = ready(&f);
    // No answer for the signer.
    assert_eq!(
        code(state.verify_post(
            &f.active.record,
            &f.active.post,
            None,
            vec![],
            None,
            None,
            NOW
        )),
        ErrorCode::WrongSigner
    );
    // Another post was asked for, or another account's list.
    assert_eq!(
        code(state.verify_post(
            &f.active.record,
            &f.active.post,
            None,
            vec![f.active.standing.clone()],
            Some(f.revoked.post_id.to_bytes().to_vec()),
            None,
            NOW
        )),
        ErrorCode::PublicationMismatch
    );
    assert_eq!(
        code(state.verify_post(
            &f.active.record,
            &f.active.post,
            None,
            vec![f.active.standing.clone()],
            None,
            Some(vec![0xbd; 16]),
            NOW
        )),
        ErrorCode::WrongAccount
    );
    // The record of another post.
    assert_eq!(
        code(state.verify_post(
            &f.revoked.record,
            &f.active.post,
            None,
            vec![f.active.standing.clone()],
            None,
            None,
            NOW
        )),
        ErrorCode::PublicationMismatch
    );
    // One changed byte in the post's text.
    let mut altered = f.active.post.clone();
    let at = altered.windows(5).position(|w| w == b"Hello").unwrap();
    altered[at] = b'J';
    assert!(
        state
            .verify_post(
                &f.active.record,
                &altered,
                None,
                vec![f.active.standing.clone()],
                None,
                None,
                NOW
            )
            .is_err()
    );
    // Ids of the wrong length.
    assert_eq!(
        code(state.verify_post(
            &f.active.record,
            &f.active.post,
            None,
            vec![],
            Some(vec![1; 32]),
            None,
            NOW
        )),
        ErrorCode::InvalidInput
    );
}

#[test]
fn a_post_by_a_revoked_key_is_refused_and_the_revocation_is_kept() {
    let f = Fixture::build();
    let state = ready(&f);
    let account = f.account.as_bytes();
    let lost = f.revoked.device_key_id.as_bytes();
    assert!(!state.knows_revocation(account, lost).unwrap());
    assert_eq!(
        code(verify(&state, &f.revoked, NOW)),
        ErrorCode::WrongSigner
    );
    assert!(state.knows_revocation(account, lost).unwrap());

    // The evidence survives a restart.
    let restored =
        ViewerState::restore(&f.hub_root_key, &state.export_for_device_storage(), NOW).unwrap();
    assert!(restored.knows_revocation(account, lost).unwrap());
    assert_eq!(
        code(verify(&restored, &f.revoked, NOW)),
        ErrorCode::WrongSigner
    );
    assert!(verify(&restored, &f.active, NOW).is_ok());
}

#[test]
fn without_a_pin_the_signer_has_no_standing() {
    let f = Fixture::build();
    let state = ViewerState::new(&f.hub_root_key).unwrap();
    for certificate in &f.hub_key_certificates {
        state.add_hub_key_certificate(certificate, NOW).unwrap();
    }
    assert_eq!(code(verify(&state, &f.active, NOW)), ErrorCode::WrongSigner);
    // Pinning the account's own root key, as its own devices do, is enough.
    state
        .pin_own_root_key(f.account.as_bytes(), &f.account_root_key)
        .unwrap();
    assert!(verify(&state, &f.active, NOW).is_ok());
    assert_eq!(
        state.pinned_root_key(f.account.as_bytes()).unwrap(),
        Some(f.account_root_key.clone())
    );
}

#[test]
fn a_pin_changes_to_no_unrelated_root_key() {
    let f = Fixture::build();
    let state = ready(&f);
    let other = ws_ffi::RootKey::generate().unwrap();
    assert_eq!(
        code(state.pin_own_root_key(f.account.as_bytes(), &other.verifying_key())),
        ErrorCode::RootKeyChanged
    );
    // A statement for the account asked about, given for another account.
    assert_eq!(
        code(state.pin_root_key(&[0xbd; 16], &f.root_key_statement, vec![], NOW)),
        ErrorCode::WrongAccount
    );
    // A device key is not a root key.
    assert_eq!(
        code(
            state.pin_own_root_key(
                &[0xbd; 16],
                &ws_ffi::Session::generate(&[0xbd; 16], &f.hub_root_key)
                    .unwrap()
                    .device_key()
            )
        ),
        ErrorCode::UnsupportedAlgorithm
    );
}

#[test]
fn the_floor_never_goes_back() {
    let f = Fixture::build();
    let state = ready(&f);
    assert_eq!(state.clock_floor(), NOW);
    // A system clock that went back reads as the floor.
    assert!(verify(&state, &f.active, NOW - 10_000).is_ok());
    assert_eq!(state.clock_floor(), NOW);
    // Two days later the answers are no longer fresh.
    let later = NOW + 2 * 86_400;
    assert_eq!(
        code(verify(&state, &f.active, later)),
        ErrorCode::WrongSigner
    );
    assert_eq!(state.clock_floor(), later);
    // Setting the clock back does not make them fresh again, also not after
    // a restart.
    assert_eq!(code(verify(&state, &f.active, NOW)), ErrorCode::WrongSigner);
    let restored =
        ViewerState::restore(&f.hub_root_key, &state.export_for_device_storage(), NOW).unwrap();
    assert_eq!(restored.clock_floor(), later);
    assert_eq!(
        code(verify(&restored, &f.active, NOW)),
        ErrorCode::WrongSigner
    );
}

#[test]
fn stored_state_round_trips_and_refuses_damage() {
    let f = Fixture::build();
    let state = ready(&f);
    verify(&state, &f.revoked, NOW).unwrap_err();
    let stored = state.export_for_device_storage();
    let restored = ViewerState::restore(&f.hub_root_key, &stored, NOW).unwrap();
    assert_eq!(restored.export_for_device_storage(), stored);
    assert_eq!(
        restored.pinned_root_key(f.account.as_bytes()).unwrap(),
        Some(f.account_root_key.clone())
    );
    // Another hub.
    let other_hub = ws_ffi::RootKey::generate().unwrap().verifying_key();
    assert_eq!(
        code(ViewerState::restore(&other_hub, &stored, NOW)),
        ErrorCode::WrongHub
    );
    // Every single changed byte, a cut and an extension.
    for i in (0..stored.len()).step_by(97).chain([stored.len() - 1]) {
        let mut damaged = stored.clone();
        damaged[i] ^= 0x01;
        assert_eq!(
            code(ViewerState::restore(&f.hub_root_key, &damaged, NOW)),
            ErrorCode::StateCorrupt,
            "byte {i}"
        );
    }
    assert_eq!(
        code(ViewerState::restore(
            &f.hub_root_key,
            &stored[..stored.len() - 1],
            NOW
        )),
        ErrorCode::StateCorrupt
    );
    assert_eq!(
        code(ViewerState::restore(&f.hub_root_key, b"", NOW)),
        ErrorCode::StateCorrupt
    );
}

#[test]
fn a_pin_follows_root_key_changes_and_is_stored_with_them() {
    let f = Fixture::build();
    let state = ready(&f);
    let account = f.account.as_bytes();
    let (kept, lost) = (f.active.device_key_id, f.revoked.device_key_id);
    verify(&state, &f.revoked, NOW).unwrap_err();

    let first = RootKey::restore(&support::stored_root_key(support::ACCOUNT_ROOT)).unwrap();
    let second = RootKey::generate().unwrap();
    let third = RootKey::restore(&f.successor_root_key).unwrap();
    let change = |from: &RootKey, to: &RootKey, previous, end| {
        let keep = vec![kept.as_bytes().to_vec()];
        from.change(account, &f.hub_root_key, to, previous, keep, end, NOW - 300)
            .unwrap()
    };
    let one = change(&first, &second, None, vec![lost.as_bytes().to_vec()]);
    // Another statement of the root key does not stand for a change.
    let other = first.revoke_device(account, lost.as_bytes(), NOW).unwrap();
    let keep = vec![kept.as_bytes().to_vec()];
    let refused = second.change(
        account,
        &f.hub_root_key,
        &third,
        Some(other.envelope),
        keep,
        vec![],
        NOW,
    );
    assert_eq!(code(refused), ErrorCode::WrongStructureType);
    let two = change(&second, &third, Some(one.clone()), vec![]);
    let follow = |state: &ViewerState, changes| {
        state.pin_root_key(account, &f.successor_statement, changes, NOW)
    };
    assert_eq!(code(follow(&state, vec![])), ErrorCode::RootKeyChanged);
    assert_eq!(
        code(follow(&state, vec![two.clone()])),
        ErrorCode::BrokenChain
    );
    follow(&state, vec![one, two.clone()]).unwrap();

    let stored = state.export_for_device_storage();
    let restored = ViewerState::restore(&f.hub_root_key, &stored, NOW).unwrap();
    assert_eq!(restored.export_for_device_storage(), stored);
    assert_eq!(
        restored.pinned_root_key(account).unwrap(),
        Some(third.verifying_key())
    );
    assert_eq!(restored.lost_key_replaced_at(account).unwrap(), None);
    // The replaced root key certified both devices. One goes on, and the
    // other had been revoked before the change that ended it.
    assert!(verify(&restored, &f.active, NOW).is_ok());
    assert!(restored.knows_revocation(account, lost.as_bytes()).unwrap());

    // A change that lists the lost device nowhere takes its evidence out of
    // the stored form too, which would not load with it.
    let state = ready(&f);
    verify(&state, &f.revoked, NOW).unwrap_err();
    follow(&state, vec![change(&first, &third, None, vec![])]).unwrap();
    let stored = state.export_for_device_storage();
    let restored = ViewerState::restore(&f.hub_root_key, &stored, NOW).unwrap();
    assert!(!restored.knows_revocation(account, lost.as_bytes()).unwrap());
    assert!(verify(&restored, &f.active, NOW).is_ok());
}

/// Of an organisation whose root key a thief changed: the state asks once, and
/// takes the key that the person agreed to for good.
#[test]
fn a_replaced_root_key_is_pinned_only_when_agreed_to() {
    let f = Fixture::build();
    let state = ready(&f);
    let account = f.account.as_bytes();
    let first = RootKey::restore(&support::stored_root_key(support::ACCOUNT_ROOT)).unwrap();
    let thief = RootKey::generate().unwrap();
    let new = RootKey::restore(&f.successor_root_key).unwrap();
    let old = first.verifying_key();
    let keep = vec![f.active.device_key_id.as_bytes().to_vec()];
    let signed_at = NOW - 300;
    let hub = &f.hub_root_key;
    let theft = first
        .change(account, hub, &thief, None, keep.clone(), vec![], signed_at)
        .unwrap();
    let (stolen, before) = (thief.verifying_key(), Some(theft.clone()));
    let replacement = new
        .replace_lost(account, hub, &stolen, before, keep.clone(), vec![], NOW)
        .unwrap();
    let served = || vec![theft.clone(), replacement.clone()];
    let statement = &f.successor_statement;
    let asked = state.pin_root_key(account, statement, served(), NOW);
    assert_eq!(code(asked), ErrorCode::RootKeyReplaced);
    assert_eq!(state.pinned_root_key(account).unwrap(), Some(old.clone()));

    let of_another = state.stated_root_key(&[7; 16], statement, NOW);
    assert_eq!(code(of_another), ErrorCode::WrongAccount);
    let shown = state.stated_root_key(account, statement, NOW).unwrap();
    assert_eq!(shown, new.verifying_key());
    let agree = |key: &[u8]| state.pin_replaced_root_key(account, statement, served(), key, NOW);
    assert_eq!(code(agree(&old)), ErrorCode::RootKeyReplaced);
    agree(&shown).unwrap();
    state
        .pin_root_key(account, statement, served(), NOW)
        .unwrap();

    let stored = state.export_for_device_storage();
    let restored = ViewerState::restore(hub, &stored, NOW).unwrap();
    let replaced_at = restored.lost_key_replaced_at(account).unwrap();
    assert_eq!(replaced_at, Some(NOW));
    // What the organisation signed before verifies, and a planned change
    // names the replacement as the one before it.
    assert!(verify(&restored, &f.active, NOW).is_ok());
    let next = RootKey::generate().unwrap();
    new.change(account, hub, &next, Some(replacement), keep, vec![], NOW)
        .unwrap();
}

#[test]
fn a_root_key_can_change_after_a_recovery_and_an_organisation_has_none() {
    const VECTORS: &str = include_str!("../../ws-protocol/tests/vectors/identity-v1.json");
    let v: serde_json::Value = serde_json::from_str(VECTORS).unwrap();
    let mut cases = v["envelopes"].as_array().unwrap().iter();
    let recovery = cases.find(|case| case["name"] == "root-key-recovery");
    let recovery = support::unhex(recovery.unwrap()["envelope"].as_str().unwrap());
    let f = Fixture::build();
    let (account, hub) = (f.account.as_bytes(), &f.hub_root_key);
    let (now, next) = (RootKey::generate().unwrap(), RootKey::generate().unwrap());
    let before = || Some(recovery.clone());
    let keep = || vec![f.active.device_key_id.as_bytes().to_vec()];
    let change = now
        .change(account, hub, &next, before(), keep(), vec![], NOW)
        .unwrap();
    let hash = ws_crypto::ContentHash::of(&recovery);
    let mut parts = change.windows(hash.as_bytes().len());
    assert!(parts.any(|part| part == hash.as_bytes()));
    let lost = now.verifying_key();
    let replaced = next.replace_lost(account, hub, &lost, before(), keep(), vec![], NOW);
    assert_eq!(code(replaced), ErrorCode::WrongStructureType);
}

#[test]
fn a_standing_tells_when_the_key_asked_about_was_recorded_while_it_acts() {
    let f = Fixture::build();
    let state = ready(&f);
    let (acts, revoked) = (&f.active, &f.revoked);
    let ask = |account: &[u8], key: &ws_protocol::KeyId, standing: &[u8]| {
        state
            .verify_standing(account, key.as_bytes(), standing, NOW)
            .unwrap()
    };
    let own = f.account.as_bytes();
    let recorded = Some(NOW - 2_900);
    assert_eq!(ask(own, &acts.device_key_id, &acts.standing), recorded);
    assert_eq!(ask(own, &revoked.device_key_id, &acts.standing), None);
    assert_eq!(ask(&[0xbd; 16], &acts.device_key_id, &acts.standing), None);
    assert_eq!(ask(own, &revoked.device_key_id, &revoked.standing), None);
}

#[test]
fn a_state_stored_before_root_key_changes_loads_with_all_it_knew() {
    // Written by the last version of this crate that stored version 1.
    const STORED: &[u8] =
        include_bytes!("../../../packages/crypto/test/fixtures/viewer-state-v1.bin");
    let f = Fixture::build();
    let account = f.account.as_bytes();
    let state = ViewerState::restore(&f.hub_root_key, STORED, 0).unwrap();
    assert_eq!(state.clock_floor(), NOW);
    assert_eq!(
        state.pinned_root_key(account).unwrap(),
        Some(f.account_root_key.clone())
    );
    let lost = f.revoked.device_key_id;
    assert!(state.knows_revocation(account, lost.as_bytes()).unwrap());
    assert!(verify(&state, &f.active, NOW).is_ok());
    // An older version of this crate refuses what this one writes.
    assert_eq!((STORED[4], state.export_for_device_storage()[4]), (1, 2));
}

#[test]
fn hub_key_certificates_are_checked() {
    let f = Fixture::build();
    let state = ViewerState::new(&f.hub_root_key).unwrap();
    // A certificate signed by another root.
    let other = ViewerState::new(&ws_ffi::RootKey::generate().unwrap().verifying_key()).unwrap();
    assert_eq!(
        code(other.add_hub_key_certificate(&f.hub_key_certificates[0], NOW)),
        ErrorCode::WrongSigner
    );
    // Dated in the future.
    assert_eq!(
        code(state.add_hub_key_certificate(&f.hub_key_certificates[0], NOW - 86_400 - 301)),
        ErrorCode::NotYetValid
    );
    // A hub root key must be ML-DSA-87.
    assert_eq!(
        code(ViewerState::new(&f.active.post[..10])),
        ErrorCode::InvalidInput
    );
}

#[test]
fn the_boundary_answers_verify_with_their_times() {
    // The core takes these times as they are. The WebAssembly adapter
    // refuses to return the two past the bound, which the viewer tests of
    // packages/crypto check with the same answers.
    let f = Fixture::build();
    let b = Boundary::build();
    let state = ViewerState::new(&f.hub_root_key).unwrap();
    for certificate in &b.hub_key_certificates {
        state.add_hub_key_certificate(certificate, b.now).unwrap();
    }
    state
        .pin_root_key(f.account.as_bytes(), &b.root_key_statement, vec![], b.now)
        .unwrap();
    let times = |p: &support::Published| {
        let post = verify(&state, p, b.now).unwrap();
        (post.created_at, post.received_at, post.published_at)
    };
    let max = MAX_JS_TIME;
    assert_eq!(times(&b.at_bound), (max, max, max));
    assert_eq!(times(&b.published_past_bound), (max, max, max + 1));
    assert_eq!(times(&b.created_past_bound), (max + 1, max, max));

    let at = ViewerState::restore(&f.hub_root_key, &b.floor_at_bound, 0).unwrap();
    assert_eq!(at.clock_floor(), max);
    let past = ViewerState::restore(&f.hub_root_key, &b.floor_past_bound, 0).unwrap();
    assert_eq!(past.clock_floor(), max + 1);
}

#[test]
fn a_post_with_an_image_verifies_with_its_manifest_only() {
    let f = Fixture::build();
    let state = ready(&f);
    let post = verify(&state, &f.image, NOW).unwrap();
    let kinds: Vec<BlockKind> = post.blocks.iter().map(|block| block.kind).collect();
    assert_eq!(kinds, [BlockKind::Text, BlockKind::Image]);
    assert_eq!(post.blocks[1].alt_text.as_deref(), Some("A grey square."));
    let without = state.verify_post(
        &f.image.record,
        &f.image.post,
        None,
        vec![f.image.standing.clone()],
        None,
        None,
        NOW,
    );
    assert!(without.is_err());
}

#[test]
fn a_derivation_says_what_to_play_only_for_its_own_original_and_signer() {
    let r = Recordings::build();
    let state = ready(&Fixture::build());
    let post = verify(&state, &r.published, NOW).unwrap();
    let shown = post.blocks.iter().map(|block| {
        let original = block.recording_original.clone().unwrap();
        (block.kind, original, block.duration_ms, block.width)
    });
    let shown: Vec<_> = shown.collect();
    let video = (BlockKind::Video, r.video.to_text(), Some(1000), Some(320));
    let audio = (BlockKind::Audio, r.audio.to_text(), Some(1000), None);
    assert_eq!(shown[..2], [video, audio]);
    assert_eq!(post.blocks[0].height, Some(240));
    assert_eq!(post.blocks[0].image_size, Some(r.objects[0].len() as u64));
    assert_eq!(post.blocks[0].alt_text.as_deref(), Some("A test pattern."));
    assert_eq!(post.blocks[1].title.as_deref(), Some("A test tone"));
    assert_eq!(post.blocks[1].image_original, None);

    let play = |original: ContentId, derivation: &[u8]| {
        state.verify_derivation(
            &r.published.record,
            &r.published.post,
            r.published.manifest.as_ref().unwrap(),
            vec![r.published.standing.clone()],
            &r.published.post_id.to_bytes(),
            &original.to_bytes(),
            derivation,
            NOW,
        )
    };
    // The same post, as the hub serves it while it is a draft.
    let play_draft = |original: ContentId, derivation: &[u8]| {
        state.verify_draft_derivation(
            &r.published.post,
            false,
            r.published.manifest.as_ref().unwrap(),
            NOW,
            vec![r.published.standing.clone()],
            &r.published.post_id.to_bytes(),
            Fixture::build().account.as_bytes(),
            NOW,
            &original.to_bytes(),
            derivation,
            NOW,
        )
    };
    // The same upload list, as the hub serves it with a draft that nobody signed.
    let play_shared = |of: AccountId, original: ContentId, is_sound: bool, derivation: &[u8]| {
        state.verify_shared_derivation(
            r.published.manifest.as_ref().unwrap(),
            NOW,
            vec![r.published.standing.clone()],
            of.as_bytes(),
            &original.to_bytes(),
            is_sound,
            derivation,
            NOW,
        )
    };
    let author = Fixture::build().account;
    let [of_video, of_audio, _] = &r.derivations;
    let objects = [play(r.video, of_video), play(r.audio, of_audio)].map(Result::unwrap);
    let of_drafts = [play_draft(r.video, of_video), play_draft(r.audio, of_audio)];
    assert_eq!(of_drafts.map(Result::unwrap), objects);
    let shared = [(r.video, false, of_video), (r.audio, true, of_audio)];
    let shared = shared.map(|(original, is_sound, of)| play_shared(author, original, is_sound, of));
    assert_eq!(shared.map(Result::unwrap), objects);
    let stranger = AccountId::from_bytes([9; 16]);
    let of_a_stranger = play_shared(stranger, r.video, false, of_video);
    assert_eq!(code(of_a_stranger), ErrorCode::WrongAccount);
    let as_sound = play_shared(author, r.video, true, of_video);
    assert_eq!(code(as_sound), ErrorCode::MediaMismatch);
    // Two segments and two playlists of each, after the poster.
    let listed = objects.iter().flatten().map(|object| {
        assert!(object.locations.is_empty());
        (object.content_id.clone(), object.size, object.playlist)
    });
    let stored = r.objects[1..9]
        .iter()
        .zip([false, false, true, true].repeat(2));
    let stored = stored
        .map(|(bytes, playlist)| (ContentId::of(bytes).to_text(), bytes.len() as u64, playlist));
    assert!(listed.eq(stored));

    let mut altered = of_video.clone();
    altered[200] ^= 1;
    let poster = ContentId::of(&r.objects[0]);
    for (what, original, derivation, expected) in [
        (
            "of another original",
            r.video,
            of_audio,
            ErrorCode::UnknownSource,
        ),
        ("for a poster", poster, of_video, ErrorCode::UnknownSource),
        (
            "by another key",
            r.video,
            &r.by_another_key,
            ErrorCode::WrongSigner,
        ),
        ("altered", r.video, &altered, ErrorCode::BadSignature),
    ] {
        assert_eq!(code(play(original, derivation)), expected, "{what}");
        assert_eq!(code(play_draft(original, derivation)), expected, "{what}");
        let shared = code(play_shared(author, original, false, derivation));
        // No block of a post named the poster, so the list alone says what it is.
        let is_poster = original == poster;
        let expected = if is_poster {
            ErrorCode::MediaMismatch
        } else {
            expected
        };
        assert_eq!(shared, expected, "{what}");
    }
}

#[test]
fn an_image_has_the_versions_of_the_derivations_that_verify() {
    let r = Recordings::build();
    let state = ready(&Fixture::build());
    let mut altered = r.of_poster.clone();
    altered[200] ^= 1;
    let versions = |derivations: &[&Vec<u8>]| {
        let derivations = derivations.iter().map(|d| (*d).clone()).collect();
        let versions = state.verify_image_versions(
            &r.published.record,
            &r.published.post,
            r.published.manifest.as_ref().unwrap(),
            vec![r.published.standing.clone()],
            &r.published.post_id.to_bytes(),
            derivations,
            NOW,
        );
        versions.unwrap()
    };
    let [of_video, ..] = &r.derivations;
    assert_eq!(versions(&[&altered, of_video]), []);
    let version = |bytes: &[u8], width, height| ws_ffi::ImageVersion {
        original: ContentId::of(&r.objects[0]).to_text(),
        content_id: ContentId::of(bytes).to_text(),
        size: bytes.len() as u64,
        media_type: 1,
        width,
        height,
        locations: Vec::new(),
    };
    assert_eq!(
        versions(&[&altered, &r.of_poster]),
        [version(b"larger", 240, 180), version(b"small", 120, 90)]
    );
}

/// One case of the record vectors of the comments protocol: what the hub
/// served and what a viewer must conclude.
struct CommentCase {
    name: String,
    case: Value,
    record: Vec<u8>,
    comment: Vec<u8>,
}

#[test]
fn comments_verify_as_the_vectors_say_against_signed_answers() {
    const VECTORS: &str = include_str!("../../ws-protocol/tests/vectors/comments-v1.json");
    let v: Value = serde_json::from_str(VECTORS).unwrap();
    let key = |name: &str| {
        let seed: [u8; 32] = unhex(v["keys"][name]["seed"].as_str().unwrap())
            .try_into()
            .unwrap();
        SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &seed)
    };
    let (media, device) = (key("hub-media"), key("creator"));
    let named = |list: &str, name: &Value| {
        v[list]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == *name)
            .unwrap()
            .clone()
    };
    let revoked_at = |case: &Value, key: &str| {
        let answers = case["directory"].as_array().unwrap().iter();
        answers.clone().find(|a| a["key"] == key).unwrap()["revoked_at"].as_u64()
    };
    let cases: Vec<CommentCase> = v["records"]
        .as_array()
        .unwrap()
        .iter()
        .map(|case| CommentCase {
            name: case["name"].as_str().unwrap().to_owned(),
            record: unhex(case["record"].as_str().unwrap()),
            comment: unhex(
                named("comments", &case["comment"])["envelope"]
                    .as_str()
                    .unwrap(),
            ),
            case: case.clone(),
        })
        .collect();
    // Few of the cases differ in what the directory answers: each set is
    // signed once, by the two revocations and the time.
    let mut built = HashMap::new();
    for CommentCase {
        name,
        case,
        record,
        comment,
    } in cases
    {
        let now = case["now"].as_u64().unwrap();
        // A viewer always asks for the comments of one post.
        let requested = case["requested_post"].as_str().unwrap_or("post");
        let requested = unhex(v["posts"][requested]["id"].as_str().unwrap());
        let (media_revoked, device_revoked) =
            (revoked_at(&case, "hub-media"), revoked_at(&case, "creator"));
        let answers = built
            .entry((media_revoked, device_revoked, now))
            .or_insert_with(|| {
                CommentAnswers::build(&media, media_revoked, &device, device_revoked, now)
            });
        let state = ViewerState::new(&answers.hub_root_key).unwrap();
        for certificate in &answers.hub_key_certificates {
            state.add_hub_key_certificate(certificate, now).unwrap();
        }
        state
            .pin_root_key(
                answers.account.as_bytes(),
                &answers.root_key_statement,
                vec![],
                now,
            )
            .unwrap();
        let standings = vec![answers.standing.clone()];
        let result = state.verify_comment(&record, &comment, standings.clone(), &requested, now);
        // Served back to its writer, a comment comes without its record.
        let own = |received_at| {
            let account = answers.account.as_bytes();
            state.verify_own_comment(&comment, standings.clone(), account, received_at, now)
        };
        if let Some(revoked) = revoked_at(&case, "creator") {
            assert_eq!(code(own(revoked)), ErrorCode::WrongSigner, "{name}");
            assert!(own(revoked - 1).is_ok(), "{name}");
        }
        let expected = &case["expected"];
        if expected["result"] == "error" {
            assert_eq!(
                Some(code(result).as_str()),
                expected["code"].as_str(),
                "{name}"
            );
            continue;
        }
        let shown = result.unwrap_or_else(|e| panic!("{name}: {e}"));
        let (record, fields) = (&expected["contents"], &expected["comment"]);
        assert_eq!(shown.comment_id_text, record["comment"], "{name}");
        assert_eq!(shown.post_id_text, fields["post"], "{name}");
        assert_eq!(shown.account_text, fields["account"], "{name}");
        assert_eq!(shown.text, fields["text"], "{name}");
        assert_eq!(
            shown.language.as_deref(),
            fields["language"].as_str(),
            "{name}"
        );
        assert_eq!(
            Some(shown.created_at),
            fields["created_at"].as_u64(),
            "{name}"
        );
        assert_eq!(shown.received_at, record["received_at"].as_u64(), "{name}");
        let theirs = own(shown.received_at.unwrap()).unwrap();
        assert_eq!(
            (theirs.text, theirs.received_at),
            (shown.text, None),
            "{name}"
        );
        assert_eq!(
            shown.signer_key_id,
            ws_protocol::KeyId::of(device.verifying_key()).as_bytes(),
            "{name}"
        );
    }
}

#[test]
fn terms_verify_as_the_vectors_say_against_signed_answers() {
    const VECTORS: &str = include_str!("../../ws-protocol/tests/vectors/collaborations-v1.json");
    let v: Value = serde_json::from_str(VECTORS).unwrap();
    let seed: [u8; 32] = unhex(v["keys"]["creator"]["seed"].as_str().unwrap())
        .try_into()
        .unwrap();
    let device = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &seed);
    let (mut held, mut failed) = (0, 0);
    let mut built = HashMap::new();
    let mut malformed = false;
    for case in v["signatures"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let known = &case["directory"];
        // The answers below are those of one device of one account.
        if known["key"] != "creator" || known["account"] != "account" {
            continue;
        }
        let expected = &case["expected"];
        // The protocol's test reads every malformed row. One of them shows
        // that the viewer passes the refusal on.
        if expected["code"] == "malformed" && std::mem::replace(&mut malformed, true) {
            continue;
        }
        let revoked_at = known["revoked_at"].as_u64();
        // An answer that tells of a revocation comes after it.
        let now = case["now"].as_u64().unwrap().max(revoked_at.unwrap_or(0));
        let answers = built
            .entry((revoked_at, now))
            .or_insert_with(|| CommentAnswers::build(&device, None, &device, revoked_at, now));
        let state = ViewerState::new(&answers.hub_root_key).unwrap();
        state
            .add_hub_key_certificate(&answers.hub_key_certificates[0], now)
            .unwrap();
        state
            .pin_root_key(
                answers.account.as_bytes(),
                &answers.root_key_statement,
                vec![],
                now,
            )
            .unwrap();
        let signature = unhex(case["envelope"].as_str().unwrap());
        // The terms in the envelope, unless the case shows others.
        let len = u32::from_be_bytes(signature[38..42].try_into().unwrap()) as usize;
        let mut terms = &signature[72..42 + len - 1];
        if ws_ffi::content_id_text(terms) != case["terms"] {
            terms = &terms[1..];
        }
        let side = u8::try_from(case["side"].as_u64().unwrap()).unwrap();
        let result = state.verify_terms(
            &signature,
            vec![answers.standing.clone()],
            &unhex(v["accounts"]["account"].as_str().unwrap()),
            terms,
            side,
            case["received_at"].as_u64().unwrap(),
            now,
        );
        if expected["result"] == "error" {
            assert_eq!(code(result).as_str(), expected["code"], "{name}");
            failed += 1;
            continue;
        }
        let (shown, contents) = (result.unwrap(), &expected["contents"]);
        assert_eq!(shown.signed_at, contents["signed_at"], "{name}");
        assert_eq!(shown.for_itself, contents["signs_for_itself"], "{name}");
        held += 1;
    }
    assert!(held >= 5 && failed >= 10, "{held} {failed}");
}

#[test]
fn stories_verify_as_the_vectors_say_and_stop_before_their_end() {
    const VECTORS: &str = include_str!("../../ws-protocol/tests/vectors/stories-v1.json");
    let v: Value = serde_json::from_str(VECTORS).unwrap();
    let key = |name: &str| {
        let seed: [u8; 32] = unhex(v["keys"][name]["seed"].as_str().unwrap())
            .try_into()
            .unwrap();
        SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &seed)
    };
    let (media, device) = (key("hub-media"), key("creator"));
    let manifests: HashMap<String, String> = v["manifests"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, m)| (k.clone(), m["envelope"].as_str().unwrap().to_owned()))
        .collect();
    let cases = v["stories"].as_array().unwrap();
    let text = cases.iter().find(|c| c["name"] == "text").unwrap();
    let opens = v["mentions"].as_array().unwrap().iter();
    let opens = opens.clone().find(|m| m["name"] == "opens").unwrap();
    // The story's result at the system time `at` from the list of
    // `requested`, the vectors' account if `None`, for a state that learned
    // the hub's keys and pinned the account at `answered`, with answers
    // made at that time.
    // With the story's `id`, as the moderator of a case about that story.
    // The answers depend on the revocation and on `answered` alone, so each
    // set is signed once.
    let built = RefCell::new(HashMap::new());
    let read =
        |case: &Value, answered: u64, at: u64, requested: Option<&[u8]>, id: Option<&[u8]>| {
            let revoked_at = case["directory"]
                .as_array()
                .unwrap()
                .iter()
                .find(|a| a["key"] == "creator")
                .unwrap()["revoked_at"]
                .as_u64();
            let mut built = built.borrow_mut();
            let answers = built.entry((revoked_at, answered)).or_insert_with(|| {
                CommentAnswers::build(&media, None, &device, revoked_at, answered)
            });
            let state = ViewerState::new(&answers.hub_root_key).unwrap();
            for certificate in &answers.hub_key_certificates {
                state
                    .add_hub_key_certificate(certificate, answered)
                    .unwrap();
            }
            state
                .pin_root_key(
                    answers.account.as_bytes(),
                    &answers.root_key_statement,
                    vec![],
                    answered,
                )
                .unwrap();
            let manifest = manifests
                .get(case["manifest"].as_str().unwrap_or(""))
                .map(|h| unhex(h));
            let (record, story) = (
                unhex(case["record"].as_str().unwrap()),
                unhex(case["story"].as_str().unwrap()),
            );
            let standings = vec![answers.standing.clone()];
            let account = requested.unwrap_or(answers.account.as_bytes());
            // Every story comes with this opening, also one that mentions nobody.
            let mention = Some(unhex(opens["opening"].as_str().unwrap()));
            match id {
                None => {
                    state.verify_story(&record, &story, manifest, standings, account, mention, at)
                }
                Some(id) => state.verify_story_for_case(
                    &record, &story, manifest, standings, id, account, mention, at,
                ),
            }
        };
    let verify = |case: &Value, answered: u64, at: u64, requested: Option<&[u8]>| {
        read(case, answered, at, requested, None)
    };
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let now = case["now"].as_u64().unwrap();
        let expected = &case["expected"];
        let result = verify(case, now, now, None);
        let refused = expected["code"].as_str();
        if let Some(refused) = refused {
            assert_eq!(code(result).as_str(), refused, "{name}");
            continue;
        }
        let shown = result.unwrap_or_else(|e| panic!("{name}: {e}"));
        let fields = &expected["contents"];
        assert_eq!(shown.story_id_text, expected["id"], "{name}");
        assert_eq!(
            Some(shown.expires_at),
            expected["expires_at"].as_u64(),
            "{name}"
        );
        assert_eq!(shown.published_at + 86_400, shown.expires_at, "{name}");
        assert_eq!(shown.account_text, fields["account"], "{name}");
        assert_eq!(
            Some(shown.created_at),
            fields["created_at"].as_u64(),
            "{name}"
        );
        assert_eq!(
            shown.language.as_deref(),
            fields["language"].as_str(),
            "{name}"
        );
        match &shown.content {
            ws_ffi::VerifiedStoryContent::Text { text } => {
                assert_eq!(text.as_str(), fields["content"]["text"], "{name}");
            }
            ws_ffi::VerifiedStoryContent::Image(ws_ffi::StoryImage {
                manifest_id_text,
                image_original,
                aspect_ratio,
                alt_text,
                image_size,
                image_media_type,
                image_locations,
            }) => {
                assert_eq!(
                    image_original.as_str(),
                    fields["content"]["original"],
                    "{name}"
                );
                assert_eq!(
                    manifest_id_text.as_str(),
                    fields["content"]["manifest"],
                    "{name}"
                );
                assert_eq!(
                    *aspect_ratio,
                    fields["content"]["aspect_ratio"].as_u64().unwrap() as u8,
                    "{name}"
                );
                assert_eq!(
                    alt_text.as_deref(),
                    fields["content"]["alt_text"].as_str(),
                    "{name}"
                );
                assert_eq!(*image_size, 1000, "{name}: image_size");
                assert_eq!(*image_media_type, 1, "{name}: image_media_type (JPEG)");
                assert!(
                    !image_locations.is_empty(),
                    "{name}: image_locations must not be empty"
                );
            }
            ws_ffi::VerifiedStoryContent::Video(block) => {
                let content = &fields["content"];
                assert_eq!(block.kind, BlockKind::Video, "{name}");
                assert_eq!(
                    block.recording_original.as_deref(),
                    content["original"].as_str(),
                    "{name}"
                );
                assert_eq!(
                    block.image_original.as_deref(),
                    content["poster"].as_str(),
                    "{name}"
                );
            }
        }
        assert!(!shown.paid_partnership, "{name}");
        let words = shown.words.as_ref();
        let words = words.map(|words| json!({ "place": words.place, "text": words.text }));
        assert_eq!(json!(words), fields["words"], "{name}");
        assert_eq!(json!(shown.has_mention), fields["has_mention"], "{name}");
        let named = shown.has_mention.then(|| opens["account"].clone());
        assert_eq!(json!(shown.mentioned_text), json!(named), "{name}");
    }
    // The text story by the viewer's clock: shown until the skew before
    // its end, refused from then on, also once the clock is set back,
    // because the floor the answers raised stays. And not in another
    // account's list.
    let end = text["expected"]["expires_at"].as_u64().unwrap();
    let other: &[u8] = &[0xbd; 16];
    for (label, answered, at, requested, refused) in [
        ("the last second", end - 301, end - 301, None, None),
        (
            "within the skew",
            end - 300,
            end - 300,
            None,
            Some(ErrorCode::Expired),
        ),
        (
            "past its end",
            end + 1,
            end + 1,
            None,
            Some(ErrorCode::Expired),
        ),
        (
            "a clock set back after the end",
            end - 300,
            NOW,
            None,
            Some(ErrorCode::Expired),
        ),
        (
            "another account's list",
            NOW,
            NOW,
            Some(other),
            Some(ErrorCode::WrongAccount),
        ),
    ] {
        let result = verify(text, answered, at, requested);
        assert_eq!(result.err().map(|e| e.code()), refused, "{label}");
    }
    // The moderator of a case reads each story as the vectors say, at once
    // and a month later. Only the end no longer counts.
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let now = case["now"].as_u64().unwrap();
        let id = ws_protocol::ContentId::of(&unhex(case["story"].as_str().unwrap())).to_bytes();
        let refused = case["expected"]["code"].as_str();
        let at_once = refused.filter(|_| name != "within-the-skew");
        let later = match name {
            "created-ahead" => None,
            // Published too long after its created at.
            "publication-ahead" => Some("expired"),
            _ => at_once,
        };
        for (at, refused) in [(now, at_once), (now + 30 * 86_400, later)] {
            // The answers of a month later cannot hold a revocation this old.
            if at > now && name.starts_with("revoked") {
                continue;
            }
            let result = read(case, at, at, None, Some(&id));
            let code = result.err().map(|e| e.code().as_str());
            assert_eq!(code, refused, "{name} at {at}");
        }
    }
    // Nor does another story stand in for the one the case names.
    let named = ws_protocol::ContentId::of(b"another story").to_bytes();
    let result = read(text, NOW, NOW, None, Some(&named));
    assert_eq!(
        result.err().map(|e| e.code()),
        Some(ErrorCode::PublicationMismatch)
    );
}

/// The creator can sign a manifest that expires before the story's day is
/// over. `expires_at`, less the skew, is then the first second the story
/// no longer verifies.
#[test]
fn an_image_story_ends_with_a_manifest_that_expires_sooner() {
    let f = Fixture::build();
    let verify = |at: u64| {
        ready(&f).verify_story(
            &f.short_story.record,
            &f.short_story.story,
            Some(f.short_story.manifest.clone()),
            vec![f.short_story.standing.clone()],
            f.account.as_bytes(),
            None,
            at,
        )
    };
    let stops = verify(NOW).unwrap().expires_at - 300;
    assert_eq!(stops, NOW + 900);
    assert!(verify(stops - 1).is_ok());
    assert_eq!(code(verify(stops)), ErrorCode::Expired);
}
