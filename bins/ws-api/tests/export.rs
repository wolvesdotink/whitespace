//! The sealed account export and the hub's keys: the export header is
//! signed by the directory key that the directory module loaded and
//! checked at start, the answer carries that key's certificates, the
//! export is fenced by the active hub key configuration, and it is signed
//! only inside the directory key's certified time (section 10.9 of
//! `docs/protocol/identity.md`).
//!
//! The opening in `Setup::export` uses a keyring that holds only the hub
//! root key, as a device does.

use crate::common;

use std::sync::Arc;

use axum::http::StatusCode;
use common::devices::{Setup, now};
use common::hub::{self, DIRECTORY_SEED, MEDIA_SEED};
use sqlx::PgPool;
use ws_directory::CertificateFile;
use ws_identity::ManualClock;
use ws_protocol::KeyId;
use ws_protocol::directory::{HubKeyRole, HubKeyState, SignedHubKeyCertificate};
use ws_protocol::identity::SignedExportHeader;

const DAY: u64 = 86_400;

/// A time well ahead of the real time, so the test clock decides every
/// reading of the hub clock.
fn ahead() -> u64 {
    now().as_secs() + 100_000
}

fn file(name: &str, seed: &[u8; 32], role: HubKeyRole, from: u64, until: u64) -> CertificateFile {
    CertificateFile {
        name: name.to_owned(),
        bytes: hub::certificate(seed, role, from, until, HubKeyState::Active),
    }
}

fn directory_key_id() -> KeyId {
    KeyId::of(hub::working(&DIRECTORY_SEED).verifying_key())
}

/// The export header and the certificates of a sealed export, read from
/// its framing (section 10.9): the preamble, the header, the certificates.
fn framing(sealed: &[u8]) -> (SignedExportHeader, Vec<Vec<u8>>) {
    assert_eq!(&sealed[..5], b"wsxb\x01", "the preamble");
    let length = |at: usize| {
        let bytes: [u8; 4] = sealed[at..at + 4]
            .try_into()
            .unwrap_or_else(|_| panic!("a length"));
        usize::try_from(u32::from_be_bytes(bytes)).unwrap_or(usize::MAX)
    };
    let header_len = length(5);
    let header = SignedExportHeader::from_bytes(&sealed[9..9 + header_len])
        .unwrap_or_else(|err| panic!("{err}"));
    let mut at = 9 + header_len;
    let count = usize::from(sealed[at]);
    at += 1;
    let mut certificates = Vec::new();
    for _ in 0..count {
        let len = length(at);
        certificates.push(sealed[at + 4..at + 4 + len].to_vec());
        at += 4 + len;
    }
    (header, certificates)
}

/// The header is signed by the directory key of the hub's settings, the
/// one the directory checked at start, and the answer carries that key's
/// certificate and no other.
#[sqlx::test(migrations = false)]
async fn the_header_is_signed_by_the_directory_key_the_directory_checked(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let device = setup.device().await;
    let (reply, bundle) = setup.export(&device).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert!(bundle.is_some());
    let (header, certificates) = framing(&reply.body);
    assert_eq!(header.signer_key_id(), directory_key_id());
    assert_eq!(certificates.len(), 1);
    let root = hub::root();
    let certificate = SignedHubKeyCertificate::from_bytes(&certificates[0])
        .and_then(|signed| signed.verify(root.verifying_key(), now()))
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(certificate.contents().key_id(), directory_key_id());
    assert_eq!(certificate.contents().role(), HubKeyRole::Directory);
}

/// A renewed directory key: the answer carries every certificate of the
/// key that the hub holds, the first and its renewal, and none of the
/// media key, and a device that holds only the hub root key opens it, also
/// after the first certificate ended.
#[sqlx::test(migrations = false)]
async fn a_renewed_directory_key_carries_every_certificate_of_the_key(pool: PgPool) {
    let t = ahead();
    let first = file(
        "directory.cert",
        &DIRECTORY_SEED,
        HubKeyRole::Directory,
        t - 60 * DAY,
        t + 20 * DAY,
    );
    let renewal = file(
        "directory-renewal.cert",
        &DIRECTORY_SEED,
        HubKeyRole::Directory,
        t - 10 * DAY,
        t + 80 * DAY,
    );
    let settings = hub::settings(vec![
        file(
            "media.cert",
            &MEDIA_SEED,
            HubKeyRole::Media,
            t - 60,
            t + 80 * DAY,
        ),
        first.clone(),
        renewal.clone(),
    ]);
    let clock = Arc::new(ManualClock::new(t));
    let setup = Setup::start_manual(pool, clock.clone(), settings)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let device = setup.device().await;
    let (reply, bundle) = setup.export(&device).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert!(bundle.is_some());
    let (header, certificates) = framing(&reply.body);
    assert_eq!(header.signer_key_id(), directory_key_id());
    assert_eq!(certificates, vec![first.bytes, renewal.bytes]);

    // After the first certificate ended, the renewal alone certifies the
    // key, and the export still carries both.
    clock.set(t + 30 * DAY);
    let device = setup.device().await;
    let (reply, bundle) = setup.export(&device).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert!(bundle.is_some());
    assert_eq!(framing(&reply.body).1.len(), 2);
}

