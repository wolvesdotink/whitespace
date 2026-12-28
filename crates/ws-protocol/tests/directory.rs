//! Behaviour of the key directory through the public API: the chain from
//! the hub root key to a verified post, the keyring after a restart, root
//! key pins, the constructors, and the rules the vectors only touch.

mod support;

use support::directory::*;
use support::{DAY, NOW};
use ws_crypto::SigningKey;
use ws_protocol::comment::{Comment, CommentRecord};
use ws_protocol::figures::FiguresRecord;
use ws_protocol::{
    AccountId, ContentId, Error, Extension, KeyId, Manifest, MediaType, ObjectEntry, ObjectRole,
    UnixTime,
    directory::{
        DirectoryState, HubKeyCertificate, HubKeyRole, HubKeyState, HubKeyring, KeyStanding,
        ProviderEntry, Revocation, RootKeyChain, RootKeyPins, RootKeyStatement, SignedKeyStanding,
        SignedRootKeyStatement,
    },
    identity::{Audience, DeviceCertificate, DeviceRevocation, SignOut, SignedDeviceCertificate},
    post::{
        AspectRatio, Block, DirectoryAnswers, ImageBlock, KeyStatus, Post, Publication, Receipts,
        SignedPost, TextBlock,
    },
};

fn t(secs: u64) -> UnixTime {
    UnixTime::from_secs(secs)
}

fn account() -> AccountId {
    AccountId::from_bytes(ACCOUNT)
}

fn hub_cert(role: HubKeyRole, key: &str, state: HubKeyState) -> Vec<u8> {
    HubKeyCertificate::new(
        role,
        dkey(key).verifying_key(),
        t(CERT_ISSUED),
        t(CERT_UNTIL),
        state,
    )
    .unwrap()
    .sign(&dkey("hub-root"))
    .unwrap()
    .as_bytes()
    .to_vec()
}

fn keyring_with(certificates: &[Vec<u8>]) -> HubKeyring {
    let mut keyring = HubKeyring::new(dkey("hub-root").verifying_key()).unwrap();
    for c in certificates {
        keyring.add(c, t(NOW)).unwrap();
    }
    keyring
}

fn base_keyring() -> HubKeyring {
    keyring_with(&[
        hub_cert(HubKeyRole::Directory, "hub-directory", HubKeyState::Active),
        hub_cert(HubKeyRole::Media, "hub-media", HubKeyState::Active),
    ])
}

fn pins() -> RootKeyPins {
    let mut pins = RootKeyPins::new();
    pins.insert(account(), dkey("root").verifying_key())
        .unwrap();
    pins
}

fn device_certificate(device: &str) -> SignedDeviceCertificate {
    DeviceCertificate::new(account(), dkey(device).verifying_key(), t(CERTIFIED_AT))
        .unwrap()
        .sign(&dkey("root"))
        .unwrap()
}

fn standing(device: &str, answered: u64, revocation: Option<(u64, Revocation)>) -> Vec<u8> {
    KeyStanding::new(
        account(),
        t(answered),
        t(CERTIFIED_AT),
        device_certificate(device),
        revocation.map(|(r, rev)| (t(r), rev)),
    )
    .unwrap()
    .sign(&dkey("hub-directory"))
    .unwrap()
    .as_bytes()
    .to_vec()
}

fn device_revocation(device: &str) -> Revocation {
    Revocation::Device(
        DeviceRevocation::new(
            account(),
            KeyId::of(dkey(device).verifying_key()),
            t(R - 10),
        )
        .sign(&dkey("root"))
        .unwrap(),
    )
}

fn sign_out(device: &str) -> Revocation {
    Revocation::SignOut(
        SignOut::new(account(), t(R - 10))
            .sign(&dkey(device))
            .unwrap(),
    )
}

/// A post by `device` with one image, its manifest and receipts at
/// `received`.
fn post(device: &SigningKey, received: u64) -> (Vec<u8>, Vec<u8>, Receipts) {
    let photo = b"pretend these are image bytes";
    let entry = ObjectEntry::new(
        ContentId::of(photo),
        photo.len() as u64,
        MediaType::Avif,
        ObjectRole::Original,
        vec![],
    )
    .unwrap();
    let created = t(received - 10);
    let manifest = Manifest::new(account(), created, vec![entry])
        .unwrap()
        .sign(device)
        .unwrap();
    let blocks = vec![
        Block::Image(
            ImageBlock::new(ContentId::of(photo), AspectRatio::Portrait4x5, "A lake").unwrap(),
        ),
        Block::Text(TextBlock::new("Morning light.").unwrap()),
    ];
    let post = Post::new(account(), created, Some(manifest.content_id()), blocks)
        .unwrap()
        .sign(device)
        .unwrap();
    let receipts = Receipts::new(t(received), Some((manifest.content_id(), t(received))));
    (
        post.as_bytes().to_vec(),
        manifest.as_bytes().to_vec(),
        receipts,
    )
}

fn state() -> DirectoryState {
    DirectoryState::new(base_keyring(), pins())
}

/// A post by `device` received at `received`, its manifest, and the
/// publication record the hub media key signed for it.
fn published(device: &str, received: u64, media: &str) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let (post_bytes, manifest_bytes, receipts) = post(&dkey(device), received);
    let record = Publication::new(ContentId::of(&post_bytes), account(), receipts, t(received))
        .unwrap()
        .sign(&dkey(media))
        .unwrap();
    (record.as_bytes().to_vec(), post_bytes, manifest_bytes)
}

fn device_id(device: &str) -> KeyId {
    KeyId::of(dkey(device).verifying_key())
}

#[test]
fn chain_from_hub_root_to_a_published_post() {
    let device = dkey("device");
    let (post_bytes, manifest_bytes, receipts) = post(&device, NOW - 100);

    // The hub checks the post against the standing it recorded itself.
    let records = DirectoryAnswers::from_hub_records().with_device_key(
        device.verifying_key(),
        account(),
        KeyStatus::Active,
    );
    let (accepted, _) = SignedPost::from_bytes(&post_bytes)
        .unwrap()
        .verify(
            &records,
            &account(),
            &receipts,
            Some(&manifest_bytes),
            t(NOW),
        )
        .unwrap();
    let record = Publication::new(accepted.id(), account(), receipts, t(NOW))
        .unwrap()
        .sign(&dkey("hub-media"))
        .unwrap();

    // A viewer verifies it with its state and the signed answer.
    let answer = standing("device", NOW - 60, None);
    let mut state = state();
    let shown = state
        .verify_published_post(
            record.as_bytes(),
            &post_bytes,
            Some(&manifest_bytes),
            [answer.as_slice()],
            None,
            Some(&account()),
            t(NOW),
        )
        .unwrap();
    assert_eq!(shown.post().contents().blocks().len(), 2);
}

#[test]
fn standing_is_resolved_at_the_time_of_post_verification() {
    // The viewer got the answer at t and verifies two days later.
    let (record, post_bytes, manifest_bytes) = published("device", NOW - 100, "hub-media");
    let answer = standing("device", NOW - 60, None);
    let mut state = state();
    let at_t = state.resolve([answer.as_slice()], t(NOW)).unwrap();
    assert_eq!(
        at_t.device_key(&device_id("device")),
        Some((account(), KeyStatus::Active))
    );
    assert_eq!(at_t.now(), t(NOW));
    // One second before the bound it still verifies.
    let result = state.verify_published_post(
        &record,
        &post_bytes,
        Some(&manifest_bytes),
        [answer.as_slice()],
        None,
        Some(&account()),
        t(NOW - 60 + FRESH - 1),
    );
    assert!(result.is_ok());
    let later = NOW + 2 * DAY;
    let result = state.verify_published_post(
        &record,
        &post_bytes,
        Some(&manifest_bytes),
        [answer.as_slice()],
        None,
        Some(&account()),
        t(later),
    );
    assert_eq!(result.map(|_| ()), Err(Error::WrongSigner));
}

/// The likes and views that the hub signed reach a side of the work through the
/// keys its device knows, for the post it asked about alone.
#[test]
fn an_upload_list_holds_a_file_of_its_account_and_kind_until_its_signer_is_revoked() {
    let entry = |bytes: &[u8], media_type| {
        let size = bytes.len() as u64;
        ObjectEntry::new(
            ContentId::of(bytes),
            size,
            media_type,
            ObjectRole::Original,
            vec![],
        )
    };
    let entries = [
        entry(b"a video", MediaType::Mp4),
        entry(b"a sound", MediaType::AudioMp4),
    ];
    let entries = entries.map(Result::unwrap).to_vec();
    let list = Manifest::new(account(), t(R - 100), entries).unwrap();
    let list = list.sign(&dkey("device")).unwrap();
    let verify = |standing: &[u8], received, of, file: &[u8], is_sound| {
        let file = (ContentId::of(file), is_sound);
        let answers = [standing];
        DirectoryState::new(base_keyring(), pins_both())
            .verify_upload_list(list.as_bytes(), t(received), answers, &of, file, t(NOW))
            .map(|verified| verified.content_id())
    };
    let active = standing("device", NOW - 60, None);
    let of_ours = |file: &[u8], is_sound| verify(&active, NOW - 100, account(), file, is_sound);
    assert_eq!(of_ours(b"a video", false), Ok(list.content_id()));
    assert_eq!(of_ours(b"a sound", true), Ok(list.content_id()));
    assert_eq!(of_ours(b"a video", true), Err(Error::MediaMismatch));
    assert_eq!(of_ours(b"another", false), Err(Error::UnknownSource));
    let theirs = verify(&active, NOW - 100, other_account(), b"a video", false);
    assert_eq!(theirs, Err(Error::WrongAccount));

    // The key was revoked at R. What the hub had before stays the account's.
    let revoked = revoked_with(R, NOW - 60);
    let at = |received| verify(&revoked, received, account(), b"a video", false);
    assert_eq!(at(R - 1), Ok(list.content_id()));
    assert_eq!(at(R + 1), Err(Error::WrongSigner));
}

