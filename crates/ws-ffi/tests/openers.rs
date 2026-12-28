//! `Opener` and the lists of openers: signing in with a passkey, and what a
//! device signs when the person changes something.

mod support;

use serde_json::Value;
use support::{ACCOUNT_ROOT, DEVICE, Fixture, LOST_DEVICE, NOW, session, stored_root_key, unhex};
use ws_ffi::{ErrorCode, Opener, OpenerEntry, OpenerList, RootKey, ViewerState};

const VECTORS: &str = include_str!("../../ws-protocol/tests/vectors/identity-openers-v1.json");

fn code<T: core::fmt::Debug>(result: ws_ffi::Result<T>) -> ErrorCode {
    result.unwrap_err().code()
}

fn bytes(value: &Value) -> Vec<u8> {
    unhex(value.as_str().unwrap())
}

#[test]
fn signing_in_answers_as_the_vectors_say_and_pins_nothing_on_an_error() {
    let v: Value = serde_json::from_str(VECTORS).unwrap();
    let account = bytes(&v["accounts"]["account"]);
    for case in v["sign_ins"].as_array().unwrap() {
        let name = &case["name"];
        let viewer = ViewerState::new(&bytes(&v["keys"]["hub-root"]["verifying_key"])).unwrap();
        for certificate in v["hub_key_certificates"].as_array().unwrap() {
            let certificate = bytes(certificate);
            viewer.add_hub_key_certificate(&certificate, NOW).unwrap();
        }
        let mut openers = v["openers"].as_array().unwrap().iter();
        let opener = openers.find(|o| o["name"] == case["opener"]).unwrap();
        let opener = Opener::from_secret(bytes(&opener["secret"])).unwrap();
        let changes = case["changes"].as_array().unwrap().iter().map(bytes);
        let result = viewer.sign_in(
            &opener,
            &bytes(&case["share"]),
            &bytes(&case["openers"]),
            &bytes(&case["statement"]),
            changes.collect(),
            case["now"].as_u64().unwrap(),
        );
        let pinned = viewer.pinned_root_key(&account).unwrap();
        let expected = &case["expected"];
        if expected["result"] == "error" {
            assert_eq!(code(result).as_str(), expected["code"], "{name}");
            assert_eq!(pinned, None, "{name}");
            continue;
        }
        let opened = result.unwrap_or_else(|error| panic!("{name}: {error}"));
        let secret = bytes(&expected["contents"]["root_secret"]);
        let root = RootKey::restore(&[b"wsks\x01\x01".as_slice(), &secret].concat()).unwrap();
        assert_eq!(opened.account(), account, "{name}");
        assert_eq!(opened.root_key().key_id(), root.key_id(), "{name}");
        assert_eq!(pinned, Some(root.verifying_key()), "{name}");
        let ids = opened.openers().openers();
        assert!(ids.iter().any(|one| one.id == opener.id()), "{name}");
    }
}

/// An account with a root key, and a device that pinned it.
struct Account {
    f: Fixture,
    root: RootKey,
    viewer: ViewerState,
}

impl Account {
    fn new() -> Self {
        let f = Fixture::build();
        let root = RootKey::restore(&stored_root_key(ACCOUNT_ROOT)).unwrap();
        let viewer = ViewerState::new(&f.hub_root_key).unwrap();
        for certificate in &f.hub_key_certificates {
            viewer.add_hub_key_certificate(certificate, NOW).unwrap();
        }
        viewer
            .pin_own_root_key(f.account.as_bytes(), &root.verifying_key())
            .unwrap();
        Self { f, root, viewer }
    }

    fn id(&self) -> &[u8] {
        self.f.account.as_bytes()
    }

    /// The entry of a passkey for `root`.
    fn entry(&self, opener: &Opener, root: &RootKey, name: &str) -> OpenerEntry {
        let (hub, key) = (&self.f.hub_root_key, root.verifying_key());
        opener
            .entry(self.id(), hub, &key, Some(vec![7; 16]), name, NOW)
            .unwrap()
    }

    fn none(&self) -> OpenerList {
        OpenerList::none(self.id(), &self.f.hub_root_key).unwrap()
    }

    fn read(&self, list: &[u8], newest: Option<&[u8]>) -> ws_ffi::Result<OpenerList> {
        let newest = newest.map(<[u8]>::to_vec);
        self.viewer.verify_openers(self.id(), list, newest, NOW)
    }
}

/// A root key that is no hub's of the fixture, to stand for another hub's.
fn other_root() -> RootKey {
    RootKey::restore(&stored_root_key(9)).unwrap()
}