/// The export signs a header only inside the directory key's certified
/// time, with no clock skew, at the hub clock reading the header carries.
/// The directory's own signing window starts 300 seconds earlier, so a
/// hub can start and serve directory answers while it answers exports
/// with 503 `export_unavailable`. The same holds once the certificates
/// ended while the hub runs.
#[sqlx::test(migrations = false)]
async fn an_export_outside_the_directory_keys_certified_time_is_unavailable(pool: PgPool) {
    let t = ahead();
    // Issued 100 seconds after the start, within the 300 seconds a start
    // accepts, and valid for 10 days.
    let issued = t + 100;
    let until = issued + 10 * DAY;
    let settings = hub::settings(vec![
        file(
            "media.cert",
            &MEDIA_SEED,
            HubKeyRole::Media,
            t - 60,
            t + 30 * DAY,
        ),
        file(
            "directory.cert",
            &DIRECTORY_SEED,
            HubKeyRole::Directory,
            issued,
            until,
        ),
    ]);
    let clock = Arc::new(ManualClock::new(t));
    let setup = Setup::start_manual(pool, clock.clone(), settings)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let device = setup.device().await;
    // Before the earliest issued at: the directory answers, the export
    // does not.
    let reply = setup.send(common::get("/directory/hub-keys")).await;
    assert_eq!(reply.status, StatusCode::OK);
    let (reply, _) = setup.export(&device).await;
    let problem = reply.assert_problem(StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(problem["code"], "export_unavailable");

    clock.set(issued);
    let (reply, bundle) = setup.export(&device).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert!(bundle.is_some());
    let (header, _) = framing(&reply.body);
    assert_eq!(header.signer_key_id(), directory_key_id());

    // The last second of the certificate, then its end.
    clock.set(until - 1);
    let (reply, bundle) = setup.export(&device).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert!(bundle.is_some());
    clock.set(until);
    let (reply, _) = setup.export(&device).await;
    let problem = reply.assert_problem(StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(problem["code"], "export_unavailable");
}

/// The export is fenced like every other use of the directory key: once
/// another process activated a different hub key configuration, a process
/// still on the earlier one signs no export header and answers 503
/// `hub_key_unusable`. The refusal leaves no slot or lock: a process on
/// the active configuration exports the same account at once.
#[sqlx::test(migrations = false)]
async fn an_export_of_a_process_whose_configuration_is_not_active_is_refused(pool: PgPool) {
    let earlier = Setup::start(pool.clone()).await;
    let device = earlier.device().await;
    let (reply, _) = earlier.export(&device).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);

    // Another start with one more certificate, a renewal of the directory
    // key, activates another configuration.
    let at = now().as_secs();
    let mut certificates = hub::certificates(at);
    let renewal = file(
        "directory-renewal.cert",
        &DIRECTORY_SEED,
        HubKeyRole::Directory,
        at - 30,
        at + 60 * DAY,
    );
    certificates.push(renewal.clone());
    let clock = ws_identity::IdentityDirectory::new();
    let (media_key, directory) = ws_api::load_hub_keys(&pool, &clock, hub::settings(certificates))
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    let (reply, bundle) = earlier.export(&device).await;
    let problem = reply.assert_problem(StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(problem["code"], "hub_key_unusable");
    assert!(bundle.is_none());

    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    let state = ws_api::state(
        &registry,
        pool.clone(),
        earlier.audience,
        media_key,
        hub::franking_keys(),
        directory,
    );
    let app = ws_api::app(&registry, state, ws_api::config::Limits::default())
        .unwrap_or_else(|err| panic!("{err}"));
    // The same hub with the app of the process on the active
    // configuration.
    let active = Setup { app, ..earlier };
    let (reply, bundle) = active.export(&device).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert!(bundle.is_some());
    // The certificates of the directory key that the hub holds now: the
    // renewal and the earlier start's, every one of them for that key.
    let (header, carried) = framing(&reply.body);
    assert_eq!(header.signer_key_id(), directory_key_id());
    assert!(carried.len() >= 2);
    assert!(carried.contains(&renewal.bytes));
    let root = hub::root();
    for certificate in &carried {
        let verified = SignedHubKeyCertificate::from_bytes(certificate)
            .and_then(|signed| signed.verify(root.verifying_key(), now()))
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(verified.contents().key_id(), directory_key_id());
    }
}