#[test]
fn chain_from_hub_root_to_the_figures_of_a_post() {
    let post = ContentId::of(b"a post");
    let signed_by = |key: &str| {
        let record = FiguresRecord::new(post, account(), (12, 340), t(NOW));
        record.sign(&dkey(key)).unwrap().as_bytes().to_vec()
    };
    let mut state = state();
    let mut read = |record: &[u8], asked: &ContentId| {
        let shown = state.verify_figures(record, asked, &account(), t(NOW))?;
        let shown = shown.contents();
        Ok((shown.likes(), shown.views(), shown.taken_at()))
    };
    let record = signed_by("hub-media");
    assert_eq!(read(&record, &post), Ok((12, 340, t(NOW))));
    let other = ContentId::of(b"another post");
    assert_eq!(read(&record, &other), Err(Error::PublicationMismatch));
    let of_a_device = signed_by("device");
    assert_eq!(read(&of_a_device, &post), Err(Error::WrongSigner));
}

/// A comment by `device` on one fixed post, received at `received`,
/// and the comment record the hub media key signed for it.
fn comment_published(device: &str, received: u64) -> (Vec<u8>, Vec<u8>) {
    let post = ContentId::of(b"a post");
    let comment = Comment::new(account(), post, t(received), "Lovely light.")
        .unwrap()
        .sign(&dkey(device))
        .unwrap();
    let record = CommentRecord::new(comment.content_id(), post, account(), t(received))
        .sign(&dkey("hub-media"))
        .unwrap();
    (record.as_bytes().to_vec(), comment.as_bytes().to_vec())
}

#[test]
fn chain_from_hub_root_to_a_published_comment() {
    let post = ContentId::of(b"a post");
    let answer = standing("device", NOW - 60, Some((R, device_revocation("device"))));
    let mut state = state();
    let (record, comment) = comment_published("device", R - 1);
    let shown = state
        .verify_published_comment(&record, &comment, [answer.as_slice()], Some(&post), t(NOW))
        .unwrap();
    assert_eq!(shown.comment().contents().text(), "Lovely light.");
    // Under another post, the same bytes do not verify.
    let other = ContentId::of(b"another post");
    assert_eq!(
        state
            .verify_published_comment(&record, &comment, [answer.as_slice()], Some(&other), t(NOW))
            .map(|_| ()),
        Err(Error::PublicationMismatch)
    );
    // Received at the revocation: refused.
    let (record, comment) = comment_published("device", R);
    assert_eq!(
        state
            .verify_published_comment(&record, &comment, [answer.as_slice()], Some(&post), t(NOW))
            .map(|_| ()),
        Err(Error::WrongSigner)
    );
    // Without a fresh standing answer for the signer: refused.
    let (record, comment) = comment_published("device", NOW - 100);
    assert_eq!(
        state
            .verify_published_comment(&record, &comment, [], Some(&post), t(NOW))
            .map(|_| ()),
        Err(Error::WrongSigner)
    );
}

#[test]
fn an_answer_stops_counting_when_its_signer_is_revoked() {
    let answer = standing("device", NOW - 60, None);
    let mut state = state();
    assert!(state.verify_standing(&answer, t(NOW)).is_ok());
    state
        .keyring_mut()
        .add(
            &hub_cert(
                HubKeyRole::Directory,
                "hub-directory",
                HubKeyState::Revoked(t(NOW - 1)),
            ),
            t(NOW),
        )
        .unwrap();
    let resolved = state.resolve([answer.as_slice()], t(NOW)).unwrap();
    assert_eq!(resolved.device_key(&device_id("device")), None);
}

#[test]
fn a_restarted_verifier_keeps_a_revocation_it_authenticated() {
    let active = standing("device", NOW - 600, None);
    let revoked = standing("device", NOW - 60, Some((R, device_revocation("device"))));
    let mut state = state();
    assert_eq!(
        state
            .resolve([revoked.as_slice()], t(NOW))
            .unwrap()
            .device_key(&device_id("device")),
        Some((account(), KeyStatus::RevokedAt(t(R))))
    );
    assert!(state.knows_revocation(&account(), &device_id("device")));
    let evidence: Vec<Vec<u8>> = state.revocation_evidence().collect();
    assert_eq!(
        evidence,
        vec![evidence_record(PROOF | CANDIDATE, None, &revoked)]
    );

    // Restart: the keyring and the pins come back, and so does the
    // evidence.
    let mut restarted = DirectoryState::new(base_keyring(), pins());
    for e in &evidence {
        restarted.restore_revocation(e, t(NOW)).unwrap();
    }
    // A network attacker replays the older answer that shows the key
    // active, within the freshness bound. The stored revocation answer is
    // still fresh, so the key stays revoked at R.
    let resolved = restarted.resolve([active.as_slice()], t(NOW)).unwrap();
    assert_eq!(
        resolved.device_key(&device_id("device")),
        Some((account(), KeyStatus::RevokedAt(t(R))))
    );
    let (record, post_bytes, manifest_bytes) = published("device", R + 10, "hub-media");
    let result = restarted.verify_published_post(
        &record,
        &post_bytes,
        Some(&manifest_bytes),
        [active.as_slice()],
        None,
        None,
        t(NOW),
    );
    assert_eq!(result.map(|_| ()), Err(Error::WrongSigner));
    // Without the evidence, the replay would have worked.
    let forgetful = DirectoryState::new(base_keyring(), pins())
        .resolve([active.as_slice()], t(NOW))
        .unwrap()
        .device_key(&device_id("device"));
    assert_eq!(forgetful, Some((account(), KeyStatus::Active)));
}

#[test]
fn a_known_revocation_outlives_the_signer_of_its_answer() {
    // The revocation answer is signed by one directory key and the older
    // active answer by another. The first key then becomes unusable.
    let mut keyring = base_keyring();
    keyring
        .add(
            &hub_cert(
                HubKeyRole::Directory,
                "hub-directory-new",
                HubKeyState::Active,
            ),
            t(NOW),
        )
        .unwrap();
    let active = KeyStanding::new(
        account(),
        t(NOW - 600),
        t(CERTIFIED_AT),
        device_certificate("device"),
        None,
    )
    .unwrap()
    .sign(&dkey("hub-directory-new"))
    .unwrap();
    let revoked = standing("device", NOW - 60, Some((R, device_revocation("device"))));
    let mut state = DirectoryState::new(keyring, pins());
    state.verify_standing(&revoked, t(NOW)).unwrap();
    state
        .keyring_mut()
        .add(
            &hub_cert(
                HubKeyRole::Directory,
                "hub-directory",
                HubKeyState::Retired(t(NOW - 30)),
            ),
            t(NOW),
        )
        .unwrap();
    let resolved = state
        .resolve([active.as_bytes(), revoked.as_slice()], t(NOW))
        .unwrap();
    assert_eq!(resolved.device_key(&device_id("device")), None);
}

#[test]
fn restoring_evidence_needs_a_revocation_the_pinned_root_proves() {
    let mut state = state();
    // An answer without a revocation is no evidence.
    assert_eq!(
        state.restore_revocation(&standing("device", NOW - 60, None), t(NOW)),
        Err(Error::Malformed)
    );
    // A revocation signed by another root key proves nothing.
    let forged = Revocation::Device(
        DeviceRevocation::new(account(), device_id("device"), t(R - 10))
            .sign(&dkey("other-root"))
            .unwrap(),
    );
    assert_eq!(
        state.restore_revocation(&standing("device", NOW - 60, Some((R, forged))), t(NOW)),
        Err(Error::WrongSigner)
    );
    assert!(!state.knows_revocation(&account(), &device_id("device")));
    // A stale answer still proves the revocation, though not R.
    let old = standing("device", R, Some((R, device_revocation("device"))));
    state.restore_revocation(&old, t(NOW + 3 * DAY)).unwrap();
    assert!(state.knows_revocation(&account(), &device_id("device")));
    let fresh_active = standing("device", NOW + 3 * DAY - 60, None);
    assert_eq!(
        state
            .resolve([fresh_active.as_slice()], t(NOW + 3 * DAY))
            .unwrap()
            .device_key(&device_id("device")),
        None
    );
}

#[test]
fn a_revocation_dated_in_the_future_disables_the_key_at_once() {
    let future = HubKeyState::Revoked(t(NOW + DAY));
    let keyring = keyring_with(&[
        hub_cert(HubKeyRole::Grant, "hub-grant-retired", future),
        hub_cert(HubKeyRole::Media, "hub-media", future),
        hub_cert(HubKeyRole::Directory, "hub-directory", future),
    ]);
    for (role, key) in [
        (HubKeyRole::Grant, "hub-grant-retired"),
        (HubKeyRole::Media, "hub-media"),
        (HubKeyRole::Directory, "hub-directory"),
    ] {
        let id = KeyId::of(dkey(key).verifying_key());
        assert_eq!(
            keyring.usable(role, &id, t(NOW)).map(|_| ()),
            Err(Error::WrongSigner),
            "{key}"
        );
        assert_eq!(keyring.standing(&id).unwrap().grant_cutoffs(), None);
    }
    assert_eq!(
        SignedKeyStanding::from_bytes(&standing("device", NOW - 60, None))
            .unwrap()
            .verify(&keyring, &pins(), t(NOW))
            .map(|_| ()),
        Err(Error::WrongSigner)
    );
}

