//! The directory's answers to other modules through `HubDirectory`: the
//! standings asked for, and the certificates a viewer needs to verify
//! them, signed for no one else.

mod common;

use std::collections::BTreeSet;

use axum::http::StatusCode;
use common::*;
use sqlx::PgPool;
use ws_core::{LookupError, SignedAnswers};
use ws_protocol::KeyId;
use ws_protocol::directory::{HubKeyRole, HubKeyState, HubKeyring};

fn media_key_id() -> KeyId {
    KeyId::of(working(&MEDIA_SEED).verifying_key())
}

fn directory_key_id() -> KeyId {
    KeyId::of(working(&DIRECTORY_SEED).verifying_key())
}

async fn answers(site: &Site, device_keys: &[KeyId], hub_keys: &[KeyId]) -> SignedAnswers {
    site.state
        .hub_directory()
        .unwrap_or_else(|| panic!("no hub directory"))
        .answers(&site.state, device_keys, hub_keys)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
}

/// The key ids of `answers`' certificates, each verified under the hub
/// root key at `now`.
fn certified(answers: &SignedAnswers, now: u64) -> BTreeSet<KeyId> {
    let mut keyring =
        HubKeyring::new(hub_root().verifying_key()).unwrap_or_else(|err| panic!("{err}"));
    for certificate in &answers.hub_key_certificates {
        keyring
            .add(certificate, t(now))
            .unwrap_or_else(|err| panic!("{err}"));
    }
    keyring.keys().map(|(id, _)| *id).collect()
}

#[sqlx::test(migrations = false)]
async fn answers_without_standings_carry_only_the_hub_keys_asked_for(pool: PgPool) {
    let site = Site::start(pool).await;
    let answers = answers(&site, &[], &[media_key_id()]).await;
    assert!(answers.key_standings.is_empty());
    assert_eq!(certified(&answers, START), BTreeSet::from([media_key_id()]));

    let none = self::answers(&site, &[], &[]).await;
    assert!(none.key_standings.is_empty());
    assert!(none.hub_key_certificates.is_empty());
}

/// A page of posts by several authors costs no look at their root keys once the
/// answers are stored: each could have 32 changes to verify.
#[sqlx::test(migrations = false)]
async fn stored_answers_are_served_without_the_root_keys_of_their_accounts(pool: PgPool) {
    let site = Site::start(pool).await;
    let mut keys = Vec::new();
    for seed in 1..=2 {
        let author = site.account(seed).await;
        keys.push(site.device(&author, seed + 100).await.key_id());
    }
    let signed = answers(&site, &keys, &[]).await.key_standings;
    assert_eq!(signed.len(), 2);
    sqlx::query("ALTER TABLE test_identity.accounts RENAME TO not_read")
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(answers(&site, &keys, &[]).await.key_standings, signed);
}

#[sqlx::test(migrations = false)]
async fn answers_with_standings_carry_the_directory_key_certificate(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.account(1).await;
    let phone = site.device(&quill, 11).await;

    let answers = answers(&site, &[phone.key_id()], &[media_key_id()]).await;
    assert_eq!(answers.key_standings.len(), 1);
    assert_eq!(
        certified(&answers, START),
        BTreeSet::from([media_key_id(), directory_key_id()])
    );
    let verified = verify_standing(&site, &quill, &answers.key_standings[0], START)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(verified.device_key_id(), phone.key_id());
}

/// A device key that a hub key certificate the directory loaded also
/// names, here as a grant key. A verifier leaves it out of a post's
/// answers (section 10.3, step 5), so the directory answers no standing
/// for it, and a caller that needs one reads again. The directory names it
/// among the certified hub keys.
#[sqlx::test(migrations = false)]
async fn answers_leave_out_a_device_key_that_is_also_a_hub_key(pool: PgPool) {
    let seed = [21u8; 32];
    let mut certificates = hub_certificates(DEFAULT_LIFETIME);
    certificates.push(certificate(
        &seed,
        HubKeyRole::Grant,
        START,
        START + DEFAULT_LIFETIME,
        HubKeyState::Active,
    ));
    let site = Site::build(pool, certificates, Vec::new(), |d| d).await;
    let quill = site.account(1).await;
    let phone = site.device_of_seed(&quill, &seed).await;
    let tablet = site.device(&quill, 12).await;
    let hub = site
        .state
        .hub_directory()
        .unwrap_or_else(|| panic!("no hub directory"));
    assert_eq!(
        hub.certified_hub_keys(&[tablet.key_id(), phone.key_id(), phone.key_id()]),
        vec![phone.key_id()]
    );

    let answers = answers(&site, &[phone.key_id(), tablet.key_id()], &[]).await;
    let answered: Vec<KeyId> = answers.standings.iter().map(|s| s.key_id).collect();
    assert_eq!(answered, vec![tablet.key_id()]);
    assert_eq!(answers.key_standings.len(), 1);

    let alone = self::answers(&site, &[phone.key_id()], &[]).await;
    assert!(alone.standings.is_empty());
    assert!(alone.key_standings.is_empty());
    assert!(alone.hub_key_certificates.is_empty());
}

/// The refusal of a hub key whose certificates ran out stands when the
/// system clock steps back.
#[sqlx::test(migrations = false)]
async fn a_hub_key_that_ran_out_stays_refused_after_the_clock_steps_back(pool: PgPool) {
    let mut certificates = hub_certificates(200);
    certificates.pop();
    certificates.push(certificate(
        &MEDIA_SEED,
        HubKeyRole::Media,
        START,
        START + 100,
        HubKeyState::Active,
    ));
    let site = Site::build(pool, certificates, Vec::new(), |d| d).await;
    let quill = site.account(1).await;
    let device = site.device(&quill, 11).await;
    let phone = device.key_id();
    answers(&site, &[phone], &[media_key_id()]).await;
    let hub = site
        .state
        .hub_directory()
        .unwrap_or_else(|| panic!("no hub directory"));
    for at in [START + 100, START] {
        site.set_clock(at).await;
        let refused = hub.answers(&site.state, &[phone], &[media_key_id()]).await;
        assert!(matches!(refused, Err(LookupError::HubKeyUnusable(_))));
    }
    // The same for the key that signed the stored answer itself.
    for at in [START + 200, START] {
        site.set_clock(at).await;
        let refused = site.standing(&device).await;
        assert_eq!(refused.status, StatusCode::SERVICE_UNAVAILABLE);
    }
}