fn opener(byte: u8) -> Opener {
    Opener::from_secret(vec![byte; 32]).unwrap()
}

#[test]
fn a_list_takes_an_opener_in_and_lets_one_go_and_its_copies_open() {
    let a = Account::new();
    let (first, second) = (opener(1), opener(2));
    let entry = a.entry(&first, &a.root, "iCloud Keychain");
    let one = a
        .root
        .sign_openers_with(&a.none(), vec![], &entry, NOW)
        .unwrap();
    let [copy] = one.shares.as_slice() else {
        panic!("{} copies", one.shares.len())
    };
    assert_eq!(copy.id, first.id());
    let open = |opener: &Opener| opener.open_share(a.id(), &a.root.verifying_key(), &copy.share);
    assert_eq!(open(&first).unwrap().key_id(), a.root.key_id());
    assert_eq!(code(open(&second)), ErrorCode::BadSignature);

    let list = a.read(&one.envelope, None).unwrap();
    let [shown] = <[_; 1]>::try_from(list.openers()).unwrap();
    assert_eq!(shown.id, first.id());
    assert_eq!(shown.credential_id, Some(vec![7; 16]));
    assert_eq!(
        (shown.name.as_str(), shown.made_on),
        ("iCloud Keychain", 20_833)
    );

    let entry = a.entry(&second, &a.root, "Bitwarden");
    let two = a
        .root
        .sign_openers_with(&list, vec![first.id()], &entry, NOW)
        .unwrap();
    // The hub has the first one's copy.
    let copies: Vec<_> = two.shares.iter().map(|copy| &copy.id).collect();
    assert_eq!(copies, [&second.id()]);
    let list = a.read(&two.envelope, Some(&one.envelope)).unwrap();
    assert_eq!(list.openers().len(), 2);

    let three = a.root.sign_openers(&list, vec![second.id()], NOW).unwrap();
    assert!(three.shares.is_empty());
    let left = a.read(&three.envelope, Some(&two.envelope)).unwrap();
    let ids: Vec<_> = left.openers().into_iter().map(|one| one.id).collect();
    assert_eq!(ids, [second.id()]);
    assert_eq!(
        code(a.read(&two.envelope, Some(&three.envelope))),
        ErrorCode::BrokenChain
    );
    let gone = a.root.sign_openers(&left, vec![first.id()], NOW);
    assert_eq!(code(gone), ErrorCode::InvalidInput);
}

#[test]
fn a_new_root_key_goes_to_the_openers_that_stay_and_to_a_new_one() {
    let a = Account::new();
    let (stays, stolen, new) = (opener(1), opener(2), opener(3));
    let mut list = a.none();
    for one in [&stays, &stolen] {
        let keep = list.openers().into_iter().map(|one| one.id).collect();
        let entry = a.entry(one, &a.root, "passkey");
        let signed = a.root.sign_openers_with(&list, keep, &entry, NOW).unwrap();
        list = a.read(&signed.envelope, None).unwrap();
    }
    let next = RootKey::restore(&a.f.successor_root_key).unwrap();
    let of_the_old_key = a.entry(&new, &a.root, "passkey");
    let keep = vec![stays.id()];
    let refused = next.sign_openers_with(&list, keep.clone(), &of_the_old_key, NOW);
    assert_eq!(code(refused), ErrorCode::OpenerMismatch);

    let entry = a.entry(&new, &next, "passkey");
    let signed = next.sign_openers_with(&list, keep, &entry, NOW).unwrap();
    assert_eq!(signed.shares.len(), 2);
    for one in [&stays, &new] {
        let copy = signed
            .shares
            .iter()
            .find(|copy| copy.id == one.id())
            .unwrap();
        let opened = one.open_share(a.id(), &next.verifying_key(), &copy.share);
        assert_eq!(opened.unwrap().key_id(), next.key_id());
    }

    // A device that pinned the new root key counts its lists from 1 again.
    let before = list.envelope().unwrap();
    let viewer = ViewerState::new(&a.f.hub_root_key).unwrap();
    viewer
        .pin_own_root_key(a.id(), &next.verifying_key())
        .unwrap();
    let read = |list: &[u8]| viewer.verify_openers(a.id(), list, Some(before.clone()), NOW);
    let ids: Vec<_> = read(&signed.envelope).unwrap().openers();
    assert_eq!(ids.len(), 2);
    assert!(ids.iter().all(|one| one.id != stolen.id()));
    assert_eq!(code(read(&before)), ErrorCode::WrongSigner);
}