#[test]
fn a_retirement_dated_in_the_future_gives_cutoffs_after_it() {
    let keyring = keyring_with(&[hub_cert(
        HubKeyRole::Grant,
        "hub-grant-retired",
        HubKeyState::Retired(t(NOW + DAY)),
    )]);
    let id = KeyId::of(dkey("hub-grant-retired").verifying_key());
    let cutoffs = keyring
        .usable(HubKeyRole::Grant, &id, t(NOW))
        .unwrap()
        .grant_cutoffs()
        .unwrap();
    assert_eq!(
        (cutoffs.grants, cutoffs.leases, cutoffs.delist_pages),
        (t(NOW + DAY + 3900), t(NOW + DAY + 3900), t(NOW + DAY + 900))
    );
}

#[test]
fn a_keyring_needs_an_ml_dsa_87_root() {
    assert_eq!(
        HubKeyring::new(dkey("hub-directory").verifying_key()).map(|_| ()),
        Err(Error::UnsupportedAlgorithm)
    );
}

#[test]
fn a_role_conflict_leaves_the_keyring_unchanged() {
    let mut keyring = base_keyring();
    let id = KeyId::of(dkey("hub-media").verifying_key());
    let before = keyring.standing(&id).unwrap().clone();
    let conflicting = hub_cert(
        HubKeyRole::Grant,
        "hub-media",
        HubKeyState::Revoked(t(NOW - 1)),
    );
    assert_eq!(keyring.add(&conflicting, t(NOW)), Err(Error::RoleConflict));
    assert_eq!(keyring.standing(&id).unwrap(), &before);
}

fn root_statement(account: AccountId, root: &str, answered: u64) -> SignedRootKeyStatement {
    let signed = RootKeyStatement::new(
        account,
        dkey(root).verifying_key(),
        t(CERTIFIED_AT),
        t(answered),
    )
    .unwrap()
    .sign(&dkey("hub-directory"))
    .unwrap();
    SignedRootKeyStatement::from_bytes(signed.as_bytes()).unwrap()
}

/// A change can end what a device revocation of the replaced root key proves.
/// It ends nothing else, and the state is the same after a restart.
#[test]
fn a_followed_change_checks_the_evidence_again() {
    // The hub signed two revocations for new-device. The answer with the
    // sign-out is older and longer, so it is no candidate for R and has not
    // the smallest bytes. It is the proof, because no change can end it.
    let padding = [1, 3].map(|kind| Extension::new(kind, &[0; 1024]).unwrap());
    let signed_out = KeyStanding::new(
        account(),
        t(NOW - 70),
        t(CERTIFIED_AT),
        device_certificate("new-device"),
        Some((t(R), sign_out("new-device"))),
    )
    .and_then(|answer| answer.with_extensions(padding.to_vec()))
    .and_then(|answer| answer.sign(&dkey("hub-directory")))
    .unwrap();
    let revoked = |device| standing(device, NOW - 60, Some((R, device_revocation(device))));
    let evidence = [
        revoked("device"),
        revoked("other-device"),
        revoked("new-device"),
        signed_out.as_bytes().to_vec(),
    ];
    let known = |state: &DirectoryState| {
        ["device", "other-device", "new-device"]
            .map(|device| state.knows_revocation(&account(), &device_id(device)))
    };
    let mut state = state();
    for answer in &evidence {
        state.verify_standing(answer, t(NOW)).unwrap();
    }
    assert_eq!(known(&state), [true; 3]);

    let devices = [("device", 1), ("other-device", 2), ("new-device", 1)];
    let change = root_key_change(["root", "second-root"], None, CHANGED, "hub-root", &devices);
    let statement = root_statement(account(), "second-root", NOW - 60);
    state
        .pin(&account(), &statement, &[&change], t(NOW))
        .unwrap();
    assert_eq!(known(&state), [false, true, true]);
    let active = standing("device", NOW - 60, None);
    let status = |state: &mut DirectoryState| {
        let resolved = state.resolve([active.as_slice()], t(NOW)).unwrap();
        resolved.device_key(&device_id("device"))
    };
    assert_eq!(status(&mut state), Some((account(), KeyStatus::Active)));

    let stored = state.pins().chain(&account()).unwrap();
    let changes: Vec<&[u8]> = stored.changes().iter().map(|c| c.as_bytes()).collect();
    let audience = Audience::of(dkey("hub-root").verifying_key());
    let chain = RootKeyChain::verify(&account(), stored.root_key(), &changes, &audience, t(NOW));
    let mut pins = RootKeyPins::new();
    pins.insert_chain(account(), chain.unwrap()).unwrap();
    let mut restarted = DirectoryState::new(base_keyring(), pins);
    for record in state.revocation_evidence() {
        restarted.restore_revocation(&record, t(NOW)).unwrap();
    }
    assert_eq!(known(&restarted), [false, true, true]);
    assert_eq!(status(&mut restarted), Some((account(), KeyStatus::Active)));
}

#[test]
fn a_statement_for_another_account_pins_nothing() {
    let keyring = base_keyring();
    let other = AccountId::from_bytes(OTHER_ACCOUNT);
    let statement = root_statement(other, "other-root", NOW - 60);
    let mut pins = RootKeyPins::new();
    assert_eq!(
        pins.pin(&account(), &statement, &[], &keyring, t(NOW))
            .map(|_| ()),
        Err(Error::WrongAccount)
    );
    assert_eq!(pins.root_key(&account()), None);
    assert_eq!(pins.root_key(&other), None);
    // Asked for the other account, the same statement pins it.
    pins.pin(&other, &statement, &[], &keyring, t(NOW)).unwrap();
    assert_eq!(
        pins.root_key(&other),
        Some(dkey("other-root").verifying_key())
    );
}

#[test]
fn a_statement_verified_before_its_signer_was_revoked_pins_nothing() {
    let mut keyring = base_keyring();
    let statement = root_statement(account(), "root", NOW - 60);
    // The verifier checked the statement and kept it.
    assert!(statement.verify(&keyring, t(NOW)).is_ok());
    // Then it learns that the directory key was revoked.
    keyring
        .add(
            &hub_cert(
                HubKeyRole::Directory,
                "hub-directory",
                HubKeyState::Revoked(t(NOW - 30)),
            ),
            t(NOW),
        )
        .unwrap();
    let mut pins = RootKeyPins::new();
    assert_eq!(
        pins.pin(&account(), &statement, &[], &keyring, t(NOW))
            .map(|_| ()),
        Err(Error::WrongSigner)
    );
    assert_eq!(pins.root_key(&account()), None);
}

#[test]
fn pins_take_only_ml_dsa_87_root_keys() {
    let mut pins = RootKeyPins::new();
    assert_eq!(
        pins.insert(account(), dkey("device").verifying_key()),
        Err(Error::UnsupportedAlgorithm)
    );
}

#[test]
fn constructors_refuse_what_the_parser_refuses() {
    let key = dkey("hub-media");
    let new = |until: u64, state| {
        HubKeyCertificate::new(
            HubKeyRole::Media,
            key.verifying_key(),
            t(CERT_ISSUED),
            t(until),
            state,
        )
        .map(|_| ())
    };
    assert_eq!(new(CERT_ISSUED, HubKeyState::Active), Err(Error::Malformed));
    assert_eq!(
        new(CERT_UNTIL + 1, HubKeyState::Active),
        Err(Error::OverLimit)
    );
    assert_eq!(
        new(CERT_UNTIL, HubKeyState::Retired(t(0))),
        Err(Error::Malformed)
    );
    assert_eq!(
        new(CERT_UNTIL, HubKeyState::Revoked(t(0))),
        Err(Error::Malformed)
    );
    assert_eq!(
        HubKeyCertificate::new(
            HubKeyRole::Media,
            dkey("root").verifying_key(),
            t(CERT_ISSUED),
            t(CERT_UNTIL),
            HubKeyState::Active,
        )
        .map(|_| ()),
        Err(Error::UnsupportedAlgorithm)
    );

    let cert = device_certificate("device");
    assert_eq!(
        KeyStanding::new(account(), t(NOW), t(NOW + 1), cert.clone(), None).map(|_| ()),
        Err(Error::Malformed)
    );
    assert_eq!(
        KeyStanding::new(
            account(),
            t(NOW),
            t(CERTIFIED_AT),
            cert.clone(),
            Some((t(NOW + 1), device_revocation("device"))),
        )
        .map(|_| ()),
        Err(Error::Malformed)
    );
    assert_eq!(
        KeyStanding::new(
            account(),
            t(NOW),
            t(CERTIFIED_AT),
            cert,
            Some((t(CERTIFIED_AT - 1), device_revocation("device"))),
        )
        .map(|_| ()),
        Err(Error::Malformed)
    );

    assert_eq!(
        RootKeyStatement::new(account(), dkey("device").verifying_key(), t(0), t(NOW)).map(|_| ()),
        Err(Error::UnsupportedAlgorithm)
    );
    assert_eq!(
        RootKeyStatement::new(account(), dkey("root").verifying_key(), t(NOW + 1), t(NOW))
            .map(|_| ()),
        Err(Error::Malformed)
    );

    let provider = dkey("provider");
    let entry = |addresses: &[&str]| {
        ProviderEntry::new(
            provider.verifying_key(),
            t(NOW),
            addresses.iter().map(|a| a.to_string()).collect(),
        )
        .map(|_| ())
    };
    assert_eq!(entry(&["https://a.example"]), Ok(()));
    assert_eq!(entry(&[]), Err(Error::Malformed));
    assert_eq!(entry(&["https://user@a.example"]), Err(Error::Malformed));
    assert_eq!(entry(&["https://a.example#x"]), Err(Error::Malformed));
    assert_eq!(entry(&["https://"]), Err(Error::Malformed));
    assert_eq!(entry(&["https://a.example/ü"]), Err(Error::Malformed));
    assert_eq!(
        entry(&[
            "https://a",
            "https://b",
            "https://c",
            "https://d",
            "https://e"
        ]),
        Err(Error::OverLimit)
    );
    assert_eq!(
        ProviderEntry::new(
            dkey("root").verifying_key(),
            t(NOW),
            vec!["https://a".into()]
        )
        .map(|_| ()),
        Err(Error::UnsupportedAlgorithm)
    );
}

