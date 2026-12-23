//! `OrganisationKey`: how the keys of an organisation reach the devices of
//! its members, and nobody else.

mod support;

use support::{DEVICE, Fixture, LOST_DEVICE, NOW, session};
use ws_crypto::VerifyingKey;
use ws_ffi::{ErrorCode, OrganisationKey, Session, ViewerState};
use ws_protocol::identity::{Audience, HttpRequest, RequestSignature};
use ws_protocol::{AccountId, UnixTime};

const ORGANISATION: [u8; 16] = [0x0e; 16];

fn code<T: core::fmt::Debug>(result: ws_ffi::Result<T>) -> ErrorCode {
    result.unwrap_err().code()
}

/// The state of an owner's device that pinned the root key of the fixture's
/// account.
fn viewer(f: &Fixture) -> ViewerState {
    let state = ViewerState::new(&f.hub_root_key).unwrap();
    for certificate in &f.hub_key_certificates {
        state.add_hub_key_certificate(certificate, NOW).unwrap();
    }
    state
        .pin_root_key(f.account.as_bytes(), &f.root_key_statement, vec![], NOW)
        .unwrap();
    state
}

/// Shares `key` with the device in good standing of the fixture's account.
fn share(f: &Fixture, key: &OrganisationKey, device: &Session) -> Vec<u8> {
    let receiving = device.receiving_key(NOW).unwrap();
    let account = f.account.as_bytes();
    key.share_with(&viewer(f), account, &f.active.standing, &receiving, NOW)
        .unwrap()
}

#[test]
fn a_member_s_device_opens_the_voice_key_and_acts_for_the_organisation() {
    let f = Fixture::build();
    let device = session(&f.hub_root_key, f.account, DEVICE);
    let voice = OrganisationKey::generate_voice(&ORGANISATION).unwrap();
    let share = share(&f, &voice, &device);

    let opened = device
        .open_share(&ORGANISATION, &voice.verifying_key(), &share)
        .unwrap();
    let signed = opened
        .session(&device)
        .unwrap()
        .sign_request("POST", "/posts", "", b"", NOW)
        .unwrap();
    let key = VerifyingKey::from_bytes(&voice.verifying_key()).unwrap();
    let hub = Audience::of(&VerifyingKey::from_bytes(&f.hub_root_key).unwrap());
    let signature = RequestSignature::from_header(&signed).unwrap();
    let request = HttpRequest::new("POST", "/posts", "", b"");
    signature
        .verify(
            &key,
            &AccountId::from_bytes(ORGANISATION),
            &hub,
            &request,
            UnixTime::from_secs(NOW),
        )
        .unwrap();
    assert_eq!(code(opened.root_key()), ErrorCode::WrongKeyKind);
}

#[test]
fn a_share_opens_on_no_other_device_of_the_same_person() {
    let f = Fixture::build();
    let device = session(&f.hub_root_key, f.account, DEVICE);
    let other = session(&f.hub_root_key, f.account, LOST_DEVICE);
    let voice = OrganisationKey::generate_voice(&ORGANISATION).unwrap();
    for share in [
        share(&f, &voice, &device),
        voice.share_with_self(&device).unwrap(),
    ] {
        let open = |on: &Session| on.open_share(&ORGANISATION, &voice.verifying_key(), &share);
        assert_eq!(open(&device).unwrap().key_id(), voice.key_id());
        assert_eq!(code(open(&other)), ErrorCode::BadSignature);
    }
}

#[test]
fn an_owner_s_device_keeps_the_root_key_and_certifies_with_it() {
    let f = Fixture::build();
    let device = session(&f.hub_root_key, f.account, DEVICE);
    let root = OrganisationKey::generate_root(&ORGANISATION).unwrap();
    let kept = root.share_with_self(&device).unwrap();
    let opened = device
        .open_share(&ORGANISATION, &root.verifying_key(), &kept)
        .unwrap();
    assert_eq!(code(opened.session(&device)), ErrorCode::WrongKeyKind);

    let voice = OrganisationKey::generate_voice(&ORGANISATION).unwrap();
    let certificate = opened
        .root_key()
        .unwrap()
        .certify_device(&ORGANISATION, &voice.verifying_key(), NOW)
        .unwrap();
    voice
        .session(&device)
        .unwrap()
        .create_account_body(&certificate, &root.verifying_key(), NOW)
        .unwrap();
}

#[test]
fn a_key_goes_only_to_a_device_that_the_pinned_root_key_certified() {
    let f = Fixture::build();
    let voice = OrganisationKey::generate_voice(&ORGANISATION).unwrap();
    let device = session(&f.hub_root_key, f.account, DEVICE);
    let lost = session(&f.hub_root_key, f.account, LOST_DEVICE);
    let own = device.receiving_key(NOW).unwrap();
    let account = f.account.as_bytes().as_slice();
    let share = |viewer: &ViewerState, account: &[u8], standing: &[u8], key: &[u8]| {
        voice.share_with(viewer, account, standing, key, NOW)
    };

    // Nobody pinned the root key.
    let unpinned = ViewerState::new(&f.hub_root_key).unwrap();
    for certificate in &f.hub_key_certificates {
        unpinned.add_hub_key_certificate(certificate, NOW).unwrap();
    }
    assert!(share(&unpinned, account, &f.active.standing, &own).is_err());
    // A device of somebody else says that it belongs to the person confirmed.
    let viewer = viewer(&f);
    let posing = session(&f.hub_root_key, AccountId::from_bytes([0xbd; 16]), DEVICE);
    let posing = posing.receiving_key(NOW).unwrap();
    assert_eq!(
        code(share(&viewer, &[0xbd; 16], &f.active.standing, &posing)),
        ErrorCode::WrongAccount
    );
    // The receiving key is another device's.
    let other = lost.receiving_key(NOW).unwrap();
    assert!(share(&viewer, account, &f.active.standing, &other).is_err());
    // The device was revoked.
    assert_eq!(
        code(share(&viewer, account, &f.revoked.standing, &other)),
        ErrorCode::WrongSigner
    );
}