#[test]
fn another_device_of_the_account_asks_for_an_opener_and_gets_it() {
    let a = Account::new();
    let device = session(&a.f.hub_root_key, a.f.account, DEVICE);
    let passkey = opener(1);
    let entry = a.entry(&passkey, &a.root, "Bitwarden");
    let verify = |request: &[u8], standing: &[u8]| {
        a.viewer
            .verify_opener_request(a.id(), standing, request, NOW)
    };

    let request = device.request_opener(&entry, NOW).unwrap();
    let asked = verify(&request, &a.f.active.standing).unwrap();
    assert_eq!(asked.info(), entry.info());
    let signed = a
        .root
        .sign_openers_with(&a.none(), vec![], &asked, NOW)
        .unwrap();
    let opened = passkey.open_share(a.id(), &a.root.verifying_key(), &signed.shares[0].share);
    assert_eq!(opened.unwrap().key_id(), a.root.key_id());

    let lost = session(&a.f.hub_root_key, a.f.account, LOST_DEVICE);
    let request = lost.request_opener(&entry, NOW).unwrap();
    for standing in [&a.f.active.standing, &a.f.revoked.standing] {
        assert_eq!(code(verify(&request, standing)), ErrorCode::WrongSigner);
    }
    // A device that knows no root key of the account has nothing to check with.
    let nothing_known = ViewerState::new(&a.f.hub_root_key).unwrap();
    let asked = nothing_known.verify_opener_request(a.id(), &[], &request, NOW);
    assert_eq!(code(asked), ErrorCode::InvalidInput);
}

#[test]
fn an_entry_goes_into_no_list_of_another_account_or_hub() {
    let a = Account::new();
    let (hub, other_hub) = (&a.f.hub_root_key, other_root().verifying_key());
    let entry = a.entry(&opener(1), &a.root, "passkey");
    for (account, hub, expected) in [
        ([1; 16].as_slice(), hub, ErrorCode::WrongAccount),
        (a.id(), &other_hub, ErrorCode::WrongAudience),
    ] {
        let list = OpenerList::none(account, hub).unwrap();
        let signed = a.root.sign_openers_with(&list, vec![], &entry, NOW);
        assert_eq!(code(signed), expected);
    }
}

#[test]
fn a_device_asks_for_no_entry_of_another_account_or_hub() {
    let a = Account::new();
    let device = session(&a.f.hub_root_key, a.f.account, DEVICE);
    let (hub, other_hub) = (&a.f.hub_root_key, other_root().verifying_key());
    for (account, hub, expected) in [
        ([1; 16].as_slice(), hub, ErrorCode::WrongAccount),
        (a.id(), &other_hub, ErrorCode::WrongAudience),
    ] {
        let key = a.root.verifying_key();
        let entry = opener(1).entry(account, hub, &key, None, "file", NOW);
        assert_eq!(code(device.request_opener(&entry.unwrap(), NOW)), expected);
    }
}

#[test]
fn a_sign_in_never_goes_back_behind_the_root_key_this_device_knows() {
    let v: Value = serde_json::from_str(VECTORS).unwrap();
    let viewer = ViewerState::new(&bytes(&v["keys"]["hub-root"]["verifying_key"])).unwrap();
    for certificate in v["hub_key_certificates"].as_array().unwrap() {
        viewer
            .add_hub_key_certificate(&bytes(certificate), NOW)
            .unwrap();
    }
    let sign_in = |name: &str| {
        let mut cases = v["sign_ins"].as_array().unwrap().iter();
        let case = cases.find(|case| case["name"] == name).unwrap();
        let mut openers = v["openers"].as_array().unwrap().iter();
        let opener = openers.find(|o| o["name"] == case["opener"]).unwrap();
        let changes = case["changes"].as_array().unwrap().iter().map(bytes);
        viewer.sign_in(
            &Opener::from_secret(bytes(&opener["secret"])).unwrap(),
            &bytes(&case["share"]),
            &bytes(&case["openers"]),
            &bytes(&case["statement"]),
            changes.collect(),
            NOW,
        )
    };
    let known = sign_in("after-a-new-root-key").unwrap().root_key();
    assert_eq!(code(sign_in("the-first-root-key")), ErrorCode::Expired);
    let account = bytes(&v["accounts"]["account"]);
    let pinned = viewer.pinned_root_key(&account).unwrap();
    assert_eq!(pinned, Some(known.verifying_key()));
}