fn other_account() -> AccountId {
    AccountId::from_bytes(OTHER_ACCOUNT)
}

/// Pins for both accounts: "root" for the account, "other-root" for the
/// other account.
fn pins_both() -> RootKeyPins {
    let mut pins = pins();
    pins.insert(other_account(), dkey("other-root").verifying_key())
        .unwrap();
    pins
}

/// A key standing answer for `device` and `account`, with a certificate
/// signed by `root`, signed by the directory key `signer`.
fn standing_as(
    account: AccountId,
    root: &str,
    device: &str,
    answered: u64,
    revocation: Option<(u64, Revocation)>,
    signer: &str,
) -> Vec<u8> {
    let certificate =
        DeviceCertificate::new(account, dkey(device).verifying_key(), t(CERTIFIED_AT))
            .unwrap()
            .sign(&dkey(root))
            .unwrap();
    KeyStanding::new(
        account,
        t(answered),
        t(CERTIFIED_AT),
        certificate,
        revocation.map(|(r, rev)| (t(r), rev)),
    )
    .unwrap()
    .sign(&dkey(signer))
    .unwrap()
    .as_bytes()
    .to_vec()
}

/// A device revocation of `device` for `account`, signed by `root` at
/// `signed`.
fn revocation_by(account: AccountId, root: &str, device: &str, signed: u64) -> Revocation {
    Revocation::Device(
        DeviceRevocation::new(account, device_id(device), t(signed))
            .sign(&dkey(root))
            .unwrap(),
    )
}

/// The other account's root certifies the account's device key for the
/// other account and revokes it there. It never held the device key.
fn foreign_revocation(answered: u64) -> Vec<u8> {
    let r = R.min(answered);
    standing_as(
        other_account(),
        "other-root",
        "device",
        answered,
        Some((
            r,
            revocation_by(other_account(), "other-root", "device", r - 10),
        )),
        "hub-directory",
    )
}

fn break_signature(mut bytes: Vec<u8>) -> Vec<u8> {
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    bytes
}

#[test]
fn evidence_for_another_account_leaves_the_key_active() {
    let mut state = DirectoryState::new(base_keyring(), pins_both());
    // Restored evidence that no hub signature vouches for: the other
    // account's root proves a revocation for the other account only.
    state
        .restore_revocation(&break_signature(foreign_revocation(NOW - 60)), t(NOW))
        .unwrap();
    // A stale but genuinely signed answer proves the same, and no more.
    state
        .restore_revocation(&foreign_revocation(NOW - 2 * DAY), t(NOW))
        .unwrap();
    assert!(state.knows_revocation(&other_account(), &device_id("device")));
    assert!(!state.knows_revocation(&account(), &device_id("device")));

    let active = standing("device", NOW - 60, None);
    assert_eq!(
        state
            .resolve([active.as_slice()], t(NOW))
            .unwrap()
            .device_key(&device_id("device")),
        Some((account(), KeyStatus::Active))
    );
    let (record, post_bytes, manifest_bytes) = published("device", NOW - 100, "hub-media");
    let shown = state.verify_published_post(
        &record,
        &post_bytes,
        Some(&manifest_bytes),
        [active.as_slice()],
        None,
        Some(&account()),
        t(NOW),
    );
    assert!(shown.is_ok());
}

#[test]
fn fresh_answers_for_two_accounts_leave_the_key_out() {
    let ours = standing("device", NOW - 60, None);
    let theirs = standing_as(
        other_account(),
        "other-root",
        "device",
        NOW - 60,
        None,
        "hub-directory",
    );
    let (record, post_bytes, manifest_bytes) = published("device", NOW - 100, "hub-media");
    for order in [[&ours, &theirs], [&theirs, &ours]] {
        let mut state = DirectoryState::new(base_keyring(), pins_both());
        let standings = order.map(|b| b.as_slice());
        assert_eq!(
            state
                .resolve(standings, t(NOW))
                .unwrap()
                .device_key(&device_id("device")),
            None
        );
        // The post's signer lookup finds no standing: wrong_signer.
        let result = state.verify_published_post(
            &record,
            &post_bytes,
            Some(&manifest_bytes),
            standings,
            None,
            Some(&account()),
            t(NOW),
        );
        assert_eq!(result.map(|_| ()), Err(Error::WrongSigner));
    }
}

#[test]
fn an_unrelated_post_cannot_plant_evidence_against_another_account() {
    // A compromised directory key signs a revocation of the account's
    // device key for the other account, and attaches it to a response for
    // a post that fails verification.
    let forged = foreign_revocation(NOW - 60);
    let mut state = DirectoryState::new(base_keyring(), pins_both());
    let (record, post_bytes, _) = published("other-device", NOW - 100, "hub-media");
    let failed = state.verify_published_post(
        &record,
        &post_bytes,
        None,
        [forged.as_slice()],
        None,
        None,
        t(NOW),
    );
    assert!(failed.is_err());
    assert!(state.knows_revocation(&other_account(), &device_id("device")));
    assert!(!state.knows_revocation(&account(), &device_id("device")));

    // While the forged answer is fresh, two accounts claim the key, and
    // it is left out.
    let ours = standing("device", NOW - 30, None);
    assert_eq!(
        state
            .resolve([ours.as_slice()], t(NOW))
            .unwrap()
            .device_key(&device_id("device")),
        None
    );
    // Once it passes the freshness bound, the account's genuine standing
    // counts again.
    let later = NOW - 60 + FRESH;
    let ours = standing("device", later - 30, None);
    assert_eq!(
        state
            .resolve([ours.as_slice()], t(later))
            .unwrap()
            .device_key(&device_id("device")),
        Some((account(), KeyStatus::Active))
    );
}

/// A revocation answer with R `r`, answered at `answered`.
fn revoked_with(r: u64, answered: u64) -> Vec<u8> {
    KeyStanding::new(
        account(),
        t(answered),
        t(CERTIFIED_AT),
        device_certificate("device"),
        Some((t(r), device_revocation("device"))),
    )
    .unwrap()
    .sign(&dkey("hub-directory"))
    .unwrap()
    .as_bytes()
    .to_vec()
}

#[test]
fn a_refreshed_revocation_keeps_r_after_the_first_answer_expires() {
    let first = revoked_with(R, NOW - 60);
    let refreshed = revoked_with(R, NOW + DAY - 60);
    let mut state = state();
    state.verify_standing(&first, t(NOW)).unwrap();
    state.verify_standing(&refreshed, t(NOW + DAY)).unwrap();
    // The first answer has expired; the refreshed one still carries R.
    let later = NOW - 60 + FRESH + 10;
    assert_eq!(
        state
            .resolve([], t(later))
            .unwrap()
            .device_key(&device_id("device")),
        Some((account(), KeyStatus::RevokedAt(t(R))))
    );
}

#[test]
fn a_restored_answer_with_a_bad_signature_does_not_move_r() {
    let genuine = revoked_with(R, NOW - 60);
    let mut state = state();
    state.verify_standing(&genuine, t(NOW)).unwrap();
    // Stored evidence with a smaller R and a broken hub signature.
    let tampered = break_signature(revoked_with(R - 100, NOW - 60));
    state.restore_revocation(&tampered, t(NOW)).unwrap();
    // A different fresh answer with a later R.
    let later_r = revoked_with(R + 100, NOW - 30);
    assert_eq!(
        state
            .resolve([later_r.as_slice()], t(NOW))
            .unwrap()
            .device_key(&device_id("device")),
        Some((account(), KeyStatus::RevokedAt(t(R))))
    );
    // A receipt between the two authenticated R values is refused.
    let (record, post_bytes, manifest_bytes) = published("device", R + 50, "hub-media");
    let result = state.verify_published_post(
        &record,
        &post_bytes,
        Some(&manifest_bytes),
        [later_r.as_slice()],
        None,
        None,
        t(NOW),
    );
    assert_eq!(result.map(|_| ()), Err(Error::WrongSigner));

    // The same after a restart, whatever order the evidence comes back in.
    let mut evidence: Vec<Vec<u8>> = state.revocation_evidence().collect();
    evidence.push(tampered);
    for order in [false, true] {
        let mut restarted = DirectoryState::new(base_keyring(), pins()).with_clock_floor(t(NOW));
        let mut list = evidence.clone();
        if order {
            list.reverse();
        }
        for e in &list {
            restarted.restore_revocation(e, t(NOW)).unwrap();
        }
        assert_eq!(
            restarted
                .resolve([later_r.as_slice()], t(NOW))
                .unwrap()
                .device_key(&device_id("device")),
            Some((account(), KeyStatus::RevokedAt(t(R))))
        );
    }
}

#[test]
fn revocation_candidates_stay_bounded() {
    let mut state = state();
    // Six answers from one signer, each later and with a later R, so none
    // covers another.
    for i in 0..6 {
        let answer = revoked_with(R + 10 * i, NOW - 60 + i);
        state.verify_standing(&answer, t(NOW)).unwrap();
    }
    // The first answer is the proof and the earliest candidate; the four
    // candidates with the earliest R stay.
    assert_eq!(state.revocation_evidence().count(), 4);
    assert_eq!(
        state
            .resolve([], t(NOW))
            .unwrap()
            .device_key(&device_id("device")),
        Some((account(), KeyStatus::RevokedAt(t(R))))
    );
    // An answer from the same signer with the same R and a later answered
    // at replaces the one it covers.
    // The proof stays as it was.
    let (first, second) = (revoked_with(R, NOW - 60), revoked_with(R, NOW - 30));
    let mut state = DirectoryState::new(base_keyring(), pins());
    state.verify_standing(&first, t(NOW)).unwrap();
    state.verify_standing(&second, t(NOW)).unwrap();
    // The first answer stays as the proof only: the second covers it.
    let evidence: Vec<Vec<u8>> = state.revocation_evidence().collect();
    assert_eq!(
        evidence,
        vec![
            evidence_record(PROOF, None, &first),
            evidence_record(CANDIDATE, None, &second)
        ]
    );
}

#[test]
fn a_candidate_the_cap_dropped_keeps_a_later_r_from_counting() {
    // Five answers from one directory key, each answered 100 seconds after
    // the one before and with an R 10 seconds later: none covers another.
    let answers: Vec<Vec<u8>> = (0..5)
        .map(|i| revoked_with(R + 10 * (i + 1), NOW + 100 * i))
        .collect();
    let learned = NOW + 400;
    let mut state = state();
    for answer in &answers {
        state.verify_standing(answer, t(learned)).unwrap();
        assert_eq!(
            state
                .resolve([], t(learned))
                .unwrap()
                .device_key(&device_id("device")),
            Some((account(), KeyStatus::RevokedAt(t(R + 10))))
        );
    }
    // The cap kept the first four and dropped the fifth.
    assert_eq!(state.revocation_evidence().count(), 4);

    // The first four expire; the fifth still passes section 11.3.
    let later = NOW + 300 + FRESH;
    let fifth_until = NOW + 400 + FRESH;
    let fifth = SignedKeyStanding::from_bytes(&answers[4]).unwrap();
    assert!(fifth.verify(&base_keyring(), &pins(), t(later)).is_ok());
    // A sixth fresh answer with a later R must not count while the fifth
    // passes: the key is left out.
    let sixth = revoked_with(R + 60, later - 60);
    let resolved = |state: &mut DirectoryState, now: u64| {
        state
            .resolve([sixth.as_slice()], t(now))
            .unwrap()
            .device_key(&device_id("device"))
    };
    assert_eq!(resolved(&mut state, later), None);
    // A post the hub received between the fifth R and the sixth is
    // refused.
    let (record, post_bytes, manifest_bytes) = published("device", R + 55, "hub-media");
    let result = state.verify_published_post(
        &record,
        &post_bytes,
        Some(&manifest_bytes),
        [sixth.as_slice()],
        None,
        None,
        t(later),
    );
    assert_eq!(result.map(|_| ()), Err(Error::WrongSigner));

    // The bound survives a restart.
    let evidence: Vec<Vec<u8>> = state.revocation_evidence().collect();
    let mut restarted = DirectoryState::new(base_keyring(), pins()).with_clock_floor(t(later));
    for e in evidence.iter().rev() {
        restarted.restore_revocation(e, t(later)).unwrap();
    }
    assert_eq!(resolved(&mut restarted, later), None);

    // Once the fifth answer has expired, the sixth answer's R counts.
    for state in [&mut state, &mut restarted] {
        assert_eq!(
            resolved(state, fifth_until),
            Some((account(), KeyStatus::RevokedAt(t(R + 60))))
        );
    }
}

/// When the first certificate of `hub-directory-new` ends.
const GAP_UNTIL: u64 = NOW + 1000;
/// The first time a verifier finds that certificate ended.
const GAP: u64 = GAP_UNTIL + 300;

/// A certificate of `hub-directory-new` as a directory key.
fn new_directory_cert(issued: u64, until: u64, state: HubKeyState) -> Vec<u8> {
    HubKeyCertificate::new(
        HubKeyRole::Directory,
        dkey("hub-directory-new").verifying_key(),
        t(issued),
        t(until),
        state,
    )
    .unwrap()
    .sign(&dkey("hub-root"))
    .unwrap()
    .as_bytes()
    .to_vec()
}

/// The base keyring with `hub-directory-new`, whose only certificate
/// ends at [`GAP_UNTIL`].
fn gap_keyring() -> HubKeyring {
    let mut keyring = base_keyring();
    keyring
        .add(
            &new_directory_cert(CERT_ISSUED, GAP_UNTIL, HubKeyState::Active),
            t(NOW),
        )
        .unwrap();
    keyring
}

/// The renewal of that certificate, issued before it ends.
fn renewal() -> Vec<u8> {
    new_directory_cert(NOW, CERT_UNTIL, HubKeyState::Active)
}

/// A revocation answer with R `r` signed by `hub-directory-new`.
fn revoked_by_new(r: u64, answered: u64) -> Vec<u8> {
    standing_as(
        account(),
        "root",
        "device",
        answered,
        Some((r, device_revocation("device"))),
        "hub-directory-new",
    )
}

#[test]
fn a_candidate_survives_a_gap_in_its_signers_certificates() {
    let early = revoked_by_new(R, NOW - 60);
    // A fresh answer with a later R from the other directory key.
    let later_r = revoked_with(R + 100, GAP - 60);
    let resolved = |state: &mut DirectoryState, now: u64| {
        state
            .resolve([later_r.as_slice()], t(now))
            .unwrap()
            .device_key(&device_id("device"))
    };
    let revoked_at = |r: u64| Some((account(), KeyStatus::RevokedAt(t(r))));

    let mut state = DirectoryState::new(gap_keyring(), pins());
    state.verify_standing(&early, t(NOW)).unwrap();
    let evidence: Vec<Vec<u8>> = state.revocation_evidence().collect();
    // The certificate of its signer has ended, the answer is still fresh:
    // it does not count, and the later R does.
    assert_eq!(resolved(&mut state, GAP), revoked_at(R + 100));
    // The verifier learns the renewal: the earlier R counts again.
    state.keyring_mut().add(&renewal(), t(GAP)).unwrap();
    assert_eq!(resolved(&mut state, GAP), revoked_at(R));
    let (record, post_bytes, manifest_bytes) = published("device", R + 50, "hub-media");
    let result = state.verify_published_post(
        &record,
        &post_bytes,
        Some(&manifest_bytes),
        [later_r.as_slice()],
        None,
        None,
        t(GAP),
    );
    assert_eq!(result.map(|_| ()), Err(Error::WrongSigner));

    // The same when the verifier restarts in the gap and learns the
    // renewal after it loaded the evidence.
    let mut restarted = DirectoryState::new(gap_keyring(), pins()).with_clock_floor(t(GAP));
    for e in &evidence {
        restarted.restore_revocation(e, t(GAP)).unwrap();
    }
    assert_eq!(resolved(&mut restarted, GAP), revoked_at(R + 100));
    restarted.keyring_mut().add(&renewal(), t(GAP)).unwrap();
    assert_eq!(resolved(&mut restarted, GAP), revoked_at(R));

    // And when the answer first arrives in the gap: it fails section 11.3
    // then, and counts after the renewal.
    let mut late = DirectoryState::new(gap_keyring(), pins());
    assert_eq!(
        late.verify_standing(&early, t(GAP)).map(|_| ()),
        Err(Error::WrongSigner)
    );
    assert_eq!(resolved(&mut late, GAP), revoked_at(R + 100));
    late.keyring_mut().add(&renewal(), t(GAP)).unwrap();
    assert_eq!(resolved(&mut late, GAP), revoked_at(R));
}

#[test]
fn a_gap_answer_that_arrives_with_a_post_is_kept_as_pending() {
    // Section 10.3, step 2: the answer with R arrives with a post while its
    // signer's certificate has ended. It gives no standing to that post,
    // and it counts once the verifier learns the renewal.
    let early = revoked_by_new(R, NOW - 60);
    let later_r = revoked_with(R + 100, GAP - 60);
    let (record, post_bytes, manifest_bytes) = published("device", R + 50, "hub-media");
    let mut state = DirectoryState::new(gap_keyring(), pins());
    let verify = |state: &mut DirectoryState, standings: &[&[u8]]| {
        state
            .verify_published_post(
                &record,
                &post_bytes,
                Some(&manifest_bytes),
                standings.iter().copied(),
                None,
                None,
                t(GAP),
            )
            .map(|_| ())
    };
    // With the pending answer alone, the signer has no standing.
    assert_eq!(verify(&mut state, &[&early]), Err(Error::WrongSigner));
    // With the later R as well, the post received before it verifies.
    assert_eq!(verify(&mut state, &[&early, &later_r]), Ok(()));
    assert!(state.knows_revocation(&account(), &device_id("device")));
    // After the renewal, the kept answer's R counts without being sent
    // again, and the same post is refused.
    state.keyring_mut().add(&renewal(), t(GAP)).unwrap();
    assert_eq!(verify(&mut state, &[&later_r]), Err(Error::WrongSigner));
    assert_eq!(
        state
            .resolve([], t(GAP))
            .unwrap()
            .device_key(&device_id("device")),
        Some((account(), KeyStatus::RevokedAt(t(R))))
    );
}

#[test]
fn a_pending_candidate_goes_when_its_signer_is_retired_or_revoked() {
    let proof = revoked_with(R + 200, NOW - 600);
    let early = revoked_by_new(R, NOW - 60);
    for state_of_signer in [HubKeyState::Retired(t(NOW)), HubKeyState::Revoked(t(NOW))] {
        let mut state = DirectoryState::new(gap_keyring(), pins());
        state.verify_standing(&proof, t(NOW)).unwrap();
        state.verify_standing(&early, t(NOW)).unwrap();
        assert_eq!(state.revocation_evidence().count(), 2);
        // In the gap the answer is pending and kept.
        state.resolve([], t(GAP)).unwrap();
        assert_eq!(state.revocation_evidence().count(), 2);
        // The verifier learns that its signer is retired or revoked: the
        // answer is dropped, and a renewal does not bring it back.
        state
            .keyring_mut()
            .add(
                &new_directory_cert(NOW, GAP_UNTIL + DAY, state_of_signer),
                t(GAP),
            )
            .unwrap();
        state.keyring_mut().add(&renewal(), t(GAP)).unwrap();
        assert_eq!(
            state
                .resolve([], t(GAP))
                .unwrap()
                .device_key(&device_id("device")),
            Some((account(), KeyStatus::RevokedAt(t(R + 200))))
        );
        // The dropped answer stays only if it is the proof of the fact,
        // which is the answer with the smaller envelope bytes.
        let evidence: Vec<Vec<u8>> = state.revocation_evidence().collect();
        let expected = if early < proof {
            vec![
                evidence_record(PROOF, None, &early),
                evidence_record(CANDIDATE, None, &proof),
            ]
        } else {
            vec![evidence_record(PROOF | CANDIDATE, None, &proof)]
        };
        assert_eq!(evidence, expected);
    }
}

/// The role flag of a stored evidence record for the proof.
const PROOF: u8 = 0x01;
/// The role flag of a stored evidence record for a candidate for R.
const CANDIDATE: u8 = 0x02;

/// A stored evidence record: the tag, the flags, the bound `(min_r,
/// until)` if any, then `answer`.
fn evidence_record(roles: u8, bound: Option<(u64, u64)>, answer: &[u8]) -> Vec<u8> {
    let mut out = b"wsev".to_vec();
    match bound {
        None => out.push(roles),
        Some((min_r, until)) => {
            out.push(roles | 0x04);
            out.extend_from_slice(&min_r.to_be_bytes());
            out.extend_from_slice(&until.to_be_bytes());
        }
    }
    out.extend_from_slice(answer);
    out
}

/// The answer envelope of a stored evidence record.
fn answer_of(record: &[u8]) -> Vec<u8> {
    let rest = record.strip_prefix(&b"wsev"[..]).unwrap();
    let skip = if rest[0] & 0x04 == 0 { 1 } else { 17 };
    rest[skip..].to_vec()
}

#[test]
fn a_malformed_evidence_record_is_refused() {
    let answer = revoked_with(R, NOW - 60);
    let bound = [(R).to_be_bytes(), (NOW + 1000).to_be_bytes()].concat();
    let cases: Vec<Vec<u8>> = vec![
        // Cut short in its flags and in its bound.
        b"wsev".to_vec(),
        b"wsev\x07\0\0\0".to_vec(),
        // No role, an unknown flag, and a bound without the proof role.
        evidence_record(0, None, &answer),
        evidence_record(PROOF | 0x08, None, &answer),
        [&b"wsev\x06"[..], &bound, &answer].concat(),
        // The bound record of the format before roles.
        [&b"wsrb"[..], &bound, &answer].concat(),
    ];
    for bytes in cases {
        let mut state = state();
        assert_eq!(
            state.restore_revocation(&bytes, t(NOW)),
            Err(Error::Malformed)
        );
        assert!(!state.knows_revocation(&account(), &device_id("device")));
    }
    // A bare answer is the proof and a candidate.
    let mut state = state();
    state.restore_revocation(&answer, t(NOW)).unwrap();
    let stored: Vec<Vec<u8>> = state.revocation_evidence().collect();
    assert_eq!(
        stored,
        vec![evidence_record(PROOF | CANDIDATE, None, &answer)]
    );
}

/// A stored proof record that is also a candidate, with the bound of
/// dropped candidates.
fn bound_record(min_r: u64, until: u64, proof: &[u8]) -> Vec<u8> {
    evidence_record(PROOF | CANDIDATE, Some((min_r, until)), proof)
}

#[test]
fn an_expired_bound_never_tightens_a_live_one() {
    // A candidate with R that counts, a live bound with minimum R, and two
    // expired bounds with an earlier minimum: one whose deadline has
    // passed and one whose deadline is exactly now.
    let proof = revoked_with(R, NOW - 60);
    let live = bound_record(R, NOW + 1000, &proof);
    let expired = bound_record(R - 20, NOW - 1, &proof);
    let at_deadline = bound_record(R - 20, NOW, &proof);
    let orders = [
        [&live, &expired, &at_deadline],
        [&expired, &live, &at_deadline],
        [&at_deadline, &expired, &live],
        [&live, &at_deadline, &expired],
    ];
    for order in orders {
        let mut state = state().with_clock_floor(t(NOW));
        for record in order {
            state.restore_revocation(record, t(NOW)).unwrap();
        }
        // Only the live bound is in force, and R is at its minimum.
        assert_eq!(
            state
                .resolve([], t(NOW))
                .unwrap()
                .device_key(&device_id("device")),
            Some((account(), KeyStatus::RevokedAt(t(R))))
        );
        let stored: Vec<Vec<u8>> = state.revocation_evidence().collect();
        assert_eq!(stored, vec![live.clone()]);
    }
    // The live bound still holds a later R back.
    let mut state = state().with_clock_floor(t(NOW));
    state
        .restore_revocation(&bound_record(R - 20, NOW + 1000, &proof), t(NOW))
        .unwrap();
    state.restore_revocation(&expired, t(NOW)).unwrap();
    assert_eq!(
        state
            .resolve([], t(NOW))
            .unwrap()
            .device_key(&device_id("device")),
        None
    );
}

#[test]
fn a_bound_record_from_the_network_is_not_a_bound() {
    // A candidate with R, then bytes in the form of a bound record that
    // would hold every R back for good, arriving where answers from the
    // network arrive.
    let proof = revoked_with(R, NOW - 60);
    let forged = bound_record(0, u64::MAX, &proof);
    let mut state = state();
    state.verify_standing(&proof, t(NOW)).unwrap();
    assert!(state.verify_standing(&forged, t(NOW)).is_err());
    let resolved = state.resolve([forged.as_slice()], t(NOW)).unwrap();
    assert_eq!(
        resolved.device_key(&device_id("device")),
        Some((account(), KeyStatus::RevokedAt(t(R))))
    );
    // A post the hub received before R still verifies with the forged
    // bytes among its answers.
    let (record, post_bytes, manifest_bytes) = published("device", R - 100, "hub-media");
    state
        .verify_published_post(
            &record,
            &post_bytes,
            Some(&manifest_bytes),
            [forged.as_slice()],
            None,
            None,
            t(NOW),
        )
        .unwrap();
    // The state stored no bound.
    let stored: Vec<Vec<u8>> = state.revocation_evidence().collect();
    assert_eq!(
        stored,
        vec![evidence_record(PROOF | CANDIDATE, None, &proof)]
    );
}

#[test]
fn the_state_refuses_a_clock_that_went_back() {
    let answer = standing("device", NOW - 60, None);
    let stale_at = NOW - 60 + FRESH;
    let mut state = state();
    assert_eq!(
        state
            .resolve([answer.as_slice()], t(stale_at))
            .unwrap()
            .device_key(&device_id("device")),
        None
    );
    assert_eq!(state.clock_floor(), t(stale_at));
    // The answer was seen as expired. A lower reading does not bring it
    // back.
    assert_eq!(
        state.resolve([answer.as_slice()], t(NOW)).map(|_| ()),
        Err(Error::ClockWentBack)
    );
    assert_eq!(
        state.verify_standing(&answer, t(NOW)).map(|_| ()),
        Err(Error::ClockWentBack)
    );
    assert_eq!(
        state.restore_revocation(&revoked_with(R, NOW - 60), t(NOW)),
        Err(Error::ClockWentBack)
    );
    let statement = root_statement(account(), "root", NOW - 60);
    assert_eq!(
        state.pin(&account(), &statement, &[], t(NOW)).map(|_| ()),
        Err(Error::ClockWentBack)
    );
    // The same after a restart with the stored floor.
    let mut restarted = DirectoryState::new(base_keyring(), pins()).with_clock_floor(t(stale_at));
    assert_eq!(
        restarted.resolve([answer.as_slice()], t(NOW)).map(|_| ()),
        Err(Error::ClockWentBack)
    );
    // A lower stored floor does not lower it.
    let restarted = restarted.with_clock_floor(t(NOW));
    assert_eq!(restarted.clock_floor(), t(stale_at));
}

#[test]
fn a_routine_directory_rotation_retires_the_old_key_after_its_answers_expire() {
    use ws_protocol::limits::MIN_DIRECTORY_KEY_RETIREMENT_DELAY_SECS as DELAY;
    assert_eq!(DELAY, 87_000);
    // The hub switches to the successor at T. The old key's last answer
    // has answered at T.
    let switch = NOW;
    let last = standing("device", switch, None);
    let retirement = HubKeyCertificate::new(
        HubKeyRole::Directory,
        dkey("hub-directory").verifying_key(),
        t(switch + DELAY),
        t(switch + DELAY + 30 * DAY),
        HubKeyState::Retired(t(switch)),
    )
    .unwrap()
    .sign(&dkey("hub-root"))
    .unwrap();
    let verify = |keyring: &HubKeyring, now: u64| {
        SignedKeyStanding::from_bytes(&last)
            .unwrap()
            .verify(keyring, &pins(), t(now))
            .map(|_| ())
    };
    // One second before a verifier can add the retirement, the answer
    // still counts, and the certificate is not yet valid.
    let before = switch + DELAY - 300 - 1;
    let mut keyring = base_keyring();
    assert_eq!(verify(&keyring, before), Ok(()));
    assert_eq!(
        keyring.add(retirement.as_bytes(), t(before)),
        Err(Error::NotYetValid)
    );
    // At the earliest time a verifier adds it, the answer has expired
    // anyway: the retirement takes nothing that was still fresh.
    let earliest = switch + DELAY - 300;
    assert_eq!(verify(&keyring, earliest), Err(Error::Expired));
    keyring.add(retirement.as_bytes(), t(earliest)).unwrap();
    assert_eq!(verify(&keyring, earliest), Err(Error::WrongSigner));
}

/// When the certificates of the tie keys other than `hub-directory-tie-2`
/// end, without renewal.
const TIE_UNTIL: u64 = NOW + 1000;
/// When a verifier first finds those certificates ended.
const TIE_LATER: u64 = TIE_UNTIL + 300;

/// Every order of `items`, by Heap's algorithm.
fn permutations<T: Clone>(items: &[T]) -> Vec<Vec<T>> {
    fn heap<T: Clone>(k: usize, items: &mut Vec<T>, out: &mut Vec<Vec<T>>) {
        if k <= 1 {
            out.push(items.clone());
            return;
        }
        for i in 0..k {
            heap(k - 1, items, out);
            let j = if k.is_multiple_of(2) { i } else { 0 };
            items.swap(j, k - 1);
        }
    }
    let mut out = Vec::new();
    heap(items.len(), &mut items.to_vec(), &mut out);
    out
}

/// The records of one snapshot, restored at one `now`, give the same state
/// in any order, and it resolves as the state the snapshot came from.
/// Records of different snapshots, or restored at different times, have no
/// such guarantee. The second half adds two records by hand and pins what
/// the reference implementation does with that mixed evidence.
#[test]
fn restoring_one_snapshot_at_one_time_gives_the_same_state_in_any_order() {
    // The five cap answers: the state keeps four and a bound for the fifth.
    let chain: Vec<Vec<u8>> = (0..5)
        .map(|i| revoked_with(R + 10 * (i + 1), NOW + 100 * i))
        .collect();
    let now = NOW + 400;
    let mut state = state();
    for answer in &chain {
        state.verify_standing(answer, t(now)).unwrap();
    }
    let mut records: Vec<Vec<u8>> = state.revocation_evidence().collect();
    assert_eq!(records.len(), 4);

    let sixth = revoked_with(R + 60, NOW + 300 + FRESH - 60);
    let outcome = |state: &DirectoryState| {
        let mut evidence: Vec<Vec<u8>> = state.revocation_evidence().collect();
        evidence.sort();
        let at = |at: u64| {
            state
                .clone()
                .resolve([sixth.as_slice()], t(at))
                .unwrap()
                .device_key(&device_id("device"))
        };
        (
            evidence,
            at(now),
            at(NOW + 300 + FRESH),
            at(NOW + 400 + FRESH),
        )
    };
    let restored_in = |order: &[Vec<u8>]| {
        let mut restarted = DirectoryState::new(base_keyring(), pins()).with_clock_floor(t(now));
        for record in order {
            restarted.restore_revocation(record, t(now)).unwrap();
        }
        outcome(&restarted)
    };

    // The snapshot as the state emitted it, in the rotations of that order
    // and of its reverse: each gives the evidence and the resolutions of
    // the state it came from.
    let never_stopped = outcome(&state);
    let mut reversed = records.clone();
    reversed.reverse();
    for start in [&records, &reversed] {
        for by in 0..start.len() {
            let mut order = start.clone();
            order.rotate_left(by);
            assert_eq!(restored_in(&order), never_stopped);
        }
    }

    // A twin of the second answer: the same signer, R and answered at,
    // with a sign-out instead of a device revocation.
    records.push(standing(
        "device",
        NOW + 100,
        Some((R + 20, sign_out("device"))),
    ));
    // A stale answer with an earlier R, in a bound record whose deadline is
    // exactly now: it proves the fact and nothing else.
    let stale = KeyStanding::new(
        account(),
        t(now - FRESH),
        t(CERTIFIED_AT),
        device_certificate("device"),
        Some((
            t(R - DAY),
            revocation_by(account(), "root", "device", R - DAY - 10),
        )),
    )
    .unwrap()
    .sign(&dkey("hub-directory"))
    .unwrap();
    records.push(bound_record(R - 20, now, stale.as_bytes()));

    // Every rotation of the records and of their reverse, and every 120th
    // of all 720 orders: restoring is slow enough in a debug build that
    // all of them would take minutes.
    let n = records.len();
    let mut reversed = records.clone();
    reversed.reverse();
    let mut orders: Vec<Vec<Vec<u8>>> = Vec::new();
    for base in [&records, &reversed] {
        for k in 0..n {
            let mut rotated = base.clone();
            rotated.rotate_left(k);
            orders.push(rotated);
        }
    }
    orders.extend(permutations(&records).into_iter().step_by(120));
    let mut first = None;
    for order in orders {
        let got = restored_in(&order);
        match &first {
            None => first = Some(got),
            Some(expected) => assert_eq!(&got, expected),
        }
    }
    let (_, at_now, held, after) = first.unwrap();
    let revoked_at = |r: u64| Some((account(), KeyStatus::RevokedAt(t(r))));
    assert_eq!(at_now, revoked_at(R + 10));
    // The first four have expired and the fifth still passes: the bound
    // keeps the sixth answer's R from counting.
    assert_eq!(held, None);
    assert_eq!(after, revoked_at(R + 60));
}

/// The base keyring with the five tie keys, where the tie key with the
/// smallest key id has a long certificate and the other four have
/// certificates that end at [`TIE_UNTIL`]. Returns the keyring and the
/// tie key names, smallest key id first.
fn smallest_lasts_keyring() -> (HubKeyring, Vec<String>) {
    let mut names: Vec<String> = (1..=5).map(|i| format!("hub-directory-tie-{i}")).collect();
    names.sort_by_key(|name| device_id(name));
    let mut keyring = base_keyring();
    for (i, name) in names.iter().enumerate() {
        let until = if i == 0 { CERT_UNTIL } else { TIE_UNTIL };
        let certificate = HubKeyCertificate::new(
            HubKeyRole::Directory,
            dkey(name).verifying_key(),
            t(CERT_ISSUED),
            t(until),
            HubKeyState::Active,
        )
        .unwrap()
        .sign(&dkey("hub-root"))
        .unwrap();
        keyring.add(certificate.as_bytes(), t(NOW)).unwrap();
    }
    (keyring, names)
}

#[test]
fn a_restart_never_makes_the_proof_the_cap_dropped_a_candidate() {
    let (keyring, names) = smallest_lasts_keyring();
    let answer = |signer: &str, r: u64, answered: u64| {
        standing_as(
            account(),
            "root",
            "device",
            answered,
            Some((r, device_revocation("device"))),
            signer,
        )
    };
    // The greatest R goes to the signer with the smallest key id, whose
    // certificate lasts. The four kept answers come from the others; the
    // first of them expires before the dropped one.
    let dropped = answer(&names[0], R + 50, NOW);
    let kept = [
        answer(&names[1], R, R),
        answer(&names[2], R + 10, NOW),
        answer(&names[3], R + 20, NOW),
        answer(&names[4], R + 30, NOW),
    ];
    let first_expires = R + FRESH;
    let dropped_expires = NOW + FRESH;

    let mut never_stopped = DirectoryState::new(keyring.clone(), pins());
    never_stopped.verify_standing(&dropped, t(NOW)).unwrap();
    for k in &kept {
        never_stopped.verify_standing(k, t(NOW)).unwrap();
    }
    // The cap dropped the answer with the greatest R, and its envelope is
    // the smallest, so it is the proof, stored as the proof only.
    let stored: Vec<Vec<u8>> = never_stopped.revocation_evidence().collect();
    assert_eq!(stored.len(), 5);
    assert!(stored.contains(&evidence_record(
        PROOF,
        Some((R + 50, dropped_expires)),
        &dropped
    )));
    let resolved = |state: &mut DirectoryState, now: u64| {
        state
            .resolve([], t(now))
            .unwrap()
            .device_key(&device_id("device"))
    };
    assert_eq!(
        resolved(&mut never_stopped, TIE_LATER - 1),
        Some((account(), KeyStatus::RevokedAt(t(R))))
    );

    // Snapshots after the kept signers' certificates end, and after the
    // first kept answer expires too, restored at the same time and later.
    let later = [
        TIE_LATER,
        first_expires,
        dropped_expires - 1,
        dropped_expires,
    ];
    for (snapshot_at, restore_at) in [
        (TIE_LATER, TIE_LATER),
        (TIE_LATER, first_expires),
        (first_expires, first_expires),
    ] {
        let mut original = never_stopped.clone();
        assert_eq!(resolved(&mut original, snapshot_at), None);
        let records: Vec<Vec<u8>> = original.revocation_evidence().collect();
        for order in [false, true] {
            let mut list = records.clone();
            if order {
                list.reverse();
            }
            let mut restarted =
                DirectoryState::new(keyring.clone(), pins()).with_clock_floor(t(snapshot_at));
            for record in &list {
                restarted.restore_revocation(record, t(restore_at)).unwrap();
            }
            let mut same = original.clone();
            for &now in later.iter().filter(|&&now| now >= restore_at) {
                assert_eq!(
                    resolved(&mut restarted, now),
                    resolved(&mut same, now),
                    "snapshot at {snapshot_at}, restored at {restore_at}, resolved at {now}"
                );
                // Nothing counts but the dropped answer, which the bound
                // holds back.
                assert_eq!(resolved(&mut same, now), None);
            }
        }
    }
}

#[test]
fn intake_order_decides_whether_the_cap_drops_an_answer() {
    // Five answers from one signer with R and answered at increasing, and
    // a sixth with the R of the first and the answered at of the second,
    // which covers both.
    let chain: Vec<Vec<u8>> = (0..5)
        .map(|i| revoked_with(R + 10 * (i + 1), NOW + 100 * i))
        .collect();
    let covering = revoked_with(R + 10, NOW + 100);
    let intake = NOW + 400;
    let mut chain_first = state();
    for answer in chain.iter().chain([&covering]) {
        chain_first.verify_standing(answer, t(intake)).unwrap();
    }
    let mut covering_first = state();
    for answer in [&covering].into_iter().chain(chain.iter()) {
        covering_first.verify_standing(answer, t(intake)).unwrap();
    }
    // Chain first: the cap dropped the fifth before the sixth freed two
    // slots, and the bound keeps it. Covering first: no cap drop.
    // The candidates each state stores, and whether it stores a bound.
    let stored = |state: &DirectoryState| {
        let records: Vec<Vec<u8>> = state.revocation_evidence().collect();
        let mut candidates: Vec<Vec<u8>> = records
            .iter()
            .filter(|e| e[4] & CANDIDATE != 0)
            .map(|e| answer_of(e))
            .collect();
        candidates.sort();
        (candidates, records.iter().any(|e| e[4] & 0x04 != 0))
    };
    let sorted = |mut v: Vec<Vec<u8>>| {
        v.sort();
        v
    };
    assert_eq!(
        stored(&chain_first),
        (
            sorted(vec![covering.clone(), chain[2].clone(), chain[3].clone()]),
            true
        )
    );
    assert_eq!(
        stored(&covering_first),
        (
            sorted(vec![
                covering.clone(),
                chain[2].clone(),
                chain[3].clone(),
                chain[4].clone()
            ]),
            false
        )
    );

    // The answers that pass at a time, by their answered at: every answer
    // here was authenticated, so the R resolution uses must be no later
    // than the earliest R among them.
    let answered: Vec<(u64, u64)> = (0..5)
        .map(|i| (NOW + 100 * i, R + 10 * (i + 1)))
        .chain([(NOW + 100, R + 10)])
        .collect();
    let earliest_passing = |now: u64| {
        answered
            .iter()
            .filter(|(at, _)| now < at + FRESH)
            .map(|(_, r)| *r)
            .min()
    };
    let revoked_at = |r: u64| Some((account(), KeyStatus::RevokedAt(t(r))));
    for now in [
        intake,
        NOW + 100 + FRESH,
        NOW + 300 + FRESH - 1,
        NOW + 300 + FRESH,
        NOW + 400 + FRESH - 1,
        NOW + 400 + FRESH,
    ] {
        let a = chain_first
            .resolve([], t(now))
            .unwrap()
            .device_key(&device_id("device"));
        let b = covering_first
            .resolve([], t(now))
            .unwrap()
            .device_key(&device_id("device"));
        for got in [a, b] {
            match (got, earliest_passing(now)) {
                (None, _) => {}
                (Some((_, KeyStatus::RevokedAt(r))), Some(min)) => assert!(r.as_secs() <= min),
                other => panic!("at {now}: {other:?}"),
            }
        }
        if now < NOW + 300 + FRESH {
            assert_eq!(a, b);
            assert_eq!(a, revoked_at(earliest_passing(now).unwrap()));
        } else if now < NOW + 400 + FRESH {
            // Only the fifth answer passes. The state that holds the bound
            // leaves the key out; the other uses the fifth answer's R.
            assert_eq!(earliest_passing(now), Some(R + 50));
            assert_eq!(a, None);
            assert_eq!(b, revoked_at(R + 50));
        } else {
            // Every answer has expired, and so has the bound.
            assert_eq!(earliest_passing(now), None);
            assert_eq!((a, b), (None, None));
        }
    }
}

#[test]
fn time_sums_saturate_at_the_largest_u64() {
    const MAX: u64 = u64::MAX;
    let issued = MAX - DAY;
    let certificate = |key: &str, role, until: u64, state| {
        HubKeyCertificate::new(role, dkey(key).verifying_key(), t(issued), t(until), state)
            .unwrap()
            .sign(&dkey("hub-root"))
            .unwrap()
            .as_bytes()
            .to_vec()
    };
    let keyring_until = |until: u64| {
        let mut keyring = HubKeyring::new(dkey("hub-root").verifying_key()).unwrap();
        let directory = certificate(
            "hub-directory",
            HubKeyRole::Directory,
            until,
            HubKeyState::Active,
        );
        keyring.add(&directory, t(issued)).unwrap();
        keyring
    };

    // Section 11.2: a key is usable before its latest valid until plus
    // the skew. For a valid until of the largest u64 minus 1, that
    // deadline saturates at the largest u64.
    let keyring = keyring_until(MAX - 1);
    let id = device_id("hub-directory");
    assert!(
        keyring
            .usable(HubKeyRole::Directory, &id, t(MAX - 1))
            .is_ok()
    );
    assert_eq!(
        keyring.usable(HubKeyRole::Directory, &id, t(MAX)).err(),
        Some(Error::WrongSigner)
    );

    // Section 10.1: an answer dated the largest u64 minus 1 has a
    // freshness deadline of the largest u64.
    let certified = MAX - 10 * DAY;
    let r = MAX - 3000;
    let device_cert =
        DeviceCertificate::new(account(), dkey("device").verifying_key(), t(certified))
            .unwrap()
            .sign(&dkey("root"))
            .unwrap();
    let revocation = Revocation::Device(
        DeviceRevocation::new(account(), device_id("device"), t(r - 10))
            .sign(&dkey("root"))
            .unwrap(),
    );
    let answer = KeyStanding::new(
        account(),
        t(MAX - 1),
        t(certified),
        device_cert,
        Some((t(r), revocation)),
    )
    .unwrap()
    .sign(&dkey("hub-directory"))
    .unwrap()
    .as_bytes()
    .to_vec();
    // One second before it, the answer counts.
    let mut state = DirectoryState::new(keyring.clone(), pins());
    assert!(state.verify_standing(&answer, t(MAX - 1)).is_ok());
    assert!(state.knows_revocation(&account(), &device_id("device")));
    // An answer whose signer's certificate has ended while it is fresh is
    // kept as pending, near the top of the range too.
    let mut lapsed = DirectoryState::new(keyring_until(MAX - 400), pins());
    assert_eq!(
        lapsed.verify_standing(&answer, t(MAX - 1)).err(),
        Some(Error::WrongSigner)
    );
    assert!(lapsed.knows_revocation(&account(), &device_id("device")));
    // At the largest u64 the signer's certificate has ended and the answer
    // has expired by the saturated deadline: it is not pending, so the
    // state does not keep it. An exact sum would keep it.
    let mut at_max = DirectoryState::new(keyring.clone(), pins());
    assert_eq!(
        at_max.verify_standing(&answer, t(MAX)).err(),
        Some(Error::WrongSigner)
    );
    assert!(!at_max.knows_revocation(&account(), &device_id("device")));

    // The floor takes the largest u64 and keeps it.
    assert!(at_max.resolve([], t(MAX)).is_ok());
    assert_eq!(at_max.clock_floor(), t(MAX));
    assert_eq!(
        at_max.resolve([], t(MAX - 1)).err(),
        Some(Error::ClockWentBack)
    );

    // Section 6.4: the cut-offs of a grant key retired at the largest u64
    // minus 1 saturate.
    let mut keyring = HubKeyring::new(dkey("hub-root").verifying_key()).unwrap();
    let grant = certificate(
        "hub-grant-retired",
        HubKeyRole::Grant,
        MAX,
        HubKeyState::Retired(t(MAX - 1)),
    );
    keyring.add(&grant, t(issued)).unwrap();
    let cutoffs = keyring
        .standing(&device_id("hub-grant-retired"))
        .unwrap()
        .grant_cutoffs()
        .unwrap();
    assert_eq!(
        (cutoffs.grants, cutoffs.leases, cutoffs.delist_pages),
        (t(MAX), t(MAX), t(MAX))
    );
}

#[test]
fn a_stale_answer_beside_a_passing_one_still_lets_the_post_verify() {
    // Two answers for the same device key and account: one past its
    // freshness deadline, one that passes.
    let stale = standing("device", NOW - FRESH, None);
    let fresh = standing("device", NOW - 60, None);
    let (record, post_bytes, manifest_bytes) = published("device", NOW - 100, "hub-media");
    for answers in [[&stale, &fresh], [&fresh, &stale]] {
        let mut state = state();
        let resolved = state.resolve(answers.map(Vec::as_slice), t(NOW)).unwrap();
        assert_eq!(
            resolved.device_key(&device_id("device")),
            Some((account(), KeyStatus::Active))
        );
        state
            .verify_published_post(
                &record,
                &post_bytes,
                Some(&manifest_bytes),
                answers.map(Vec::as_slice),
                None,
                None,
                t(NOW),
            )
            .unwrap();
    }
    // The stale answer alone gives no standing: the signer is left out and
    // the post is refused.
    let result = state().verify_published_post(
        &record,
        &post_bytes,
        Some(&manifest_bytes),
        [stale.as_slice()],
        None,
        None,
        t(NOW),
    );
    assert_eq!(result.map(|_| ()), Err(Error::WrongSigner));
}
